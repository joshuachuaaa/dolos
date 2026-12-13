use super::*;

pub(super) fn badge(status: JobStatus) -> Line<'static> {
    use JobStatus::*;
    let (name, color) = match status {
        Working => ("working", Cyan),
        RunningCommand => ("running command", LightBlue),
        WaitingOnBackground => ("waiting on bg", Magenta),
        Finished => ("finished", Green),
        Stopped => ("stopped", Red),
        Stalled => ("stalled", Yellow),
    };
    let mut text = format!("● {name}").fg(color);
    if matches!(status, Stopped | Stalled) {
        text = text.bold();
    }
    Line::from(vec![" ".into(), text, " ".into()]).right_aligned()
}

pub(super) fn duration(d: Duration) -> String {
    let s = d.as_secs();
    match (s / 3600, s / 60 % 60, s % 60) {
        (0, 0, s) => format!("{s}s"),
        (0, m, 0) => format!("{m}m"),
        (0, m, s) => format!("{m}m {s}s"),
        (h, 0, _) => format!("{h}h"),
        (h, m, _) => format!("{h}h {m:02}m"),
    }
}

pub(super) fn metadata(job: &JobState, now: SystemTime) -> (String, String, String, String) {
    let run = job
        .run_elapsed(now)
        .map(duration)
        .unwrap_or_else(|| "—".into());
    let idle = job
        .since_last_activity(now)
        .map(|d| format!("{} ago", duration(d)))
        .unwrap_or_else(|| "—".into());
    let tokens = match job.tokens_used() {
        n @ 1_000_000.. => format!("{:.2}M", n as f64 / 1e6),
        n @ 1000.. => format!("{:.1}k", n as f64 / 1e3),
        n => n.to_string(),
    };
    let files = job
        .changed_files
        .map(|n| n.to_string())
        .unwrap_or_else(|| "—".into());
    (run, idle, tokens, files)
}

pub(super) fn truncate(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.into();
    }
    if width == 0 {
        return String::new();
    }
    text.chars().take(width - 1).chain(['…']).collect()
}

pub(super) fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = vec![];
    let mut line = String::new();
    let mut len = 0;
    for word in text.split_whitespace() {
        let n = word.chars().count();
        if len > 0 && len + 1 + n > width {
            lines.push(std::mem::take(&mut line));
            len = 0;
        }
        if len > 0 {
            line.push(' ');
            len += 1;
        }
        for ch in word.chars() {
            if len == width {
                lines.push(std::mem::take(&mut line));
                len = 0;
            }
            line.push(ch);
            len += 1;
        }
    }
    lines.push(line);
    lines
}
