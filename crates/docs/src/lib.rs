//! The user guide, built into the app.
//!
//! The pages are the Markdown files of `docs/book`. The app shows them, the
//! MCP server gives them to assistants, and [`export`] writes them for the docs
//! site. A link from one page to another reads `slug.md` or `slug.md#heading`.

mod export;
mod page;
mod search;

pub use export::{SITE_PATH, check_markdown, export, mdx, pictures, pictures_folder, resolve};
pub use page::{Heading, Page, page, pages};
pub use search::{Hit, LIMIT_MAX, WORD_BYTES_MAX, WORDS_MAX, search};
