#[allow(dead_code)]
mod common;

use dolos::{
    job::{HistoryEntry, JobState},
    log::{ChecklistStatus, Parser, StepOutcome},
    stats::{Rates, by_model},
    watch::Watcher,
};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Output, Stdio},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

fn apply(kind: &str, events: &[Value]) -> JobState {
    let mut job = JobState::new(format!("trial.{kind}.jsonl").into());
    let mut parser = Parser::new(job.worker());
    for event in events {
        if let Some(event) = parser.parse(&event.to_string(), None) {
            job.apply_event(event, UNIX_EPOCH);
        }
    }
    job
}

fn outcomes(job: &JobState) -> Vec<StepOutcome> {
    let steps = (0..job.history.len()).filter_map(|i| match &job.history[i] {
        HistoryEntry::Step(step) => Some(step.outcome.clone()),
        _ => None,
    });
    steps.collect()
}

fn messages(job: &JobState) -> Vec<&str> {
    let texts = (0..job.history.len()).filter_map(|i| match &job.history[i] {
        HistoryEntry::StatusMessage(_, text) => Some(text.as_str()),
        HistoryEntry::FinalReport(_, report) => Some(report.response.as_str()),
        _ => None,
    });
    texts.collect()
}

#[test]
fn a_real_stream_shows_its_commands_checklist_model_and_report() {
    let job = common::replay("walk.freehand", 13);
    assert!(!job.ended());
    assert_eq!(job.checklist[1].status, ChecklistStatus::InProgress);
    assert_eq!(job.last_failed.as_ref().unwrap().command, "cargo-nope test");

    let job = common::replay("walk.freehand", usize::MAX);
    let model = job.model.as_ref().unwrap();
    assert_eq!(model.name, "gpt-6.3-astra");
    assert_eq!(model.effort.as_deref(), Some("max"));
    assert_eq!(job.worktree_name().as_deref(), Some("repo-demo"));
    assert_eq!(
        outcomes(&job),
        [
            StepOutcome::ExitCode(0),
            StepOutcome::ExitCode(0),
            StepOutcome::ExitCode(127),
            StepOutcome::Terminated,
            StepOutcome::ExitCode(0),
        ]
    );
    assert!(job.ended() && job.stop_reason().is_none());
    assert!(
        job.checklist
            .iter()
            .all(|item| item.status == ChecklistStatus::Done)
    );
    assert_eq!(
        messages(&job),
        ["Done: added src/new.rs and changed src/lib.rs."]
    );
    assert_eq!(job.tokens_used(), 240);
}

#[test]
fn times_come_from_the_log_and_not_from_when_dolos_read_it() {
    let log = "tests/fixtures/freehand/walk.freehand.jsonl".into();
    let mut watcher = Watcher::new(vec![log], true);
    watcher.poll(SystemTime::now(), &mut 0).unwrap();
    let job = &watcher.jobs[0];
    assert_eq!(
        job.run_elapsed(SystemTime::now()),
        Some(Duration::from_secs(32))
    );
    assert_eq!(
        job.last_activity_at,
        Some(UNIX_EPOCH + Duration::from_secs(1_797_922_527))
    );
}

#[test]
fn only_the_last_line_of_output_says_how_a_command_ended() {
    let run = |result: &str| {
        let job = apply(
            "freehand",
            &[
                json!({"type":"session","id":"s"}),
                json!({"type":"tool_start","name":"bash","args":{"command":"./x"}}),
                json!({"type":"tool_end","name":"bash","result":result}),
            ],
        );
        outcomes(&job).remove(0)
    };
    assert_eq!(
        run("[exit 0, 0.1s]\n[exit 3, 12.5s]"),
        StepOutcome::ExitCode(3)
    );
    assert_eq!(run("[exit -9, 0.1s]"), StepOutcome::ExitCode(-9));
    assert_eq!(run("[killed after 600s timeout]"), StepOutcome::Terminated);
    for bad in ["", "[exit 0]", "[exit zero, 1s]"] {
        assert_eq!(run(bad), StepOutcome::Error(bad.into()), "{bad}");
    }
}

