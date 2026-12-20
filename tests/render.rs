mod common;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, UNIX_EPOCH};

use common::{Scratch, replay};
use crossterm::event::{KeyCode::*, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use ratatui::style::Color;

use dolos::job::{JobState, STALL_THRESHOLD};
use dolos::ui::{
    ViewState, detail_max_scroll, draw, grid_dimensions, render_to_string, shorten_command,
};
use dolos::watch::Watcher;

fn load_job(fixture: &str, name: &str, lines: usize, changed: usize) -> JobState {
    let mut job = replay(fixture, lines);
    job.name = name.into();
    job.changed_files = Some(changed);
    job
}

fn press(view: &mut ViewState, jobs: &[JobState], key: crossterm::event::KeyCode) {
    view.key(
        KeyEvent::new(key, KeyModifiers::NONE),
        jobs,
        Rect::new(0, 0, 120, 12),
    );
}

fn snapshot(dir: &Path, args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_dolos"))
        .args(args)
        .env("HOME", dir.canonicalize().unwrap())
        .arg(dir)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn demo_has_four_jobs_and_colours_are_opt_in() {
    let dir = Path::new("examples/demo");
    let plain = snapshot(dir, &["--snapshot"]);
    assert!(!plain.contains('\x1b'));
    assert_eq!(plain.matches("● running command").count(), 2);
    for text in [
        "[agy]",
        "[codex]",
        "run 5m · atlas-code-2",
        "make test-reader CASE=multiline (41s)",
        "Finished",
        "✓ guide-refresh [codex]",
        "atlas-mini high normal",
        "7m  ended 1m35s ago",
        "✗ schema-check [agy]",
        "2m4s  ended 4m12s ago",
        "▶ Check row numbers in error messages",
        "refused read_file",
        "4 jobs",
    ] {
        assert!(plain.contains(text), "{plain}");
    }
    assert!(!plain.contains("Fail:"));
    let ansi = snapshot(dir, &["--snapshot", "--ansi"]);
    assert!(ansi.contains("\x1b[38;5;"));
    assert!(ansi.contains("\x1b[0m"));
    let unstyled: String = ansi
        .split('\x1b')
        .map(|s| s.split_once('m').map_or(s, |(_, rest)| rest))
        .collect();
    assert_eq!(unstyled, plain);
    let guide = snapshot(dir, &["--snapshot-detail", "guide-refresh"]);
    assert!(guide.contains("+05:48 run_command  make docs-test"));
    assert!(guide.contains("45.0s   exit 0"));
}

#[test]
fn effort_and_tier_flags_change_only_the_warning() {
    let dir = Path::new("examples/demo");
    for mut args in [
        vec!["--snapshot", "--ansi"],
        vec!["--snapshot-detail", "guide-refresh", "--ansi"],
    ] {
        let warns = |s: &str| {
            let span = s
                .split("\x1b[0m")
                .find(|s| s.contains("atlas-mini high normal"))
                .unwrap();
            span.contains("\x1b[38;5;3;")
        };
        assert!(warns(&snapshot(dir, &args)));
        args.extend(["--expect-tier", "normal"]);
        assert!(warns(&snapshot(dir, &args)));
        args.extend(["--expect-effort", "high"]);
        assert!(!warns(&snapshot(dir, &args)));
    }
}

#[test]
fn finished_workers_with_the_same_name_keep_their_own_results_and_worktrees() {
    let dir = Scratch::new("mixed");
    for file in [
        "agy/sample.agy.jsonl",
        "codex/sample.codex.jsonl",
        "codex/sample.codex.err",
        "codex/sample.cwd",
    ] {
        let path = Path::new("tests/fixtures").join(file);
        fs::copy(&path, dir.0.join(path.file_name().unwrap())).unwrap();
    }
    let sessions = dir.0.join(".codex/sessions/2026/01/07");
    fs::create_dir_all(&sessions).unwrap();
    let file = "rollout-2026-01-07T12-00-00-example-manual.jsonl";
    let source = Path::new("tests/fixtures/codex/sessions/2026/01/07");
    fs::copy(source.join(file), sessions.join(file)).unwrap();
    let grid = snapshot(&dir.0, &["--snapshot", "--size", "160x16"]);
    assert!(grid.contains("No jobs in progress."), "{grid}");
    assert!(grid.contains("✓ sample [agy]"), "{grid}");
    assert!(grid.contains("✓ sample [codex]"), "{grid}");
    assert!(grid.contains("Guide examples verified."));
    assert!(grid.contains("One broken link found."));
    assert!(!grid.contains("Fail:"));
    assert!(grid.contains("atlas-code-2 max fast"), "{grid}");
    assert!(grid.contains("2 jobs"));
    let mut watcher = Watcher::new(vec![dir.0.clone()], true);
    watcher.poll(UNIX_EPOCH, &mut 0).unwrap();
    for job in &watcher.jobs {
        assert_eq!(job.worktree_name().as_deref(), Some("manual-preview"));
    }
    assert_eq!(watcher.jobs[1].tokens_used(), 400);
}

const TIMING: &str = include_str!("fixtures/codex/timing.codex.jsonl");
const SESSION: &str = include_str!(
    "fixtures/codex/sessions/2026/01/07/rollout-2026-01-07T12-00-00-example-clock.jsonl"
);

// A bundled session gives the watcher a deterministic clock without changing HOME.
fn timed_grid(name: &str, session: &str) -> String {
    let tmp = Scratch::new(name);
    let dir = tmp.0.join("examples/demo");
    let sessions = dir.join("sessions/2026/01/07");
    fs::create_dir_all(&sessions).unwrap();
    if !session.is_empty() {
        fs::write(
            sessions.join("rollout-2026-01-07T12-00-00-example-clock.jsonl"),
            session,
        )
        .unwrap();
    }
    fs::write(dir.join("job.codex.jsonl"), TIMING).unwrap();
    let mut watcher = Watcher::new(vec![dir], true);
    watcher.poll(UNIX_EPOCH, &mut 0).unwrap();
    let now = UNIX_EPOCH + Duration::from_secs(35);
    let job = &watcher.jobs[0];
    let grid = render_to_string(&watcher.jobs, &ViewState::default(), now, 120, 14, false);
    let history = dolos::ui::build_detail_lines(job, 120);
    grid + &history
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn codex_replay_times_overlapping_commands_by_completion_order() {
    let text = timed_grid("timing", SESSION);
    for expected in [
        "run 1m15s",
        "Now: make test (35s)",
        "Bg:  make docs (1m10s)",
        "Fail: make check (exit 1, 55s ago)",
        "+00:02 run_command  make check",
        "17.2s   exit 1",
        "0ms   exit 0",
    ] {
        assert!(text.contains(expected), "{text}");
    }
}

#[test]
fn missing_session_hides_codex_times() {
    let text = timed_grid("missing", "");
    assert!(text.contains("Now: make test"));
    assert!(!text.contains("Now: make test ("));
    assert!(text.contains("Bg:  make docs"));
    assert!(!text.contains("Bg:  make docs ("));
    assert!(text.contains("Fail: make check (exit 1)"));
    assert!(!text.contains("+00:"));
}

#[test]
fn mismatched_type_stops_pairing_even_if_the_next_command_matches() {
    let session = SESSION.replacen("CommandExecution", "FileChange", 1);
    let text = timed_grid("mismatch", &session);
    assert!(text.contains("+00:05 ◆ Checking the build."));
    assert!(text.contains("Fail: make check (exit 1)"));
    assert!(!text.contains("Now: make test ("));
    assert!(!text.contains("+00:02"));
}

#[test]
fn only_work_in_progress_gets_panels() {
    let mut jobs = vec![
        load_job("finished.agy", "quote-tests", usize::MAX, 12),
        load_job("refused_read.agy", "config-check", usize::MAX, 3),
        load_job("background_task.agy", "index-build", 5, 7),
        load_job("stalled.agy", "load-test", usize::MAX, 1),
    ];
    let render_now = jobs[3].last_activity_at.unwrap() + STALL_THRESHOLD + Duration::from_secs(300);
    jobs[2].last_activity_at = Some(render_now - Duration::from_secs(40));
    assert_eq!(grid_dimensions(2, Rect::new(0, 0, 160, 40)), (2, 1));

    let view = ViewState::default();
    let backend = TestBackend::new(160, 45);
    let mut terminal = Terminal::new(backend).expect("test terminal");
    terminal
        .draw(|frame| draw(frame, &jobs, &view, render_now))
        .expect("draw 4-job grid");

    let text = render_to_string(&jobs, &view, render_now, 160, 45, false);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 45, "frame must have exactly 45 rows");
    for (idx, line) in lines.iter().enumerate() {
        assert!(
            line.chars().count() <= 160,
            "row {idx} exceeded 160 cols: {}",
            line.chars().count()
        );
    }

    let (grid, finished) = text.split_once(" Finished ").unwrap();
    assert!(!grid.contains("quote-tests"));
    assert!(!grid.contains("config-check"));
    assert!(!text.contains("Fail:"));
    assert!(finished.contains("✓ quote-tests [agy]"));
    assert!(finished.contains("✗ config-check [agy]"));
    assert!(finished.contains("refused read_file"));
    assert!(finished.contains("lumen-2-pro xhigh"));
    assert!(finished.contains("Added cases for doubled quotes"));
    for expected in [
        "index-build",
        "image-index",
        "waiting on bg",
        "Bg:",
        "load-test",
        "queue-monitor",
        "stalled",
        "Enter: detail",
        "q: quit",
        "4 jobs",
    ] {
        assert!(
            text.contains(expected),
            "expected '{expected}' in 160x45 grid:\n{text}"
        );
    }

    let buf = terminal.backend().buffer();
    assert!((0..45u16).any(|y| (0..160u16).any(|x| {
        let cell = &buf[(x, y)];
        cell.symbol() == "✗" && cell.fg == Color::Red
    })));
    let has_fg = |color: Color| (0..45u16).any(|y| (0..160u16).any(|x| buf[(x, y)].fg == color));
    assert!(has_fg(Color::Green), "expected green for finished");
    assert!(has_fg(Color::Red), "expected red for stopped / failure");
    assert!(
        has_fg(Color::Yellow),
        "expected yellow for stalled / current step"
    );
    assert!(has_fg(Color::Magenta), "expected magenta for waiting on bg");
}

#[test]
fn newest_finished_rows_show_first_and_arrows_reach_every_job() {
    let now = UNIX_EPOCH + Duration::from_secs(100);
    let mut jobs: Vec<_> = (0..5)
        .map(|i| {
            let mut job = load_job("finished.agy", &format!("done-{i}"), usize::MAX, 1);
            job.last_activity_at = Some(UNIX_EPOCH + Duration::from_secs(80 + i));
            job
        })
        .collect();
    jobs.push(load_job("plan.codex", "active", 2, 0));
    let mut view = ViewState::default();
    let render = |view: &ViewState| render_to_string(&jobs, view, now, 120, 12, false);
    let initial = render(&view);
    assert!(initial.find("done-4").unwrap() < initial.find("done-3").unwrap());
    assert!(initial.contains("ended 16s ago"));
    assert!(!initial.contains("done-2"));
    assert!(initial.contains("+3 more"));
    for i in (0..5).rev() {
        press(&mut view, &jobs, Down);
        assert_eq!(view.selected, i);
        assert!(render(&view).contains(&format!("› ✓ done-{i}")));
    }
    press(&mut view, &jobs, Enter);
    let detail = render(&view);
    assert!(detail.contains("done-0 [agy]"));
    assert!(detail.contains("History (newest at bottom)"));
    press(&mut view, &jobs, Esc);
    for _ in 0..5 {
        press(&mut view, &jobs, Char('k'));
    }
    assert_eq!(jobs[view.selected].name, "active");
    assert_eq!(render(&view), initial);
}

#[test]
fn a_failed_turn_shows_its_reason_even_when_nothing_is_running() {
    let jobs = [replay("turn_failed.codex", usize::MAX)];
    let mut view = ViewState::default();
    let board = render_to_string(&jobs, &view, UNIX_EPOCH, 120, 12, false);
    assert!(board.contains("No jobs in progress."));
    assert!(board.contains("✗ turn_failed [codex]"));
    assert!(board.contains("Example endpoint unavailable"));
    assert!(!board.contains("Now:"));
    press(&mut view, &jobs, Down);
    press(&mut view, &jobs, Enter);
    assert!(view.detail.is_some());
}

#[test]
fn stderr_can_end_an_agy_job_without_a_result() {
    let mut job = replay("refused_read.agy", 5);
    let at = job.last_activity_at.unwrap();
    let error = include_str!("fixtures/agy/refused_read.agy.err");
    job.apply_err_event(dolos::log::parse_err_line(error).unwrap());
    let later = at + Duration::from_secs(90);
    assert_eq!(job.run_elapsed(later), job.run_elapsed(at));
    let board = render_to_string(&[job], &ViewState::default(), later, 140, 12, false);
    assert!(board.contains("✗ refused_read [agy]"));
    assert!(board.contains("ended 1m30s ago"));
    assert!(board.contains("permission refused for read_file"));
    assert!(!board.contains("Fail:"));
}

#[test]
fn resuming_the_same_log_moves_it_back_to_the_grid() {
    let dir = Scratch::new("resume-board");
    for (worker, boundary) in [("codex", 5), ("agy", 11)] {
        let file = format!("two_runs.{worker}.jsonl");
        let data = fs::read_to_string(format!("tests/fixtures/{worker}/{file}")).unwrap();
        let path = dir.0.join(file);
        let split = data.match_indices('\n').nth(boundary - 1).unwrap().0 + 1;
        fs::write(&path, &data[..split]).unwrap();
        let mut watcher = Watcher::new(vec![path.clone()], true);
        let mut view = ViewState::default();
        let now = std::time::SystemTime::now();
        watcher.poll(now, &mut view.selected).unwrap();
        let done = render_to_string(&watcher.jobs, &view, now, 120, 14, false);
        assert!(done.contains(" Finished "));
        assert!(!done.contains("Fail:"));
        let mut log = fs::OpenOptions::new().append(true).open(path).unwrap();
        writeln!(log, "{}", data[split..].lines().next().unwrap()).unwrap();
        watcher.poll(now, &mut view.selected).unwrap();
        let active = render_to_string(&watcher.jobs, &view, now, 120, 14, false);
        assert!(active.contains("(#2)"));
        assert!(active.contains("Now: thinking"));
        assert!(!active.contains(" Finished "));
    }
}

#[test]
fn detail_screen_draws_and_scrolls() {
    let t0 = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let job = load_job("two_runs.agy", "config-check", usize::MAX, 0);
    let now = t0 + Duration::from_secs(300);
    let jobs = vec![job];

    let mut view = ViewState::default();
    press(&mut view, &jobs, Enter);
    assert!(view.detail.is_some());

    let text = render_to_string(&jobs, &view, now, 160, 45, false);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 45);

    for expected in [
        "config-check",
        "config-reader",
        "History (newest at bottom)",
        "Run #1",
        "Run #2",
        "run_command",
        "exit 128",
        "exit 0",
        "Final Report (SUCCESS)",
        "Esc: back",
    ] {
        assert!(
            text.contains(expected),
            "expected '{expected}' in detail screen:\n{text}"
        );
    }

    let short_area = Rect::new(0, 0, 120, 12);
    let max_scroll = detail_max_scroll(&jobs[0], short_area);
    assert!(max_scroll > 0, "expected overflow on 12-row viewport");

    press(&mut view, &jobs, Home);
    let top_frame = render_to_string(&jobs, &view, now, 120, 12, false);
    assert!(top_frame.contains("Run #1"));

    press(&mut view, &jobs, End);
    let bottom_frame = render_to_string(&jobs, &view, now, 120, 12, false);
    assert!(bottom_frame.contains("Final Report (SUCCESS)"));

    press(&mut view, &jobs, Esc);
    assert!(view.detail.is_none());
}

#[test]
fn grid_navigation_moves_across_rows_and_columns() {
    let mut view = ViewState::default();
    let jobs: Vec<_> = (0..4).map(|_| JobState::default()).collect();
    for (key, index) in [(Right, 1), (Down, 3), (Char('h'), 2), (Char('k'), 0)] {
        press(&mut view, &jobs, key);
        assert_eq!(view.selected, index);
    }
    view.selected = 1;
    press(&mut view, &jobs[..3], Down);
    assert_eq!(view.selected, 2);
}

#[test]
fn detail_names_codex_tools_and_keeps_reasoning_private() {
    let job = replay("two_runs.codex", usize::MAX);
    let history = dolos::ui::build_detail_lines(&job, 100);
    for name in ["thinking", "web_search", "mcp_tool_call", "error"] {
        assert!(history.iter().any(|l| l.to_string().contains(name)));
    }
    assert!(
        !history
            .iter()
            .any(|l| l.to_string().contains("Example internal note"))
    );
}

#[test]
fn yellow_is_reserved_for_codex_setting_mismatches() {
    use dolos::model::Model;
    for (tier, effort, expected) in [
        (None, "low", false),
        (Some(true), "max", false),
        (Some(false), "max", true),
        (Some(true), "xhigh", true),
    ] {
        let mut job = JobState::new(
            if tier.is_some() {
                "test.codex.jsonl"
            } else {
                "test.agy.jsonl"
            }
            .into(),
        );
        job.model = Some(Model {
            name: "example".into(),
            effort: Some(effort.into()),
            fast: tier,
        });
        let mut term = Terminal::new(TestBackend::new(100, 12)).unwrap();
        term.draw(|frame| draw(frame, &[job], &ViewState::default(), UNIX_EPOCH))
            .unwrap();
        let buf = term.backend().buffer();
        let x = (0..100u16).find(|x| buf[(*x, 1)].symbol() == "x").unwrap();
        assert_eq!(buf[(x, 1)].fg == Color::Yellow, expected);
    }
}

#[test]
fn shorten_command_drops_wrappers_and_long_paths() {
    let cwd = "/home/user/work/example-repo";
    let cmd = "umask 027; export BUILD_DIR=/home/user/work/example-repo/build; nice -n 5 /opt/tools/heavy-run timeout 90 make -C /home/user/work/example-repo/reader check";
    assert_eq!(shorten_command(cmd, Some(cwd)), "make -C reader check");
}

#[test]
fn shorten_command_handles_chained_wrappers_and_external_paths() {
    let cwd = "/home/user/work/reader";
    let cmd = "umask 027; export BUILD_DIR=/tmp/example; cd reader && timeout 90 nice -n 5 make check && python3 /tmp/demo/tools/scripts/check_docs.py";
    assert_eq!(
        shorten_command(cmd, Some(cwd)),
        "cd reader && make check && python3 .../scripts/check_docs.py"
    );
}

#[test]
fn shorten_command_handles_multiline_wrappers() {
    let cmd = "umask 027\nexport BUILD_DIR=/tmp/example\nMODE=fast timeout 45 nice -n 5 heavy-run make check";
    assert_eq!(shorten_command(cmd, None), "MODE=fast make check");
}

#[test]
fn rollout_only_records_do_not_break_timing() {
    let extra = SESSION.replace("ContextCompaction", "ImageView");
    let records = extra.replace("Reasoning", "Extension");
    let text = timed_grid("images", &records);
    assert!(
        text.contains("Fail: make check (exit 1, 55s ago)"),
        "{text}"
    );
    assert!(text.contains("Now: make test (35s)"));
}

#[test]
fn late_sessions_and_appended_settings_are_picked_up_without_a_resume() {
    let tmp = Scratch::new("late");
    let dir = tmp.0.join("examples/demo");
    let day = dir.join("sessions/2026/01/07");
    fs::create_dir_all(&day).unwrap();
    fs::write(dir.join("job.codex.jsonl"), TIMING).unwrap();
    let mut w = Watcher::new(vec![dir], true);
    w.poll(UNIX_EPOCH, &mut 0).unwrap();
    assert!(w.jobs[0].model.is_none());
    let path = day.join("rollout-example-clock.jsonl");
    let settings = |model: &str, tier: &str| {
        format!(
            "{}\n",
            serde_json::json!({"type":"event_msg","payload":{"type":"thread_settings_applied","thread_settings":{"model":model,"service_tier":tier}}})
        )
    };
    fs::write(&path, settings("first", "priority")).unwrap();
    w.poll(UNIX_EPOCH + Duration::from_secs(1), &mut 0).unwrap();
    assert_eq!(w.jobs[0].model.as_ref().unwrap().label(), "first fast");
    let mut file = fs::OpenOptions::new().append(true).open(path).unwrap();
    file.write_all(settings("second", "default").as_bytes())
        .unwrap();
    w.poll(UNIX_EPOCH + Duration::from_secs(2), &mut 0).unwrap();
    assert_eq!(w.jobs[0].model.as_ref().unwrap().label(), "second normal");
    writeln!(
        file,
        r#"{{"type":"turn_context","payload":{{"model":"third","effort":"high"}}}}"#
    )
    .unwrap();
    w.poll(UNIX_EPOCH + Duration::from_secs(3), &mut 0).unwrap();
    assert_eq!(
        w.jobs[0].model.as_ref().unwrap().label(),
        "third high normal"
    );
}

#[test]
fn git_counts_individual_untracked_paths_and_times_out() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = Scratch::new("status");
    let repo = tmp.0.join("tree");
    fs::create_dir_all(repo.join("new")).unwrap();
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .arg(&repo)
            .status()
            .unwrap()
            .success()
    );
    for i in 0..3 {
        fs::write(repo.join(format!("new/{i}.txt")), "").unwrap();
    }
    fs::write(tmp.0.join("job.agy.jsonl"), "{\"event\":\"init\"}\n").unwrap();
    fs::write(tmp.0.join("job.cwd"), repo.to_str().unwrap()).unwrap();
    assert!(snapshot(&tmp.0, &["--snapshot"]).contains("3 files"));
    let git = tmp.0.join("git");
    fs::write(
        &git,
        "#!/bin/sh\necho $$ > \"$HOME/pid\"\nexec /bin/sleep 5\n",
    )
    .unwrap();
    fs::set_permissions(git, fs::Permissions::from_mode(0o755)).unwrap();
    let start = std::time::Instant::now();
    let output = Command::new(env!("CARGO_BIN_EXE_dolos"))
        .env("PATH", tmp.0.canonicalize().unwrap())
        .env("HOME", &tmp.0)
        .arg("--snapshot")
        .arg(&tmp.0)
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(start.elapsed() < Duration::from_secs(2));
    let pid = fs::read_to_string(tmp.0.join("pid")).unwrap();
    assert!(!Path::new("/proc").join(pid.trim()).exists());
}

