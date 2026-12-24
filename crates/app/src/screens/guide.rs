//! The built-in guide: the pages of `oxabl_schema_docs`, a search, headings, links and back.
//!
//! Interface: `GuideScreen::new(session, window, cx)`, `show(slug, window, cx)`
//! that opens a page (with `page#anchor` for a heading), and `set_compact` for
//! the panel beside another screen.

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::text::TextView;
use gpui_kit::component::{Disableable as _, IconName, Sizable as _};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, ElementId, Entity, FocusHandle, Role, ScrollHandle, SharedString,
    Subscription, Window, div,
};
use oxabl_schema_docs::{Hit, Page, page, pages, resolve};

use crate::actions::GuideBack;
use crate::session::Session;
use crate::theme::Look;
use crate::widgets::{caption, icon_button, quiet};

/// The most pages that back remembers.
const HISTORY_MAX: usize = 64;
/// The most search hits that the list shows.
const HITS_MAX: usize = 30;
/// Where the focus handles of pages, hits and headings start in `stops`.
const PAGES_AT: usize = 0;
const HITS_AT: usize = 40;
const HEADINGS_AT: usize = HITS_AT + HITS_MAX;
/// The most focus handles of the guide: pages, hits and headings.
const STOPS_MAX: usize = 160;

/// A part of a page, from one heading to the next.
struct Section {
    anchor: Option<String>,
    text: &'static str,
}

pub struct GuideScreen {
    _session: Entity<Session>,
    slug: SharedString,
    back: Vec<SharedString>,
    search: Entity<InputState>,
    hits: Vec<Hit>,
    scroll: ScrollHandle,
    compact: bool,
    stops: Vec<FocusHandle>,
    _subscriptions: Vec<Subscription>,
}

impl GuideScreen {
    pub fn new(session: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search the guide"));
        let subscription = cx.subscribe_in(
            &search,
            window,
            |this, input, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let text = input.read(cx).value().to_string();
                    this.hits = if text.trim().is_empty() {
                        Vec::new()
                    } else {
                        oxabl_schema_docs::search(&text, HITS_MAX)
                    };
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    if let Some(hit) = this.hits.first() {
                        let target = target(hit);
                        this.show(&target, window, cx);
                    }
                }
                _ => {}
            },
        );
        GuideScreen {
            _session: session,
            slug: first_slug(),
            back: Vec::new(),
            search,
            hits: Vec::new(),
            scroll: ScrollHandle::new(),
            compact: false,
            stops: (0..STOPS_MAX)
                .map(|_| cx.focus_handle().tab_stop(true))
                .collect(),
            _subscriptions: vec![subscription],
        }
    }

    /// Opens a page, as `slug` or `slug#anchor`. An unknown slug opens the first page.
    pub fn show(&mut self, target: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.compact && !self.hits.is_empty() {
            self.hits.clear();
            self.search
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        let href = if target.contains(".md") {
            target.to_string()
        } else {
            match target.split_once('#') {
                Some((slug, anchor)) => format!("{slug}.md#{anchor}"),
                None => format!("{target}.md"),
            }
        };
        let (found, anchor) = match resolve(&href) {
            Some((found, anchor)) => (found.slug, anchor.map(str::to_string)),
            None => (first_page().map_or("", |p| p.slug), None),
        };
        let slug = found;
        if self.slug.as_ref() != slug {
            if self.back.len() == HISTORY_MAX {
                self.back.remove(0);
            }
            self.back.push(self.slug.clone());
            self.slug = SharedString::from(slug.to_string());
        }
        let index = anchor.and_then(|anchor| {
            sections(self.page()?)
                .iter()
                .position(|s| s.anchor.as_deref() == Some(anchor.as_str()))
        });
        self.scroll
            .scroll_to_top_of_item(index.map_or(0, |i| i + 1));
        cx.notify();
    }

    pub fn go_back(&mut self, cx: &mut Context<Self>) {
        if let Some(slug) = self.back.pop() {
            self.slug = slug;
            self.scroll.scroll_to_top_of_item(0);
            cx.notify();
        }
    }

    /// The focus handle of the stop at `index`; the last one when there are more.
    fn stop(&self, index: usize) -> &FocusHandle {
        &self.stops[index.min(STOPS_MAX - 1)]
    }

    pub fn set_compact(&mut self, compact: bool) {
        self.compact = compact;
    }

    #[must_use]
    pub fn slug(&self) -> &str {
        &self.slug
    }

    fn page(&self) -> Option<&'static Page> {
        page(&self.slug)
    }
}

fn first_page() -> Option<&'static Page> {
    pages().iter().min_by_key(|p| p.order)
}

fn first_slug() -> SharedString {
    SharedString::from(first_page().map_or("", |p| p.slug))
}

fn target(hit: &Hit) -> String {
    match &hit.anchor {
        Some(anchor) => format!("{}#{anchor}", hit.slug),
        None => hit.slug.to_string(),
    }
}