#[test]
fn text_ends_at_the_next_step_and_a_retry_starts_it_again() {
    let job = apply(
        "freehand",
        &[
            json!({"type":"session","id":"s"}),
            json!({"type":"text","delta":"Half a sen"}),
            json!({"type":"retry","reason":"overloaded","attempt":1}),
            json!({"type":"text","delta":"Reading "}),
            json!({"type":"reasoning","delta":"private"}),
            json!({"type":"text","delta":"the code."}),
            json!({"type":"tool_start","name":"bash","args":{"command":"ls"}}),
        ],
    );
    assert_eq!(messages(&job), ["Reading the code."]);
    assert_eq!(outcomes(&job), [StepOutcome::Running]);
}

#[test]
fn a_resumed_session_adds_only_its_own_usage_and_failures_are_not_successes() {
    let end = |status: &str, output: u64| {
        json!({"type":"result","status":status,"summary":"Usage limit reached",
            "usage":{"input_tokens":output * 10,"output_tokens":output,"cost_usd":0.0}})
    };
    let start = json!({"type":"session","id":"s","model":"gpt-6.3-astra","effort":"max"});
    let first = [start.clone(), end("done", 100)];
    let mut job = apply("freehand", &first);
    assert_eq!((job.run_count, job.tokens_used()), (1, 100));
    for status in ["stopped_usage_limit", "error", "stopped_max_turns"] {
        job = apply(
            "freehand",
            &[first.as_slice(), &[start.clone(), end(status, 150)]].concat(),
        );
        assert_eq!((job.run_count, job.tokens_used()), (2, 150));
        assert_eq!(
            job.stop_reason(),
            Some("status FAILED: Usage limit reached"),
            "{status}"
        );
    }
    job = apply("freehand", &[start, end("replied", 5)]);
    assert!(job.stop_reason().is_none());
}

#[test]
fn a_claude_stream_shows_its_commands_checklist_model_and_report() {
    let job = common::replay("walk.claude", 10);
    assert!(!job.ended());
    assert_eq!(job.checklist[1].status, ChecklistStatus::InProgress);
    assert_eq!(job.last_failed.as_ref().unwrap().exit_code, 127);

    let job = common::replay("walk.claude", 16);
    let model = job.model.as_ref().unwrap();
    assert_eq!(model.label(), "claude-opus-5-6 xhigh");
    assert_eq!(
        outcomes(&job),
        [0, 0, 0, 127, 143, 1].map(StepOutcome::ExitCode)
    );
    assert!(job.ended() && job.stop_reason().is_none());
    assert!(
        job.checklist
            .iter()
            .all(|item| item.status == ChecklistStatus::Done)
    );
    assert_eq!(
        messages(&job),
        ["Done: added src/new.rs and changed src/lib.rs."]
    );
    assert_eq!(job.tokens_used(), 240);

    let job = common::replay("walk.claude", usize::MAX);
    assert_eq!((job.run_count, job.tokens_used()), (2, 280));
    let jobs = [job];
    let rows = by_model(&jobs);
    let ((worker, model), stats) = rows.iter().next().unwrap();
    assert_eq!((*worker, stats.completed), ("claude", 2));
    assert_eq!(stats.cost(model, &Rates::default()), "$0.0182");
}

#[test]
fn claude_failures_and_other_tools_keep_their_meaning() {
    let start =
        json!({"type":"system","subtype":"init","session_id":"s","model":"claude-opus-5-6"});
    let call = |id: &str, name: &str, input: Value| {
        json!({"type":"assistant","message":{"content":[
            {"type":"tool_use","id":id,"name":name,"input":input}]}})
    };
    let end = |id: &str, bad: bool, content: Value| {
        json!({"type":"user","message":{"content":[
            {"type":"tool_result","tool_use_id":id,"is_error":bad,"content":content}]}})
    };
    let events = [
        start.clone(),
        call("a", "Bash", json!({"command":"./x"})),
        call("b", "Edit", json!({"file_path":"/w/lib.rs"})),
        end("b", false, json!("ok")),
        end(
            "a",
            true,
            json!([{"type":"text","text":"Permission denied\nmore"}]),
        ),
    ];
    assert_eq!(
        outcomes(&apply("claude", &events)),
        [
            StepOutcome::Error("Permission denied".into()),
            StepOutcome::Done
        ]
    );
    for (result, reason) in [
        (
            json!({"type":"result","subtype":"success","is_error":true,"result":"Not logged in"}),
            "Not logged in",
        ),
        (
            json!({"type":"result","subtype":"error_max_turns","is_error":true}),
            "error_max_turns",
        ),
    ] {
        let job = apply("claude", &[start.clone(), result]);
        let expected = format!("status FAILED: {reason}");
        assert_eq!(job.stop_reason(), Some(expected.as_str()));
    }
}

