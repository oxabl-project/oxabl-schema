//! The less-used attributes of the selected table, field, index or sequence.

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, Focusable as _, Role, SharedString, Subscription, Window, div};
use oxabl_schema_api::{
    AttributeEdit, Edit, FieldView, IndexView, ObjectKind, ObjectName, SequenceView, TableView,
};

use super::df;
use crate::session::Session;
use crate::theme::Look;
use crate::widgets::{caption, quiet};

/// The most attributes that one object shows.
const ATTRIBUTES_MAX: usize = 16;

/// What the inspector shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    None,
    Table,
    Field(String),
    Index(String),
    Sequence(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A quoted string.
    Text,
    Number,
    /// A keyword with no value.
    Flag,
    /// `yes` or `no`.
    YesNo,
}

struct Attribute {
    keyword: &'static str,
    title: &'static str,
    kind: Kind,
    value: String,
    input: Option<Entity<InputState>>,
}

pub struct Inspector {
    session: Entity<Session>,
    target: Target,
    object: Option<ObjectName>,
    attributes: Vec<Attribute>,
    /// The inputs of text attributes, kept from one object to the next.
    inputs: Vec<Entity<InputState>>,
    facts: Vec<(&'static str, String)>,
    /// What the attributes were read from, to know when to read them again.
    source: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl Inspector {
    pub fn new(session: Entity<Session>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let observe = cx.observe(&session, |_, _, cx| cx.notify());
        Inspector {
            session,
            target: Target::None,
            object: None,
            attributes: Vec::new(),
            inputs: Vec::new(),
            facts: Vec::new(),
            source: None,
            _subscriptions: vec![observe],
        }
    }

    pub fn set_target(&mut self, target: Target, cx: &mut Context<Self>) {
        if self.target != target {
            self.target = target;
            self.source = None;
            cx.notify();
        }
    }

    /// Reads the attributes again when the object changed.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let session = self.session.read(cx);
        let table = session.table.clone();
        let summary = session.summary.clone();
        let read = match (&self.target, &table) {
            (Target::Table, Some(t)) => Some(table_attributes(t)),
            (Target::Field(name), Some(t)) => t
                .fields
                .iter()
                .find(|f| &f.name == name)
                .map(|f| field_attributes(&t.name, f)),
            (Target::Index(name), Some(t)) => t
                .indexes
                .iter()
                .find(|i| &i.name == name)
                .map(|i| index_attributes(&t.name, i)),
            (Target::Sequence(name), _) => summary
                .as_ref()
                .and_then(|s| s.sequences.iter().find(|q| &q.name == name))
                .map(sequence_attributes),
            _ => None,
        };
        let Some((object, values, facts)) = read else {
            self.object = None;
            self.attributes.clear();
            self.facts.clear();
            self.source = None;
            return;
        };
        let key = format!("{object:?}{values:?}{facts:?}");
        if self.source.as_deref() == Some(key.as_str()) {
            return;
        }
        self.source = Some(key);
        self.object = Some(object);
        self.facts = facts;
        let mut slot = 0;
        self.attributes = values
            .into_iter()
            .take(ATTRIBUTES_MAX)
            .map(|spec| self.attribute(spec, &mut slot, window, cx))
            .collect();
    }

    /// The input of a slot, made the first time and kept after that.
    fn slot(
        &mut self,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        assert!(at < ATTRIBUTES_MAX);
        while self.inputs.len() <= at {
            let index = self.inputs.len();
            let input = cx.new(|cx| InputState::new(window, cx));
            let subscription =
                cx.subscribe_in(&input, window, move |this, _, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                        this.commit_slot(index, cx);
                    }
                });
            self._subscriptions.push(subscription);
            self.inputs.push(input);
        }
        self.inputs[at].clone()
    }

    fn commit_slot(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(input) = self.inputs.get(index).cloned() else {
            return;
        };
        let keyword = self
            .attributes
            .iter()
            .find(|a| a.input.as_ref() == Some(&input))
            .map(|a| a.keyword);
        if let Some(keyword) = keyword {
            self.commit(keyword, cx);
        }
    }

    fn attribute(
        &mut self,
        spec: Spec,
        slot: &mut usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Attribute {
        let (keyword, title, kind, value) = spec;
        let input = matches!(kind, Kind::Text | Kind::Number).then(|| {
            let input = self.slot(*slot, window, cx);
            *slot += 1;
            let typing = input.read(cx).focus_handle(cx).is_focused(window);
            if !typing && input.read(cx).value() != value.as_str() {
                let value = value.clone();
                input.update(cx, |input, cx| input.set_value(value, window, cx));
            }
            input
        });
        Attribute {
            keyword,
            title,
            kind,
            value,
            input,
        }
    }

    fn commit(&mut self, keyword: &str, cx: &mut Context<Self>) {
        let Some(object) = self.object.clone() else {
            return;
        };
        let Some(attribute) = self.attributes.iter().find(|a| a.keyword == keyword) else {
            return;
        };
        let Some(input) = &attribute.input else {
            return;
        };
        let value = input.read(cx).value().trim().to_string();
        if value == attribute.value {
            return;
        }
        let edit = if value.is_empty() {
            Edit::Unset {
                object,
                keyword: keyword.to_string(),
            }
        } else {
            Edit::Set {
                object,
                attribute: AttributeEdit {
                    keyword: keyword.to_string(),
                    value: Some(value),
                },
            }
        };
        self.session.update(cx, |s, cx| s.edit(vec![edit], cx));
    }

    fn toggle(&mut self, keyword: &'static str, on: bool, cx: &mut Context<Self>) {
        let Some(object) = self.object.clone() else {
            return;
        };
        let Some(attribute) = self.attributes.iter().find(|a| a.keyword == keyword) else {
            return;
        };
        let edit = match (attribute.kind, on) {
            (Kind::YesNo, on) => Edit::Set {
                object,
                attribute: AttributeEdit {
                    keyword: keyword.into(),
                    value: Some(if on { "yes" } else { "no" }.into()),
                },
            },
            (_, true) => Edit::Set {
                object,
                attribute: AttributeEdit {
                    keyword: keyword.into(),
                    value: None,
                },
            },
            (_, false) => Edit::Unset {
                object,
                keyword: keyword.into(),
            },
        };
        self.session.update(cx, |s, cx| s.edit(vec![edit], cx));
    }
}

