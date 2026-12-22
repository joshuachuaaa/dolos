use super::*;

pub(super) fn draw(
    frame: &mut Frame,
    board: &Board,
    jobs: &[JobState],
    expected: &Expectations,
    now: SystemTime,
) {
    let area = board.list;
    if area.height < 3 {
        return;
    }
    let finished = &board.order[board.active..];
    let selected = board.cursor.checked_sub(board.active);
    let capacity = (area.height - 2) as usize;
    let first = (selected.unwrap_or_default() + 1).saturating_sub(capacity);
    let end = (first + capacity).min(finished.len());
    let color = if selected.is_some() { Cyan } else { DarkGray };
    let mut block = Block::bordered()
        .border_style(color)
        .title(" Finished ".fg(color).bold());
    if first > 0 {
        block = block.title_top(Line::from(format!(" ↑ {first} newer ")).right_aligned());
    }
    if end < finished.len() {
        let more = format!(" +{} more ", finished.len() - end);
        block = block.title_bottom(Line::from(more).right_aligned());
    }

    let width = block.inner(area).width as usize;
    let rows = finished[first..end]
        .iter()
        .map(|&i| {
            let job = &jobs[i];
            let label = format!("{} [{}]", job.name, job.worker().label());
            let model = job.model.as_ref().map(|m| m.label()).unwrap_or_default();
            (job, label, model)
        })
        .collect::<Vec<_>>();
    let names = rows
        .iter()
        .map(|r| r.1.width())
        .max()
        .unwrap_or(0)
        .min((width / 3).max(20));
    let models = rows
        .iter()
        .map(|r| r.2.width())
        .max()
        .unwrap_or(0)
        .min(width.saturating_sub(names + 50));
    let mut lines = Vec::new();
    for (i, (job, label, model)) in rows.into_iter().enumerate() {
        let focused = selected == Some(first + i);
        let reason = job.stop_reason();
        let mark = if reason.is_some() {
            "✗ ".red().bold()
        } else {
            "✓ ".green()
        };
        let label = pad(&label, names);
        let mut line = Line::from(vec![
            if focused { "› ".cyan() } else { "  ".into() },
            mark,
            if focused {
                label.cyan().bold()
            } else {
                label.white()
            },
        ]);
        if models > 0 {
            let warn = job.model.as_ref().is_some_and(|m| m.mismatch(expected));
            let label = format!("  {}", pad(&model, models));
            line.push_span(label.fg(if warn { Yellow } else { Gray }));
        }
        if width >= names + 40 {
            let run = job
                .run_elapsed(now)
                .map(duration)
                .unwrap_or_else(|| "—".into());
            let age = job
                .since_last_activity(now)
                .map(|d| format!("ended {} ago", duration(d)))
                .unwrap_or_default();
            line.push_span(format!("  {run:>6}  {age:<16}").dark_gray());
        }
        if let Some(warning) = &job.warning {
            line.push_span(format!("  {warning}").yellow());
        }
        let text = truncate(summary(job), width.saturating_sub(line.width() + 2));
        line.push_span(format!("  {text}").fg(if reason.is_some() { Red } else { Gray }));
        lines.push(line);
    }
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn summary(job: &JobState) -> &str {
    if let Some(reason) = job.stop_reason() {
        return reason
            .strip_prefix("status FAILED: ")
            .or_else(|| reason.strip_prefix("jetski: no output produced — "))
            .unwrap_or(reason);
    }
    if let (true, Some(HistoryEntry::FinalReport(_, report))) =
        (job.worker() != crate::log::Worker::Agy, job.history.last())
    {
        if let Some(line) = headline(&report.response) {
            return line;
        }
    }
    job.latest_status.as_deref().unwrap_or_default()
}

fn headline(report: &str) -> Option<&str> {
    let lines = || report.lines().map(str::trim).filter(|l| !l.is_empty());
    let line = lines()
        .find(|l| !["#", "|", "---", "- ["].iter().any(|p| l.starts_with(p)))
        .or_else(|| lines().next())?;
    let line = line.trim_start_matches('#').trim_start();
    match line
        .strip_prefix("**")
        .and_then(|rest| rest.split_once("**"))
    {
        Some((bold, rest)) if rest.trim().is_empty() || bold.ends_with(['.', '!']) => Some(bold),
        _ => Some(line),
    }
}
