//! The pages of rows in memory: a window that moves over the table.

use std::collections::VecDeque;

use oxabl_schema_api::{PageDirection, Row, RowPage};

/// The rows that one request asks for.
pub const PAGE_ROWS: u32 = 200;
/// The most pages in memory; the farthest one goes when another comes.
pub const PAGES_MAX: usize = 5;

struct Page {
    rows: Vec<Row>,
    next: Option<String>,
    previous: Option<String>,
}

#[derive(Default)]
pub struct Pages {
    pages: VecDeque<Page>,
    pub fields: Vec<String>,
    rows: usize,
}

/// What a new page did to the rows in view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shift {
    /// Rows that came before the first row in view.
    pub added_before: usize,
    /// Rows that went from before the first row in view.
    pub dropped_before: usize,
}

fn cursor(text: Option<String>) -> Option<String> {
    text.filter(|t| !t.is_empty())
}

impl Pages {
    #[must_use]
    pub fn len(&self) -> usize {
        self.rows
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rows == 0
    }

    #[must_use]
    pub fn loaded(&self) -> bool {
        !self.pages.is_empty()
    }

    #[must_use]
    pub fn row(&self, mut at: usize) -> Option<&Row> {
        for page in &self.pages {
            if at < page.rows.len() {
                return page.rows.get(at);
            }
            at -= page.rows.len();
        }
        None
    }

    /// The cursor to read the next page after the last one in memory.
    #[must_use]
    pub fn next(&self) -> Option<String> {
        self.pages.back().and_then(|p| p.next.clone())
    }

    /// The cursor to read the page before the first one in memory.
    #[must_use]
    pub fn previous(&self) -> Option<String> {
        self.pages.front().and_then(|p| p.previous.clone())
    }

    pub fn clear(&mut self) {
        self.pages.clear();
        self.fields.clear();
        self.rows = 0;
    }

    /// Puts a page at the end it was read for, and drops one at the other end
    /// past [`PAGES_MAX`].
    pub fn put(&mut self, page: RowPage, direction: PageDirection) -> Shift {
        let mut shift = Shift {
            added_before: 0,
            dropped_before: 0,
        };
        if self.fields.is_empty() {
            self.fields = page.fields;
        }
        let page = Page {
            rows: page.rows,
            next: cursor(page.next),
            previous: cursor(page.previous),
        };
        self.rows += page.rows.len();
        match direction {
            PageDirection::Next => {
                self.pages.push_back(page);
                if self.pages.len() > PAGES_MAX {
                    let gone = self.pages.pop_front().map_or(0, |p| p.rows.len());
                    self.rows -= gone;
                    shift.dropped_before = gone;
                }
            }
            PageDirection::Previous => {
                shift.added_before = page.rows.len();
                self.pages.push_front(page);
                if self.pages.len() > PAGES_MAX {
                    let gone = self.pages.pop_back().map_or(0, |p| p.rows.len());
                    self.rows -= gone;
                }
            }
        }
        assert!(self.pages.len() <= PAGES_MAX);
        shift
    }
}
