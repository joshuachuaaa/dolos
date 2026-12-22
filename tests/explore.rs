use dolos::{job::JobStatus, watch::Watcher};
use serde_json::Value;
use std::{
    env, fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
    process::Command,
    time::SystemTime,
};

// A local executable captures the CLI contract. Tests never consult a provider.
fn setup(dir: &Path, script: &str) -> Command {
    let repo = dir.join("repo");
    let src = repo.join("source");
    fs::create_dir_all(src.join("src")).unwrap();
    fs::write(repo.join("outside.txt"), "outside").unwrap();
    fs::write(src.join("src/lib.rs"), "first").unwrap();
    fs::write(src.join(".env"), "private").unwrap();
    fs::write(src.join("opencode.json"), "untrusted").unwrap();
    fs::write(src.join("key.pem"), "private").unwrap();
    fs::write(src.join("bin"), [0u8, 255]).unwrap();
    fs::create_dir(src.join("sub")).unwrap();
    fs::write(src.join("sub/outside.txt"), "original").unwrap();
    symlink("../outside.txt", src.join("link")).unwrap();
    for args in [["init", "-q"], ["add", "."]] {
        assert!(
            Command::new("git")
                .current_dir(&repo)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    fs::rename(src.join("sub"), src.join("renamed")).unwrap();
    symlink("..", src.join("sub")).unwrap();
    fs::write(src.join("untracked.rs"), "private").unwrap();
    fs::write(src.join("src/lib.rs"), "current").unwrap();

    let stub = dir.join("opencode");
    fs::write(&stub, format!("#!/bin/sh\nset -eu\n{script}\n")).unwrap();
    fs::set_permissions(stub, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(
        dir.join("events"),
        include_str!("fixtures/opencode/walk.opencode.jsonl"),
    )
    .unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_dolos"));
    cmd.current_dir(dir)
        .env("TEST_ROOT", dir)
        .env(
            "PATH",
            format!("{}:{}", dir.display(), env::var("PATH").unwrap()),
        )
        .env(
            "DOLOS_OPENCODE_MODEL",
            "examplecloud/lumen-labs/Lumen-2.1-Flash-fast#max",
        )
        .args([
            "--explore",
            "repo/source",
            "test.opencode.jsonl",
            "--a literal question",
        ]);
    cmd
}

fn watch(dir: &Path) -> Watcher {
    let mut w = Watcher::new(vec![dir.into()], true);
    w.poll(SystemTime::now(), &mut 0).unwrap();
    w
}

#[test]
fn explore_limits_the_snapshot_and_logs_only_tool_targets_and_messages() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut cmd = setup(
        root,
        r#"
        pwd > "$TEST_ROOT/cwd"
        printf '%s' "$OPENCODE_CONFIG_CONTENT" > "$TEST_ROOT/config"
        test "$*" = "run --standalone --archived --format json --agent dolos-explore --model examplecloud/lumen-labs/Lumen-2.1-Flash-fast#max"
        test "$(cat)" = "--a literal question"
        test "$(find . -type f)" = "./src/lib.rs"
        test "$(cat src/lib.rs)" = current
        test "$(stat -c "%a" .)" = 700
        cat "$TEST_ROOT/events"
    "#,
    );
    let out = cmd.output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.stdout, b"See src/lib.rs:4 for the parser.\n");
    let temp = fs::read_to_string(root.join("cwd")).unwrap();
    assert!(!Path::new(temp.trim()).exists());
    let config: Value = serde_json::from_slice(&fs::read(root.join("config")).unwrap()).unwrap();
    let rules = config["agents"]["dolos-explore"]["permissions"]
        .as_array()
        .unwrap();
    assert_eq!(
        rules[0],
        serde_json::json!({"action":"*", "resource":"*", "effect":"deny"})
    );
    assert_eq!(
        rules[1..]
            .iter()
            .map(|r| r["action"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["read", "glob", "grep"]
    );
    let path = root.join("test.opencode.jsonl");
    let log = fs::read_to_string(&path).unwrap();
    assert!(!log.contains("private"));
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let w = watch(root);
    let job = &w.jobs[0];
    assert_eq!(job.status_at(SystemTime::now()), JobStatus::Finished);
    assert_eq!(job.run_count, 1);
    assert_eq!(job.worktree_name().unwrap(), "source");
    assert_eq!(
        job.model.as_ref().unwrap().label(),
        "Lumen-2.1-Flash-fast#max"
    );
    assert_eq!(job.tokens_used(), 60);
    assert!(!cmd.output().unwrap().status.success());
    assert_eq!(fs::read_to_string(&path).unwrap(), log);
}

#[test]
fn incomplete_or_failed_process_never_publishes_success() {
    for script in [
        r#"cat "$TEST_ROOT/events"; exit 37"#,
        r#"head -n 13 "$TEST_ROOT/events""#,
        r#"echo '{"type":"error","error":{"message":"provider offline"}}'"#,
        r#"echo 'broken'"#,
    ] {
        let dir = tempfile::tempdir().unwrap();
        let out = setup(dir.path(), script).output().unwrap();
        assert!(!out.status.success());
        assert!(out.stdout.is_empty());
        let w = watch(dir.path());
        assert_eq!(w.jobs[0].status_at(SystemTime::now()), JobStatus::Stopped);
        assert_eq!(
            w.jobs[0]
                .history
                .iter()
                .filter(|h| matches!(h, dolos::job::HistoryEntry::FinalReport(..)))
                .count(),
            1
        );
    }
}

#[test]
fn interrupted_exploration_reaps_the_worker_and_removes_its_copy() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let out = setup(
        root,
        r#"
        pwd > "$TEST_ROOT/cwd"
        kill -INT "$PPID"
        sleep 4
    "#,
    )
    .output()
    .unwrap();
    assert!(!out.status.success());
    let temp = fs::read_to_string(root.join("cwd")).unwrap();
    assert!(!Path::new(temp.trim()).exists());
    let w = watch(root);
    assert!(w.jobs[0].stop_reason().unwrap().contains("cancelled"));
}

#[test]
fn diagnosis_is_opt_in_scoped_to_latest_failure_and_matches_local_preview() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let _ = setup(
        dir,
        r#"
        cat > "$TEST_ROOT/prompt"
        test "$(find . -type f)" = "./src/lib.rs"
        cat "$TEST_ROOT/events"
    "#,
    );
    let failed = dir.join("failed.codex.jsonl");
    fs::write(&failed, r#"{"type":"thread.started"}
{"type":"turn.failed","error":{"message":"old reason"}}
{"type":"thread.started"}
{"type":"item.completed","item":{"id":1,"type":"file_change","changes":[{"path":"src/lib.rs","kind":"update"}]}}
{"type":"item.completed","item":{"id":2,"type":"command_execution","command":"cargo test parse","exit_code":37,"aggregated_output":"private raw output"}}
{"type":"turn.failed","error":{"message":"API_KEY=do-not-forward"}}
"#).unwrap();
    let call = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_dolos"))
            .current_dir(dir)
            .env("TEST_ROOT", dir)
            .env("DOLOS_OPENCODE_MODEL", "examplecloud/lumen-2-fast")
            .env(
                "PATH",
                format!("{}:{}", dir.display(), env::var("PATH").unwrap()),
            )
            .args(args)
            .output()
            .unwrap()
    };
    let preview = call(&["--diagnose-preview", "failed.codex.jsonl"]);
    assert!(preview.status.success());
    let text = String::from_utf8(preview.stdout).unwrap();
    assert!(
        text.contains("cargo test parse") && text.contains("37") && text.contains("src/lib.rs")
    );
    assert!(text.contains("[withheld]"));
    for private in ["do-not-forward", "private raw output", "old reason"] {
        assert!(!text.contains(private));
    }
    let prompt = dir.join("prompt");
    assert!(!prompt.exists());
    let success = call(&["--diagnose", "repo/source", "events", "out.opencode.jsonl"]);
    assert!(!success.status.success());
    fs::copy(dir.join("events"), dir.join("ok.opencode.jsonl")).unwrap();
    assert!(
        !call(&[
            "--diagnose",
            "repo/source",
            "ok.opencode.jsonl",
            "out.opencode.jsonl"
        ])
        .status
        .success()
    );
    assert!(!prompt.exists());
    let result = call(&[
        "--diagnose",
        "repo/source",
        "failed.codex.jsonl",
        "out.opencode.jsonl",
    ]);
    assert!(result.status.success(), "{result:?}");
    assert_eq!(fs::read_to_string(prompt).unwrap(), text);
    assert!(
        fs::read_to_string(dir.join("out.opencode.jsonl"))
            .unwrap()
            .contains("See src/lib.rs")
    );
}

#[test]
fn an_unset_model_uses_the_default_and_a_failure_says_how_to_change_it() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    for chosen in [None, Some(" "), Some("examplecloud/lumen-2-fast")] {
        let mut cmd = setup(root, r#"echo "$*" > "$TEST_ROOT/called"; exit 1"#);
        match chosen {
            None => cmd.env_remove("DOLOS_OPENCODE_MODEL"),
            Some(name) => cmd.env("DOLOS_OPENCODE_MODEL", name),
        };
        let output = cmd.output().unwrap();
        assert!(!output.status.success());
        let own = chosen.filter(|name| !name.trim().is_empty());
        let model = own.unwrap_or("lithosai/deepseek-ai/DeepSeek-V4.1-Flash-fast#max");
        let called = fs::read_to_string(root.join("called")).unwrap();
        assert!(called.trim_end().ends_with(&format!("--model {model}")));
        let error = String::from_utf8_lossy(&output.stderr);
        assert_eq!(error.contains("opencode models"), own.is_none(), "{error}");
        fs::remove_dir_all(root.join("repo")).unwrap();
        fs::remove_file(root.join("test.opencode.jsonl")).unwrap();
    }
}
