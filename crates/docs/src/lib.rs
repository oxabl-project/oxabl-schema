//! The user guide, built into the app.

/// One page of the guide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Page {
    /// The path of the page, such as `versions`.
    pub slug: &'static str,
    pub title: &'static str,
    pub summary: &'static str,
    /// Markdown without the title.
    pub body: &'static str,
}

/// Every page, in reading order.
#[must_use]
pub fn pages() -> &'static [Page] {
    &[]
}
