mod common;
use common::{Scratch, replay};
use dolos::{
    job::{HistoryEntry, JobStatus::*, STALL_THRESHOLD},
    log::{ChecklistStatus::*, Parser, StepOutcome, Worker},
    watch::Watcher,
};
use std::{
    fs,
    io::Write,
    time::{Duration, UNIX_EPOCH as NOW},
};

#[test]
fn finished_run_keeps_the_plan_and_report() {
    let job = replay("finished.agy", usize::MAX);
    assert_eq!(job.name, "finished");
    assert_eq!(job.worktree_name().as_deref(), Some("text-encoder"));
    assert_eq!(job.status_at(NOW), Finished);
    assert_eq!(job.run_count, 1);
    assert_eq!(job.tokens_used(), 3_850 + 1_250);
    assert_eq!(job.checklist.len(), 4);
    assert!(job.checklist.iter().all(|item| item.status == Done));
    assert!(job.latest_status.unwrap().contains("test_quotes.py"));
    assert!(matches!(
        job.history.last(),
        Some(HistoryEntry::FinalReport(_, report)) if report.status == "SUCCESS"
    ));
}

#[test]
fn refused_read_stops_an_otherwise_successful_run() {
    let job = replay("refused_read.agy", usize::MAX);
    assert_eq!(job.status_at(NOW), Stopped);
    assert!(job.stop_reason().unwrap().contains("read_file"));
    assert_eq!(job.tokens_used(), 420 + 160);
    assert_eq!(job.last_failed.unwrap().exit_code, 128);
}

#[test]
fn background_commands_keep_their_start_time_until_completion() {
    let active = replay("background_task.agy", 2);
    assert_eq!(active.status_at(NOW), RunningCommand);
    assert!(active.background_tasks().is_empty());
    let waiting = replay("background_task.agy", 5);
    let time = NOW + Duration::from_secs(35);
    assert_eq!(waiting.status_at(time), WaitingOnBackground);
    let tasks = waiting.background_tasks();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].step_index, 12);
    assert!(tasks[0].command.contains("python -m pytest"));
    assert_eq!(
        time.duration_since(tasks[0].started_at.unwrap()).unwrap(),
        Duration::from_secs(30)
    );
    let done = replay("background_task.agy", usize::MAX);
    assert!(done.background_tasks().is_empty());
    assert_eq!(done.status_at(time), Working);
    assert!(done.history.iter().any(|entry| matches!(
        entry,
        HistoryEntry::Step(t) if t.index == 12 && t.outcome == StepOutcome::ExitCode(0)
    )));
}

#[test]
fn only_a_passing_retry_clears_the_failing_command() {
    for (name, retry) in [("fail_then_pass.agy", 7), ("fail_then_pass.codex", 4)] {
        let active = replay(name, 2);
        assert_eq!(active.status_at(NOW), RunningCommand);
        assert!(
            active
                .current_action(NOW)
                .text
                .starts_with("make check-format")
        );
        let job = replay(name, 3);
        assert_eq!(job.status_at(NOW), Working);
        let failed = job.last_failed.unwrap();
        assert_eq!(failed.exit_code, 2);
        assert!(failed.command.starts_with("make check-format"));
        assert!(replay(name, retry).last_failed.is_some());
        assert!(replay(name, retry + 1).last_failed.is_none());
    }
}

#[test]
fn a_passing_retry_can_change_script_arguments_but_not_the_script_or_program() {
    let mut job = replay("sample.codex", 1);
    let mut parser = Parser::new(Worker::Codex);
    for (i, (command, code, failed)) in [
        (
            "cd source; export MODE=dev; python3 scratch/check.py",
            1,
            true,
        ),
        ("python3 scratch/other.py main", 0, true),
        ("python scratch/check.py main", 0, true),
        ("cd source && python3 scratch/check.py main", 0, false),
        ("cargo test reader", 1, true),
        ("cargo test writer", 0, true),
        ("cargo test reader", 0, false),
        ("bash verify --quick", 1, true),
        ("bash verify --all", 0, false),
        ("python3 -c 'raise Exception()'", 1, true),
        ("python3 -c 'print(1)'", 0, true),
    ]
    .into_iter()
    .enumerate()
    {
        let line = serde_json::json!({
            "type": "item.completed",
            "item": { "id": i, "type": "command_execution", "command": command, "exit_code": code },
        });
        job.apply_event(parser.parse(&line.to_string(), None).unwrap(), NOW);
        assert_eq!(job.last_failed.is_some(), failed, "{command}");
    }
}

