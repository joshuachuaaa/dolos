use super::*;
use crossterm::event::{KeyCode::*, KeyEvent, KeyModifiers};

#[derive(Default)]
pub struct ViewState {
    pub selected: usize,
    pub expected: Expectations,
    // None is the grid. MAX follows the tail as new history arrives.
    pub detail: Option<usize>,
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
        let Some(job) = jobs.get(self.selected) else {
            return false;
        };
        if let Some(scroll) = self.detail {
            let max = detail_max_scroll(job, area);
            let page = area.height.saturating_sub(7).max(1) as usize;
            let up = |n| Some(scroll.min(max).saturating_sub(n));
            let down = |n| {
                let next = scroll.saturating_add(n);
                Some(if next < max { next } else { usize::MAX })
            };
            self.detail = match key.code {
                Esc => None,
                Up | Char('k') => up(1),
                Down | Char('j') => down(1),
                PageUp => up(page),
                PageDown => down(page),
                Home => Some(0),
                End => Some(usize::MAX),
                _ => self.detail,
            };
        } else {
            let end = jobs.len() - 1;
            let mut body = area;
            body.height = body.height.saturating_sub(1);
            let (cols, _) = grid_dimensions(jobs.len(), body);
            let i = self.selected;
            match key.code {
                Left | Char('h') => self.selected = i.saturating_sub(1),
                Right | Char('l') => self.selected = (i + 1).min(end),
                Up | Char('k') if i >= cols => self.selected = i - cols,
                Down | Char('j') if i / cols < end / cols => self.selected = (i + cols).min(end),
                Enter => self.open_selected(),
                _ => {}
            }
        }
        false
    }
}