/// The parts of a page, split at its headings outside code blocks.
fn sections(page: &'static Page) -> Vec<Section> {
    let body = page.body;
    let mut parts = Vec::new();
    let mut start = 0;
    let mut anchor = None;
    let mut fenced = false;
    let mut offset = 0;
    for raw in body.split_inclusive('\n') {
        let line = raw.trim_end_matches(['\r', '\n']);
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        } else if !fenced {
            if let Some(text) = heading_text(line) {
                if offset > start {
                    parts.push(Section {
                        anchor: anchor.take(),
                        text: &body[start..offset],
                    });
                }
                start = offset;
                anchor = Some(heading_anchor(text));
            }
        }
        offset += raw.len();
    }
    if body.len() > start {
        parts.push(Section {
            anchor,
            text: &body[start..],
        });
    }
    parts
}

fn heading_text(line: &str) -> Option<&str> {
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    let text = line.get(hashes..)?.strip_prefix(' ')?.trim();
    ((2..=4).contains(&hashes) && !text.is_empty()).then_some(text)
}

fn heading_anchor(text: &str) -> String {
    text.chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            '-' | '_' => Some(c),
            c if c.is_alphanumeric() => Some(c.to_ascii_lowercase()),
            _ => None,
        })
        .collect()
}

impl GuideScreen {
    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        let list: Vec<AnyElement> = if self.hits.is_empty() {
            let mut sorted: Vec<&'static Page> = pages().iter().collect();
            sorted.sort_by_key(|p| p.order);
            sorted
                .into_iter()
                .enumerate()
                .map(|(i, p)| self.page_row(i, p, cx))
                .collect()
        } else {
            self.hits
                .iter()
                .enumerate()
                .map(|(i, hit)| self.hit_row(i, hit, cx))
                .collect()
        };
        let empty = self.hits.is_empty() && !self.search.read(cx).value().trim().is_empty();
        div()
            .w(look.grid(60))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(look.c(|p| p.border))
            .bg(look.c(|p| p.surface))
            .child(
                div().p(look.grid(2)).child(
                    Input::new(&self.search)
                        .id("guide-search")
                        .aria_label("Search the guide")
                        .small()
                        .prefix(gpui_kit::component::Icon::new(IconName::Search).small()),
                ),
            )
            .child(
                div()
                    .id("guide-pages")
                    .test_support()
                    .role(Role::List)
                    .aria_label("Pages of the guide")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(look.grid(1))
                    .pb(look.grid(2))
                    .when(empty, |this| this.child(quiet("Nothing found.", cx)))
                    .children(list),
            )
    }

    fn page_row(&self, index: usize, page: &'static Page, cx: &mut Context<Self>) -> AnyElement {
        let selected = page.slug == self.slug.as_ref();
        let slug = page.slug;
        row(
            ("guide-page", index, self.stop(PAGES_AT + index)),
            page.title,
            None,
            selected,
            cx,
        )
        .on_click(cx.listener(move |this, _, w, cx| this.show(slug, w, cx)))
        .into_any_element()
    }

    fn hit_row(&self, index: usize, hit: &Hit, cx: &mut Context<Self>) -> AnyElement {
        let target = target(hit);
        let title = match hit.heading {
            Some(heading) => format!("{} › {heading}", hit.page_title),
            None => hit.page_title.to_string(),
        };
        row(
            ("guide-hit", index, self.stop(HITS_AT + index)),
            &title,
            Some(&hit.snippet),
            false,
            cx,
        )
        .on_click(cx.listener(move |this, _, w, cx| this.show(&target, w, cx)))
        .into_any_element()
    }

    fn toolbar(&self, page: &'static Page, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        div()
            .flex_none()
            .h(look.grid(10))
            .px(look.grid(3))
            .flex()
            .items_center()
            .gap(look.grid(2))
            .border_b_1()
            .border_color(look.c(|p| p.border))
            .child(
                icon_button("guide-back", IconName::ArrowLeft, "Back")
                    .disabled(self.back.is_empty())
                    .on_click(cx.listener(|this, _, _, cx| this.go_back(cx))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .text_color(look.c(|p| p.text_muted))
                    .child(SharedString::from(page.title)),
            )
    }

    fn outline(&self, page: &'static Page, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        let parts = sections(page);
        let headings: Vec<AnyElement> = page
            .headings()
            .into_iter()
            .filter(|h| h.level <= 3)
            .enumerate()
            .map(|(i, h)| {
                let target = format!("{}#{}", page.slug, h.anchor);
                let has = parts
                    .iter()
                    .any(|s| s.anchor.as_deref() == Some(h.anchor.as_str()));
                div()
                    .id(ElementId::NamedInteger("guide-heading".into(), i as u64))
                    .test_support()
                    .role(Role::Link)
                    .aria_label(SharedString::from(h.text))
                    .track_focus(self.stop(HEADINGS_AT + i))
                    .when(h.level == 3, |this| this.pl(look.grid(3)))
                    .py(look.grid(1))
                    .text_xs()
                    .text_color(look.c(|p| p.text_muted))
                    .truncate()
                    .cursor_pointer()
                    .hover(|s| s.text_color(look.c(|p| p.text)))
                    .when(has, |this| {
                        this.on_click(cx.listener(move |this, _, w, cx| this.show(&target, w, cx)))
                    })
                    .child(SharedString::from(h.text))
                    .into_any_element()
            })
            .collect();
        div()
            .w(look.grid(52))
            .flex_none()
            .p(look.grid(4))
            .flex()
            .flex_col()
            .gap(look.grid(1))
            .when(!headings.is_empty(), |this| {
                this.child(caption("On this page", cx))
            })
            .children(headings)
    }

    fn body(&self, page: &'static Page, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        let this = cx.entity().downgrade();
        let parts: Vec<AnyElement> = sections(page)
            .into_iter()
            .enumerate()
            .map(|(i, section)| {
                let this = this.clone();
                let spaced = section.anchor.is_some();
                let view = TextView::markdown(
                    SharedString::from(format!("guide-{}-{i}", page.slug)),
                    section.text,
                )
                .selectable(true)
                .on_link_click(move |href, _, window, cx| {
                    let href = href.to_string();
                    if href.starts_with("http://") || href.starts_with("https://") {
                        cx.open_url(&href);
                        return;
                    }
                    this.update(cx, |guide, cx| guide.show(&href, window, cx))
                        .ok();
                });
                div()
                    .when(spaced, |this| this.pt(look.grid(5)))
                    .child(view)
                    .into_any_element()
            })
            .collect();
        div()
            .id("guide-body")
            .test_support()
            .role(Role::Document)
            .aria_label(SharedString::from(page.title))
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .px(look.grid(if self.compact { 4 } else { 8 }))
            .py(look.grid(6))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(look.grid(1))
                    .pb(look.grid(4))
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child(SharedString::from(page.title)),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(look.c(|p| p.text_muted))
                            .child(SharedString::from(page.summary)),
                    ),
            )
            .children(parts)
    }
}

