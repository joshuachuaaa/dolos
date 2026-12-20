use dolos::{
    files::Overlap,
    ui::{ViewState, render_to_string},
    watch::Watcher,
};
use serde_json::json;
use std::{fs, io::Write, path::Path, process::Command, time::SystemTime};

fn append(path: &Path, record: serde_json::Value) {
    writeln!(
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap(),
        "{record}"
    )
    .unwrap();
}

fn git(dir: &Path, args: &[&str]) {
    let result = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
}

#[test]
fn identify_linked_worktrees_and_remove_resolved_conflicts() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    git(dir, &["init", "-q", "one"]);
    let one = dir.join("one");
    git(
        &one,
        &[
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
        ],
    );
    git(&one, &["worktree", "add", "-q", "--detach", "../two"]);
    git(dir, &["init", "-q", "other"]);
    let a = dir.join("a.agy.jsonl");
    let b = dir.join("b.codex.jsonl");
    let c = dir.join("c.opencode.jsonl");
    append(&a, json!({"event":"init","init":{"cwd":one}}));
    append(
        &a,
        json!({"event":"step_update","step_update":{"step_type":"tool","step_index":1,"tool_name":"edit_file","state":"DONE","tool_info":{"parameters":{"TargetFile":one.join("src/a, b.rs")}}}}),
    );
    fs::write(dir.join("b.cwd"), dir.join("two").to_str().unwrap()).unwrap();
    append(&b, json!({"type":"thread.started"}));
    append(
        &b,
        json!({"type":"item.started","item":{"id":1,"type":"file_change","changes":[{"path":"src/a, b.rs","kind":"update"},{"path":"src/foo.rs","kind":"add"}]}}),
    );
    append(
        &b,
        json!({"type":"item.completed","item":{"id":1,"type":"file_change"}}),
    );
    append(&c, json!({"type":"step_start","cwd":dir.join("other")}));
    append(
        &c,
        json!({"type":"tool_use","part":{"id":"rd","tool":"read","state":{"status":"completed","input":{"path":"src/a, b.rs"}}}}),
    );
    let mut w = Watcher::new(vec![dir.into()], true);
    let now = SystemTime::now();
    w.poll(now, &mut 0).unwrap();
    assert_eq!(w.jobs[0].files[0].overlap, Overlap::Writers);
    assert!(w.jobs[0].files[0].linked);
    assert_eq!(w.jobs[1].files.len(), 2);
    assert_eq!(w.jobs[2].files[0].overlap, Overlap::Single);
    let board = render_to_string(&w.jobs, &ViewState::default(), now, 140, 32, false);
    assert!(board.contains("Merge risk [f] src/a, b.rs"), "{board}");
    let output = Command::new(env!("CARGO_BIN_EXE_dolos"))
        .arg("--snapshot-files")
        .arg(dir)
        .output()
        .unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    assert_eq!(text.matches("Merge risk").count(), 2, "{text}");
    assert!(text.contains("b [codex]") && text.contains("c [opencode]"));
    // A linked writer must not downgrade an immediate conflict in the first tree.
    let d = dir.join("d.opencode.jsonl");
    append(&d, json!({"type":"step_start","cwd":one}));
    append(
        &d,
        json!({"type":"tool_use","part":{"id":"write","tool":"write","state":{"status":"completed","input":{"path":"src/a, b.rs"}}}}),
    );
    fs::write(dir.join("c.cwd"), one.to_str().unwrap()).unwrap();
    w.poll(now, &mut 0).unwrap();
    for i in [0, 3] {
        assert_eq!(w.jobs[i].files[0].overlap, Overlap::Writers);
        assert!(!w.jobs[i].files[0].linked);
    }
    assert!(w.jobs[1].files[0].linked);
    assert_eq!(w.jobs[2].files[0].overlap, Overlap::ReadWrite);
    assert!(!w.jobs[2].files[0].linked);
    fs::remove_file(&d).unwrap();
    append(&b, json!({"type":"turn.completed"}));
    w.poll(now, &mut 0).unwrap();
    assert_eq!(w.jobs[0].files[0].overlap, Overlap::ReadWrite);
    assert!(!w.jobs[0].files[0].linked);
    assert_eq!(w.jobs[1].files[0].overlap, Overlap::Ended);
    append(&a, json!({"event":"init","init":{"cwd":one}}));
    w.poll(now, &mut 0).unwrap();
    assert!(w.jobs[0].files.is_empty());
    assert_eq!(w.jobs[2].files[0].overlap, Overlap::Single);
}

#[test]
fn readers_do_not_trigger_writes_and_failed_tools_drop_pending_claims() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let a = dir.join("a.opencode.jsonl");
    let b = dir.join("b.codex.jsonl");
    append(&a, json!({"type":"step_start","cwd":dir}));
    append(
        &a,
        json!({"type":"tool_use","part":{"id":"a","tool":"read","state":{"status":"completed","input":{"path":"./lib.rs"}}}}),
    );
    fs::write(dir.join("b.cwd"), dir.to_str().unwrap()).unwrap();
    append(
        &b,
        json!({"type":"item.completed","item":{"id":1,"type":"command_execution","command":"cat src/../lib.rs","exit_code":0}}),
    );
    let mut w = Watcher::new(vec![dir.into()], true);
    for (status, expected) in [
        ("running", Overlap::ReadWrite),
        ("error", Overlap::SharedRead),
    ] {
        append(
            &a,
            json!({"type":"tool_use","part":{"id":"b","tool":"write","state":{"status":status,"input":{"path":"lib.rs"}}}}),
        );
        w.poll(SystemTime::now(), &mut 0).unwrap();
        for job in &w.jobs {
            assert_eq!(job.files.len(), 1);
            assert_eq!(job.files[0].overlap, expected);
        }
    }
    fs::remove_file(&b).unwrap();
    w.poll(SystemTime::now(), &mut 0).unwrap();
    assert_eq!(w.jobs[0].files[0].overlap, Overlap::Single);
}

#[test]
fn a_relative_working_directory_cannot_link_unrelated_jobs_to_the_viewers_repo() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["a", "b"] {
        let path = dir.path().join(format!("{name}.opencode.jsonl"));
        append(&path, json!({"type":"step_start","cwd":"."}));
        append(
            &path,
            json!({"type":"tool_use","part":{"id":"edit","tool":"write","state":{"status":"completed","input":{"path":"src/lib.rs"}}}}),
        );
    }
    let mut watcher = Watcher::new(vec![dir.path().into()], true);
    watcher.poll(SystemTime::now(), &mut 0).unwrap();
    for job in watcher.jobs {
        assert_eq!(job.files[0].overlap, Overlap::Single);
    }
}