const STUB: &str = r#"#!/bin/sh
case "$1 $2" in "auth status"|"status ") exit "${SIGNED_OUT:-0}";; esac
env > "$OUT/env"
echo "$PWD" > "$OUT/pwd"
printf '%s\n' "$@" > "$OUT/args"
echo 'activity' >&2
[ -n "$DIES" ] && exit 3
case $0 in
  *agy) echo '{"event":"init","conversation_id":"session-7","init":{"model":"gemini-4-neon-xhigh"}}'
    echo '{"event":"result","result":{"conversation_id":"session-7","status":"SUCCESS","response":"ok"}}'
    exit;;
  *claude) echo '{"type":"system","subtype":"init","session_id":"session-7","model":"claude-opus-5-6"}';;
  *) echo '{"type":"session","id":"session-7"}';;
esac
echo 'edited by a shell' > made.rs
echo '{"type":"result","status":"done","summary":"ok","subtype":"success","is_error":false,"result":"ok"}'
"#;

fn script(root: &Path, name: &str, kind: &str, set: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new("bash");
    cmd.arg(format!("skills/fable-agy-pipeline/scripts/{name}-bash.sh"))
        .arg(kind)
        .arg("demo")
        .arg(root.join("task.md"))
        .env("PIPELINE_ENV", "/dev/null")
        .env("PIPELINE_REPO", root.join("work tree"))
        .env("PIPELINE_LOGS", root)
        .env("PIPELINE_BRIEFS", root)
        .env("PIPELINE_SANDBOX", "off")
        .env("PIPELINE_CLAUDE_HOME", root.join("claude home"))
        .env("FREEHAND_HOME", root.join("state"))
        .env("HOME", root)
        .env("OUT", root)
        .env("PATH", format!("{}:/usr/bin:/bin", root.display()));
    for name in [
        "WORKTREES",
        "BASE",
        "BRANCH_PREFIX",
        "WRITABLE",
        "CLAUDE_BILLING",
    ] {
        cmd.env_remove(format!("PIPELINE_{name}"));
    }
    cmd.envs(set.iter().copied()).output().unwrap()
}

fn install(path: &Path, body: &str) {
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

fn setup(root: &Path) {
    let repo = root.join("work tree");
    let git = |args: &[&str]| {
        let done = Command::new("git").args(args).output().unwrap();
        assert!(done.status.success(), "{done:?}");
    };
    let at = repo.to_str().unwrap();
    git(&["init", "-q", "-b", "main", at]);
    git(&[
        "-C",
        at,
        "-c",
        "user.name=Example",
        "-c",
        "user.email=example@example.com",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "--allow-empty",
        "-qm",
        "initial",
    ]);
    fs::write(root.join("task.md"), "Local test").unwrap();
    install(&root.join("freehand"), STUB);
    install(&root.join("claude"), STUB);
    install(&root.join("agy"), STUB);
}

#[test]
fn the_launcher_logs_what_dolos_needs_and_resumes_the_session() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    setup(root);
    let result = script(root, "launch", "freehand", &[]);
    assert!(result.status.success(), "{result:?}");
    let tree = root.join("work tree-demo");
    let seen = |name: &str| fs::read_to_string(root.join(name)).unwrap();
    assert_eq!(seen("pwd").trim(), tree.to_str().unwrap());
    let args = seen("args");
    assert!(args.contains("--json\n--model\ngpt-6.3-astra\n--effort\nmax\n"));
    assert!(!args.contains("Start every command with"), "{args}");

    let mut watcher = Watcher::new(vec![root.into()], true);
    watcher.poll(SystemTime::now(), &mut 0).unwrap();
    let job = &watcher.jobs[0];
    assert_eq!(job.model.as_ref().unwrap().label(), "gpt-6.3-astra max");
    assert_eq!(job.cwd.as_deref(), tree.to_str());
    assert!(job.ended() && job.stop_reason().is_none());

    let result = script(root, "resume", "freehand", &[]);
    assert!(result.status.success(), "{result:?}");
    assert!(seen("args").starts_with("--resume\nsession-7\n-p\n"));
    watcher.poll(SystemTime::now(), &mut 0).unwrap();
    assert_eq!(watcher.jobs[0].run_count, 2);
}