#[test]
fn controls_never_reach_layout_or_snapshot_text() {
    let tmp = Scratch::new("controls");
    let escape = "\x1b[31m\x1b]52;c;secret\x07\u{9b}2J\0\x1bPsecret\x1b\\";
    let field = |s: &str| format!("{escape}{s}\x1b[0m");
    let log = [
        serde_json::json!({"event":"init","cwd":field("tree"),"model":field("model")}),
        serde_json::json!({"event":"step_update","step_index":0,"step_type":"tool","state":"DONE","tool_name":"update_steps","tool_info":{"parameters":{"steps":[{"title":field("checklist")}]}}}),
        serde_json::json!({"event":"step_update","step_index":1,"step_type":"agent_response","state":"ACTIVE","text_delta":"first\n\u{1b}["}),
        serde_json::json!({"event":"step_update","step_index":1,"step_type":"agent_response","state":"DONE","text_delta":"32msecond"}),
        serde_json::json!({"event":"step_update","step_index":2,"step_type":"tool","state":"ACTIVE","tool_name":"run_command","tool_info":{"parameters":{"command":field("make")}}}),
    ];
    fs::write(
        tmp.0.join("\x1b[31mjob.agy.jsonl"),
        log.iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n"),
    )
    .unwrap();
    let grid = snapshot(&tmp.0, &["--snapshot"]);
    let detail = snapshot(&tmp.0, &["--snapshot-detail", "job"]);
    for text in [&grid, &detail] {
        assert!(!text.chars().any(|c| c.is_control() && c != '\n'));
        for expected in ["tree", "model", "first", "make"] {
            assert!(text.contains(expected), "{text}");
        }
        for hidden in ["secret", "[31m", "[32m", "2J"] {
            assert!(!text.contains(hidden), "{text}");
        }
    }
    assert!(grid.contains("checklist"));
    assert!(detail.contains("second"));
}

