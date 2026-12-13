mod common;
use std::fs;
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
        "● finished",
        "stopped: refused read_file",
        "4 jobs",
    ] {
        assert!(plain.contains(text), "{plain}");
    }
    let ansi = snapshot(dir, &["--snapshot", "--ansi"]);
    assert!(ansi.contains("\x1b[38;5;"));
    assert!(ansi.contains("\x1b[0m"));
    let unstyled: String = ansi
        .split('\x1b')
        .map(|s| s.split_once('m').map_or(s, |(_, rest)| rest))
        .collect();
    assert_eq!(unstyled, plain);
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
fn mixed_workers_share_the_grid_and_prefer_the_cwd_file() {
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
    let titles = grid.lines().next().unwrap();
    assert!(titles.contains("sample [agy] · manual-preview"), "{grid}");
    assert!(titles.contains("sample [codex] · manual-preview"), "{grid}");
    assert!(grid.contains("Guide examples verified."));
    assert!(grid.contains("Fail: test -f docs/faq.md (exit 1,"));
    assert!(grid.contains("400 tok"));
    assert!(
        grid.contains("run 0s · atlas-code-2 max fast · last"),
        "{grid}"
    );
    assert!(grid.contains("2 jobs"));
}

#[test]
fn four_job_grid_fits_at_160x45() {
    let mut jobs = vec![
        load_job("finished.agy", "quote-tests", usize::MAX, 12),
        load_job("refused_read.agy", "config-check", usize::MAX, 3),
        load_job("background_task.agy", "index-build", 5, 7),
        load_job("stalled.agy", "load-test", usize::MAX, 1),
    ];
    let render_now = jobs[3].last_activity_at.unwrap() + STALL_THRESHOLD + Duration::from_secs(300);
    jobs[2].last_activity_at = Some(render_now - Duration::from_secs(40));
    assert_eq!(
        grid_dimensions(jobs.len(), Rect::new(0, 0, 160, 44)),
        (2, 2)
    );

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

    for expected in [
        "quote-tests",
        "text-encoder",
        "lumen-2-pro xhigh",
        "finished",
        "12 files",
        "config-check",
        "config-reader",
        "stopped",
        "Fail:",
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
