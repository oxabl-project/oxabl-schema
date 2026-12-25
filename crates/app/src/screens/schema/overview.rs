//! What the Schema screen shows before a table is picked: the size of the
//! schema, what to do next, the main findings, the last versions and the
//! largest tables.

use std::rc::Rc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{IconName, Sizable as _};
use gpui_kit::prelude::*;
use gpui_kit::{
    Action, AnyElement, App, Context, Div, ElementId, Entity, EventEmitter, FocusHandle, Focusable,
    Role, SharedString, Subscription, Window, div,
};
use oxabl_schema_api::{
    Command, Finding, FindingLevel, ObjectKind, ObjectName, Reply, SchemaSummary, VersionInfo,
};

use crate::actions::{Commit, GoChanges, GoHealth, GoVersions};
use crate::session::Session;
use crate::theme::Look;
use crate::widgets::format::{ago, now_ms};
use crate::widgets::{caption, count, level_mark, level_word};

const FINDINGS_SHOWN: usize = 3;
const VERSIONS_SHOWN: usize = 3;
const TABLES_SHOWN: usize = 5;
const STOPS: usize = FINDINGS_SHOWN + VERSIONS_SHOWN + TABLES_SHOWN;

pub enum OverviewEvent {
    Open(ObjectName),
}

pub struct Overview {
    session: Entity<Session>,
    versions: Rc<Vec<VersionInfo>>,
    findings: Rc<Vec<Finding>>,
    read_revision: Option<u64>,
    stops: Vec<FocusHandle>,
    focus: FocusHandle,
    _subscription: Subscription,
}

impl EventEmitter<OverviewEvent> for Overview {}

impl Focusable for Overview {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Overview {
    pub fn new(session: Entity<Session>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&session, |this, _, cx| this.sync(cx));
        let stops = (0..STOPS)
            .map(|_| cx.focus_handle().tab_stop(true))
            .collect();
        let mut overview = Overview {
            session,
            versions: Rc::new(Vec::new()),
            findings: Rc::new(Vec::new()),
            read_revision: None,
            stops,
            focus: cx.focus_handle(),
            _subscription: subscription,
        };
        overview.sync(cx);
        overview
    }

    /// Reads the versions and the findings again once the project changed.
    fn sync(&mut self, cx: &mut Context<Self>) {
        let revision = self.session.read(cx).project.as_ref().map(|p| p.revision);
        if revision == self.read_revision {
            return;
        }
        self.read_revision = revision;
        if revision.is_none() {
            self.versions = Rc::new(Vec::new());
            self.findings = Rc::new(Vec::new());
            return;
        }
        let this = cx.entity().downgrade();
        let again = this.clone();
        self.session.update(cx, |session, cx| {
            session.send(Command::Versions, cx, move |_, reply, cx| {
                if let Reply::Versions(list) = reply {
                    this.update(cx, |overview, cx| {
                        overview.versions = Rc::new(list);
                        cx.notify();
                    })
                    .ok();
                }
            });
            session.send(Command::Findings, cx, move |_, reply, cx| {
                if let Reply::Findings(mut list) = reply {
                    list.sort_by_key(|f| std::cmp::Reverse(f.level));
                    again
                        .update(cx, |overview, cx| {
                            overview.findings = Rc::new(list);
                            cx.notify();
                        })
                        .ok();
                }
            });
        });
    }
}

impl Render for Overview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        let session = self.session.read(cx);
        let name = session
            .project
            .as_ref()
            .map(|p| p.name.clone())
            .unwrap_or_default();
        let changed = session.project.as_ref().map_or(0, |p| p.changed_objects);
        let Some(summary) = session.summary.clone() else {
            return div().into_any_element();
        };
        let cards = div()
            .flex()
            .flex_wrap()
            .gap(look.grid(4))
            .child(self.findings_card(cx))
            .child(self.versions_card(cx))
            .child(self.tables_card(&summary, cx));
        div()
            .id("overview")
            .test_support()
            .role(Role::Region)
            .aria_label("Overview")
            .track_focus(&self.focus)
            .size_full()
            .overflow_y_scroll()
            .child(
                div()
                    .max_w(look.grid(240))
                    .px(look.grid(8))
                    .py(look.grid(6))
                    .flex()
                    .flex_col()
                    .gap(look.grid(6))
                    .child(heading(&name, &summary, cx))
                    .children(next_step(changed, self.versions.is_empty(), cx))
                    .child(cards),
            )
            .into_any_element()
    }
}