#[test]
fn revising_a_plan_moves_the_current_item() {
    for (name, first, size) in [("checklist.agy", 3, 8), ("plan.codex", 2, 3)] {
        let before = replay(name, first);
        assert_eq!(before.checklist.len(), size);
        assert_eq!(before.checklist[0].status, InProgress);
        assert_eq!(before.checklist[1].status, Pending);
        let after = replay(name, first + 1);
        assert_eq!(after.checklist.len(), size);
        assert_eq!(after.checklist[0].status, Done);
        assert_eq!(after.checklist[1].status, InProgress);
        assert_eq!(after.checklist[2].status, Pending);
    }
}

#[test]
fn file_changes_are_updated_in_place() {
    let editing = replay("plan.codex", 4);
    assert_eq!(editing.checklist[1].title, "Handle empty rows");
    assert_eq!(
        editing.current_action(NOW).text,
        "file_change update src/rows.rs, add tests/empty.rs"
    );
    let done = replay("plan.codex", 5);
    assert_eq!(done.history.len(), 3);
    assert_eq!(done.current_action(NOW).text, "thinking");
}

#[test]
fn resumed_agy_usage_is_cumulative() {
    let first = replay("two_runs.agy", 11);
    assert_eq!(first.status_at(NOW), Stopped);
    assert_eq!(first.run_count, 1);
    assert_eq!(first.tokens_used(), 420 + 160);
    let job = replay("two_runs.agy", usize::MAX);
    assert_eq!(job.run_count, 2);
    assert_eq!(job.status_at(NOW), Finished);
    assert!(job.last_failed.is_none());
    assert_eq!(job.tokens_used(), 1_760 + 640);
    assert_eq!(
        job.history
            .iter()
            .filter(|e| matches!(e, HistoryEntry::RunHeader(..)))
            .count(),
        2
    );
}

#[test]
fn a_resumed_thread_can_reuse_item_ids() {
    let first = replay("two_runs.codex", 5);
    assert_eq!(first.tokens_used(), 100);
    assert!(first.last_failed.is_some());
    let resumed = replay("two_runs.codex", 6);
    assert_eq!(resumed.run_count, 2);
    assert_eq!(resumed.conversation_id.as_deref(), Some("example-resume"));
    assert_eq!(resumed.status_at(NOW), Working);
    assert!(resumed.last_failed.is_none());
    assert!(resumed.latest_status.is_none());
    assert_eq!(
        replay("two_runs.codex", 8).current_action(NOW).text,
        "thinking"
    );
    assert_eq!(replay("two_runs.codex", 12).status_at(NOW), Working);
    let finished = replay("two_runs.codex", usize::MAX);
    assert_eq!(finished.status_at(NOW), Finished);
    assert_eq!(finished.tokens_used(), 330);
    assert!(matches!(
        finished.history.last(),
        Some(HistoryEntry::FinalReport(_, report)) if report.response.is_empty()
    ));
}

#[test]
fn turn_failure_and_top_level_error_stop_the_job() {
    let job = replay("turn_failed.codex", usize::MAX);
    assert_eq!(job.status_at(NOW), Stopped);
    assert!(
        job.stop_reason()
            .unwrap()
            .contains("Example endpoint unavailable")
    );
    let mut job = replay("sample.codex", 1);
    let error = r#"{"type":"error","message":"Review required"}"#;
    job.apply_event(Parser::new(Worker::Codex).parse(error, None).unwrap(), NOW);
    assert_eq!(job.status_at(NOW), Stopped);
    assert!(job.stop_reason().unwrap().contains("Review required"));
}

#[test]
fn stalled_after_ten_minutes_without_activity() {
    let job = replay("stalled.agy", usize::MAX);
    let last = job.last_activity_at.unwrap();
    let before = STALL_THRESHOLD - Duration::from_secs(1);
    assert_eq!(job.status_at(last + before), RunningCommand);
    assert_eq!(job.current_action(last + before).elapsed, Some(before));
    assert_eq!(job.status_at(last + STALL_THRESHOLD), Stalled);
    assert_eq!(job.status_at(last + Duration::from_secs(7200)), Stalled);
}

