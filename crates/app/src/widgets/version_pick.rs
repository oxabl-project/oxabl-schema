//! A button that picks one side of a comparison: the working copy, a version,
//! a tag, the database, a file or nothing.

use std::rc::Rc;

use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{IconName, Sizable as _};
use gpui_kit::{App, ElementId, PathPromptOptions, SharedString, Window};
use oxabl_schema_api::{VersionInfo, VersionRef};

/// The most versions that the menu lists, newest first.
const VERSIONS_SHOWN: usize = 30;
/// The most tags that the menu lists.
const TAGS_SHOWN: usize = 30;

pub type OnPick = Rc<dyn Fn(VersionRef, &mut Window, &mut App)>;

/// The words for a side, such as `Working copy` or `Version 4`.
#[must_use]
pub fn label(side: &VersionRef) -> String {
    match side {
        VersionRef::Draft => "Working copy".to_string(),
        VersionRef::Head => "Newest version".to_string(),
        VersionRef::Empty => "Empty".to_string(),
        VersionRef::Version(id) => format!("Version {}", id.0),
        VersionRef::Tag(tag) => format!("Tag {tag}"),
        VersionRef::Database => "Database".to_string(),
        VersionRef::File(path) => std::path::Path::new(path)
            .file_name()
            .map_or_else(|| path.clone(), |n| n.to_string_lossy().into_owned()),
    }
}

/// A button that shows `current` and opens the list of sides.
pub fn picker(
    id: impl Into<ElementId>,
    name: &'static str,
    current: &VersionRef,
    versions: &Rc<Vec<VersionInfo>>,
    on_pick: OnPick,
) -> impl gpui_kit::IntoElement {
    let text = label(current);
    let current = current.clone();
    let versions = versions.clone();
    Button::new(id)
        .outline()
        .small()
        .label(SharedString::from(text.clone()))
        .icon(IconName::ChevronDown)
        .accessibility_label(SharedString::from(format!("{name}: {text}")))
        .dropdown_menu(move |menu, _, _| {
            let mut menu = menu.max_h(gpui_kit::px(480.)).scrollable(true);
            let fixed = [VersionRef::Draft, VersionRef::Head];
            for side in fixed {
                menu = menu.item(item(&side, label(&side), &current, &on_pick));
            }
            let mut tags = Vec::new();
            if !versions.is_empty() {
                menu = menu.separator();
            }
            for info in versions.iter().rev().take(VERSIONS_SHOWN) {
                let side = VersionRef::Version(info.id);
                let words = format!("Version {} · {}", info.id.0, first_line(&info.message));
                menu = menu.item(item(&side, words, &current, &on_pick));
                tags.extend(info.tags.iter().cloned());
            }
            if !tags.is_empty() {
                menu = menu.separator();
            }
            for tag in tags.into_iter().take(TAGS_SHOWN) {
                let side = VersionRef::Tag(tag);
                menu = menu.item(item(&side, label(&side), &current, &on_pick));
            }
            menu = menu.separator();
            for side in [VersionRef::Database, VersionRef::Empty] {
                menu = menu.item(item(&side, label(&side), &current, &on_pick));
            }
            let pick = on_pick.clone();
            menu.item(
                PopupMenuItem::new("A .df file…")
                    .on_click(move |_, window, cx| pick_file(pick.clone(), window, cx)),
            )
        })
}

fn item(side: &VersionRef, text: String, current: &VersionRef, on_pick: &OnPick) -> PopupMenuItem {
    let pick = on_pick.clone();
    let chosen = side.clone();
    PopupMenuItem::new(text)
        .checked(side == current)
        .on_click(move |_, window, cx| pick(chosen.clone(), window, cx))
}

fn pick_file(on_pick: OnPick, window: &mut Window, cx: &mut App) {
    let paths = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some("Compare".into()),
    });
    window
        .spawn(cx, async move |cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let side = VersionRef::File(path.to_string_lossy().into_owned());
            cx.update(|window, cx| on_pick(side, window, cx)).ok();
        })
        .detach();
}

/// The first line of a message.
#[must_use]
pub fn first_line(message: &str) -> &str {
    message.lines().next().unwrap_or_default()
}