fn heading(name: &str, summary: &SchemaSummary, cx: &App) -> impl IntoElement {
    let look = *Look::global(cx);
    let mut parts = vec![
        plural(summary.tables.len() as u64, "table", "tables"),
        plural(summary.field_count.into(), "field", "fields"),
        plural(summary.index_count.into(), "index", "indexes"),
    ];
    if !summary.sequences.is_empty() {
        parts.push(plural(
            summary.sequences.len() as u64,
            "sequence",
            "sequences",
        ));
    }
    div()
        .flex()
        .flex_col()
        .gap(look.grid(1))
        .child(
            div()
                .id("overview-name")
                .test_support()
                .role(Role::Heading)
                .aria_label(SharedString::from(name.to_string()))
                .text_xl()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .truncate()
                .child(SharedString::from(name.to_string())),
        )
        .child(
            div()
                .id("overview-size")
                .test_support()
                .aria_label(SharedString::from(parts.join(", ")))
                .text_sm()
                .text_color(look.c(|p| p.text_muted))
                .child(SharedString::from(parts.join(" · "))),
        )
}

fn plural(n: u64, one: &str, many: &str) -> String {
    format!("{}\u{a0}{}", count(n), if n == 1 { one } else { many })
}

/// The one thing to do next, if there is one.
fn next_step(changed: u32, unversioned: bool, cx: &App) -> Option<AnyElement> {
    let look = *Look::global(cx);
    let (text, buttons): (String, Vec<Button>) = if changed > 0 {
        (
            format!(
                "{} not committed.",
                plural(changed.into(), "change", "changes")
            ),
            vec![
                action_button("overview-review", "Review", Box::new(GoChanges)).outline(),
                action_button("overview-commit", "Commit", Box::new(Commit)).primary(),
            ],
        )
    } else if unversioned {
        (
            "No version yet.".to_string(),
            vec![action_button("overview-commit", "Commit", Box::new(Commit)).primary()],
        )
    } else {
        return None;
    };
    Some(
        div()
            .id("overview-next")
            .test_support()
            .role(Role::Status)
            .aria_label(SharedString::from(text.clone()))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(look.grid(3))
            .px(look.grid(4))
            .py(look.grid(3))
            .rounded(look.grid(2))
            .border_1()
            .border_color(look.c(|p| p.border))
            .bg(look.c(|p| p.surface))
            .child(
                div()
                    .flex_1()
                    .min_w(look.grid(40))
                    .text_sm()
                    .child(SharedString::from(text)),
            )
            .children(buttons)
            .into_any_element(),
    )
}

fn action_button(id: &'static str, label: &'static str, action: Box<dyn Action>) -> Button {
    Button::new(id)
        .small()
        .label(label)
        .on_click(move |_, window, cx| window.dispatch_action(action.boxed_clone(), cx))
}

fn card(id: &'static str, title: &'static str, cx: &App) -> Div {
    let look = *Look::global(cx);
    div()
        .flex_1()
        .min_w(look.grid(64))
        .p(look.grid(4))
        .flex()
        .flex_col()
        .gap(look.grid(2))
        .rounded(look.grid(2))
        .border_1()
        .border_color(look.c(|p| p.border))
        .bg(look.c(|p| p.raised))
        .child(
            div()
                .id(id)
                .test_support()
                .role(Role::Heading)
                .aria_label(title)
                .child(caption(title, cx)),
        )
}

/// A row of a card that opens something.
fn line(
    id: ElementId,
    label: String,
    stop: &FocusHandle,
    cx: &App,
) -> impl IntoElement + ParentElement + StatefulInteractiveElement + Styled + use<> {
    let look = *Look::global(cx);
    div()
        .id(id)
        .test_support()
        .role(Role::Link)
        .aria_label(SharedString::from(label))
        .track_focus(stop)
        .mx(-look.grid(2))
        .px(look.grid(2))
        .py(look.grid(1))
        .rounded(look.grid(1))
        .border_1()
        .border_color(gpui_kit::transparent_black())
        .flex()
        .items_center()
        .gap(look.grid(2))
        .text_sm()
        .cursor_pointer()
        .hover(|style| style.bg(look.c(|p| p.hover)))
        .focus_visible(|style| {
            style
                .bg(look.c(|p| p.hover))
                .border_color(look.c(|p| p.accent))
        })
}

fn footer(id: &'static str, label: &'static str, action: Box<dyn Action>) -> Button {
    Button::new(id)
        .ghost()
        .xsmall()
        .label(label)
        .icon(IconName::ArrowRight)
        .on_click(move |_, window, cx| window.dispatch_action(action.boxed_clone(), cx))
}

fn muted(text: impl Into<SharedString>, cx: &App) -> Div {
    let look = *Look::global(cx);
    div()
        .text_sm()
        .text_color(look.c(|p| p.text_muted))
        .child(text.into())
}

fn object_text(object: &ObjectName) -> String {
    match (&object.kind, &object.table) {
        (ObjectKind::Field | ObjectKind::Index, Some(table)) => {
            format!("{table}.{}", object.name)
        }
        _ => object.name.clone(),
    }
}