fn row(
    (id, index, stop): (&'static str, usize, &FocusHandle),
    title: &str,
    detail: Option<&str>,
    selected: bool,
    cx: &App,
) -> impl IntoElement + StatefulInteractiveElement + use<> {
    let look = *Look::global(cx);
    div()
        .id(ElementId::NamedInteger(id.into(), index as u64))
        .test_support()
        .role(Role::ListItem)
        .aria_label(SharedString::from(title.to_string()))
        .aria_selected(selected)
        .track_focus(stop)
        .w_full()
        .px(look.grid(2))
        .py(look.grid(1))
        .rounded(look.grid(1))
        .text_sm()
        .cursor_pointer()
        .when(selected, |this| this.bg(look.c(|p| p.selection)))
        .when(!selected, |this| this.hover(|s| s.bg(look.c(|p| p.hover))))
        .focus_visible(|s| s.border_1().border_color(look.c(|p| p.accent)))
        .child(
            div()
                .truncate()
                .child(SharedString::from(title.to_string())),
        )
        .children(detail.map(|text| {
            div()
                .text_xs()
                .text_color(look.c(|p| p.text_muted))
                .line_clamp(2)
                .child(SharedString::from(text.to_string()))
        }))
}

impl GuideScreen {
    fn searching(&self, cx: &App) -> bool {
        !self.search.read(cx).value().trim().is_empty()
    }

    fn compact_search(&self, cx: &App) -> impl IntoElement {
        let look = *Look::global(cx);
        div().px(look.grid(3)).py(look.grid(2)).child(
            Input::new(&self.search)
                .id("guide-search")
                .aria_label("Search the guide")
                .small()
                .prefix(gpui_kit::component::Icon::new(IconName::Search).small()),
        )
    }

    fn compact_hits(&self, cx: &mut Context<Self>) -> AnyElement {
        let look = *Look::global(cx);
        let rows: Vec<AnyElement> = self
            .hits
            .iter()
            .enumerate()
            .map(|(i, hit)| self.hit_row(i, hit, cx))
            .collect();
        let empty = rows.is_empty();
        div()
            .id("guide-hits")
            .test_support()
            .role(Role::List)
            .aria_label("Results")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(look.grid(2))
            .when(empty, |this| this.child(quiet("Nothing found.", cx)))
            .children(rows)
            .into_any_element()
    }
}

impl Render for GuideScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(page) = self.page() else {
            return div()
                .size_full()
                .child(quiet("The guide is empty.", cx))
                .into_any_element();
        };
        let wide = window.viewport_size().width > gpui_kit::px(1100.);
        let compact = self.compact;
        div()
            .id("guide")
            .test_support()
            .key_context("Guide")
            .size_full()
            .flex()
            .on_action(cx.listener(|this, _: &GuideBack, _, cx| this.go_back(cx)))
            .when(!compact, |this| this.child(self.sidebar(cx)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(self.toolbar(page, cx))
                    .when(compact, |this| this.child(self.compact_search(cx)))
                    .child(if compact && self.searching(cx) {
                        self.compact_hits(cx)
                    } else {
                        div()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .child(self.body(page, cx))
                            .when(wide && !compact, |this| this.child(self.outline(page, cx)))
                            .into_any_element()
                    }),
            )
            .into_any_element()
    }
}