#[test]
fn a_worker_that_dies_is_shown_as_stopped() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    setup(root);
    let result = script(root, "launch", "freehand", &[("DIES", "1")]);
    assert_eq!(result.status.code(), Some(3), "{result:?}");
    let mut watcher = Watcher::new(vec![root.into()], true);
    watcher.poll(SystemTime::now(), &mut 0).unwrap();
    assert!(
        watcher.jobs[0]
            .stop_reason()
            .unwrap()
            .contains("without a result")
    );
    let result = script(root, "resume", "freehand", &[]);
    assert_eq!(result.status.code(), Some(1), "{result:?}");
}

#[test]
fn freehand_is_sandboxed_unless_the_config_says_otherwise() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    setup(root);
    install(
        &root.join("bwrap"),
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$OUT/box\"\nwhile [ \"$1\" != -- ]; do shift; done\nshift\nexec \"$@\"\n",
    );
    let extra = root.join("cache dir");
    let held = root.join("build x/holdback-1.md");
    fs::create_dir(root.join("build x")).unwrap();
    fs::write(&held, "secret").unwrap();
    fs::write(root.join("build x/stage-1.md"), "open").unwrap();
    let on = [
        ("PIPELINE_SANDBOX", "on"),
        ("PIPELINE_WRITABLE", extra.to_str().unwrap()),
    ];
    let result = script(root, "launch", "freehand", &on);
    assert!(result.status.success(), "{result:?}");
    let box_args = fs::read_to_string(root.join("box")).unwrap();
    assert!(box_args.contains("--ro-bind\n/\n/\n"), "{box_args}");
    let writable: Vec<_> = box_args.split("--bind\n").skip(1).collect();
    let writable: Vec<_> = writable.iter().filter_map(|s| s.lines().next()).collect();
    let expected = [&root.join("work tree-demo"), &root.join("state"), &extra];
    assert_eq!(writable, expected.map(|p| p.to_str().unwrap()));
    let hidden = format!("--ro-bind\n/dev/null\n{}\n", held.display());
    assert_eq!(box_args.matches("/dev/null").count(), 1, "{box_args}");
    assert!(box_args.contains(&hidden), "{box_args}");
    assert!(
        box_args.contains("--unsetenv\nPIPELINE_BRIEFS\n"),
        "{box_args}"
    );
}

#[test]
fn the_claude_worker_has_one_tool_and_its_own_sign_in() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    setup(root);
    let seen = |name: &str| fs::read_to_string(root.join(name)).unwrap();
    let outer = [
        ("ANTHROPIC_API_KEY", "billed-per-token"),
        ("ANTHROPIC_BASE_URL", "http://caller"),
        ("CLAUDE_CODE_OAUTH_TOKEN", "caller"),
        ("CLAUDECODE", "1"),
    ];
    let result = script(root, "launch", "claude", &outer);
    assert!(result.status.success(), "{result:?}");
    let args = seen("args");
    for part in [
        "\n--model\nclaude-opus-5-6\n--effort\nxhigh\n",
        "\n--tools\nBash\n--allowedTools\nBash\n--setting-sources\n\n--strict-mcp-config\n",
        "workers/claude.md\n",
        "meter.py",
    ] {
        assert!(args.contains(part), "{part}: {args}");
    }
    let env = seen("env");
    let home = root.join("claude home");
    assert!(env.contains(&format!("CLAUDE_CONFIG_DIR={}\n", home.display())));
    for (name, _) in outer {
        assert!(!env.contains(&format!("{name}=")), "{name}");
    }
    let result = script(root, "resume", "claude", &[]);
    assert!(result.status.success(), "{result:?}");
    assert!(seen("args").starts_with("--resume\nsession-7\n-p\n"));
    let mut watcher = Watcher::new(vec![root.into()], true);
    watcher.poll(SystemTime::now(), &mut 0).unwrap();
    let job = &watcher.jobs[0];
    assert_eq!(job.model.as_ref().unwrap().label(), "claude-opus-5-6 xhigh");
    assert_eq!((job.run_count, job.stop_reason()), (2, None));

    let api = [
        outer[0],
        ("PIPELINE_CLAUDE_BILLING", "api"),
        ("SIGNED_OUT", "1"),
    ];
    assert!(script(root, "launch", "claude", &api).status.success());
    assert!(seen("env").contains("ANTHROPIC_API_KEY=billed-per-token"));
    let result = script(root, "launch", "claude", &[("SIGNED_OUT", "1")]);
    assert_eq!(result.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&result.stderr).contains("claude auth login"));
}

