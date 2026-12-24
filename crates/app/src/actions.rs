//! The actions of the window, their shortcuts and their names in the palette.

use gpui_kit::{Action, App, KeyBinding};

gpui_kit::actions!(
    oxabl_schema,
    [
        OpenPalette,
        OpenProject,
        NewProject,
        NewFromDatabase,
        CloseProject,
        Commit,
        Undo,
        Redo,
        AddTable,
        AddSequence,
        AddField,
        AddIndex,
        RemoveSelected,
        RenameSelected,
        FocusFilter,
        ToggleObjects,
        ToggleInspector,
        ZoomIn,
        ZoomOut,
        ZoomReset,
        UseLight,
        UseDark,
        UseSystem,
        Help,
        GoSchema,
        GoChanges,
        GoVersions,
        GoDiagram,
        GoData,
        GoHealth,
        GoGuide,
        GoSettings,
        Quit,
        Dismiss,
    ]
);

/// The key context of the whole window.
pub const SHELL: &str = "Shell";
/// The key context of the field grid and the object list.
pub const GRID: &str = "SchemaGrid";

gpui_kit::actions!(
    oxabl_schema_grid,
    [
        CellUp,
        CellDown,
        CellLeft,
        CellRight,
        CellNext,
        CellPrevious,
        CellEdit,
        CellCancel,
        CellToggle,
        CellFirst,
        CellLast,
    ]
);

pub fn bind(cx: &mut App) {
    let shell = Some(SHELL);
    let grid = Some(GRID);
    cx.bind_keys([
        KeyBinding::new("ctrl-k", OpenPalette, shell),
        KeyBinding::new("ctrl-o", OpenProject, shell),
        KeyBinding::new("ctrl-n", NewProject, shell),
        KeyBinding::new("ctrl-s", Commit, shell),
        KeyBinding::new("ctrl-z", Undo, shell),
        KeyBinding::new("ctrl-shift-z", Redo, shell),
        KeyBinding::new("ctrl-y", Redo, shell),
        KeyBinding::new("ctrl-shift-t", AddTable, shell),
        KeyBinding::new("ctrl-shift-f", AddField, shell),
        KeyBinding::new("ctrl-shift-i", AddIndex, shell),
        KeyBinding::new("ctrl-shift-q", AddSequence, shell),
        KeyBinding::new("ctrl-f", FocusFilter, shell),
        KeyBinding::new("ctrl-b", ToggleObjects, shell),
        KeyBinding::new("ctrl-i", ToggleInspector, shell),
        KeyBinding::new("ctrl-=", ZoomIn, shell),
        KeyBinding::new("ctrl-+", ZoomIn, shell),
        KeyBinding::new("ctrl--", ZoomOut, shell),
        KeyBinding::new("ctrl-0", ZoomReset, shell),
        KeyBinding::new("f1", Help, shell),
        KeyBinding::new("ctrl-1", GoSchema, shell),
        KeyBinding::new("ctrl-2", GoChanges, shell),
        KeyBinding::new("ctrl-3", GoVersions, shell),
        KeyBinding::new("ctrl-4", GoDiagram, shell),
        KeyBinding::new("ctrl-5", GoData, shell),
        KeyBinding::new("ctrl-6", GoHealth, shell),
        KeyBinding::new("ctrl-7", GoGuide, shell),
        KeyBinding::new("ctrl-,", GoSettings, shell),
        KeyBinding::new("ctrl-q", Quit, shell),
        KeyBinding::new("escape", Dismiss, shell),
        KeyBinding::new("up", CellUp, grid),
        KeyBinding::new("down", CellDown, grid),
        KeyBinding::new("left", CellLeft, grid),
        KeyBinding::new("right", CellRight, grid),
        KeyBinding::new("tab", CellNext, grid),
        KeyBinding::new("shift-tab", CellPrevious, grid),
        KeyBinding::new("enter", CellEdit, grid),
        KeyBinding::new("f2", CellEdit, grid),
        KeyBinding::new("escape", CellCancel, grid),
        KeyBinding::new("space", CellToggle, grid),
        KeyBinding::new("home", CellFirst, grid),
        KeyBinding::new("end", CellLast, grid),
        KeyBinding::new("delete", RemoveSelected, grid),
    ]);
}

/// One entry of the command palette.
pub struct PaletteEntry {
    pub label: &'static str,
    pub action: fn() -> Box<dyn Action>,
    /// Whether the entry needs an open project.
    pub project: bool,
}

const fn entry(
    label: &'static str,
    action: fn() -> Box<dyn Action>,
    project: bool,
) -> PaletteEntry {
    PaletteEntry {
        label,
        action,
        project,
    }
}

/// Every action that the palette offers.
pub const PALETTE: &[PaletteEntry] = &[
    entry("Open project", || Box::new(OpenProject), false),
    entry(
        "New project from a .df file",
        || Box::new(NewProject),
        false,
    ),
    entry(
        "New project from a database",
        || Box::new(NewFromDatabase),
        false,
    ),
    entry("Close project", || Box::new(CloseProject), true),
    entry("Commit", || Box::new(Commit), true),
    entry("Undo", || Box::new(Undo), true),
    entry("Redo", || Box::new(Redo), true),
    entry("Add table", || Box::new(AddTable), true),
    entry("Add sequence", || Box::new(AddSequence), true),
    entry("Add field", || Box::new(AddField), true),
    entry("Add index", || Box::new(AddIndex), true),
    entry("Remove selected", || Box::new(RemoveSelected), true),
    entry("Rename selected", || Box::new(RenameSelected), true),
    entry("Filter tables", || Box::new(FocusFilter), true),
    entry("Show or hide tables", || Box::new(ToggleObjects), true),
    entry("Show or hide details", || Box::new(ToggleInspector), true),
    entry("Go to Schema", || Box::new(GoSchema), false),
    entry("Go to Changes", || Box::new(GoChanges), false),
    entry("Go to Versions", || Box::new(GoVersions), false),
    entry("Go to Diagram", || Box::new(GoDiagram), false),
    entry("Go to Data", || Box::new(GoData), false),
    entry("Go to Health", || Box::new(GoHealth), false),
    entry("Go to Guide", || Box::new(GoGuide), false),
    entry("Go to Settings", || Box::new(GoSettings), false),
    entry("Larger text", || Box::new(ZoomIn), false),
    entry("Smaller text", || Box::new(ZoomOut), false),
    entry("Default text size", || Box::new(ZoomReset), false),
    entry("Light theme", || Box::new(UseLight), false),
    entry("Dark theme", || Box::new(UseDark), false),
    entry("System theme", || Box::new(UseSystem), false),
    entry("Help for this page", || Box::new(Help), false),
    entry("Quit", || Box::new(Quit), false),
];
