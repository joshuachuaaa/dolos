use super::*;

fn compact(count: usize, area: Rect) -> bool {
    area.width < 40 || area.height < 5 || (count > 1 && area.width < 96 && area.height < 10)
}

pub fn grid_dimensions(count: usize, area: Rect) -> (usize, usize) {
    if compact(count, area) {
        return (1, count.min(area.height as usize).max(1));
    }
    match count {
        0 | 1 => (1, 1),
        2..=4 if area.width < 96 => (1, 2),
        2..=4 if count == 2 || area.height < 20 => (2, 1),
        3 | 4 => (2, 2),
        _ => {
            let cols = (area.width / 52).clamp(1, 3) as usize;
            let rows = (area.height / 14).clamp(1, 3) as usize;
            (cols, rows.min(count.div_ceil(cols)))
        }
    }
}

pub(super) fn draw(
    frame: &mut Frame,
    board: &Board,
    jobs: &[JobState],
    expected: &Expectations,
    now: SystemTime,
) {
    let area = board.grid;
    if board.active == 0 {
        let message = if jobs.is_empty() {
            "  No jobs in progress. Waiting for *.agy.jsonl, *.codex.jsonl or *.opencode.jsonl…"
        } else {
            "  No jobs in progress."
        };
        frame.render_widget(message.dark_gray(), area);
        return;
    }
    let active = &board.order[..board.active];
    let (cols, rows) = grid_dimensions(active.len(), area);
    let first = (board.cursor.min(active.len() - 1) / cols).saturating_sub(rows - 1);
    if compact(active.len(), area) {
        let width = area.width as usize;
        let lines = active
            .iter()
            .enumerate()
            .skip(first)
            .take(rows)
            .map(|(i, &idx)| {
                let job = &jobs[idx];
                let state = match job.status_at(now) {
                    JobStatus::Unavailable => "unavailable",
                    JobStatus::Stalled => "stalled",
                    JobStatus::RunningCommand => "run",
                    JobStatus::WaitingOnBackground => "wait",
                    _ => "work",
                };
                let name = truncate(
                    &job.name,
                    width.saturating_sub(state.len() + 3).min(width / 2),
                );
                let action = job.current_action(now);
                let alert = super::overview::alert(job);
                let text = job
                    .warning
                    .as_deref()
                    .or_else(|| alert.as_ref().map(|a| a.0.as_str()))
                    .unwrap_or(&action.text);
                let line = truncate(&format!(" {name} {state} {text}"), width);
                if i == board.cursor {
                    Line::from(line.black().on_cyan())
                } else {
                    Line::from(line)
                }
            })
            .collect::<Vec<_>>();
        frame.render_widget(Paragraph::new(lines), area);
        return;
    }
    let layout = Layout::vertical(vec![Ratio(1, rows as u32); rows]);
    let columns = Layout::horizontal(vec![Ratio(1, cols as u32); cols]);
    for (r, &row) in layout.split(area).iter().enumerate() {
        for (c, &cell) in columns.split(row).iter().enumerate() {
            let i = (first + r) * cols + c;
            let Some(&index) = active.get(i) else { return };
            let job = &jobs[index];
            let status = job.status_at(now);
            let color = match status {
                _ if i == board.cursor => Cyan,
                JobStatus::Stalled => Yellow,
                _ => DarkGray,
            };
            let badge = badge(status);
            let budget = (cell.width as usize).saturating_sub(badge.width() + 5);
            let block = Block::bordered()
                .border_style(color)
                .title(title(job, i == board.cursor, budget))
                .title_top(badge);
            let inner = block.inner(cell);
            frame.render_widget(block, cell);
            if inner.width >= 4 && inner.height > 0 {
                let lines = panel(job, now, status, inner, expected);
                frame.render_widget(Paragraph::new(lines), inner);
            }
        }
    }
}

fn title(job: &JobState, selected: bool, width: usize) -> Line<'static> {
    let mut worker = format!(" [{}]", job.worker().label());
    let mut run = if job.run_count > 1 {
        format!(" (#{})", job.run_count)
    } else {
        String::new()
    };
    if worker.len() + run.len() >= width {
        run.clear();
    }
    if worker.len() >= width {
        worker.clear();
    }
    let budget = width.saturating_sub(worker.len() + run.len());
    let name = truncate(&job.name, budget);
    let remaining = budget.saturating_sub(name.width());
    let color = if selected { Cyan } else { White };
    let mut title = Line::from(vec![" ".into(), name.fg(color).bold(), worker.gray()]);
    if let Some(tree) = job.worktree_name().filter(|_| remaining > 4) {
        title.push_span(format!(" · {}", truncate(&tree, remaining - 3)).gray());
    }
    title.push_span(run.dark_gray());
    title.push_span(" ");
    title
}

fn stats(job: &JobState, now: SystemTime, width: usize, expected: &Expectations) -> Line<'static> {
    let (run, idle, tokens, files) = metadata(job, now);
    let prefix = format!("run {run}");
    let mut rest = format!(" · last {idle} · {tokens} tok · {files} files");
    let mut line = Line::default();
    if let Some(model) = &job.model {
        let label = model.label();
        let mut sep = " · ";
        if format!("{prefix}{sep}{label}{rest}").width() > width {
            sep = " ";
            let idle = idle.trim_end_matches(" ago");
            rest = format!(" {idle} ago {tokens} {files}f");
        }
        line.push_span(prefix.dark_gray());
        let color = if model.mismatch(expected) {
            Yellow
        } else {
            DarkGray
        };
        line.push_span(format!("{sep}{label}").fg(color));
    } else {
        line.push_span(prefix.dark_gray());
    }
    line.push_span(truncate(&rest, width.saturating_sub(line.width())).dark_gray());
    line
}

