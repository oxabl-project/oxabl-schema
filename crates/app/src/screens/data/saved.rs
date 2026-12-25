//! Filters that the person saved for a table. They are kept in the settings
//! of the person, for the project, and not in the project file.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::{DialogAction, DialogClose, DialogFooter};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::select::Select;
use gpui_kit::component::{Disableable as _, IndexPath, Sizable as _, WindowExt as _};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Focusable as _, SharedString, WeakEntity, Window, div};

use super::DataScreen;
use crate::settings::{NAME_CHARS_MAX, Prefs, SAVED_MAX, clean_name};
use crate::theme::Look;

/// A name dialog: the screen it works for, what it does, and what it said last.
struct Naming {
    screen: WeakEntity<DataScreen>,
    ask: Ask,
    problem: RefCell<String>,
}

impl Naming {
    /// Keeps the filter. When it cannot, the dialog stays open and says why.
    fn submit(&self, name: &str, window: &mut Window, cx: &mut App) -> bool {
        if name.is_empty() {
            return false;
        }
        let kept = self
            .screen
            .update(cx, |screen, cx| screen.keep_filter(self.ask, name, cx))
            .unwrap_or(Ok(()));
        match kept {
            Ok(()) => true,
            Err(text) => {
                *self.problem.borrow_mut() = text;
                window.refresh();
                false
            }
        }
    }
}

/// What a dialog of the saved filters does with the name that it was given.
#[derive(Clone, Copy)]
enum Ask {
    Save,
    Rename,
}

impl DataScreen {
    fn project_path(&self, cx: &App) -> Option<String> {
        self.session
            .read(cx)
            .project
            .as_ref()
            .map(|project| project.path.clone())
    }

