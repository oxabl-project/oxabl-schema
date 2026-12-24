//! The findings, grouped by level, with a filter, a jump to the object and a fix.

use std::rc::Rc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::base::ObservedElement;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, ElementId, Role, SharedString, WeakEntity, div, list,
};
use oxabl_schema_api::{Command, Finding, FindingLevel, ObjectKind, ObjectName};

use super::{Filter, HealthScreen};
use crate::actions::GoSchema;
use crate::session::Selected;
use crate::theme::Look;
use crate::widgets::{caption, count, quiet};

const LEVELS: [FindingLevel; 3] = [
    FindingLevel::Problem,
    FindingLevel::Warning,
    FindingLevel::Hint,
];

pub(super) enum Item {
    Level(FindingLevel, usize),
    Finding(usize),
}

fn level_name(level: FindingLevel) -> &'static str {
    match level {
        FindingLevel::Problem => "Problems",
        FindingLevel::Warning => "Warnings",
        FindingLevel::Hint => "Hints",
    }
}

/// A mark of a level: a letter in a shape, so it reads without color.
fn level_mark(level: FindingLevel, cx: &App) -> Div {
    let look = Look::global(cx);
    let (letter, color) = match level {
        FindingLevel::Problem => ("!", look.c(|p| p.problem)),
        FindingLevel::Warning => ("W", look.c(|p| p.changed)),
        FindingLevel::Hint => ("i", look.c(|p| p.text_muted)),
    };
    div()
        .flex_none()
        .w(look.grid(4))
        .h(look.grid(4))
        .rounded(look.grid(1))
        .border_1()
        .border_color(color)
        .text_color(color)
        .text_size(gpui_kit::rems(0.625))
        .font_weight(gpui_kit::FontWeight::BOLD)
        .flex()
        .items_center()
        .justify_center()
        .child(letter)
}

fn object_text(object: &ObjectName) -> String {
    match &object.table {
        Some(table) => format!("{table}.{}", object.name),
        None => object.name.clone(),
    }
}

impl HealthScreen {
    pub(super) fn rebuild_items(&mut self) {
        self.items = Rc::new(self.items());
        self.list.reset(self.items.len());
    }

    fn items(&self) -> Vec<Item> {
        let mut items = Vec::new();
        for level in LEVELS {
            if self.filter != Filter::All && self.filter != Filter::Level(level) {
                continue;
            }
            let at: Vec<usize> = (0..self.findings.len())
                .filter(|i| self.findings[*i].level == level)
                .collect();
            if at.is_empty() {
                continue;
            }
            items.push(Item::Level(level, at.len()));
            items.extend(at.into_iter().map(Item::Finding));
        }
        items
    }

    fn fix(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(finding) = self.findings.get(at) else {
            return;
        };
        let Some(object) = finding.object.clone() else {
            return;
        };
        let title = finding.title.clone();
        let command = Command::Fix {
            code: finding.code.clone(),
            object,
        };
        let this = cx.entity().downgrade();
        self.session.update(cx, |session, cx| {
            session.send_cancellable(command, cx, move |session, answer, cx| {
                let fixed = match answer {
                    Ok(_) => Ok(title),
                    Err(failure) => Err(failure.message),
                };
                if fixed.is_ok() {
                    session.refresh(cx);
                }
                this.update(cx, |screen, cx| {
                    screen.fixed = Some(fixed);
                    cx.notify();
                })
                .ok();
            });
        });
    }

    fn undo_fix(&mut self, cx: &mut Context<Self>) {
        self.fixed = None;
        self.session.update(cx, |session, cx| session.undo(cx));
        cx.notify();
    }

    fn filters(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = *Look::global(cx);
        let total = self.findings.len();
        let counted = |level| self.findings.iter().filter(|f| f.level == level).count();
        let mut choices = vec![(Filter::All, format!("All {}", count(total as u64)))];
        for level in LEVELS {
            choices.push((
                Filter::Level(level),
                format!("{} {}", level_name(level), count(counted(level) as u64)),
            ));
        }
        div()
            .id("health-filter")
            .test_support()
            .role(Role::Group)
            .aria_label("Show")
            .flex()
            .flex_wrap()
            .gap(look.grid(1))
            .children(
                choices
                    .into_iter()
                    .enumerate()
                    .map(|(at, (filter, label))| {
                        Button::new(("health-filter", at as u64))
                            .small()
                            .ghost()
                            .label(SharedString::from(label.clone()))
                            .accessibility_label(SharedString::from(label))
                            .toggled(self.filter == filter)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.filter = filter;
                                cx.notify();
                            }))
                    }),
            )
    }

    fn fixed_note(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let look = *Look::global(cx);
        let fixed = self.fixed.clone()?;
        let (text, ok) = match fixed {
            Ok(title) => (format!("Fixed in the draft: {title}"), true),
            Err(message) => (message, false),
        };
        Some(
            div()
                .id("health-fixed")
                .test_support()
                .role(Role::Status)
                .aria_label(SharedString::from(text.clone()))
                .mx(look.grid(3))
                .p(look.grid(2))
                .flex()
                .items_center()
                .gap(look.grid(2))
                .rounded(look.grid(1))
                .bg(look.c(|p| p.surface))
                .text_sm()
                .when(!ok, |d| d.text_color(look.c(|p| p.problem)))
                .child(div().flex_1().min_w_0().child(SharedString::from(text)))
                .when(ok, |d| {
                    d.child(
                        Button::new("health-undo")
                            .small()
                            .ghost()
                            .label("Undo")
                            .accessibility_label("Undo the fix")
                            .on_click(cx.listener(|this, _, _, cx| this.undo_fix(cx))),
                    )
                }),
        )
    }

    pub(super) fn findings_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let look = *Look::global(cx);
        let items = self.items.clone();
        let findings = self.findings.clone();
        let this = cx.entity().downgrade();
        let empty = items.is_empty();
        let list = list(self.list.clone(), move |at, _, cx| match items.get(at) {
            Some(item) => finding_row(at, item, &findings, &this, cx),
            None => div().into_any_element(),
        })
        .flex_1();
        let text = if !self.findings_read {
            "Reading the findings…"
        } else if self.findings.is_empty() {
            "No findings. The schema looks healthy."
        } else {
            "Nothing at this level."
        };
        let filters = self.filters(cx);
        let note = self.fixed_note(cx);
        div()
            .id("health-findings-panel")
            .test_support()
            .role(Role::Region)
            .aria_label("Findings")
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .p(look.grid(3))
                    .flex()
                    .flex_col()
                    .gap(look.grid(2))
                    .child(
                        div()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child("Findings"),
                    )
                    .child(filters),
            )
            .children(note)
            .when(empty, |d| d.child(quiet(text, cx)))
            .child(
                div()
                    .id("health-finding-list")
                    .test_support()
                    .role(Role::List)
                    .aria_label("Findings")
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(list),
            )
            .into_any_element()
    }
}

