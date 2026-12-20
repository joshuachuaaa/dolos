use super::HistoryEntry;
use std::{ops::Index, sync::Arc};

const PAGE: usize = 128;

// Published UI frames share history with the log reader. Appends and delayed
// command completions copy only the affected page, never the entire transcript.
#[derive(Clone, Default)]
pub struct History {
    pages: Vec<Arc<Vec<HistoryEntry>>>,
}

impl History {
    pub fn len(&self) -> usize {
        self.pages
            .last()
            .map_or(0, |page| (self.pages.len() - 1) * PAGE + page.len())
    }

    pub fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &HistoryEntry> + ExactSizeIterator {
        (0..self.len()).map(|i| &self[i])
    }

    pub fn last(&self) -> Option<&HistoryEntry> {
        self.pages.last()?.last()
    }

    pub(super) fn push(&mut self, entry: HistoryEntry) {
        if self.pages.last().is_none_or(|p| p.len() == PAGE) {
            self.pages.push(Arc::new(Vec::new()));
        }
        Arc::make_mut(self.pages.last_mut().unwrap()).push(entry);
    }

    pub(super) fn pop(&mut self) -> Option<HistoryEntry> {
        let page = Arc::make_mut(self.pages.last_mut()?);
        let entry = page.pop();
        if page.is_empty() {
            self.pages.pop();
        }
        entry
    }

    pub(super) fn get_mut(&mut self, i: usize) -> Option<&mut HistoryEntry> {
        if i >= self.len() {
            return None;
        }
        Arc::make_mut(&mut self.pages[i / PAGE]).get_mut(i % PAGE)
    }

    pub(crate) fn shared_prefix(&self, previous: &Self) -> usize {
        let pages = self
            .pages
            .iter()
            .zip(&previous.pages)
            .take_while(|(a, b)| Arc::ptr_eq(a, b))
            .count();
        (pages * PAGE).min(self.len())
    }
}

impl Index<usize> for History {
    type Output = HistoryEntry;
    fn index(&self, i: usize) -> &Self::Output {
        &self.pages[i / PAGE][i % PAGE]
    }
}

#[test]
fn snapshots_share_unchanged_pages_and_keep_prior_values() {
    let mut history = History::default();
    for n in 0..PAGE * 2 {
        history.push(HistoryEntry::RunHeader(n, None, None));
    }
    let first = history.clone();
    history.push(HistoryEntry::RunHeader(999, None, None));
    assert_eq!(history.shared_prefix(&first), PAGE * 2);
    history.pop();
    history.pop();
    assert_eq!(history.shared_prefix(&first), PAGE);
    assert_eq!(history.len(), PAGE * 2 - 1);
    assert_eq!(first.len(), PAGE * 2);
    *history.get_mut(0).unwrap() = HistoryEntry::RunHeader(111, None, None);
    assert!(matches!(first[0], HistoryEntry::RunHeader(0, ..)));
    assert_eq!(history.shared_prefix(&first), 0);
}
