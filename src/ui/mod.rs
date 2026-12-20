mod command;
mod detail;
mod finished;
mod format;
mod grid;
mod overview;
mod view;

use crate::job::{HistoryEntry, JobState, JobStatus};
use crate::log::{ChecklistItem, ChecklistStatus, StepOutcome};
use crate::model::Expectations;
pub(crate) use command::{CommandKey, command_key, read_arguments};
pub use command::{folder_name, shorten_command, shorten_path, words};
pub(crate) use detail::HistoryIndex;
pub use detail::{build_detail_lines, detail_max_scroll};
use format::*;
pub use grid::grid_dimensions;
use ratatui::{
    Frame, Terminal,
    backend::TestBackend,
    layout::{Constraint::*, Layout, Rect},
    style::{Color::*, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Paragraph},
};
use std::time::{Duration, SystemTime};
use unicode_width::UnicodeWidthStr;
use view::Board;
pub use view::{Overview, ViewState};

pub fn draw(frame: &mut Frame, jobs: &[JobState], view: &ViewState, now: SystemTime) {
    let area = frame.area();
    if area.height < 2 || area.width < 10 {
        return;
    }
    let [body, bar] = Layout::vertical([Min(1), Length(1)]).areas(area);
    let (keys, right) = if let Some(page) = view.overview {
        let pos = page.draw(frame, body, jobs, view);
        (
            " ↑↓ / jk: scroll  PgUp/PgDn: page  Home/End  Esc: back  q: quit",
            pos,
        )
    } else if let (Some(scroll), Some(job)) = (view.detail, jobs.get(view.selected)) {
        detail::draw(frame, body, job, scroll, now, &view.expected);
        (
            " ↑↓ / jk: scroll  PgUp/PgDn: page  Home/End: top/bottom  Esc: back  q: quit",
            format!("{} ", job.name),
        )
    } else {
        let board = Board::new(jobs, view.selected, body);
        grid::draw(frame, &board, jobs, &view.expected, now);
        finished::draw(frame, &board, jobs, &view.expected, now);
        let noun = if jobs.len() == 1 { "job" } else { "jobs" };
        let keys = if board.list.height > 0 {
            " ↑↓←→ / hjkl: grid and Finished  Enter: detail  f: files  s: stats  q: quit"
        } else {
            " ↑↓←→ / hjkl: move  Enter: detail  f: files  s: stats  q: quit"
        };
        (keys, format!("{} {noun} ", jobs.len()))
    };
    let width = bar.width as usize;
    let gap = width.saturating_sub(keys.width() + right.width());
    let mut text = truncate(keys, width);
    if gap > 1 {
        text.push_str(&" ".repeat(gap));
        text.push_str(&right);
    }
    frame.render_widget(Paragraph::new(text).black().on_gray(), bar);
}

pub fn fits(width: u16, height: u16) -> bool {
    u32::from(width) * u32::from(height) <= 1_000_000
}

pub fn render_to_string(
    jobs: &[JobState],
    view: &ViewState,
    now: SystemTime,
    width: u16,
    height: u16,
    ansi: bool,
) -> String {
    use crossterm::style::{Colors, SetColors};
    use ratatui::style::Modifier;
    use std::fmt::Write;

    if !fits(width, height) {
        return String::new();
    }
    let mut term = Terminal::new(TestBackend::new(width, height)).unwrap();
    term.draw(|frame| draw(frame, jobs, view, now)).unwrap();
    let mut output = String::new();
    let cells = &term.backend().buffer().content;
    for row in cells.chunks(width.max(1) as usize) {
        let end = row
            .iter()
            .rposition(|c| !c.symbol().trim().is_empty())
            .map_or(0, |i| i + 1);
        let mut skip = 0;
        for run in row[..end].chunk_by(|a, b| !ansi || a.style() == b.style()) {
            if ansi {
                let cell = &run[0];
                let colors = Colors::new(cell.fg.into(), cell.bg.into());
                write!(output, "{}", SetColors(colors)).unwrap();
                if cell.modifier.contains(Modifier::BOLD) {
                    output.push_str("\x1b[1m");
                }
            }
            for cell in run {
                if skip > 0 {
                    skip -= 1;
                    continue;
                }
                output.push_str(cell.symbol());
                skip = cell.symbol().width().saturating_sub(1);
            }
            if ansi {
                output.push_str("\x1b[0m");
            }
        }
        output.push('\n');
    }
    output
}
