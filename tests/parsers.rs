use dolos::log::{Action, ErrEvent, LogEvent, Parser, StepOutcome, Worker, parse_err_line};
use dolos::model::{Model, session};
use std::path::Path;

#[test]
fn agy_only_splits_trailing_effort_words() {
    for suffix in ["low", "medium", "high", "xhigh", "max", "ultra"] {
        let m = Model::agy(&format!("lumen-2-pro-{suffix}"));
        assert_eq!(m.name, "lumen-2-pro");
        assert_eq!(m.effort.as_deref(), Some(suffix));
        assert!(!m.mismatch(&Default::default()));
    }
    assert_eq!(Model::agy("model-max-preview").label(), "model-max-preview");
}

#[test]
fn latest_turn_overrides_settings_in_the_newest_matching_session() {
    let root = Path::new("tests/fixtures/codex/sessions");
    let model = session(root, "example-manual").unwrap();
    assert_eq!(model.label(), "atlas-code-2 max fast");
    assert!(!model.mismatch(&Default::default()));
    let normal = session(root, "example-default").unwrap();
    assert_eq!(normal.label(), "atlas-base max normal");
    assert!(normal.mismatch(&Default::default()));
    assert!(session(root, "missing").is_none());
}

#[test]
fn codex_takes_only_the_thread_id_from_startup() {
    let line = r#"{"type":"thread.started","thread_id":"actual","model":"requested"}"#;
    let event = Parser::new(Worker::Codex).parse(line, None);
    assert!(
        matches!(event, Some(LogEvent::Init { id: Some(id), model: None, .. }) if id == "actual")
    );
}

#[test]
fn only_agy_stderr_denials_stop_a_job() {
    let err = include_str!("fixtures/agy/refused_read.agy.err");
    assert!(
        err.lines()
            .filter_map(parse_err_line)
            .any(|e| matches!(e, ErrEvent::NoOutputProduced(s) if s.contains("read_file")))
    );
    let warnings = include_str!("fixtures/codex/sample.codex.err");
    assert!(warnings.lines().all(|l| parse_err_line(l).is_none()));
}

#[test]
fn agy_command_exit_is_read_only_from_the_preamble() {
    for (output, expected) in [
        (
            "Command exited with code 0.\n\nNo output.",
            StepOutcome::ExitCode(0),
        ),
        (
            "Duration: 32s\nCommand exited with code 17.\n\nerror",
            StepOutcome::ExitCode(17),
        ),
        (
            "Output truncated.\nPreview:\nDuration: 7s\nCommand exited with code 0.\n\nCommand output:\npreview",
            StepOutcome::ExitCode(0),
        ),
        (
            "Command was terminated by signal or canceled.\n\n",
            StepOutcome::Terminated,
        ),
        (
            "Command output:\nCommand exited with code 9.",
            StepOutcome::Done,
        ),
    ] {
        let v = serde_json::json!({
            "event": "step_update",
            "step_update": {
                "step_index": 1, "state": "DONE", "step_type": "tool",
                "tool_name": "run_command", "tool_info": {"output": output}
            }
        });
        let Some(LogEvent::Step(step)) = Parser::new(Worker::Agy).parse(&v.to_string(), None)
        else {
            panic!("command missing")
        };
        assert!(matches!(step.action, Action::Tool(..)));
        assert_eq!(step.outcome, expected);
    }
}
