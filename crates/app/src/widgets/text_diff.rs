//! The `.df` text of an object before and after, as a diff that the kit's
//! diff view shows.

use std::sync::Arc;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::diff::DiffFile;
use gpui_kit::{App, HighlightStyle};

use super::df_highlight::{self, floor_boundary};

/// The most lines of one side that the diff reads.
const LINES_MAX: usize = 20_000;
/// The most cells of the table of common lines; past it, the changed part
/// shows as removed and then added.
const CELLS_MAX: usize = 4_000_000;
/// The most bytes of one hunk that the highlighter reads.
const HIGHLIGHT_BYTES_MAX: usize = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Line {
    Same,
    Removed,
    Added,
}

/// The diff of two texts of one object. `None` stands for no text.
#[must_use]
pub fn file(name: &str, old: Option<&str>, new: Option<&str>) -> Option<DiffFile> {
    let text = patch(name, old, new);
    let mut files = DiffFile::parse(&text).ok()?;
    let file = files.pop()?;
    Some(file.with_language(df_highlight::LANGUAGE))
}

/// A unified patch of one hunk that holds every line of both texts.
#[must_use]
pub fn patch(name: &str, old: Option<&str>, new: Option<&str>) -> String {
    let a: Vec<&str> = old.map_or_else(Vec::new, |t| t.lines().take(LINES_MAX).collect());
    let b: Vec<&str> = new.map_or_else(Vec::new, |t| t.lines().take(LINES_MAX).collect());
    let path = name.replace(char::is_whitespace, "_");
    let mut out = String::with_capacity(a.len().saturating_add(b.len()).saturating_mul(32));
    out.push_str(&format!("diff --git a/{path}.df b/{path}.df\n"));
    match old {
        Some(_) => out.push_str(&format!("--- a/{path}.df\n")),
        None => out.push_str("--- /dev/null\n"),
    }
    match new {
        Some(_) => out.push_str(&format!("+++ b/{path}.df\n")),
        None => out.push_str("+++ /dev/null\n"),
    }
    let start = |n: usize| usize::from(n > 0);
    out.push_str(&format!(
        "@@ -{},{} +{},{} @@\n",
        start(a.len()),
        a.len(),
        start(b.len()),
        b.len()
    ));
    let (mut i, mut j) = (0, 0);
    for line in lines(&a, &b) {
        let (mark, text) = match line {
            Line::Same => {
                i += 1;
                j += 1;
                (' ', a[i - 1])
            }
            Line::Removed => {
                i += 1;
                ('-', a[i - 1])
            }
            Line::Added => {
                j += 1;
                ('+', b[j - 1])
            }
        };
        out.push(mark);
        out.push_str(text);
        out.push('\n');
    }
    assert_eq!((i, j), (a.len(), b.len()));
    out
}

/// Every line of both sides in order, marked same, removed or added.
fn lines(a: &[&str], b: &[&str]) -> Vec<Line> {
    let prefix = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let rest = a.len().min(b.len()) - prefix;
    let suffix = (a[prefix..].iter().rev())
        .zip(b[prefix..].iter().rev())
        .take(rest)
        .take_while(|(x, y)| x == y)
        .count();
    let middle_a = &a[prefix..a.len() - suffix];
    let middle_b = &b[prefix..b.len() - suffix];
    let mut out = Vec::with_capacity(a.len() + b.len());
    out.extend(std::iter::repeat_n(Line::Same, prefix));
    out.extend(middle(middle_a, middle_b));
    out.extend(std::iter::repeat_n(Line::Same, suffix));
    out
}

/// The lines of the changed middle, through the longest common subsequence.
fn middle(a: &[&str], b: &[&str]) -> Vec<Line> {
    let (n, m) = (a.len(), b.len());
    let cells = (n + 1).saturating_mul(m + 1);
    if n == 0 || m == 0 || cells > CELLS_MAX {
        let mut out = vec![Line::Removed; n];
        out.extend(std::iter::repeat_n(Line::Added, m));
        return out;
    }
    let width = m + 1;
    let mut table = vec![0_u32; cells];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            table[i * width + j] = if a[i] == b[j] {
                table[(i + 1) * width + j + 1] + 1
            } else {
                table[(i + 1) * width + j].max(table[i * width + j + 1])
            };
        }
    }
    let mut out = Vec::with_capacity(n + m);
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if a[i] == b[j] {
            out.push(Line::Same);
            i += 1;
            j += 1;
        } else if table[(i + 1) * width + j] >= table[i * width + j + 1] {
            out.push(Line::Removed);
            i += 1;
        } else {
            out.push(Line::Added);
            j += 1;
        }
    }
    out.extend(std::iter::repeat_n(Line::Removed, n - i));
    out.extend(std::iter::repeat_n(Line::Added, m - j));
    out
}

/// A function that highlights `.df` text in the colors of the current theme.
pub type Highlighter =
    Arc<dyn Fn(&str, &str) -> Vec<(std::ops::Range<usize>, HighlightStyle)> + Send + Sync>;

/// Highlights `.df` text in the colors of the current theme.
#[must_use]
pub fn highlighter(cx: &App) -> Highlighter {
    let theme = cx.theme().highlight_theme.clone();
    Arc::new(move |_: &str, text: &str| {
        let end = floor_boundary(text, HIGHLIGHT_BYTES_MAX);
        df_highlight::tokens(&text[..end])
            .into_iter()
            .filter_map(|(range, name)| theme.style(name).map(|style| (range, style)))
            .collect()
    })
}