// Reserve the suffix (exit status or elapsed time) when shortening a command.
fn row(
    width: usize,
    label: Span<'static>,
    text: &str,
    style: Style,
    tail: Span<'static>,
) -> Line<'static> {
    let room = width.saturating_sub(label.width());
    let mut line = Line::from(label);
    if room > tail.width() {
        line.push_span(Span::styled(truncate(text, room - tail.width()), style));
        line.push_span(tail);
    } else {
        line.push_span(Span::styled(
            truncate(&format!("{text}{tail}"), room),
            style,
        ));
    }
    line
}

fn panel(
    job: &JobState,
    now: SystemTime,
    status: JobStatus,
    area: Rect,
    expected: &Expectations,
) -> Vec<Line<'static>> {
    let (w, h) = (area.width as usize, area.height as usize);
    let style = match status {
        JobStatus::Stalled => Style::new().yellow().bold(),
        _ => White.into(),
    };
    let action = job.current_action(now);
    let time = |d| format!(" ({})", duration(d));
    let elapsed = action.elapsed.map(time).unwrap_or_default();
    let suffix = Span::styled(elapsed, style);
    let action = row(w, "Now: ".cyan(), &action.text, style, suffix);
    let mut lines = vec![stats(job, now, w, expected), action];
    if let Some(warning) = &job.warning {
        lines.push(truncate(warning, w).yellow().into());
    }
    if let Some((label, color)) = super::overview::alert(job) {
        lines.push(truncate(&label, w).fg(color).bold().into());
    }
    // OpenCode run emits tool_use after the result, often between two polls.
    if job.worker() == crate::log::Worker::OpenCode {
        if let Some(HistoryEntry::Step(tool)) = job.history.last() {
            if tool.outcome != StepOutcome::Running {
                let color = if matches!(tool.outcome, StepOutcome::Error(_)) {
                    Red
                } else {
                    Gray
                };
                lines.push(row(
                    w,
                    "Last: ".dark_gray(),
                    &tool.label(),
                    color.into(),
                    Span::default(),
                ));
            }
        }
    }
    let bg = job.background_tasks();
    for t in bg.iter().take(2) {
        let age = t.started_at.and_then(|t| now.duration_since(t).ok());
        let suffix = age.map(time).unwrap_or_default().magenta();
        lines.push(row(w, "Bg:  ".magenta(), &t.command, White.into(), suffix));
    }
    if bg.len() > 2 {
        let more = format!("     +{} more background task(s)", bg.len() - 2);
        lines.push(more.magenta().into());
    }
    if let Some(f) = &job.last_failed {
        let ago = f
            .failed_at
            .and_then(|t| now.duration_since(t).ok())
            .map(|d| format!(", {} ago", duration(d)))
            .unwrap_or_default();
        let tail = format!(" (exit {}{ago})", f.exit_code).red().bold();
        lines.push(row(w, "Fail: ".red().bold(), &f.command, Red.into(), tail));
    }
    let message = job.latest_status.as_deref().filter(|s| !s.is_empty());
    let reserved = if message.is_some() { 2 } else { 0 };
    if !job.checklist.is_empty() && h > lines.len() {
        let available = h.saturating_sub(lines.len() + reserved).max(1);
        checklist(&mut lines, &job.checklist, w, available);
    }
    if let Some(msg) = message.filter(|_| h > lines.len()) {
        let width = w.saturating_sub(5).max(1);
        let mut chunks = wrap(msg, width);
        let show = (h - lines.len()).min(2);
        for i in 0..show {
            let Some(range) = chunks.next() else { break };
            let mut chunk = msg[range].to_owned();
            let lead = if i == 0 { "Msg: " } else { "     " };
            if i + 1 == show && chunks.next().is_some() {
                chunk.push('…');
            }
            lines.push(Line::from(vec![
                lead.dark_gray(),
                truncate(&chunk, width).gray(),
            ]));
        }
    }
    lines
}

fn checklist(lines: &mut Vec<Line<'static>>, items: &[ChecklistItem], width: usize, rows: usize) {
    use ChecklistStatus::*;
    let n = items.len();
    let show = if n <= rows { n } else { (rows - 1).max(1) };
    let focus = items
        .iter()
        .position(|i| i.status == InProgress)
        .unwrap_or(n - 1);
    let start = focus.saturating_sub(show / 2).min(n - show);
    for item in &items[start..start + show] {
        let text = truncate(&item.title, width.saturating_sub(4).max(1));
        let (mark, text) = match item.status {
            Done => ("✓ ".green(), text.dark_gray()),
            InProgress => ("▶ ".yellow().bold(), text.yellow().bold()),
            Pending => ("○ ".dark_gray(), text.gray()),
            Skipped => ("- ".dark_gray(), text.dark_gray()),
            Failed => ("✗ ".red(), text.red()),
        };
        lines.push(Line::from(vec!["  ".into(), mark, text]));
    }
    if show < n && rows > 1 {
        let done = items.iter().filter(|i| i.status == Done).count();
        let summary = format!("  ... ({done}/{n} done, +{} more)", n - show);
        lines.push(summary.dark_gray().into());
    }
}
