use super::*;

pub fn detail_max_scroll(job: &JobState, area: Rect) -> usize {
    let width = area.width.saturating_sub(2) as usize;
    let height = area.height.saturating_sub(7).max(1) as usize;
    if width == 0 {
        return 0;
    }
    let mut index = job.layout.borrow_mut();
    index.update(&job.history, width);
    index.rows.len().saturating_sub(height)
}

pub(super) fn draw(
    frame: &mut Frame,
    area: Rect,
    job: &JobState,
    scroll: usize,
    now: SystemTime,
    expected: &Expectations,
) {
    let [head, body] = Layout::vertical([Length(4), Min(3)]).areas(area);
    let mut title = Line::from(format!(" {} [{}] ", job.name, job.worker().label()));
    if let Some(wt) = job.worktree_name() {
        title.push_span(format!("· {wt} "));
    }
    if let Some(model) = &job.model {
        let color = if model.mismatch(expected) {
            Yellow
        } else {
            Cyan
        };
        title.push_span(format!("· {} ", model.full_name()).fg(color));
    }
    let block = Block::bordered()
        .border_style(Cyan)
        .title(title.cyan().bold())
        .title_top(badge(job.status_at(now)));
    let w = area.width.saturating_sub(2) as usize;
    let (run, idle, tokens, files) = metadata(job, now);
    let meta = format!(
        "runs {} · run {run} · last {idle} · tokens {tokens} · {files} changed",
        job.run_count
    );
    let mut action = job.current_action(now);
    if let Some(d) = action.elapsed {
        action.text.push_str(&format!(" ({})", duration(d)));
    }
    let info = vec![
        Line::from(truncate(&meta, w).gray()),
        Line::from(vec![
            "Now: ".cyan(),
            truncate(&action.text, w.saturating_sub(5)).white(),
        ]),
    ];
    frame.render_widget(Paragraph::new(info).block(block), head);

    let h = body.height.saturating_sub(2) as usize;
    let (start, n, visible) = visible(job, w, scroll, h);
    let end = start + visible.len();
    let pos = if n == 0 {
        " empty ".into()
    } else {
        format!(" {}-{end} / {n} ", start + 1)
    };
    let block = Block::bordered()
        .border_style(DarkGray)
        .title(" History (newest at bottom) ")
        .title_bottom(Line::from(pos.dark_gray()).right_aligned());
    frame.render_widget(Paragraph::new(visible).block(block), body);
}

fn clock(elapsed: Option<Duration>) -> String {
    let Some(d) = elapsed else {
        return String::new();
    };
    let s = d.as_secs();
    let ms = format!("{:02}:{:02}", s / 60 % 60, s % 60);
    if s >= 3600 {
        format!("+{}:{ms}", s / 3600)
    } else {
        format!("+{ms}")
    }
}

// Steps always occupy one row, including after an in-place completion.
// Only appended messages/reports (or a change of width) need new breaks.
#[derive(Default)]
pub(crate) struct HistoryIndex {
    width: usize,
    rows: Vec<(usize, std::ops::Range<usize>)>,
}

impl HistoryIndex {
    pub fn truncate(&mut self, len: usize) {
        while self.rows.last().is_some_and(|(i, _)| *i >= len) {
            self.rows.pop();
        }
    }

    fn update(&mut self, history: &crate::job::History, width: usize) {
        if self.width != width {
            self.width = width;
            self.rows.clear();
        }
        self.truncate(history.len());
        let next = self.rows.last().map_or(0, |(i, _)| i + 1);
        for (i, entry) in history.iter().enumerate().skip(next) {
            if !matches!(entry, HistoryEntry::StatusMessage(..)) {
                self.rows.push((i, 0..0));
            }
            let (text, indent) = match entry {
                HistoryEntry::StatusMessage(t, text) => {
                    // The clock column grows by one cell per extra hour digit.
                    let hours = t.unwrap_or_default().as_secs() / 3600;
                    (text, 11 + hours.checked_ilog10().unwrap_or(0) as usize)
                }
                HistoryEntry::FinalReport(_, report) => (&report.response, 9),
                _ => continue,
            };
            self.rows
                .extend(wrap(text, width.saturating_sub(indent).max(1)).map(|range| (i, range)));
        }
    }
}

