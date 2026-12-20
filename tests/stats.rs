use dolos::{
    stats::{Rates, by_model},
    watch::Watcher,
};
use std::{
    fs,
    process::Command,
    time::{Duration, SystemTime},
};

#[test]
fn per_step_costs_retries_and_completion_times_are_grouped_by_model() {
    let d = tempfile::tempdir().unwrap();
    fs::write(d.path().join("job.opencode.jsonl"), r#"{"type":"step_start","model":"vendor/fast","sessionID":"a","timestamp":1000}
{"type":"tool_use","part":{"tool":"shell","id":"check","state":{"status":"completed","input":{"command":"cargo test"},"metadata":{"metadata":{"exit":1}}}}}
{"type":"step_finish","part":{"reason":"tool-calls","cost":0.25,"tokens":{"output":1}}}
{"type":"tool_use","part":{"tool":"shell","id":"lint","state":{"status":"completed","input":{"command":"cargo clippy"},"metadata":{"metadata":{"exit":1}}}}}
{"type":"tool_use","part":{"tool":"shell","id":"retry","state":{"status":"completed","input":{"command":"cargo test"},"metadata":{"metadata":{"exit":0}}}}}
{"type":"step_finish","timestamp":5000,"part":{"reason":"stop","cost":0.125,"tokens":{"output":1}}}
{"type":"step_start","model":"vendor/fast","sessionID":"a","timestamp":6000}
{"type":"step_finish","timestamp":12000,"part":{"reason":"stop","cost":0.125}}
{"type":"step_start","model":"vendor/other","sessionID":"b","timestamp":15000}
{"type":"error","timestamp":17000,"error":{"message":"offline"}}
"#).unwrap();
    let mut w = Watcher::new(vec![d.path().into()], true);
    w.poll(SystemTime::now(), &mut 0).unwrap();
    let rows = by_model(&w.jobs);
    assert_eq!(rows.len(), 2);
    let stats = &rows[&("opencode", "vendor/fast".into())];
    assert_eq!((stats.runs, stats.completed, stats.stopped), (2, 2, 0));
    assert_eq!(stats.mean(), Some(Duration::from_secs(5)));
    assert_eq!((stats.retries, stats.commands), (1, 3));
    assert_eq!(stats.cost("vendor/fast", &Rates::default()), "$0.5000");
    let stopped = &rows[&("opencode", "vendor/other".into())];
    assert_eq!(stopped.stopped, 1);
    assert!(stopped.mean().is_none());
    assert_eq!(stopped.cost("vendor/other", &Rates::default()), "—");
    let out = Command::new(env!("CARGO_BIN_EXE_dolos"))
        .arg("--snapshot-stats")
        .arg(d.path())
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    for word in ["vendor/fast", "vendor/other", "33.3%", "$0.5000", "5s"] {
        assert!(text.contains(word), "{text}");
    }
}

#[test]
fn cumulative_cost_is_not_added_twice_and_incomplete_prices_are_marked() {
    let d = tempfile::tempdir().unwrap();
    fs::write(
        d.path().join("a.agy.jsonl"),
        r#"{"event":"init","conversation_id":"a","init":{"model":"m"}}
{"event":"result","result":{"status":"SUCCESS","duration_seconds":10,"cost_usd":0.2}}
{"event":"init","conversation_id":"a","init":{"model":"m"}}
{"event":"result","result":{"status":"SUCCESS","duration_seconds":35,"cost_usd":0.9}}
"#,
    )
    .unwrap();
    fs::write(d.path().join("b.agy.jsonl"),r#"{"event":"init","conversation_id":"b","init":{"model":"m"}}
{"event":"result","result":{"status":"FAILED","usage":{"input_tokens":100000,"output_tokens":10000,"thinking_tokens":20000}}}
"#).unwrap();
    let mut w = Watcher::new(vec![d.path().into()], true);
    w.poll(SystemTime::now(), &mut 0).unwrap();
    let rows = by_model(&w.jobs);
    let stats = &rows[&("agy", "m".into())];
    assert_eq!(stats.mean(), Some(Duration::from_millis(17500)));
    assert_eq!(stats.cost("m", &Rates::default()), "$0.9000*");
    let rates = d.path().join("rates.json");
    fs::write(&rates, r#"{"m":{"input":1,"output":2}}"#).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_dolos"))
        .args(["--snapshot-stats", "--rates"])
        .arg(&rates)
        .arg(d.path())
        .output()
        .unwrap();
    assert!(String::from_utf8(out.stdout).unwrap().contains("~$1.0600"));
    fs::write(&rates, r#"{"m":{"input":-1,"output":1}}"#).unwrap();
    assert!(Rates::read(&rates).is_err());
}

#[test]
fn codex_resumes_use_each_turn_model_and_token_delta() {
    let d = tempfile::tempdir().unwrap();
    let demo = d.path().join("examples/demo");
    let sessions = demo.join("sessions/2026/01/01");
    fs::create_dir_all(&sessions).unwrap();
    fs::write(
        sessions.join("rollout-01-t.jsonl"),
        r#"{"type":"event_msg","payload":{"type":"task_started"}}
{"type":"turn_context","payload":{"model":"first","effort":"high"}}
{"type":"event_msg","payload":{"type":"task_started"}}
{"type":"turn_context","payload":{"model":"second","effort":"low"}}
"#,
    )
    .unwrap();
    fs::write(
        demo.join("work.codex.jsonl"),
        r#"{"type":"thread.started","thread_id":"t"}
{"type":"turn.completed","usage":{"input_tokens":100,"output_tokens":10}}
{"type":"thread.started","thread_id":"t"}
{"type":"turn.completed","usage":{"input_tokens":200,"output_tokens":20}}
"#,
    )
    .unwrap();
    let rates = d.path().join("rates.json");
    fs::write(&rates, r#"{"first high normal":{"input":1,"output":10},"second low normal":{"input":1,"output":10}}"#).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_dolos"))
        .args(["--snapshot-stats", "--rates"])
        .arg(&rates)
        .arg(&demo)
        .output()
        .unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(
        text.contains("first high normal") && text.contains("second low normal"),
        "{text}"
    );
    assert_eq!(text.matches("~$0.0002").count(), 2, "{text}");
}

#[test]
fn duplicate_steps_and_missing_usage_on_resume_do_not_inflate_totals() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("check.agy.jsonl"), r#"{"event":"init","conversation_id":"job","init":{"model":"m"}}
{"event":"step_update","step_update":{"step_index":1,"step_type":"tool","tool_name":"run_command","state":"DONE","tool_info":{"parameters":{"CommandLine":"cargo test"},"output":"Command exited with code 101."}}}
{"event":"step_update","step_update":{"step_index":1,"step_type":"tool","tool_name":"run_command","state":"DONE","tool_info":{"parameters":{"CommandLine":"cargo test"},"output":"Command exited with code 101."}}}
{"event":"result","result":{"status":"FAILED","cost_usd":0.3}}
{"event":"init","conversation_id":"job","init":{"model":"m"}}
{"event":"result","result":{"status":"FAILED"}}
{"event":"init","conversation_id":"job","init":{"model":"m"}}
{"event":"result","result":{"status":"SUCCESS","cost_usd":0.8}}
"#).unwrap();
    let mut watcher = Watcher::new(vec![dir.path().into()], true);
    watcher.poll(SystemTime::now(), &mut 0).unwrap();
    let rows = by_model(&watcher.jobs);
    let stats = &rows[&("agy", "m".into())];
    assert_eq!((stats.commands, stats.retries), (1, 0));
    assert_eq!(stats.cost("m", &Rates::default()), "$0.8000*");
}