#[test]
fn the_agy_worker_has_one_tool_and_the_same_launcher() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    setup(root);
    let seen = |name: &str| fs::read_to_string(root.join(name)).unwrap();
    let result = script(root, "launch", "agy", &[]);
    assert!(result.status.success(), "{result:?}");
    let args = seen("args");
    assert!(
        args.starts_with("--no-server\n--agent\ndolos-bash\n-p\n"),
        "{args}"
    );
    assert!(args.contains("\n--model\ngemini-4-neon-xhigh\n"), "{args}");
    assert!(!args.contains("in the foreground"), "{args}");
    assert_eq!(
        seen(".gemini/config/agents/dolos-bash.md"),
        include_str!("../skills/fable-agy-pipeline/workers/agy.md")
    );
    let result = script(root, "resume", "agy", &[]);
    assert!(result.status.success(), "{result:?}");
    assert!(seen("args").contains("\n--conversation\nsession-7\n-p\n"));
    let mut watcher = Watcher::new(vec![root.into()], true);
    watcher.poll(SystemTime::now(), &mut 0).unwrap();
    assert_eq!(
        (watcher.jobs[0].run_count, watcher.jobs[0].stop_reason()),
        (2, None)
    );
}

#[test]
fn the_meter_counts_each_reply_once() {
    let temp = tempfile::tempdir().unwrap();
    let log = temp.path().join("transcript.jsonl");
    let reply = |id: &str, call: &str, read: u64, out: u64| {
        json!({"type":"assistant","timestamp":"2026-12-22T08:00:00.000Z",
            "message":{"id":id,"model":"claude-opus-5-6","content":[{"type":"tool_use","id":call}],
            "usage":{"input_tokens":10,"cache_read_input_tokens":read,"cache_creation_input_tokens":1000,
                "cache_creation":{"ephemeral_1h_input_tokens":1000},"output_tokens":out}}})
        .to_string()
    };
    let lines = [
        reply("one", "a", 0, 500),
        reply("one", "b", 0, 500),
        reply("two", "c", 1_000_000, 100_000),
        "{\"half\":".into(),
    ];
    fs::write(&log, lines.join("\n")).unwrap();
    let mut meter = Command::new("python3")
        .arg("skills/fable-agy-pipeline/scripts/meter.py")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let hook = json!({"hook_event_name":"PostToolUse","tool_use_id":"c","transcript_path":log});
    write!(meter.stdin.take().unwrap(), "{hook}").unwrap();
    let output = meter.wait_with_output().unwrap();
    let output: Value = serde_json::from_slice(&output.stdout).unwrap();
    let line = output["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    let expected = "[harness] turn 2 | context 1001010 tokens | total in 1002020 (cached 1000000) out 100500 | $2.23 | ";
    assert!(line.starts_with(expected), "{line}");
}

#[test]
fn without_a_config_the_launcher_uses_the_repository_it_is_run_in() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    setup(&root);
    let repo = root.join("work tree");
    let here = std::env::current_dir().unwrap();
    let run = |action: &str, dir: &Path, signed_out: &str| {
        let scripts = here.join("skills/fable-agy-pipeline/scripts");
        Command::new("bash")
            .arg(scripts.join(format!("{action}-bash.sh")))
            .args(["freehand", "demo", "../task.md"])
            .current_dir(dir)
            .env_clear()
            .env("HOME", &root)
            .env("OUT", &root)
            .env("SIGNED_OUT", signed_out)
            .env("PIPELINE_SANDBOX", "off")
            .env("PATH", format!("{}:/usr/bin:/bin", root.display()))
            .output()
            .unwrap()
    };
    let result = run("launch", &repo, "1");
    assert_eq!(result.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&result.stderr).contains("freehand login"));
    assert!(
        !root.join("work tree-demo").exists(),
        "nothing is made before the sign-in"
    );

    let result = run("launch", &repo, "0");
    assert!(result.status.success(), "{result:?}");
    let logs = root.join(".local/state/dolos/work tree");
    let printed = String::from_utf8_lossy(&result.stdout).into_owned();
    assert!(
        printed.contains(&format!("dolos '{}'", logs.display())),
        "{printed}"
    );
    let mut watcher = Watcher::new(vec![logs], true);
    watcher.poll(SystemTime::now(), &mut 0).unwrap();
    assert_eq!(
        watcher.jobs[0].cwd.as_deref(),
        root.join("work tree-demo").to_str()
    );
    let status = Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(root.join("work tree-demo"))
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&status.stdout), "?? made.rs\n");
    assert!(run("resume", &repo, "0").status.success());

    let outside = root.join("elsewhere");
    fs::create_dir(&outside).unwrap();
    let result = run("launch", &outside, "0");
    assert_eq!(result.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&result.stderr).contains("inside a Git repository"));
}

