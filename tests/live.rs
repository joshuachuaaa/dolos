use dolos::{
    job::JobStatus,
    live::Live,
    ui::{ViewState, render_to_string},
};
use std::{
    fs,
    io::Write,
    thread,
    time::{Duration, Instant, SystemTime},
};

fn wait(live: &mut Live, selected: &mut usize) {
    let start = Instant::now();
    while !live.update(selected).unwrap() {
        assert!(start.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn background_frames_follow_appends_rotation_and_selection_by_path() {
    let dir = tempfile::tempdir().unwrap();
    let b = dir.path().join("b.opencode.jsonl");
    fs::write(
        &b,
        r#"{"type":"step_start","sessionID":"s"}
{"type":"text","part":{"text":"The answer is ready."}}
"#,
    )
    .unwrap();
    let mut live = Live::start(vec![dir.path().into()]).unwrap();
    let mut view = ViewState {
        selected: 0,
        ..Default::default()
    };
    view.open_selected();
    wait(&mut live, &mut view.selected);
    assert!(!live.loading);
    assert!(
        render_to_string(&live.jobs, &view, SystemTime::now(), 100, 13, false)
            .contains("The answer is ready.")
    );
    fs::write(dir.path().join("a.agy.jsonl"), "").unwrap();
    let mut file = fs::OpenOptions::new().append(true).open(&b).unwrap();
    writeln!(
        file,
        "{}",
        serde_json::json!({"type":"step_finish","part":{"reason":"stop","tokens":{"output":72}}})
    )
    .unwrap();
    wait(&mut live, &mut view.selected);
    assert_eq!(view.selected, 1);
    let job = &live.jobs[1];
    assert_eq!(job.status_at(SystemTime::now()), JobStatus::Finished);
    assert_eq!(job.tokens_used(), 72);
    let detail = render_to_string(&live.jobs, &view, SystemTime::now(), 100, 13, false);
    assert!(detail.contains("Final Report") && detail.matches("The answer is ready.").count() == 1);
    fs::rename(&b, dir.path().join("old")).unwrap();
    fs::write(&b, "{\"type\":\"text\",\"part\":{\"text\":\"New\"}}\n").unwrap();
    wait(&mut live, &mut view.selected);
    let detail = render_to_string(&live.jobs, &view, SystemTime::now(), 100, 13, false);
    assert!(detail.contains("New") && !detail.contains("The answer is ready."));
}
