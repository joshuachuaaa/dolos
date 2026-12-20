use dolos::{
    job::{HistoryEntry, JobStatus},
    log::{StepOutcome, Worker},
    ui::{ViewState, render_to_string},
    watch::Watcher,
};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    time::{Duration, UNIX_EPOCH},
};

const WALK: &str = include_str!("fixtures/opencode/walk.opencode.jsonl");

#[test]
fn raw_stream_live_and_replayed_use_event_time_and_finish_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("walk.opencode.jsonl");
    let (tools, rest) = WALK.split_at(
        WALK.find(r#"{"type":"step_start","timestamp":1797681607000"#)
            .unwrap(),
    );
    fs::write(&path, tools).unwrap();
    fs::write(
        dir.path().join("walk.opencode.err"),
        "root agent idle; waiting for 1 background task\n",
    )
    .unwrap();
    let mut live = Watcher::new(vec![dir.path().into()], false);
    let now = UNIX_EPOCH + Duration::from_secs(1_797_681_620);
    fs::File::open(&path).unwrap().set_modified(now).unwrap();
    live.poll(now, &mut 0).unwrap();
    let job = &live.jobs[0];
    assert_eq!(job.worker(), Worker::OpenCode);
    assert_eq!(job.run_count, 1);
    assert_eq!(job.tokens_used(), 20);
    assert_eq!(job.status_at(now), JobStatus::Working);
    assert!(matches!(&job.history[1], HistoryEntry::Step(s) if
        s.name == "list" && s.elapsed == Some(Duration::from_secs(1)) &&
        s.duration == Some(Duration::from_millis(250))));
    let board = render_to_string(&live.jobs, &ViewState::default(), now, 100, 12, false);
    assert!(board.contains("Last: grep fn parse in src"), "{board}");

    let mut file = OpenOptions::new().append(true).open(&path).unwrap();
    file.write_all(rest.as_bytes()).unwrap();
    file.set_modified(now).unwrap();
    live.poll(now, &mut 0).unwrap();
    let mut replay = Watcher::new(vec![path], true);
    replay.poll(now, &mut 0).unwrap();
    for watcher in [&live, &replay] {
        let job = &watcher.jobs[0];
        assert_eq!(job.run_count, 1);
        assert_eq!(job.status_at(now), JobStatus::Finished);
        assert_eq!(job.run_elapsed(now), Some(Duration::from_secs(13)));
        assert_eq!(job.since_last_activity(now), Some(Duration::from_secs(7)));
        assert_eq!(job.tokens_used(), 60);
        assert_eq!(job.history.len(), 6);
        let mut view = ViewState {
            selected: 0,
            ..ViewState::default()
        };
        view.open_selected();
        let detail = render_to_string(&watcher.jobs, &view, now, 120, 22, false);
        for label in [
            "list",
            "glob",
            "**/*.rs in src",
            "grep",
            "read_file",
            "Final Report",
        ] {
            assert!(detail.contains(label), "{detail}");
        }
        assert_eq!(detail.matches("See src/lib.rs:4").count(), 1);
        assert!(!detail.contains("private"));
    }
}

#[test]
fn resumes_accumulate_usage_and_errors_are_not_successes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("retry.opencode.jsonl");
    let followup = r#"{"type":"step_start","timestamp":1797681630000,"sessionID":"s1"}
{"type":"tool_use","timestamp":1797681631000,"sessionID":"s1","part":{"tool":"shell","id":"cmd","state":{"status":"running","input":{"command":"cargo test"}}}}
{"type":"tool_use","timestamp":1797681632000,"sessionID":"s1","part":{"tool":"shell","id":"cmd","state":{"status":"completed","input":{"command":"cargo test"},"metadata":{"metadata":{"exit":2}}}}}
{"type":"step_finish","timestamp":1797681633000,"sessionID":"s1","part":{"reason":"tool-calls","tokens":{"output":9}}}
{"type":"error","timestamp":1797681634000,"error":{"data":{"message":"\u001b[31mProvider unavailable\u001b[0m"}}}"#;
    fs::write(&path, format!("{WALK}{followup}")).unwrap();
    let now = UNIX_EPOCH + Duration::from_secs(1_797_681_655);
    fs::File::open(&path).unwrap().set_modified(now).unwrap();
    let mut watcher = Watcher::new(vec![path], true);
    watcher.poll(now, &mut 0).unwrap();
    let job = &watcher.jobs[0];
    assert_eq!(job.run_count, 2);
    assert_eq!(job.tokens_used(), 69);
    assert_eq!(job.run_elapsed(now), Some(Duration::from_secs(4)));
    assert_eq!(job.status_at(now), JobStatus::Stopped);
    assert_eq!(
        job.stop_reason(),
        Some("status FAILED: Provider unavailable")
    );
    assert_eq!(job.history.len(), 9);
    assert!(
        matches!(&job.history[7], HistoryEntry::Step(s) if s.outcome == StepOutcome::ExitCode(2))
    );
}

#[test]
fn partial_tool_failure_and_context_limit_are_distinct() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("search.opencode.jsonl");
    fs::write(&path, r#"{"type":"step_start","sessionID":"s2","cwd":"/example/project"}
{"type":"tool_use","part":{"id":"1","tool":"read","state":{"status":"error","input":{"filePath":"/example/project/missing.rs"},"error":"not found"}}}
{"type":"step_finish","part":{"reason":"len"#).unwrap();
    fs::write(dir.path().join("search.cwd"), "/example/review").unwrap();
    let mut watcher = Watcher::new(vec![path.clone()], false);
    let now = std::time::SystemTime::now();
    watcher.poll(now, &mut 0).unwrap();
    let job = &watcher.jobs[0];
    assert_eq!(job.worktree_name().as_deref(), Some("review"));
    assert_eq!(job.warning.as_deref(), Some("incomplete record"));
    assert_eq!(job.status_at(now), JobStatus::Working);
    assert!(matches!(&job.history[1], HistoryEntry::Step(s) if
        s.name == "read_file" && s.outcome == StepOutcome::Error("not found".into())));
    fs::remove_file(dir.path().join("search.cwd")).unwrap();
    let mut file = OpenOptions::new().append(true).open(path).unwrap();
    file.write_all(b"gth\"}}\n").unwrap();
    watcher.poll(now, &mut 0).unwrap();
    let job = &watcher.jobs[0];
    assert_eq!(job.worktree_name().as_deref(), Some("project"));
    assert!(job.warning.is_none());
    assert_eq!(job.stop_reason(), Some("status FAILED: length"));
}