#[test]
fn new_logs_preserve_selection_even_with_the_same_job_name() {
    let dir = Scratch::new("discovery");
    let codex = dir.0.join("job.codex.jsonl");
    fs::write(&codex, "{\"type\":\"turn.completed\"}\n").unwrap();
    let mut watcher = Watcher::new(vec![dir.0.clone()], true);
    let mut selected = 0;
    watcher.poll(NOW, &mut selected);
    assert_eq!(watcher.jobs[selected].status_at(NOW), Finished);
    fs::write(dir.0.join("job.agy.jsonl"), "").unwrap();
    fs::write(dir.0.join("ignore.jsonl"), "").unwrap();
    watcher.poll(NOW, &mut selected);
    assert_eq!(watcher.jobs.len(), 2);
    assert_eq!(watcher.jobs[selected].log_path, codex);
    fs::write(&codex, "").unwrap();
    watcher.poll(NOW, &mut selected);
    assert_eq!(watcher.jobs[selected].run_count, 0);
}

#[test]
fn codex_appends_use_the_poll_clock_even_after_an_empty_log() {
    let dir = Scratch::new("live-codex");
    let path = dir.0.join("live.codex.jsonl");
    fs::write(&path, "").unwrap();
    let mut watcher = Watcher::new(vec![path.clone()], true);
    watcher.poll(NOW, &mut 0);

    let log = include_str!("fixtures/codex/fail_then_pass.codex.jsonl");
    let append = |skip, take| {
        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        for line in log.lines().skip(skip).take(take) {
            writeln!(file, "{line}").unwrap();
        }
    };
    append(0, 2);
    watcher.poll(NOW + Duration::from_secs(10), &mut 0);
    let later = NOW + Duration::from_secs(35);
    assert_eq!(
        watcher.jobs[0].current_action(later).elapsed,
        Some(Duration::from_secs(25))
    );
    append(2, 1);
    watcher.poll(later, &mut 0);
    assert_eq!(
        watcher.jobs[0].last_failed.as_ref().unwrap().failed_at,
        Some(later)
    );
}

#[test]
fn partial_lines_wait_for_newline_across_polls() {
    let tmp = Scratch::new("partial");
    for worker in ["agy", "codex"] {
        let file = format!("partial_line.{worker}.jsonl");
        let path = tmp.0.join(&file);
        fs::copy(format!("tests/fixtures/{worker}/{file}"), &path).unwrap();
        let mut watcher = Watcher::new(vec![path.clone()], true);
        let now = std::time::SystemTime::now();
        for _ in 0..2 {
            watcher.poll(now, &mut 0);
            assert_eq!(watcher.jobs[0].status_at(now), Working);
        }
        let tail = if worker == "agy" {
            r#""example-split", "step_index":2,"state":"ACTIVE","step_type":"tool","tool_name":"run_command","tool_info":{"parameters":{"CommandLine":"make verify-rows"}}}}"#
        } else {
            r#"eted"}"#
        };
        writeln!(
            fs::OpenOptions::new().append(true).open(path).unwrap(),
            "{tail}"
        )
        .unwrap();
        watcher.poll(now, &mut 0);
        let job = &watcher.jobs[0];
        if worker == "agy" {
            assert_eq!(job.status_at(now), RunningCommand);
            assert_eq!(job.current_action(now).text, "make verify-rows");
        } else {
            assert_eq!(job.status_at(now), Finished);
            assert_eq!(job.latest_status.as_deref(), Some("Index rebuilt."));
        }
    }
}

#[test]
fn sample_keeps_commentary_separate_from_the_final_report() {
    let job = replay("sample.codex", usize::MAX);
    assert_eq!(job.name, "sample");
    assert!(
        job.log_path
            .with_extension("err")
            .ends_with("sample.codex.err")
    );
    assert_eq!(job.status_at(NOW), Finished);
    assert_eq!(job.run_count, 1);
    assert_eq!(job.tokens_used(), 400);
    assert!(job.latest_status.unwrap().starts_with("The guide links"));
    assert_eq!(job.last_failed.unwrap().command, "test -f docs/faq.md");
    assert!(matches!(
        &job.history[3],
        HistoryEntry::Step(t) if t.target == "ls docs" && t.outcome == StepOutcome::ExitCode(0)
    ));
    assert!(matches!(
        job.history.last(),
        Some(HistoryEntry::FinalReport(_, report)) if report.response == "One broken link found."
    ));
    assert_eq!(job.history.len(), 6);
}