fn visible(
    job: &JobState,
    w: usize,
    scroll: usize,
    height: usize,
) -> (usize, usize, Vec<Line<'static>>) {
    let mut index = job.layout.borrow_mut();
    index.update(&job.history, w);
    let n = index.rows.len();
    let start = scroll.min(n.saturating_sub(height));
    let lines = index
        .rows
        .iter()
        .enumerate()
        .skip(start)
        .take(height)
        .map(|(row, (i, range))| {
            let first = row == 0 || index.rows[row - 1].0 != *i;
            match &job.history[*i] {
                HistoryEntry::RunHeader(run_number, model, cwd) => {
                    let mut title = format!("── Run #{run_number}");
                    if let Some(m) = model {
                        title.push_str(&format!(" · {m}"));
                    }
                    if let Some(path) = cwd {
                        title.push_str(&format!(" · {}", folder_name(path)));
                    }
                    truncate(&format!("{title} ──"), w).cyan().bold().into()
                }
                HistoryEntry::Step(tool) => step(tool, w),
                HistoryEntry::StatusMessage(elapsed, text) => {
                    let stamp = format!("{:>8} ", clock(*elapsed));
                    let mut line = if first {
                        Line::from(vec![stamp.dark_gray(), "◆ ".yellow()])
                    } else {
                        Line::from(" ".repeat(stamp.len() + 2))
                    };
                    line.push_span(text[range.clone()].to_owned().white());
                    line
                }
                HistoryEntry::FinalReport(_, report) if !first => Line::from(vec![
                    "         ".into(),
                    report.response[range.clone()].to_owned().gray(),
                ]),
                HistoryEntry::FinalReport(elapsed, report) => {
                    let status = &report.status;
                    let (title, color) = if !report.denied.is_empty() {
                        (
                            format!("══ Stopped (refused {}) ══", report.denied.join(", ")),
                            Red,
                        )
                    } else if !status.eq_ignore_ascii_case("SUCCESS") {
                        (format!("══ Run ended ({status}) ══"), Red)
                    } else {
                        (format!("══ Final Report ({status}) ══"), Green)
                    };
                    Line::from(vec![
                        format!("{:>8} ", clock(*elapsed)).dark_gray(),
                        truncate(&title, w.saturating_sub(9)).fg(color).bold(),
                    ])
                }
            }
        })
        .collect();
    (start, n, lines)
}

pub fn build_detail_lines(job: &JobState, w: usize) -> Vec<Line<'static>> {
    visible(job, w, 0, usize::MAX).2
}

fn step(record: &crate::job::ToolStep, width: usize) -> Line<'static> {
    let tool = record.name.as_str();
    let target = &record.target;
    let outcome = &record.outcome;
    use StepOutcome::*;
    let stamp = format!("{:>8}", clock(record.elapsed));
    let time = match record.duration {
        Some(d) if d.as_millis() < 1000 => format!("{}ms", d.as_millis()),
        Some(d) if d.as_secs() < 60 => format!("{:.1}s", d.as_secs_f64()),
        Some(d) => duration(d),
        None if *outcome == Running => "running".into(),
        None => String::new(),
    };
    let time = format!("{time:>7}");
    let code = match outcome {
        Running => "     ...".yellow(),
        Done => "        ".into(),
        ExitCode(0) => "  exit 0".green(),
        ExitCode(n) => format!("{:>8}", format!("exit {n}")).red().bold(),
        Interrupted => "interrupted".yellow(),
        Terminated => "  killed".yellow(),
        Error(_) => "   error".red().bold(),
    };
    let target = match outcome {
        Error(msg) if !msg.is_empty() => format!("{target} [{msg}]"),
        _ => target.to_string(),
    };
    let available = width.saturating_sub(stamp.len() + time.len() + code.width() + 4);
    let limit = if target.is_empty() {
        available.saturating_sub(8).max(12)
    } else {
        12
    };
    let name = pad(tool, limit.min(12.max(tool.width())).min(available));
    let size = available.saturating_sub(name.width());
    let target = pad(&target, size);
    let color = match tool {
        "run_command" => LightBlue,
        "edit_file" | "write_file" => Yellow,
        "read_file" | "list" | "glob" | "grep" => Cyan,
        "manage_task" => Magenta,
        "update_steps" => Green,
        _ => White,
    };
    Line::from(vec![
        format!("{stamp} ").dark_gray(),
        format!("{name} ").fg(color),
        format!("{target} ").white(),
        format!("{time} ").dark_gray(),
        code,
    ])
}

#[test]
fn layout_tracks_appends_and_replacements_but_escape_needs_no_layout() {
    use crate::log::{Parser, Worker};
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let mut job = JobState::new("demo.codex.jsonl".into());
    let mut parser = Parser::new(Worker::Codex);
    let event = serde_json::json!({"type":"item.completed","item":{"type":"agent_message","id":1,"text":"word ".repeat(200),"phase":"final_answer"}});
    job.apply_event(
        parser.parse(&event.to_string(), None).unwrap(),
        SystemTime::now(),
    );
    let narrow = Rect::new(0, 0, 40, 10);
    let wide = Rect::new(0, 0, 100, 10);
    assert!(detail_max_scroll(&job, narrow) > detail_max_scroll(&job, wide));
    assert_eq!(visible(&job, 98, usize::MAX, 3).2.len(), 3);
    job.apply_event(
        parser.parse(r#"{"type":"turn.completed"}"#, None).unwrap(),
        SystemTime::now(),
    );
    assert!(
        visible(&job, 98, 0, 1).2[0]
            .to_string()
            .contains("Final Report")
    );
    let jobs = [job];
    let mut view = ViewState {
        selected: 0,
        ..Default::default()
    };
    view.open_selected();
    let _guard = jobs[0].layout.borrow_mut();
    view.key(
        KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        &jobs,
        narrow,
    );
    assert!(view.detail.is_none());
}
