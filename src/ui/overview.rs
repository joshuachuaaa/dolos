use super::*;
use crate::files::{FileRow, Overlap};
use ratatui::style::Color;

fn risk(row: &FileRow) -> (&'static str, Color) {
    match row.overlap {
        Overlap::Writers if row.linked => ("Merge risk", Yellow),
        Overlap::Writers => ("Writers", Red),
        Overlap::ReadWrite if row.linked => ("Linked R/W", Yellow),
        Overlap::ReadWrite => ("Read/write", Yellow),
        Overlap::SharedRead => ("Shared read", Cyan),
        Overlap::Single => ("Single", Gray),
        Overlap::Ended => ("Ended", DarkGray),
    }
}

pub(super) fn alert(job: &JobState) -> Option<(String, Color)> {
    let row = job
        .files
        .first()
        .filter(|r| r.overlap <= Overlap::ReadWrite)?;
    let (label, color) = risk(row);
    let count = job
        .files
        .partition_point(|r| r.overlap <= Overlap::ReadWrite);
    let more = if count > 1 {
        format!(" +{}", count - 1)
    } else {
        String::new()
    };
    Some((format!("{label} [f] {}{more}", row.path), color))
}

impl Overview {
    pub(super) fn len(self, jobs: &[JobState]) -> usize {
        match self {
            Self::Files => jobs.iter().map(|j| j.files.len()).sum(),
        }
    }

    pub(super) fn draw(
        self,
        frame: &mut Frame,
        area: Rect,
        jobs: &[JobState],
        offset: usize,
    ) -> String {
        let width = area.width.saturating_sub(2) as usize;
        let capacity = area.height.saturating_sub(3) as usize;
        let n = self.len(jobs);
        let first = offset.min(n.saturating_sub(capacity));
        let (title, lines) = match self {
            Self::Files => (
                " Files · latest run per job ",
                files(jobs, width, first, capacity),
            ),
        };
        let block = Block::bordered()
            .border_style(DarkGray)
            .title(title.cyan().bold());
        frame.render_widget(Paragraph::new(lines).block(block), area);
        if n == 0 {
            String::new()
        } else {
            format!(" {}-{} / {n} ", first + 1, (first + capacity).min(n))
        }
    }
}

fn files(jobs: &[JobState], width: usize, first: usize, capacity: usize) -> Vec<Line<'static>> {
    let mut rows = jobs
        .iter()
        .flat_map(|j| j.files.iter().map(move |file| (file, j)))
        .collect::<Vec<_>>();
    if rows.is_empty() {
        return vec![" No file access recorded yet.".dark_gray().into()];
    }
    rows.sort_by_key(|(file, _)| (file.overlap, &file.path));
    let state = if width >= 66 { 12 } else { 0 };
    let tree = if width >= 86 { (width / 6).min(28) } else { 0 };
    let name = (width / 4).min(32);
    let column = |s: &str, n| {
        if n == 0 {
            String::new()
        } else {
            format!("{} ", pad(s, n - 1))
        }
    };
    let header = format!(
        " {}{}{}{}File",
        column("Overlap", state),
        column("Job", name),
        column("Worktree", tree),
        column("Use", 5)
    );
    let mut lines = vec![header.gray().bold().into()];
    for (file, job) in rows.into_iter().skip(first).take(capacity) {
        let (label, color) = risk(file);
        let mode = match (file.access.read, file.access.write) {
            (true, true) => "R+W",
            (_, true) => "W",
            _ => "R",
        };
        let id = format!("{} [{}]", job.name, job.worker().label());
        let path = truncate(&file.path, width.saturating_sub(6 + state + name + tree));
        lines.push(Line::from(vec![
            " ".into(),
            column(label, state).fg(color).bold(),
            column(&id, name).white(),
            column(job.worktree_name().as_deref().unwrap_or("—"), tree).gray(),
            column(mode, 5).fg(if file.access.write { Yellow } else { Cyan }),
            path.fg(color),
        ]));
    }
    lines
}
