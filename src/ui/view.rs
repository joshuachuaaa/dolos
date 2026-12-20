use super::*;
use crossterm::event::{KeyCode::*, KeyEvent, KeyModifiers};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Overview {
    Files,
    Stats,
}

pub struct ViewState {
    pub overview: Option<Overview>,
    pub offset: usize,
    pub rates: crate::stats::Rates,
    pub selected: usize,
    pub expected: Expectations,
    // None is the board. MAX follows the tail as new history arrives.
    pub detail: Option<usize>,
}

impl Default for ViewState {
    fn default() -> Self {
        Self {
            // Follow the first visible job until the user moves the selection.
            overview: None,
            offset: 0,
            rates: Default::default(),
            selected: usize::MAX,
            expected: Expectations::default(),
            detail: None,
        }
    }
}

// The watcher keeps selection by log path. Draw and navigate in screen order
// without moving the underlying jobs when a run ends or resumes.
pub(super) struct Board {
    pub order: Vec<usize>,
    pub active: usize,
    pub cursor: usize,
    pub grid: Rect,
    pub list: Rect,
}

impl Board {
    pub fn new(jobs: &[JobState], selected: usize, area: Rect) -> Self {
        let (mut order, mut done): (Vec<_>, Vec<_>) =
            (0..jobs.len()).partition(|&i| !jobs[i].ended());
        done.sort_by_key(|&i| std::cmp::Reverse(jobs[i].last_activity_at));
        let active = order.len();
        let height = if done.is_empty() {
            0
        } else {
            let cap = (area.height.saturating_add(1) / 3)
                .max(3)
                .min(area.height.saturating_sub(1));
            (done.len() + 2).min(cap as usize) as u16
        };
        let grid = Rect {
            height: if active == 0 { 1 } else { area.height - height },
            ..area
        };
        let list = Rect {
            y: grid.bottom(),
            height,
            ..area
        };
        order.extend(done);
        let cursor = order.iter().position(|&i| i == selected).unwrap_or(0);
        Self {
            order,
            active,
            cursor,
            grid,
            list,
        }
    }
}

impl ViewState {
    pub fn open_selected(&mut self) {
        self.detail = Some(usize::MAX);
    }

    pub fn key(&mut self, key: KeyEvent, jobs: &[JobState], area: Rect) -> bool {
        if key.code == Char('q')
            || key.code == Char('c') && key.modifiers.contains(KeyModifiers::CONTROL)
        {
            return true;
        }
        if self.detail.is_none() && matches!(key.code, Char('f' | 's')) {
            let page = if key.code == Char('f') {
                Overview::Files
            } else {
                Overview::Stats
            };
            self.overview = (self.overview != Some(page)).then_some(page);
            self.offset = 0;
            return false;
        }
        if let Some(page) = self.overview {
            let size = area.height.saturating_sub(4).max(1) as usize;
            let max = page.len(jobs).saturating_sub(size);
            let offset = self.offset.min(max);
            self.offset = match key.code {
                Esc => {
                    self.overview = None;
                    0
                }
                Up | Char('k') => offset.saturating_sub(1),
                Down | Char('j') => (offset + 1).min(max),
                PageUp => offset.saturating_sub(size),
                PageDown => (offset + size).min(max),
                Home => 0,
                End => max,
                _ => offset,
            };
            return false;
        }
        if self.detail.is_some() && key.code == Esc {
            self.detail = None;
            return false;
        }
        if let (Some(scroll), Some(job)) = (self.detail, jobs.get(self.selected)) {
            let max = detail_max_scroll(job, area);
            let page = area.height.saturating_sub(7).max(1) as usize;
            let up = |n| Some(scroll.min(max).saturating_sub(n));
            let down = |n| {
                let next = scroll.saturating_add(n);
                Some(if next < max { next } else { usize::MAX })
            };
            self.detail = match key.code {
                Up | Char('k') => up(1),
                Down | Char('j') => down(1),
                PageUp => up(page),
                PageDown => down(page),
                Home => Some(0),
                End => Some(usize::MAX),
                _ => self.detail,
            };
        } else if !jobs.is_empty() {
            let body = Rect {
                height: area.height.saturating_sub(1),
                ..area
            };
            let board = Board::new(jobs, self.selected, body);
            let (cols, _) = grid_dimensions(board.active, board.grid);
            let i = board.cursor;
            let end = jobs.len() - 1;
            let next = match key.code {
                Left | Char('h') => i.saturating_sub(1),
                Right | Char('l') => (i + 1).min(end),
                Up | Char('k') if i >= board.active => i.saturating_sub(1),
                Up | Char('k') if i >= cols => i - cols,
                Down | Char('j') if i >= board.active => (i + 1).min(end),
                Down | Char('j') if i / cols == (board.active - 1) / cols => board.active.min(end),
                Down | Char('j') => (i + cols).min(board.active - 1),
                Enter => {
                    self.open_selected();
                    i
                }
                _ => return false,
            };
            self.selected = board.order[next];
        }
        false
    }
}