    pub(super) fn saved_names(&self, cx: &App) -> Vec<SharedString> {
        let (Some(path), Some(table)) = (self.project_path(cx), &self.table) else {
            return Vec::new();
        };
        Prefs::get(cx)
            .project(&path)
            .map(|prefs| {
                prefs
                    .filters_of(table)
                    .map(|saved| SharedString::from(saved.name.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Shows the saved filters of the table in the list, when they changed.
    pub(super) fn sync_saved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.saved_dirty) {
            return;
        }
        let names = self.saved_names(cx);
        let at = self
            .saved_name
            .as_ref()
            .and_then(|name| names.iter().position(|n| n.as_ref() == name.as_str()));
        self.saved.update(cx, |state, cx| {
            state.set_items(names, window, cx);
            state.set_selected_index(at.map(IndexPath::new), window, cx);
        });
    }

    /// Fills in the conditions of a saved filter and applies them.
    pub(super) fn use_saved(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(path), Some(table)) = (self.project_path(cx), self.table.clone()) else {
            return;
        };
        let found = Prefs::get(cx)
            .project(&path)
            .and_then(|prefs| prefs.filters_of(&table).find(|saved| saved.name == name))
            .map(|saved| saved.conditions.clone());
        let Some(filters) = found else {
            return;
        };
        self.conditions = filters
            .iter()
            .map(|filter| self.new_condition(Some(filter), window, cx))
            .collect();
        self.saved_name = Some(name.to_string());
        self.filter_open = true;
        self.apply_filters(cx);
    }

    /// Keeps the filter under the name, or says why it could not.
    fn keep_filter(&mut self, ask: Ask, name: &str, cx: &mut Context<Self>) -> Result<(), String> {
        let (Some(path), Some(table)) = (self.project_path(cx), self.table.clone()) else {
            return Ok(());
        };
        let name = clean_name(name);
        let conditions = self.written(cx);
        let from = self.saved_name.clone();
        let room = Prefs::get(cx)
            .project(&path)
            .is_none_or(|prefs| prefs.has_room_for(&table, &name));
        if matches!(ask, Ask::Save) && !room {
            return Err(format!("You can keep {SAVED_MAX} filters for a project."));
        }
        let mut done = false;
        Prefs::update(cx, |settings| {
            let prefs = settings.project_mut(&path);
            done = match (ask, from) {
                (Ask::Save, _) if !conditions.is_empty() => {
                    prefs.save_filter(&table, &name, &conditions)
                }
                (Ask::Rename, Some(from)) => prefs.rename_filter(&table, &from, &name),
                _ => false,
            };
        });
        cx.notify();
        if !done && matches!(ask, Ask::Rename) {
            return Err("A filter has that name already.".into());
        }
        if done {
            self.saved_name = Some(name);
            self.saved_dirty = true;
        }
        Ok(())
    }

    fn remove_saved(&mut self, cx: &mut Context<Self>) {
        let (Some(path), Some(table), Some(name)) = (
            self.project_path(cx),
            self.table.clone(),
            self.saved_name.take(),
        ) else {
            return;
        };
        Prefs::update(cx, |settings| {
            settings.project_mut(&path).remove_filter(&table, &name);
        });
        self.saved_dirty = true;
        cx.notify();
    }

    fn name_dialog(&mut self, ask: Ask, window: &mut Window, cx: &mut Context<Self>) {
        let (title, button) = match ask {
            Ask::Save => ("Save the filter", "Save"),
            Ask::Rename => ("Rename the filter", "Rename"),
        };
        let start = match ask {
            Ask::Save => String::new(),
            Ask::Rename => self.saved_name.clone().unwrap_or_default(),
        };
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Name of the filter")
                .validate(|text, _| text.chars().count() <= NAME_CHARS_MAX)
                .default_value(start)
        });
        let first = Cell::new(true);
        let naming = Rc::new(Naming {
            screen: cx.entity().downgrade(),
            ask,
            problem: RefCell::new(String::new()),
        });
        window.open_dialog(cx, move |dialog, window, cx| {
            if first.replace(false) {
                input.focus_handle(cx).focus(window, cx);
            }
            let look = *Look::global(cx);
            let input_ok = input.clone();
            let naming = Rc::clone(&naming);
            let said = naming.problem.borrow().clone();
            dialog
                .title(title)
                .w(look.grid(100))
                .child(
                    Input::new(&input)
                        .id("saved-filter-name")
                        .aria_label("Name"),
                )
                .when(!said.is_empty(), |this| {
                    this.child(
                        div()
                            .id("saved-filter-problem")
                            .test_support()
                            .aria_label(SharedString::from(said.clone()))
                            .pt(look.grid(2))
                            .text_sm()
                            .child(SharedString::from(said.clone())),
                    )
                })
                .footer(
                    DialogFooter::new()
                        .child(DialogClose::new().trigger(|b| b.label("Cancel").ghost()))
                        .child(
                            DialogAction::new()
                                .child(Button::new("saved-filter-ok").label(button).primary()),
                        ),
                )
                .on_ok(move |_, window, cx| {
                    let name = input_ok.read(cx).value().trim().to_string();
                    naming.submit(&name, window, cx)
                })
        });
    }

    /// The list of saved filters and the buttons that change it.
    pub(super) fn saved_controls(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = *Look::global(cx);
        let none = self.saved_names(cx).is_empty();
        let chosen = self.saved_name.is_some();
        div()
            .flex()
            .items_center()
            .gap(look.grid(1))
            .child(
                div().w(look.grid(40)).child(
                    Select::new(&self.saved)
                        .id("data-saved")
                        .placeholder("Saved filters")
                        .accessibility_label("Saved filters")
                        .disabled(none)
                        .small(),
                ),
            )
            .child(
                Button::new("data-saved-save")
                    .small()
                    .ghost()
                    .label("Save…")
                    .accessibility_label("Save the filter")
                    .disabled(self.conditions.is_empty())
                    .on_click(cx.listener(|this, _, w, cx| this.name_dialog(Ask::Save, w, cx))),
            )
            .child(
                Button::new("data-saved-rename")
                    .small()
                    .ghost()
                    .label("Rename…")
                    .accessibility_label("Rename the saved filter")
                    .disabled(!chosen)
                    .on_click(cx.listener(|this, _, w, cx| this.name_dialog(Ask::Rename, w, cx))),
            )
            .child(
                Button::new("data-saved-remove")
                    .small()
                    .ghost()
                    .label("Remove")
                    .accessibility_label("Remove the saved filter")
                    .disabled(!chosen)
                    .on_click(cx.listener(|this, _, _, cx| this.remove_saved(cx))),
            )
    }
}