#[test]
fn snapshots_wrap_whole_graphemes_and_reserve_the_exit_code() {
    use unicode_width::UnicodeWidthStr;
    let tmp = Scratch::new("wide");
    let wide = "界".repeat(22);
    let accents = "e\u{301}".repeat(30);
    let path = tmp.0.join("job.codex.jsonl");
    let message = |s: String| serde_json::json!({"type":"item.completed","item":{"type":"agent_message","id":1,"text":s}});
    let cmd = serde_json::json!({"type":"item.completed","item":{"type":"command_execution","id":2,"command":format!("echo {wide}"),"exit_code":17}});
    fs::write(&path, format!("{}\n{cmd}\n", message(format!("{wide}END")))).unwrap();
    for (args, w) in [
        (vec!["--snapshot", "--size", "40x12"], 40),
        (vec!["--snapshot-detail", "job", "--size", "64x12"], 64),
    ] {
        let frame = snapshot(&tmp.0, &args);
        assert!(
            frame.contains("END") && frame.contains("exit 17"),
            "{frame}"
        );
        assert!(frame.lines().all(|l| l.width() <= w), "{frame}");
        assert_eq!(
            frame
                .lines()
                .filter(|l| !l.contains("exit"))
                .map(|l| l.matches('界').count())
                .sum::<usize>(),
            22
        );
    }
    fs::write(path, message(accents.clone()).to_string()).unwrap();
    assert!(snapshot(&tmp.0, &["--snapshot", "--size", "40x10"]).contains(&accents));
}

