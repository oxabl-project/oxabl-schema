//! What a step of a migration that is not a script or a load does: an index
//! build, an area move, or a step that the person does.

use std::rc::Rc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClipboardItem, Role, SharedString, Window, div};
use oxabl_schema_api::{MigrationStep, StepAction};

use crate::theme::Look;

pub type OnDone = Rc<dyn Fn(&mut Window, &mut App)>;

/// What the step does, in plain words.
#[must_use]
pub fn explain(action: &StepAction) -> String {
    match action {
        StepAction::ActivateIndex { table, index } => format!(
            "Builds index {index} of {table}. The schema adds it inactive so that the load stays \
             short; this step reads the rows and makes it active. The app runs it next to the \
             database. When it cannot, the run stops here and shows the command for you."
        ),
        StepAction::Move { table, index, area } => match index {
            Some(index) => format!(
                "Moves index {index} of {table} to area {area}. The app runs it next to the database. \
                 When it cannot, the run stops here and shows the command for you."
            ),
            None => format!(
                "Moves table {table} to area {area}, with its rows. The app runs it next to the \
                 database. When it cannot, the run stops here and shows the command for you."
            ),
        },
        StepAction::ForPerson { .. } => {
            "No tool of the app can do this. Do it yourself, then choose I did it: the app checks \
             the database before it goes on."
                .to_string()
        }
        StepAction::Script { name } => format!("Runs the script {name}."),
        StepAction::Load { .. } => "Loads a part of the schema.".to_string(),
    }
}

/// The detail of a step, with Copy and "I did it" for a step for the person.
/// `waiting` is the line to run when an apply stopped at this step for the
/// person, such as the `proutil` line of an index build.
pub fn view(
    step: &MigrationStep,
    waiting: Option<String>,
    on_done: Option<OnDone>,
    cx: &App,
) -> AnyElement {
    let look = *Look::global(cx);
    let todo = waiting.or_else(|| match &step.action {
        StepAction::ForPerson { text } => Some(text.clone()),
        _ => None,
    });
    let explanation = explain(&step.action);
    div()
        .id("step-detail")
        .test_support()
        .role(Role::Group)
        .aria_label(SharedString::from(step.name.clone()))
        .size_full()
        .p(look.grid(4))
        .flex()
        .flex_col()
        .gap(look.grid(3))
        .child(
            div()
                .id("step-title")
                .test_support()
                .role(Role::Heading)
                .aria_label(SharedString::from(step.name.clone()))
                .text_lg()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .child(SharedString::from(step.name.clone())),
        )
        .child(
            div()
                .id("step-explain")
                .test_support()
                .role(Role::Note)
                .aria_label(SharedString::from(explanation.clone()))
                .text_sm()
                .child(SharedString::from(explanation)),
        )
        .children(todo.map(|text| todo_block(STEP_IDS, text, on_done, cx)))
        .into_any_element()
}

/// The ids of the text, the Copy button and the "I did it" button.
pub type TodoIds = (&'static str, &'static str, &'static str);

const STEP_IDS: TodoIds = ("step-todo", "step-copy", "step-done-by-me");

/// The text of a step for the person, with Copy and "I did it".
pub fn todo_block(
    (text_id, copy_id, done_id): TodoIds,
    text: String,
    on_done: Option<OnDone>,
    cx: &App,
) -> impl IntoElement + use<> {
    let look = *Look::global(cx);
    let copy = text.clone();
    div()
        .flex()
        .flex_col()
        .gap(look.grid(2))
        .child(
            div()
                .id(text_id)
                .test_support()
                .role(Role::Document)
                .aria_label(SharedString::from(text.clone()))
                .p(look.grid(3))
                .rounded(look.grid(1))
                .border_1()
                .border_color(look.c(|p| p.border))
                .bg(look.c(|p| p.raised))
                .font_family(cx.theme().mono_font_family.clone())
                .text_sm()
                .child(SharedString::from(text)),
        )
        .child(
            div()
                .flex()
                .gap(look.grid(2))
                .child(
                    Button::new(copy_id)
                        .small()
                        .outline()
                        .icon(IconName::Copy)
                        .label("Copy")
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                        }),
                )
                .children(on_done.map(|done| {
                    Button::new(done_id)
                        .small()
                        .primary()
                        .label("I did it")
                        .tooltip("Apply again: the app checks this step and goes on")
                        .on_click(move |_, window, cx| done(window, cx))
                })),
        )
}