impl Overview {
    fn findings_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tally = [
            (FindingLevel::Problem, "problem", "problems"),
            (FindingLevel::Warning, "warning", "warnings"),
            (FindingLevel::Hint, "hint", "hints"),
        ]
        .iter()
        .filter_map(|(level, one, many)| {
            let n = self.findings.iter().filter(|f| f.level == *level).count() as u64;
            (n > 0).then(|| plural(n, one, many))
        })
        .collect::<Vec<_>>()
        .join(" · ");
        let rows = self
            .findings
            .iter()
            .take(FINDINGS_SHOWN)
            .zip(&self.stops)
            .enumerate()
            .map(|(at, (finding, stop))| self.finding_row(at, finding, stop, cx))
            .collect::<Vec<_>>();
        let empty = rows.is_empty();
        card("overview-findings", "Findings", cx)
            .when(empty, |this| this.child(muted("None.", cx)))
            .when(!empty, |this| {
                this.child(muted(tally, cx))
                    .children(rows)
                    .child(div().flex().child(footer(
                        "overview-all-findings",
                        "Health",
                        Box::new(GoHealth),
                    )))
            })
    }

    fn finding_row(
        &self,
        at: usize,
        finding: &Finding,
        stop: &FocusHandle,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let look = *Look::global(cx);
        let entity = cx.entity().downgrade();
        let target = finding.object.clone();
        let place = target.as_ref().map(object_text).unwrap_or_default();
        let spoken = match place.as_str() {
            "" => format!("{}: {}", level_word(finding.level), finding.title),
            _ => format!("{}: {}, {place}", level_word(finding.level), finding.title),
        };
        line(
            ElementId::NamedInteger("overview-finding".into(), at as u64),
            spoken,
            stop,
            cx,
        )
        .items_start()
        .child(div().pt(look.grid(1)).child(level_mark(finding.level, cx)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .truncate()
                        .child(SharedString::from(finding.title.clone())),
                )
                .when(!place.is_empty(), |this| {
                    this.child(
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(look.c(|p| p.text_muted))
                            .child(SharedString::from(place)),
                    )
                }),
        )
        .on_click(move |_, window, cx| match target.clone() {
            Some(target) => {
                entity
                    .update(cx, |_, cx| cx.emit(OverviewEvent::Open(target)))
                    .ok();
            }
            None => window.dispatch_action(Box::new(GoHealth), cx),
        })
    }

    fn versions_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        let now = now_ms();
        let rows = self
            .versions
            .iter()
            .rev()
            .take(VERSIONS_SHOWN)
            .zip(&self.stops[FINDINGS_SHOWN..])
            .enumerate()
            .map(|(at, (version, stop))| {
                let message = if version.message.trim().is_empty() {
                    "No message".to_string()
                } else {
                    version.message.clone()
                };
                let when = ago(version.created_ms, now);
                line(
                    ElementId::NamedInteger("overview-version".into(), at as u64),
                    format!("{message}, {when}"),
                    stop,
                    cx,
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(SharedString::from(message)),
                )
                .children(version.tags.first().map(|tag| {
                    div()
                        .flex_none()
                        .px(look.grid(1))
                        .rounded(look.grid(1))
                        .border_1()
                        .border_color(look.c(|p| p.border_strong))
                        .text_xs()
                        .child(SharedString::from(tag.clone()))
                }))
                .child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(look.c(|p| p.text_muted))
                        .child(SharedString::from(when)),
                )
                .on_click(|_, window, cx| window.dispatch_action(Box::new(GoVersions), cx))
            })
            .collect::<Vec<_>>();
        let empty = rows.is_empty();
        card("overview-versions", "Versions", cx)
            .when(empty, |this| this.child(muted("None yet.", cx)))
            .when(!empty, |this| {
                this.children(rows).child(div().flex().child(footer(
                    "overview-all-versions",
                    "Versions",
                    Box::new(GoVersions),
                )))
            })
    }

    fn tables_card(&self, summary: &SchemaSummary, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        let mut largest: Vec<_> = summary.tables.iter().collect();
        largest.sort_by_key(|t| std::cmp::Reverse(t.field_count));
        let entity = cx.entity().downgrade();
        let rows = largest
            .into_iter()
            .take(TABLES_SHOWN)
            .zip(&self.stops[FINDINGS_SHOWN + VERSIONS_SHOWN..])
            .enumerate()
            .map(|(at, (table, stop))| {
                let fields = plural(table.field_count.into(), "field", "fields");
                let target = ObjectName {
                    kind: ObjectKind::Table,
                    table: None,
                    name: table.name.clone(),
                };
                let entity = entity.clone();
                line(
                    ElementId::NamedInteger("overview-table".into(), at as u64),
                    format!("{}, {fields}", table.name),
                    stop,
                    cx,
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(SharedString::from(table.name.clone())),
                )
                .child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(look.c(|p| p.text_muted))
                        .child(SharedString::from(fields)),
                )
                .on_click(move |_, _, cx| {
                    entity
                        .update(cx, |_, cx| cx.emit(OverviewEvent::Open(target.clone())))
                        .ok();
                })
            })
            .collect::<Vec<_>>();
        let empty = rows.is_empty();
        card("overview-tables", "Largest tables", cx)
            .when(empty, |this| this.child(muted("No tables yet.", cx)))
            .children(rows)
    }
}
