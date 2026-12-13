use super::*;

pub fn detail_max_scroll(job: &JobState, area: Rect) -> usize {
    let width = area.width.saturating_sub(2) as usize;
    let height = area.height.saturating_sub(7).max(1) as usize;
    if width == 0 {
        return 0;
    }
    build_detail_lines(job, width).len().saturating_sub(height)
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
    let lines = build_detail_lines(job, w);
    let n = lines.len();
    let start = scroll.min(n.saturating_sub(h));
    let end = (start + h).min(n);
    let pos = if n == 0 {
        " empty ".into()
    } else {
        format!(" {}-{end} / {n} ", start + 1)
    };
    let block = Block::bordered()
        .border_style(DarkGray)
        .title(" History (newest at bottom) ")
        .title_bottom(Line::from(pos.dark_gray()).right_aligned());
    let visible: Vec<_> = lines.into_iter().skip(start).take(h).collect();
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

pub fn build_detail_lines(job: &JobState, w: usize) -> Vec<Line<'static>> {
    let mut out = vec![];
    for entry in &job.history {
        match entry {
            HistoryEntry::RunHeader(run_number, model, cwd) => {
                let mut title = format!("── Run #{run_number}");
                if let Some(m) = model {
                    title.push_str(&format!(" · {m}"));
                }
                if let Some(path) = cwd {
                    title.push_str(&format!(" · {}", folder_name(path)));
                }
                out.push(truncate(&format!("{title} ──"), w).cyan().bold().into());
            }
            HistoryEntry::Step(tool) => out.push(step(tool, w)),
            HistoryEntry::StatusMessage(elapsed, text) => {
                let stamp = format!("{:>8} ", clock(*elapsed));
                let indent = stamp.len() + 2;
                for (i, chunk) in wrap(text, w.saturating_sub(indent).max(1))
                    .into_iter()
                    .enumerate()
                {
                    let mut line = if i == 0 {
                        Line::from(vec![stamp.clone().dark_gray(), "◆ ".yellow()])
                    } else {
                        Line::from(" ".repeat(indent))
                    };
                    line.push_span(chunk.white());
                    out.push(line);
                }
            }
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
                let width = w.saturating_sub(9);
                out.push(Line::from(vec![
                    format!("{:>8} ", clock(*elapsed)).dark_gray(),
                    truncate(&title, width).fg(color).bold(),
                ]));
                for line in report.response.lines() {
                    if line.trim().is_empty() {
                        out.push(Line::default());
                        continue;
                    }
                    for chunk in wrap(line, width.max(1)) {
                        out.push(Line::from(vec!["         ".into(), chunk.gray()]));
                    }
                }
            }
        }
    }
    out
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
    let name = format!("{:<12}", truncate(tool, limit));
    let size = available.saturating_sub(name.chars().count()).max(8);
    let target = format!("{:<size$}", truncate(&target, size));
    let color = match tool {
        "run_command" => LightBlue,
        "edit_file" | "write_file" => Yellow,
        "read_file" => Cyan,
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