/// An attribute: its keyword, its title, its kind and its value.
type Spec = (&'static str, &'static str, Kind, String);
type Read = (ObjectName, Vec<Spec>, Vec<(&'static str, String)>);

fn text(value: Option<&String>) -> String {
    value.cloned().unwrap_or_default()
}

fn number(value: Option<impl ToString>) -> String {
    value.map(|v| v.to_string()).unwrap_or_default()
}

fn flag(on: bool) -> String {
    if on { "yes" } else { "no" }.to_string()
}

fn table_attributes(t: &TableView) -> Read {
    let object = ObjectName {
        kind: ObjectKind::Table,
        table: None,
        name: t.name.clone(),
    };
    let values = vec![
        ("LABEL", "Label", Kind::Text, text(t.label.as_ref())),
        (
            "DESCRIPTION",
            "Description",
            Kind::Text,
            text(t.description.as_ref()),
        ),
        (
            "DUMP-NAME",
            "Dump name",
            Kind::Text,
            text(t.dump_name.as_ref()),
        ),
        ("AREA", "Area", Kind::Text, text(t.area.as_ref())),
        (
            "VALEXP",
            "Validation",
            Kind::Text,
            text(t.validation.as_ref()),
        ),
        (
            "VALMSG",
            "Validation message",
            Kind::Text,
            text(t.validation_message.as_ref()),
        ),
        ("FROZEN", "Frozen", Kind::Flag, flag(t.frozen)),
        ("HIDDEN", "Hidden", Kind::Flag, flag(t.hidden)),
    ];
    let facts = vec![
        ("Fields", t.fields.len().to_string()),
        ("Indexes", t.indexes.len().to_string()),
        ("Triggers", t.triggers.len().to_string()),
    ];
    (object, values, facts)
}

fn field_attributes(table: &str, f: &FieldView) -> Read {
    let values = vec![
        (
            "DESCRIPTION",
            "Description",
            Kind::Text,
            text(f.description.as_ref()),
        ),
        ("HELP", "Help", Kind::Text, text(f.help.as_ref())),
        (
            "COLUMN-LABEL",
            "Column label",
            Kind::Text,
            text(f.column_label.as_ref()),
        ),
        (
            "VALEXP",
            "Validation",
            Kind::Text,
            text(f.validation.as_ref()),
        ),
        (
            "VALMSG",
            "Validation message",
            Kind::Text,
            text(f.validation_message.as_ref()),
        ),
        ("DECIMALS", "Decimals", Kind::Number, number(f.decimals)),
        ("ORDER", "Order", Kind::Number, number(f.order)),
        ("POSITION", "Position", Kind::Number, number(f.position)),
        ("MAX-WIDTH", "Max width", Kind::Number, number(f.max_width)),
        (
            "CASE-SENSITIVE",
            "Case sensitive",
            Kind::Flag,
            flag(f.case_sensitive),
        ),
    ];
    let mut facts = Vec::new();
    if !f.indexes.is_empty() {
        facts.push(("Indexes", f.indexes.join(", ")));
    }
    for trigger in &f.triggers {
        facts.push((
            "Trigger",
            format!(
                "{} {}",
                trigger.event,
                trigger.procedure.clone().unwrap_or_default()
            ),
        ));
    }
    (df::field(table, &f.name), values, facts)
}

fn index_attributes(table: &str, i: &IndexView) -> Read {
    let values = vec![
        (
            "DESCRIPTION",
            "Description",
            Kind::Text,
            text(i.description.as_ref()),
        ),
        ("AREA", "Area", Kind::Text, text(i.area.as_ref())),
    ];
    let fields = i
        .fields
        .iter()
        .map(|f| f.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    (df::index(table, &i.name), values, vec![("Fields", fields)])
}

fn sequence_attributes(s: &SequenceView) -> Read {
    let object = ObjectName {
        kind: ObjectKind::Sequence,
        table: None,
        name: s.name.clone(),
    };
    let values = vec![
        ("INITIAL", "Initial", Kind::Number, number(s.initial)),
        ("INCREMENT", "Increment", Kind::Number, number(s.increment)),
        ("MIN-VAL", "Minimum", Kind::Number, number(s.minimum)),
        ("MAX-VAL", "Maximum", Kind::Number, number(s.maximum)),
        ("CYCLE-ON-LIMIT", "Cycles", Kind::YesNo, flag(s.cycles)),
    ];
    (object, values, Vec::new())
}

impl Inspector {
    fn title(&self) -> SharedString {
        match &self.target {
            Target::None => "Details".into(),
            Target::Table => "Table".into(),
            Target::Field(name) | Target::Index(name) | Target::Sequence(name) => {
                name.clone().into()
            }
        }
    }

    fn row(&self, attribute: &Attribute, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let look = *Look::global(cx);
        let keyword = attribute.keyword;
        match &attribute.input {
            Some(input) => div()
                .flex()
                .flex_col()
                .gap(look.grid(1))
                .child(caption(attribute.title, cx))
                .child(
                    Input::new(input)
                        .id(SharedString::from(format!(
                            "inspect-{}",
                            keyword.to_lowercase()
                        )))
                        .aria_label(attribute.title)
                        .small(),
                )
                .into_any_element(),
            None => Checkbox::new(SharedString::from(format!(
                "inspect-{}",
                keyword.to_lowercase()
            )))
            .label(attribute.title)
            .accessibility_label(attribute.title)
            .checked(attribute.value == "yes")
            .on_click(cx.listener(move |this, on: &bool, _, cx| this.toggle(keyword, *on, cx)))
            .into_any_element(),
        }
    }
}

impl Render for Inspector {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync(window, cx);
        let look = *Look::global(cx);
        let rows: Vec<_> = (0..self.attributes.len())
            .map(|index| self.row(&self.attributes[index], cx))
            .collect();
        div()
            .id("inspector")
            .test_support()
            .role(Role::Group)
            .aria_label("Details")
            .size_full()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .p(look.grid(3))
            .gap(look.grid(3))
            .child(
                div()
                    .text_sm()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .truncate()
                    .child(self.title()),
            )
            .when(self.object.is_none(), |this| {
                this.child(quiet("Select a row to see more.", cx))
            })
            .children(rows)
            .children(self.facts.iter().map(|(title, value)| {
                div()
                    .flex()
                    .flex_col()
                    .gap(look.grid(1))
                    .child(caption(*title, cx))
                    .child(
                        div()
                            .text_sm()
                            .text_color(look.c(|p| p.text_muted))
                            .child(SharedString::from(value.clone())),
                    )
            }))
    }
}