#[test]
fn tiny_layout_and_cli_errors_are_explicit() {
    use std::os::unix::ffi::OsStrExt;
    let demo = snapshot(
        Path::new("examples/demo"),
        &["--snapshot", "--size", "20x6"],
    );
    assert!(
        demo.contains("csv-reader run") && demo.contains("cache-"),
        "{demo}"
    );
    let tmp = Scratch::new("cli");
    for name in ["a.agy.jsonl", "a.codex.jsonl"] {
        fs::write(tmp.0.join(name), "").unwrap();
    }
    for args in [
        vec!["--snapshot-detail", "a"],
        vec!["--snapshot", "--size", "65535x65535"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_dolos"))
            .args(args)
            .arg(&tmp.0)
            .output()
            .unwrap();
        assert!(matches!(output.status.code(), Some(1 | 2)));
    }
    assert!(snapshot(&tmp.0, &["--snapshot-detail", "a.codex.jsonl"]).contains("a [codex]"));
    let output = Command::new(env!("CARGO_BIN_EXE_dolos"))
        .arg(std::ffi::OsStr::from_bytes(b"bad\xff"))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn older_wait_notices_never_replace_the_result() {
    let tmp = Scratch::new("old-stderr");
    let path = tmp.0.join("test.agy.jsonl");
    fs::write(
        &path,
        "{\"event\":\"result\",\"status\":\"SUCCESS\",\"response\":\"All done.\"}\n",
    )
    .unwrap();
    let err = path.with_extension("err");
    fs::write(&err, "root agent idle; waiting for 1 background task\n").unwrap();
    fs::File::open(err)
        .unwrap()
        .set_modified(UNIX_EPOCH)
        .unwrap();
    let grid = snapshot(&tmp.0, &["--snapshot"]);
    assert!(
        grid.contains("All done.") && !grid.contains("waiting for"),
        "{grid}"
    );
}

#[test]
fn closed_stdout_is_a_normal_exit() {
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixStream;
    let (output, reader) = UnixStream::pair().unwrap();
    drop(reader);
    let status = Command::new(env!("CARGO_BIN_EXE_dolos"))
        .args(["--snapshot", "examples/demo"])
        .stdout(OwnedFd::from(output))
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
fn team_demo_compares_files_and_performance_offline() {
    let dir = Path::new("examples/team");
    let files = snapshot(dir, &["--snapshot-files"]);
    assert_eq!(files.matches("Writers").count(), 2);
    for label in ["Read/write", "Shared read", "Ended", "tests/header.rs"] {
        assert!(files.contains(label), "{files}");
    }
    let stats = snapshot(
        dir,
        &["--snapshot-stats", "--rates", "examples/team/rates.json"],
    );
    for label in ["50.0%", "~$0.0040", "34s", "$0.0090", "example/flash"] {
        assert!(stats.contains(label), "{stats}");
    }
    let laptop = snapshot(
        Path::new("tests/fixtures/opencode"),
        &["--snapshot-stats", "--size", "80x12"],
    );
    assert!(laptop.contains("DeepSeek"), "{laptop}");
    let prompt = snapshot(&dir.join("verify.agy.jsonl"), &["--diagnose-preview"]);
    assert!(prompt.contains("cargo test header") && prompt.contains("tests/header.rs"));
    let mut w = Watcher::new(vec![dir.into()], true);
    let now = std::time::SystemTime::now();
    w.poll(now, &mut 0).unwrap();
    let mut view = ViewState::default();
    for (key, title) in [
        (Char('f'), "Files"),
        (Char('s'), "Performance"),
        (Esc, "Finished"),
        (Char('s'), "Performance"),
        (Char('s'), "Finished"),
    ] {
        press(&mut view, &w.jobs, key);
        let text = render_to_string(&w.jobs, &view, now, 89, 21, false);
        assert!(text.contains(title), "{text}");
        if view.overview.is_some() {
            let narrow = render_to_string(&w.jobs, &view, now, 20, 6, false);
            assert!(narrow.contains(title), "{narrow}");
        }
    }
}