fn go_to(
    object: &ObjectName,
    window: &mut gpui_kit::Window,
    cx: &mut App,
    screen: &WeakEntity<HealthScreen>,
) {
    let selected = match (&object.kind, &object.table) {
        (ObjectKind::Sequence, _) => Selected::Sequence(object.name.clone()),
        (_, Some(table)) => Selected::Table(table.clone()),
        (_, None) => Selected::Table(object.name.clone()),
    };
    if let Some(screen) = screen.upgrade() {
        let session = screen.read(cx).session.clone();
        session.update(cx, |session, cx| session.select(Some(selected), cx));
    }
    window.dispatch_action(Box::new(GoSchema), cx);
}

fn finding_row(
    at: usize,
    item: &Item,
    findings: &Rc<Vec<Finding>>,
    this: &WeakEntity<HealthScreen>,
    cx: &App,
) -> AnyElement {
    let look = *Look::global(cx);
    let row = div()
        .id(ElementId::NamedInteger("health-item".into(), at as u64))
        .test_support()
        .w_full()
        .h(look.grid(16))
        .px(look.grid(3))
        .flex()
        .items_center()
        .gap(look.grid(2))
        .border_b_1()
        .border_color(look.c(|p| p.border));
    let finding = match item {
        Item::Level(level, n) => {
            return row
                .h(look.grid(8))
                .role(Role::Heading)
                .aria_label(SharedString::from(format!("{}, {n}", level_name(*level))))
                .bg(look.c(|p| p.surface))
                .child(level_mark(*level, cx))
                .child(
                    div()
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .child(level_name(*level)),
                )
                .child(caption(count(*n as u64), cx))
                .into_any_element();
        }
        Item::Finding(index) => match findings.get(*index) {
            Some(finding) => (*index, finding),
            None => return row.into_any_element(),
        },
    };
    finding_body(row, finding, this, cx)
}

fn finding_body(
    row: ObservedElement<gpui_kit::Stateful<Div>>,
    (index, finding): (usize, &Finding),
    this: &WeakEntity<HealthScreen>,
    cx: &App,
) -> AnyElement {
    let look = *Look::global(cx);
    let object = finding.object.clone();
    let place = object.as_ref().map(object_text).unwrap_or_default();
    let mut label = format!("{}: {}", finding.code, finding.title);
    if !place.is_empty() {
        label = format!("{label}, {place}");
    }
    if finding.measured {
        label.push_str(", measured");
    }
    let can_fix = !finding.fix.is_empty() && object.is_some();
    row.role(Role::ListItem)
        .aria_label(SharedString::from(label))
        .child(level_mark(finding.level, cx))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(look.grid(1))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(look.grid(2))
                        .text_sm()
                        .child(
                            div()
                                .truncate()
                                .child(SharedString::from(finding.title.clone())),
                        )
                        .child(caption(finding.code.clone(), cx)),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(look.c(|p| p.text_muted))
                        .truncate()
                        .child(SharedString::from(finding.advice.clone())),
                ),
        )
        .children(object.map(|object| {
            let this = this.clone();
            Button::new(("health-go", index as u64))
                .small()
                .ghost()
                .label(SharedString::from(place.clone()))
                .accessibility_label(SharedString::from(format!("Go to {place}")))
                .tooltip(SharedString::from(format!("Go to {place}")))
                .on_click(move |_, window, cx| go_to(&object, window, cx, &this))
        }))
        .when(can_fix, |d| {
            let this = this.clone();
            d.child(
                Button::new(("health-fix", index as u64))
                    .small()
                    .outline()
                    .label("Fix")
                    .accessibility_label(SharedString::from(format!("Fix: {}", finding.title)))
                    .on_click(move |_, _, cx| {
                        this.update(cx, |screen, cx| screen.fix(index, cx)).ok();
                    }),
            )
        })
        .into_any_element()
}