#[test]
fn packing_warns_about_what_would_stop_a_worker() {
    let temp = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
    let root = temp.path().canonicalize().unwrap();
    let briefs = root.join("briefs");
    fs::create_dir(&briefs).unwrap();
    fs::write(briefs.join("plan.md"), "").unwrap();
    fs::write(root.join("notes.md"), "").unwrap();
    let pack = |brief: String| {
        fs::write(briefs.join("stage-1.md"), brief).unwrap();
        let output = Command::new("python3")
            .arg("skills/fable-agy-pipeline/scripts/pack.py")
            .args([&root.join("tree"), &briefs.join("stage-1.md")])
            .env("PIPELINE_ENV", "/dev/null")
            .env("PIPELINE_BRIEFS", &briefs)
            .env_remove("PIPELINE_SHARED_ROOTS")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stderr).unwrap()
    };
    let at = |name: &str| root.join(name).display().to_string();
    let quiet = pack(format!(
        "Done means the test passes. See {} and https://example.com/usr/bin, src/usr/bin, /dev/null or /no/such/file.",
        at("briefs/plan.md")
    ));
    assert_eq!(quiet, "");
    let loud = pack(format!("Follow {}.", at("notes.md")));
    assert!(
        loud.contains(&format!("outside the brief folders: {}", at("notes.md"))),
        "{loud}"
    );
    assert!(loud.contains("Done means"), "{loud}");
}

#[test]
fn the_decision_log_only_grows() {
    let temp = tempfile::tempdir().unwrap();
    let log = |cells: &[&str]| {
        Command::new("python3")
            .arg("skills/fable-agy-pipeline/scripts/log.py")
            .arg(temp.path())
            .args(cells)
            .output()
            .unwrap()
            .status
            .success()
    };
    assert!(log(&[
        "1",
        "held check",
        "touches\tmoney\nand roles",
        "abc123",
        "passed"
    ]));
    assert!(log(&[
        "1",
        "landed",
        "all checks passed",
        "def456",
        "on main"
    ]));
    assert!(
        !log(&["1", "landed", "", "def456", "on main"]),
        "every cell is needed"
    );
    assert!(!log(&["1", "landed"]));
    let rows = fs::read_to_string(temp.path().join("decisions.tsv")).unwrap();
    let rows: Vec<Vec<_>> = rows.lines().map(|row| row.split('\t').collect()).collect();
    assert_eq!(
        rows[0],
        ["when", "stage", "what", "why", "evidence", "result"]
    );
    assert_eq!(
        rows[1][1..],
        [
            "1",
            "held check",
            "touches money and roles",
            "abc123",
            "passed"
        ]
    );
    assert_eq!((rows.len(), rows[2].len()), (3, 6));
}

#[test]
fn the_example_config_builds_with_claude_and_checks_with_another_vendor() {
    let example = include_str!("../skills/fable-agy-pipeline/pipeline.env.example");
    for line in [
        "PIPELINE_ARCHITECT=opus-architect",
        "PIPELINE_WORKER=claude",
        "PIPELINE_BACKUP_WORKER=freehand",
    ] {
        assert!(example.lines().any(|l| l == line), "{line}");
    }
    let architect = include_str!("../skills/fable-agy-pipeline/agents/opus-architect.md");
    assert!(architect.contains("\nmodel: claude-opus-5-6\n"));
}

