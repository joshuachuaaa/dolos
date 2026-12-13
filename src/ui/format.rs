use super::*;
use unicode_segmentation::UnicodeSegmentation;

pub(super) fn badge(status: JobStatus) -> Line<'static> {
    use JobStatus::*;
    let (name, color) = match status {
        Unavailable => ("unavailable", Red),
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
        (0, m, s) => format!("{m}m{s}s"),
        (h, 0, _) => format!("{h}h"),
        (h, m, _) => format!("{h}h{m:02}m"),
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
    if width == 0 {
        return String::new();
    }
    let mut used = 0;
    let mut cut = 0;
    for (i, g) in text.grapheme_indices(true) {
        used += g.width();
        if used > width {
            return format!("{}…", &text[..cut]);
        }
        if used < width {
            cut = i + g.len();
        }
    }
    text.into()
}

pub(super) fn pad(text: &str, width: usize) -> String {
    let mut text = truncate(text, width);
    text.push_str(&" ".repeat(width.saturating_sub(text.width())));
    text
}

// Byte ranges let history keep line breaks without copying or styling text.
// The grid takes only its first few rows, even for a single very long word.
pub(super) fn wrap(text: &str, width: usize) -> impl Iterator<Item = std::ops::Range<usize>> + '_ {
    let mut pos = 0;
    std::iter::from_fn(move || {
        if pos >= text.len() {
            return None;
        }
        let start = pos;
        let mut used = 0;
        let mut space = None;
        for (i, g) in text[start..].grapheme_indices(true) {
            let at = start + i;
            if g == "\n" {
                pos = at + 1;
                return Some(start..at);
            }
            if g == " " && i > 0 {
                space = Some(at);
            }
            used += g.width();
            if used > width {
                let end = space.unwrap_or(if i == 0 { at + g.len() } else { at });
                pos = end;
                while text[pos..].starts_with(' ') {
                    pos += 1;
                }
                if text[pos..].starts_with('\n') {
                    pos += 1;
                }
                return Some(start..end);
            }
        }
        pos = text.len();
        Some(start..pos)
    })
}
