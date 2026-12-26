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
        RemoveTable,
        RenameTable,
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
        GoMigration,
        NextChange,
        PreviousChange,
        GoDiagram,
        GoData,
        GoHealth,
        GoGuide,
        GoSettings,
        Quit,
        Dismiss,
        OpenConnect,
        DisconnectDatabase,
        ToggleGuide,
        GuideBack,
        CopyTableDf,
        CopyTempTable,
        DuplicateTable,
        PasteFields,
        GoBack,
        GoForward,
        GoOverview,
        CopyFind,
        CopyForEach,
        TogglePin,
        ExportReport,
        ExportReportFindings,
    ]
);

/// The key context of the whole window.
pub const SHELL: &str = "Shell";
/// The key context of the Schema screen, where the keys that change objects work.
pub const SCHEMA: &str = "SchemaScreen";
/// The key context of the field grid and the object list.
pub const GRID: &str = "SchemaGrid";
/// The key context of the lists of Versions, Changes and Migration, which change no object.
pub const LIST: &str = "ListGrid";
/// The key context of the grid of rows on the Data screen.
pub const DATA: &str = "DataGrid";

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

gpui_kit::actions!(
    oxabl_schema_fields,
    [
        SelectUp,
        SelectDown,
        CursorUp,
        CursorDown,
        ToggleMark,
        SelectAll,
        MoveUp,
        MoveDown,
        CopyFields,
        CopyTableJson,
    ]
);

gpui_kit::actions!(
    oxabl_schema_data,
    [CopyCell, CopyRow, PageUp, PageDown, FilterByCell]
);

pub fn bind(cx: &mut App) {
    let shell = Some(SHELL);
    let schema = Some(SCHEMA);
    let grid = Some(GRID);
    cx.bind_keys([
        KeyBinding::new("ctrl-k", OpenPalette, shell),
        KeyBinding::new("ctrl-o", OpenProject, shell),
        KeyBinding::new("ctrl-n", NewProject, shell),
        KeyBinding::new("ctrl-s", Commit, shell),
        KeyBinding::new("ctrl-z", Undo, shell),
        KeyBinding::new("ctrl-shift-z", Redo, shell),
        KeyBinding::new("ctrl-y", Redo, shell),
        KeyBinding::new("ctrl-shift-t", AddTable, schema),
        KeyBinding::new("ctrl-shift-f", AddField, schema),
        KeyBinding::new("ctrl-shift-i", AddIndex, schema),
        KeyBinding::new("ctrl-shift-q", AddSequence, schema),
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
        KeyBinding::new("ctrl-8", GoMigration, shell),
        KeyBinding::new("f8", NextChange, shell),
        KeyBinding::new("shift-f8", PreviousChange, shell),
        KeyBinding::new("ctrl-4", GoDiagram, shell),
        KeyBinding::new("ctrl-5", GoData, shell),
        KeyBinding::new("ctrl-6", GoHealth, shell),
        KeyBinding::new("ctrl-7", GoGuide, shell),
        KeyBinding::new("ctrl-,", GoSettings, shell),
        KeyBinding::new("ctrl-q", Quit, shell),
        KeyBinding::new("escape", Dismiss, shell),
        KeyBinding::new("alt-left", GuideBack, Some("Guide")),
        KeyBinding::new("alt-left", GoBack, shell),
        KeyBinding::new("alt-right", GoForward, shell),
        KeyBinding::new("ctrl-shift-p", TogglePin, shell),
        KeyBinding::new("ctrl-v", PasteFields, grid),
        KeyBinding::new("ctrl-d", DuplicateTable, schema),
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
        KeyBinding::new("shift-up", SelectUp, grid),
        KeyBinding::new("shift-down", SelectDown, grid),
        KeyBinding::new("ctrl-up", CursorUp, grid),
        KeyBinding::new("ctrl-down", CursorDown, grid),
        KeyBinding::new("ctrl-space", ToggleMark, grid),
        KeyBinding::new("ctrl-a", SelectAll, grid),
        KeyBinding::new("alt-up", MoveUp, grid),
        KeyBinding::new("alt-down", MoveDown, grid),
        KeyBinding::new("ctrl-c", CopyFields, grid),
    ]);
    bind_data(cx);
    bind_lists(cx);
}

fn bind_lists(cx: &mut App) {
    let list = Some(LIST);
    cx.bind_keys([
        KeyBinding::new("up", CellUp, list),
        KeyBinding::new("down", CellDown, list),
        KeyBinding::new("left", CellLeft, list),
        KeyBinding::new("right", CellRight, list),
        KeyBinding::new("tab", CellNext, list),
        KeyBinding::new("shift-tab", CellPrevious, list),
        KeyBinding::new("enter", CellEdit, list),
        KeyBinding::new("f2", CellEdit, list),
        KeyBinding::new("escape", CellCancel, list),
        KeyBinding::new("space", CellToggle, list),
        KeyBinding::new("home", CellFirst, list),
        KeyBinding::new("end", CellLast, list),
    ]);
}

fn bind_data(cx: &mut App) {
    let data = Some(DATA);
    cx.bind_keys([
        KeyBinding::new("up", CellUp, data),
        KeyBinding::new("down", CellDown, data),
        KeyBinding::new("left", CellLeft, data),
        KeyBinding::new("right", CellRight, data),
        KeyBinding::new("pageup", PageUp, data),
        KeyBinding::new("pagedown", PageDown, data),
        KeyBinding::new("home", CellFirst, data),
        KeyBinding::new("end", CellLast, data),
        KeyBinding::new("enter", CellEdit, data),
        KeyBinding::new("escape", CellCancel, data),
        KeyBinding::new("ctrl-c", CopyCell, data),
        KeyBinding::new("ctrl-shift-c", CopyRow, data),
        KeyBinding::new("ctrl-shift-f", FilterByCell, data),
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
    entry("Go to Migration", || Box::new(GoMigration), false),
    entry("Next change", || Box::new(NextChange), true),
    entry("Previous change", || Box::new(PreviousChange), true),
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
    entry("Copy the table as .df", || Box::new(CopyTableDf), true),
    entry(
        "Copy the table as a temp-table",
        || Box::new(CopyTempTable),
        true,
    ),
    entry("Copy the table as JSON", || Box::new(CopyTableJson), true),
    entry("Copy a FIND of the table", || Box::new(CopyFind), true),
    entry(
        "Copy a FOR EACH of the table",
        || Box::new(CopyForEach),
        true,
    ),
    entry("Back to the table before", || Box::new(GoBack), true),
    entry("Forward to the next table", || Box::new(GoForward), true),
    entry("Overview of the schema", || Box::new(GoOverview), true),
    entry("Pin or unpin the table", || Box::new(TogglePin), true),
    entry(
        "Export a report of the schema",
        || Box::new(ExportReport),
        true,
    ),
    entry(
        "Export a report with the findings",
        || Box::new(ExportReportFindings),
        true,
    ),
    entry("Copy the chosen fields", || Box::new(CopyFields), true),
    entry("Move the chosen fields up", || Box::new(MoveUp), true),
    entry("Move the chosen fields down", || Box::new(MoveDown), true),
    entry("Choose every field", || Box::new(SelectAll), true),
    entry("Duplicate the table", || Box::new(DuplicateTable), true),
    entry(
        "Paste fields from a spreadsheet",
        || Box::new(PasteFields),
        true,
    ),
    entry("Connect to a database", || Box::new(OpenConnect), false),
    entry("Disconnect", || Box::new(DisconnectDatabase), false),
    entry("Show or hide the guide", || Box::new(ToggleGuide), false),
    entry("Quit", || Box::new(Quit), false),
];