#[test]
fn a_finished_row_shows_what_happened_not_a_heading() {
    let temp = tempfile::tempdir().unwrap();
    for (job, report, shown) in [
        (
            "held",
            "- [x] Run them\n\n## Results\n\n**All four checks passed.** No failures.",
            "All four checks passed.",
        ),
        (
            "table",
            "| Check | Result |\n|---|---|\n| one | PASS |\n\nOne check passed.",
            "One check passed.",
        ),
        ("only", "## Done", "Done"),
    ] {
        let start = json!({"type":"session","session":"s","model":"m","at":1_797_922_500_000_u64});
        let end = json!({"type":"result","status":"done","summary":report,"session":"s","model":"m",
            "usage":{"model_calls":1,"tool_calls":0,"input_tokens":1,"output_tokens":1},"at":1_797_922_527_000_u64});
        fs::write(
            temp.path().join(format!("{job}.freehand.jsonl")),
            format!("{start}\n{end}\n"),
        )
        .unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_dolos"))
            .args(["--snapshot", "--size", "120x20"])
            .arg(temp.path())
            .output()
            .unwrap();
        let screen = String::from_utf8(output.stdout).unwrap();
        let row = screen
            .lines()
            .find(|line| line.contains(&format!("{job} [freehand]")))
            .unwrap();
        assert!(row.contains(&format!("  {shown}")), "{row}");
        assert!(!row.contains("**") && !row.contains('#'), "{row}");
    }
}

#[test]
fn a_stage_lands_only_with_a_verdict_on_the_code_it_lands() {
    let temp = tempfile::tempdir().unwrap();
    let (tree, build) = (temp.path().join("tree"), temp.path().join("build"));
    fs::create_dir_all(&build).unwrap();
    fs::create_dir(&tree).unwrap();
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .current_dir(&tree)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    let save = |name: &str, text: &str| {
        fs::write(tree.join(name), text).unwrap();
        git(&["add", name]);
        git(&["commit", "-qm", name]);
        git(&["rev-parse", "HEAD"])
    };
    let script = |name: &str, args: &[&str]| {
        let output = Command::new("python3")
            .arg(format!("skills/fable-agy-pipeline/scripts/{name}"))
            .args(args)
            .output()
            .unwrap();
        let said = [output.stdout, output.stderr].concat();
        (output.status.success(), String::from_utf8(said).unwrap())
    };
    let folder = build.to_str().unwrap();
    let land = || script("landing.py", &[folder, "1", tree.to_str().unwrap(), "main"]);
    let verdict = |commit: &str, result: &str| {
        assert!(
            script(
                "log.py",
                &[folder, "1", "held check", "money", commit, result]
            )
            .0
        );
    };
    let refused = |why: &str| {
        let (ok, said) = land();
        assert!(!ok && said.contains(why), "{said}");
    };

    git(&["init", "-qb", "main"]);
    save("pay.py", "a = 1\nb = 2\nc = 3\nd = 4\ne = 5\nf = 6\n");
    git(&["switch", "-qc", "stage"]);
    let built = save("pay.py", "a = 1\nb = 2\nc = 3\nd = 4\ne = 5\nf = 60\n");
    assert!(land().0, "a stage without held-back checks may land");

    fs::write(build.join("holdback-1.md"), "").unwrap();
    refused("no \"held check\" row");
    verdict(&built, "not proven");
    refused("not proven");
    verdict(&built, "passed");
    assert!(land().0);

    git(&["switch", "-q", "main"]);
    save("pay.py", "a = 10\nb = 2\nc = 3\nd = 4\ne = 5\nf = 6\n");
    git(&["switch", "-q", "stage"]);
    git(&["merge", "-q", "--no-edit", "main"]);
    save("test_held.py", "");
    let (ok, said) = land();
    assert!(
        ok && said.contains("read it: test_held.py"),
        "a merge keeps the verdict: {said}"
    );

    fs::write(tree.join("pay.py"), "loose").unwrap();
    refused("uncommitted");
    let fixed = save("pay.py", "a = 10\nb = 2\nc = 3\nd = 4\ne = 5\nf = 61\n");
    refused("changed after its held check");
    verdict(&fixed, "passed");
    assert!(land().0);
}
