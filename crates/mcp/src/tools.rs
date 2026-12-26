use oxabl_schema_api::{
    Access, Command, Failure, FailureKind, FilterOp, ImportMode, MigrationScript, PageDirection,
    Reply, RowFilter, RowQuery, SearchQuery, VersionId, VersionRef,
};
use oxabl_schema_engine::FIND_LIMIT_MAX;
use oxabl_schema_link::{FILTER_CHARS_MAX, FILTERS_MAX};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use crate::answer::Window;
use crate::protocol::{self, Call, RpcError};
use crate::{Permissions, answer, names, scope, shape};

/// The switch that a tool needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Switch {
    Read,
    Edit,
    Database,
    EditAndDatabase,
    Rows,
    DatabaseAndPrograms,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Effect {
    Read,
    /// Adds or changes in a way that undo or a later call takes back.
    Write,
    /// Removes, replaces or overwrites.
    Destructive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    Integer,
    Version,
    VersionId,
    Edits,
    Renames,
    Scripts,
    Object,
    Texts,
    Direction,
    Flag,
    Level,
    Filters,
}

struct Param {
    name: &'static str,
    kind: Kind,
    required: bool,
    description: &'static str,
}

type Build = fn(&Args<'_>) -> Result<Command, String>;

struct Tool {
    name: &'static str,
    title: &'static str,
    description: &'static str,
    switch: Switch,
    effect: Effect,
    params: &'static [Param],
    /// `None` for the guide, which needs no engine.
    build: Option<Build>,
    /// The lists in the answer that page one after the other, as JSON pointers.
    lists: &'static [&'static str],
    /// Whether the answer can hold text that the app did not write: from a schema, a
    /// project, a script or a database.
    outside_text: bool,
}

pub(crate) struct Args<'a>(&'a Map<String, Value>);

const fn param(name: &'static str, kind: Kind, description: &'static str) -> Param {
    Param {
        name,
        kind,
        required: true,
        description,
    }
}

const fn optional(name: &'static str, kind: Kind, description: &'static str) -> Param {
    Param {
        name,
        kind,
        required: false,
        description,
    }
}

const VERSION_TEXT: &str = "draft (the working copy), head (the newest version), empty, \
database (the connected database, with the database switch), a version number, a tag, or file:PATH \
for a .df file.";
const OFFSET: Param = optional(
    "offset",
    Kind::Integer,
    "Skip this many items of the list. Pass next_offset of the answer before to read on.",
);
const VERSION_NUMBER: Param = param("version", Kind::VersionId, "The number of a version.");
const RENAMES: Param = optional(
    "renames",
    Kind::Renames,
    "Objects that were renamed, so that they are not seen as removed and added.",
);
const CONFIRM: Param = param(
    "confirm",
    Kind::Text,
    "The name of the connected database connection, typed out to confirm.",
);

const PLAN: Param = optional(
    "plan",
    Kind::Text,
    "The digest of the plan that you read, from the migration tool. Another plan is refused. \
     Needed to apply a plan that may lose data.",
);

const fn tool(name: &'static str, title: &'static str, description: &'static str) -> Tool {
    Tool {
        name,
        title,
        description,
        switch: Switch::Read,
        effect: Effect::Read,
        params: &[],
        build: None,
        lists: &[],
        outside_text: true,
    }
}

const fn takes(mut tool: Tool, params: &'static [Param]) -> Tool {
    tool.params = params;
    tool
}

const fn reads(mut tool: Tool, params: &'static [Param], build: Build) -> Tool {
    tool.params = params;
    tool.build = Some(build);
    tool
}

const fn needs(mut tool: Tool, switch: Switch, effect: Effect) -> Tool {
    tool.switch = switch;
    tool.effect = effect;
    tool
}

const fn pages(mut tool: Tool, lists: &'static [&'static str]) -> Tool {
    tool.lists = lists;
    tool
}

const fn own_text(mut tool: Tool) -> Tool {
    tool.outside_text = false;
    tool
}

const READ_TOOLS: [Tool; 17] = [
    reads(
        tool(
            "project",
            "Open project",
            "The open project: its file, newest version, counts of tables and findings, and \
             whether the working copy has changes. Call it first.",
        ),
        &[],
        |_| Ok(Command::Project),
    ),
    pages(
        reads(
            tool(
                "schema_summary",
                "Schema summary",
                "Every table of a version with its label, area and counts of fields, indexes \
                 and findings, then every sequence. Large schemas come in pages, and a page counts both.",
            ),
            &[
                optional(
                    "version",
                    Kind::Version,
                    "The version to read. Default: draft.",
                ),
                OFFSET,
            ],
            |args| {
                Ok(Command::Summary {
                    version: args.version("version", VersionRef::Draft)?,
                })
            },
        ),
        &["/tables", "/sequences"],
    ),
    pages(
        reads(
            tool(
                "table",
                "Table",
                "Tables in full: their fields with data types, formats, labels and initial \
             values, their indexes and triggers. Give names to read up to 20 tables at once. A \
             long answer comes in pages, so call again with next_offset as offset: a table alone \
             pages its fields, then its indexes, then its triggers.",
            ),
            &[
                optional("name", Kind::Text, "The name of the table."),
                optional(
                    "names",
                    Kind::Texts,
                    "The names of up to 20 tables, in place of name.",
                ),
                optional(
                    "include_df",
                    Kind::Flag,
                    "Add the .df text of each table. Default: false.",
                ),
                optional(
                    "version",
                    Kind::Version,
                    "The version to read. Default: draft.",
                ),
                OFFSET,
            ],
            |args| {
                Ok(Command::Table {
                    version: args.version("version", VersionRef::Draft)?,
                    name: args.text("name")?,
                })
            },
        ),
        &["/fields", "/indexes", "/triggers"],
    ),
    pages(
        reads(
            tool(
                "find",
                "Find",
                "Finds tables, fields, indexes and sequences of the working copy by name, label \
                 or description. Words match in any order.",
            ),
            &[
                param("text", Kind::Text, "The words to find."),
                optional(
                    "limit",
                    Kind::Integer,
                    "The most matches of one page. Default: 50.",
                ),
                OFFSET,
            ],
            |args| {
                Ok(Command::Find {
                    text: args.text("text")?,
                    limit: FIND_LIMIT_MAX,
                })
            },
        ),
        &[""],
    ),
    pages(
        reads(
            tool(
                "relations",
                "Relations",
                "Likely joins between tables, from shared field names and indexes, each with a \
                 confidence from 0 to 1000. The schema itself has no foreign keys.",
            ),
            &[
                optional("table", Kind::Text, "Only the joins of this table."),
                OFFSET,
            ],
            |args| {
                Ok(Command::Relations {
                    table: args.optional_text("table")?,
                })
            },
        ),
        &[""],
    ),
    pages(
        reads(
            tool(
                "versions",
                "Versions",
                "The committed versions of the project, oldest first, with message, author, \
                 tags, counts of changes and whether a migration is saved.",
            ),
            &[OFFSET],
            |_| Ok(Command::Versions),
        ),
        &[""],
    ),
    pages(
        reads(
            tool(
                "compare",
                "Compare",
                "The changes from one version to another: tables, fields, indexes and sequences \
                 that were added, removed, renamed or changed, attribute by attribute. The \
                 answer has not_kept when something was not kept.",
            ),
            &[
                param("from", Kind::Version, VERSION_TEXT),
                param("to", Kind::Version, VERSION_TEXT),
                RENAMES,
                OFFSET,
            ],
            |args| {
                Ok(Command::Compare {
                    from: args.version("from", VersionRef::Head)?,
                    to: args.version("to", VersionRef::Draft)?,
                    renames: args.parsed("renames")?,
                })
            },
        ),
        &["/objects"],
    ),
    reads(
        tool(
            "plan_migration",
            "Plan a migration",
            "Plans the migration from one version to another and saves nothing: the .df delta \
             in an order that loads, the reverse delta, the risks with codes (data loss, \
             offline, recompile), the blockers, and generated ABL scripts that move data. To \
             see the risk of a change before you keep it, edit the draft, plan from head to \
             draft, then undo.",
        ),
        &[
            optional("from", Kind::Version, "Default: head."),
            optional("to", Kind::Version, "Default: draft."),
            RENAMES,
        ],
        |args| {
            Ok(Command::PlanMigration {
                from: args.version("from", VersionRef::Head)?,
                to: args.version("to", VersionRef::Draft)?,
                renames: args.parsed("renames")?,
            })
        },
    ),
    reads(
        tool(
            "migration",
            "Saved migration",
            "The migration that is saved with a version, with its scripts.",
        ),
        &[VERSION_NUMBER],
        |args| {
            Ok(Command::Migration {
                version: args.version_id("version")?,
            })
        },
    ),
    reads(
        tool(
            "object_history",
            "History of an object",
            "The versions where one table, sequence, field or index changed, newest first, \
             with the attributes that changed, following renames. For older versions, call \
             again with before set to next and object set to next_object of the answer.",
        ),
        &[
            param(
                "object",
                Kind::Object,
                "The object, named as in the newest version.",
            ),
            optional(
                "before",
                Kind::VersionId,
                "Only versions older than this one.",
            ),
            optional("limit", Kind::Integer, "The most versions. Default: 20."),
        ],
        |args| {
            let before = match args.present("before") {
                Some(_) => Some(args.version_id("before")?),
                None => None,
            };
            Ok(Command::ObjectHistory {
                object: args.parsed_required("object")?,
                before,
                limit: args.integer("limit", 20)?,
            })
        },
    ),
    reads(
        tool(
            "applied_migrations",
            "Applied migrations",
            "For each saved connection, the newest migration that was applied to its \
             database: from and to which version, each step, and whether it finished. A \
             migration that stopped goes on when apply_migration is called again for the \
             same version.",
        ),
        &[],
        |_| Ok(Command::Applied),
    ),
    pages(
        reads(
            tool(
                "findings",
                "Findings",
                "Problems and advice about the working copy, each with a stable code, the \
                 object, and fix_edits when fix_finding can fix it. The code says the topic: \
                 AR storage areas, IX indexes, FD fields, NM names, SQ sequences, SC security, \
                 US measured use of the database (reads, scans, lock waits, full areas). \
                 Measured findings need a measured database.",
            ),
            &[
                optional(
                    "codes",
                    Kind::Texts,
                    "Only codes that start with one of these, such as [\"IX\", \"US005\"].",
                ),
                optional(
                    "level",
                    Kind::Level,
                    "The lowest level to list. Default: hint.",
                ),
                optional(
                    "table",
                    Kind::Text,
                    "Only the findings of this table and its parts.",
                ),
                OFFSET,
            ],
            |_| Ok(Command::Findings),
        ),
        &[""],
    ),
    reads(
        tool(
            "forecasts",
            "Forecasts",
            "Measured growth of areas, tables and sequences, and when each meets its limit.",
        ),
        &[],
        |_| Ok(Command::Forecasts),
    ),
    pages(
        reads(
            tool(
                "history",
                "Measurements",
                "The stored measurements of the database, oldest first. Each has the counters \
                 of the database since it started (reads, writes, locks, waits), the size and \
                 fill of each storage area, the sessions and the lock waits. The newest one \
                 also has the reads and writes of each table and index, the record count of \
                 each table and the value of each sequence. Tables and indexes with no \
                 activity are left out. Compare two measurements to get rates.",
            ),
            &[
                optional(
                    "limit",
                    Kind::Integer,
                    "The most measurements. Default: 10.",
                ),
                optional(
                    "full",
                    Kind::Flag,
                    "Give every measurement in full. Default: false.",
                ),
                OFFSET,
            ],
            |args| {
                Ok(Command::History {
                    limit: args.integer("limit", 10)?,
                })
            },
        ),
        &[""],
    ),
    reads(
        tool(
            "connection_state",
            "Connection",
            "Whether a database is connected, its name, version, code page and whether the \
             connection may change it (develop) or not (read_only).",
        ),
        &[],
        |_| Ok(Command::ConnectionState),
    ),
    own_text(reads(
        tool(
            "store_stats",
            "Project file size",
            "The size of the project file, and how much smaller it is than whole .df files.",
        ),
        &[],
        |_| Ok(Command::StoreStats),
    )),
    takes(
        tool(
            "guide",
            "User guide",
            "Searches or reads the user guide of the app. With no arguments, lists its pages.",
        ),
        &[
            optional("search", Kind::Text, "Words to find in the guide."),
            optional("page", Kind::Text, "The page to read, such as migrations."),
        ],
    ),
];

const EDIT_TOOLS: [Tool; 17] = [
    needs(
        reads(
            tool(
                "edit_schema",
                "Edit the schema",
                "Changes the working copy. Every edit applies or none, as one step that the \
                 person sees in the window at once and can undo. Attribute values are plain \
                 text without quotes: LABEL with Customer, FORMAT with x(8), ORDER with 10. \
                 Read the table first.",
            ),
            &[param("edits", Kind::Edits, "The edits, in order.")],
            |args| {
                Ok(Command::Edit {
                    edits: args.parsed("edits")?,
                })
            },
        ),
        Switch::Edit,
        Effect::Destructive,
    ),
    needs(
        reads(
            tool(
                "undo",
                "Undo",
                "Takes back the last change of the working copy.",
            ),
            &[],
            |_| Ok(Command::Undo),
        ),
        Switch::Edit,
        Effect::Write,
    ),
    needs(
        reads(
            tool(
                "redo",
                "Redo",
                "Makes again the change that undo took back.",
            ),
            &[],
            |_| Ok(Command::Redo),
        ),
        Switch::Edit,
        Effect::Write,
    ),
    needs(
        reads(
            tool(
                "discard",
                "Discard changes",
                "Throws away every change of the working copy since the newest version.",
            ),
            &[],
            |_| Ok(Command::Discard),
        ),
        Switch::Edit,
        Effect::Destructive,
    ),
    needs(
        reads(
            tool(
                "discard_change",
                "Discard one change",
                "Gives one object of the working copy back its state in the newest version and \
                 keeps every other change, as one undo step. A field or an index goes back \
                 alone; a table or a sequence goes back whole. Name a removed object by its \
                 old name.",
            ),
            &[
                param("object", Kind::Object, "The object to give back."),
                RENAMES,
            ],
            |args| {
                Ok(Command::DiscardChange {
                    object: args.parsed_required("object")?,
                    renames: args.parsed("renames")?,
                })
            },
        ),
        Switch::Edit,
        Effect::Write,
    ),
    needs(
        reads(
            tool(
                "commit_version",
                "Commit",
                "Keeps the working copy as a new version, with a message and an optional tag.",
            ),
            &[
                param("message", Kind::Text, "What changed and why."),
                optional(
                    "tag",
                    Kind::Text,
                    "A name for the version, such as release-12.",
                ),
            ],
            |args| {
                Ok(Command::Commit {
                    message: args.text("message")?,
                    tag: args.optional_text("tag")?,
                })
            },
        ),
        Switch::Edit,
        Effect::Write,
    ),
    needs(
        reads(
            tool("tag_version", "Tag", "Gives a version a name."),
            &[VERSION_NUMBER, param("tag", Kind::Text, "The name.")],
            |args| {
                Ok(Command::Tag {
                    version: args.version_id("version")?,
                    tag: args.text("tag")?,
                })
            },
        ),
        Switch::Edit,
        Effect::Write,
    ),
    needs(
        reads(
            tool(
                "restore_version",
                "Restore",
                "Makes the working copy equal to an earlier version.",
            ),
            &[VERSION_NUMBER],
            |args| {
                Ok(Command::Restore {
                    version: args.version_id("version")?,
                })
            },
        ),
        Switch::Edit,
        Effect::Destructive,
    ),
    needs(
        reads(
            tool(
                "import_df",
                "Import a .df file",
                "Replaces the working copy by a full .df file, or applies a delta .df file to it. \
                 A full file that would remove tables, sequences, fields or indexes of the working \
                 copy fails and names them: send mode add or replace to choose. The answer has not_kept when \
                 something was not kept.",
            ),
            &[
                param("path", Kind::Text, "The path of the .df file."),
                optional(
                    "mode",
                    Kind::Text,
                    "add: put the objects of the file in the working copy, remove nothing, and \
                     keep the fields and indexes of a table that the file does not name. \
                     replace: make the working copy equal to the file.",
                ),
            ],
            |args| {
                let mode = match args.optional_text("mode")?.as_deref() {
                    None => ImportMode::Ask,
                    Some("add") => ImportMode::Add,
                    Some("replace") => ImportMode::Replace,
                    Some(_) => return Err("mode is add or replace.".into()),
                };
                Ok(Command::ImportDf {
                    path: args.text("path")?,
                    mode,
                })
            },
        ),
        Switch::Edit,
        Effect::Destructive,
    ),
    needs(
        reads(
            tool(
                "export_df",
                "Export a .df file",
                "Writes a version as a .df file. Replaces the file if it is there.",
            ),
            &[
                param("path", Kind::Text, "The path of the file to write."),
                optional("version", Kind::Version, "Default: draft."),
            ],
            |args| {
                Ok(Command::ExportDf {
                    version: args.version("version", VersionRef::Draft)?,
                    path: args.text("path")?,
                })
            },
        ),
        Switch::Edit,
        Effect::Destructive,
    ),
    needs(
        reads(
            tool(
                "export_report",
                "Export a report",
                "Writes a version as one HTML page with its tables, fields, indexes and joins. \
                 Replaces the file if it is there, but never a project.",
            ),
            &[
                param("path", Kind::Text, "The path of the file to write."),
                optional("version", Kind::Version, "Default: draft."),
                optional("findings", Kind::Flag, "Add the findings. Default: false."),
            ],
            |args| {
                Ok(Command::ExportReport {
                    version: args.version("version", VersionRef::Draft)?,
                    path: args.text("path")?,
                    findings: args.parsed::<bool>("findings")?,
                })
            },
        ),
        Switch::Edit,
        Effect::Destructive,
    ),
    needs(
        reads(
            tool(
                "save_migration",
                "Save a migration",
                "Keeps the migration that leads to a version, with its data scripts. Plan it \
                 first with plan_migration from the version before. Scripts or renames that you \
                 leave out stay as they are saved. Those that you send replace all the saved \
                 ones, and an empty list removes them.",
            ),
            &[
                VERSION_NUMBER,
                optional("scripts", Kind::Scripts, "The ABL scripts that move data."),
                RENAMES,
            ],
            |args| {
                Ok(Command::SaveMigration {
                    version: args.version_id("version")?,
                    scripts: args.scripts("scripts")?,
                    renames: args.parsed("renames")?,
                })
            },
        ),
        Switch::Edit,
        Effect::Write,
    ),
    needs(
        reads(
            tool(
                "export_plan",
                "Export a planned migration",
                "Plans the migration from one version to another and writes its files in a \
                 directory, without saving it: the .df deltas, the scripts and a readme.",
            ),
            &[
                param("from", Kind::Version, VERSION_TEXT),
                param("to", Kind::Version, VERSION_TEXT),
                param("directory", Kind::Text, "The directory to write into."),
                RENAMES,
            ],
            |args| {
                Ok(Command::ExportPlan {
                    from: args.version("from", VersionRef::Head)?,
                    to: args.version("to", VersionRef::Draft)?,
                    renames: args.parsed("renames")?,
                    directory: args.text("directory")?,
                })
            },
        ),
        Switch::Edit,
        Effect::Destructive,
    ),
    needs(
        reads(
            tool(
                "export_migration",
                "Export a migration",
                "Writes the saved migration of a version as files in a directory: the .df \
                 deltas, the scripts and a readme.",
            ),
            &[
                VERSION_NUMBER,
                param("directory", Kind::Text, "The directory to write into."),
            ],
            |args| {
                Ok(Command::ExportMigration {
                    version: args.version_id("version")?,
                    directory: args.text("directory")?,
                })
            },
        ),
        Switch::Edit,
        Effect::Destructive,
    ),
    needs(
        reads(
            tool(
                "fix_finding",
                "Fix a finding",
                "Applies the fix of a finding to the working copy, as one undo step.",
            ),
            &[
                param(
                    "code",
                    Kind::Text,
                    "The code of the finding, such as IX002.",
                ),
                param("object", Kind::Object, "The object of the finding."),
            ],
            |args| {
                Ok(Command::Fix {
                    code: args.text("code")?,
                    object: args.parsed_required("object")?,
                })
            },
        ),
        Switch::Edit,
        Effect::Write,
    ),
    needs(
        reads(
            tool(
                "open_project",
                "Open a project",
                "Opens a project file (.oxs) in place of the open one. The answer has repaired when \
                 the file was damaged: the app cut it after the last whole version and kept a \
                 copy.",
            ),
            &[param("path", Kind::Text, "The path of the project file.")],
            |args| {
                Ok(Command::OpenProject {
                    path: args.text("path")?,
                })
            },
        ),
        Switch::Edit,
        Effect::Write,
    ),
    needs(
        reads(
            tool(
                "create_project",
                "Make a project",
                "Makes a project file and opens it, with a .df file as its first version.",
            ),
            &[
                param(
                    "path",
                    Kind::Text,
                    "The path of the new project file (.oxs).",
                ),
                optional(
                    "df",
                    Kind::Text,
                    "A .df file to import as the first version.",
                ),
            ],
            |args| {
                Ok(Command::CreateProject {
                    path: args.text("path")?,
                    df: args.optional_text("df")?,
                })
            },
        ),
        Switch::Edit,
        Effect::Write,
    ),
];

const DATABASE_TOOLS: [Tool; 12] = [
    needs(
        reads(
            tool(
                "connections",
                "Connections",
                "The database connections that the person saved, by name.",
            ),
            &[],
            |_| Ok(Command::Connections),
        ),
        Switch::Database,
        Effect::Read,
    ),
    needs(
        reads(
            tool(
                "connect",
                "Connect",
                "Connects to a saved database connection.",
            ),
            &[param("name", Kind::Text, "The name of the connection.")],
            |args| {
                Ok(Command::Connect {
                    name: args.text("name")?,
                })
            },
        ),
        Switch::Database,
        Effect::Write,
    ),
    needs(
        reads(
            tool("disconnect", "Disconnect", "Ends the database connection."),
            &[],
            |_| Ok(Command::Disconnect),
        ),
        Switch::Database,
        Effect::Write,
    ),
    needs(
        reads(
            tool(
                "measure",
                "Measure",
                "Measures the connected database now and stores the measurement: the counters \
                 of the database, the activity of tables and indexes, the sizes of areas, the \
                 sessions and lock waits. Tables and indexes with no activity are left out. \
                 Measured findings and forecasts use the stored measurements.",
            ),
            &[],
            |_| Ok(Command::Measure),
        ),
        Switch::Database,
        Effect::Write,
    ),
    needs(
        reads(
            tool(
                "import_database",
                "Import the database schema",
                "Replaces the working copy by the schema of the connected database. The answer \
                 has not_kept when something was not kept.",
            ),
            &[],
            |_| Ok(Command::ImportDatabase),
        ),
        Switch::EditAndDatabase,
        Effect::Destructive,
    ),
    needs(
        reads(
            tool(
                "simulate_migration",
                "Simulate a migration",
                "Runs the migration of a version, each step of the plan in its order, in a \
                 scratch database that the app makes and removes, and reports each step.",
            ),
            &[VERSION_NUMBER, PLAN],
            |args| {
                Ok(Command::SimulateMigration {
                    version: args.version_id("version")?,
                    run_scripts: false,
                    scripts: None,
                    plan: args.optional_text("plan")?,
                })
            },
        ),
        Switch::Database,
        Effect::Write,
    ),
    needs(
        reads(
            tool(
                "apply_migration",
                "Apply a migration",
                "Runs the steps of the migration of a version in the connected database, in \
                 the order of the plan: sections, scripts, index builds and area moves. A step \
                 that the app cannot run says what to do; apply again when it is done. Needs a \
                 Develop connection. Simulate it first. It runs to its end even when the client \
                 stops waiting; applied_migrations shows how it ended.",
            ),
            &[VERSION_NUMBER, CONFIRM, PLAN],
            |args| {
                Ok(Command::ApplyMigration {
                    version: args.version_id("version")?,
                    confirm: args.text("confirm")?,
                    script_ran: None,
                    plan: args.optional_text("plan")?,
                })
            },
        ),
        Switch::Database,
        Effect::Destructive,
    ),
    needs(
        reads(
            tool(
                "end_apply",
                "End a stopped apply",
                "Ends a migration that stopped in the connected database, and records the \
                 database at the version as it is now. Without the right confirm, it is refused \
                 and says what differs from the version. Needs a Develop connection.",
            ),
            &[VERSION_NUMBER, CONFIRM],
            |args| {
                Ok(Command::EndApply {
                    version: args.version_id("version")?,
                    confirm: args.text("confirm")?,
                })
            },
        ),
        Switch::EditAndDatabase,
        Effect::Destructive,
    ),
    needs(
        reads(
            tool(
                "run_abl",
                "Run ABL",
                "Runs an ABL program in the connected database and returns its output. Needs a \
                 Develop connection. It runs to its end even when the client stops waiting; \
                 last_abl_run gives its answer then.",
            ),
            &[param("abl", Kind::Text, "The ABL source."), CONFIRM],
            |args| {
                Ok(Command::RunScript {
                    abl: args.text("abl")?,
                    confirm: args.text("confirm")?,
                })
            },
        ),
        Switch::DatabaseAndPrograms,
        Effect::Destructive,
    ),
    needs(
        tool(
            "last_abl_run",
            "Last ABL run",
            "The answer of the last run_abl since the server started, also when the client \
             stopped waiting for it. A program runs to its end once it started.",
        ),
        Switch::DatabaseAndPrograms,
        Effect::Read,
    ),
    needs(
        reads(
            tool(
                "rows",
                "Rows",
                "Reads a page of rows of a table of the connected database, in the order of an \
                 index. Give filters to keep the rows that match every one; when no index \
                 answers them, the rows are read one by one and the answer says scan. Pass \
                 next or previous of the answer as cursor to turn the page.",
            ),
            &[
                param("table", Kind::Text, "The name of the table."),
                optional(
                    "fields",
                    Kind::Texts,
                    "The fields to read. Default: every field.",
                ),
                optional(
                    "index",
                    Kind::Text,
                    "The index that orders the rows. Default: primary.",
                ),
                optional(
                    "filters",
                    Kind::Filters,
                    "Conditions that every row must meet, up to 8.",
                ),
                optional("cursor", Kind::Text, "The cursor of the page before."),
                optional(
                    "direction",
                    Kind::Direction,
                    "next or previous. Default: next.",
                ),
                optional("limit", Kind::Integer, "The most rows. Default: 50."),
            ],
            rows_command,
        ),
        Switch::Rows,
        Effect::Read,
    ),
    needs(
        reads(
            tool(
                "search_rows",
                "Search rows",
                "Searches the character fields of the connected database for text. Uses word \
                 indexes where there are some and scans the rest up to a limit.",
            ),
            &[
                param("text", Kind::Text, "The text to find."),
                optional(
                    "tables",
                    Kind::Texts,
                    "The tables to search. Default: every table.",
                ),
                optional("limit", Kind::Integer, "The most hits. Default: 50."),
            ],
            |args| {
                Ok(Command::SearchRows {
                    query: SearchQuery {
                        text: args.text("text")?,
                        tables: args.parsed("tables")?,
                        limit: args.integer("limit", 50)?,
                    },
                })
            },
        ),
        Switch::Rows,
        Effect::Read,
    ),
];

fn rows_command(args: &Args<'_>) -> Result<Command, String> {
    let direction = match args.optional_text("direction")?.as_deref() {
        None | Some("next") => PageDirection::Next,
        Some("previous") => PageDirection::Previous,
        Some(_) => return Err("direction is next or previous.".into()),
    };
    Ok(Command::Rows {
        query: RowQuery {
            table: args.text("table")?,
            fields: args.parsed("fields")?,
            index: args.optional_text("index")?,
            cursor: args.optional_text("cursor")?,
            direction,
            limit: args.integer("limit", 50)?,
            filters: row_filters(args)?,
            ..RowQuery::default()
        },
    })
}

#[derive(Deserialize)]
struct FilterArgument {
    field: String,
    #[serde(default)]
    op: FilterOp,
    value: Option<String>,
}

fn row_filters(args: &Args<'_>) -> Result<Vec<RowFilter>, String> {
    let given: Vec<FilterArgument> = args.parsed("filters")?;
    if given.len() > FILTERS_MAX {
        return Err(format!("filters holds at most {FILTERS_MAX} conditions."));
    }
    let filters: Vec<RowFilter> = given
        .into_iter()
        .map(|filter| RowFilter {
            field: filter.field,
            op: filter.op,
            value: filter.value,
        })
        .collect();
    for filter in &filters {
        let field = &filter.field;
        if field.trim().is_empty() {
            return Err("Every filter needs a field.".into());
        }
        match (&filter.value, filter.op) {
            (None, op) if op != FilterOp::Unknown => {
                return Err(format!("The filter on {field} needs a value."));
            }
            (Some(value), _) if value.chars().count() > FILTER_CHARS_MAX => {
                return Err(format!(
                    "The value of the filter on {field} has more than {FILTER_CHARS_MAX} characters."
                ));
            }
            _ => {}
        }
    }
    Ok(filters)
}

fn every_tool() -> impl Iterator<Item = &'static Tool> {
    static TOOLS: [&[Tool]; 3] = [&READ_TOOLS, &EDIT_TOOLS, &DATABASE_TOOLS];
    TOOLS.iter().flat_map(|group| group.iter())
}

/// The commands that no tool sends: a saved connection is a command line that the app runs,
/// testing one is a step of the window's dialog for it, closing the project would stop
/// the window's work, and only a person gives up a working copy that cannot be saved.
pub const LEFT_OUT: [&str; 7] = [
    "close_project",
    "give_up_changes",
    "save_connection",
    "add_connection",
    "replace_connection",
    "remove_connection",
    "test_connection",
];

/// The commands that a tool sends in place of its own when a switch is off:
/// `apply_migration` with no programs switch.
pub const SHARED_TOOLS: [&str; 1] = ["apply_generated_migration"];

/// The tool that sends a command, or `None` for a command in [`LEFT_OUT`].
fn tool_of(command: &Command) -> Option<&'static str> {
    let name = match command {
        Command::CloseProject
        | Command::GiveUpChanges
        | Command::SaveConnection { .. }
        | Command::AddConnection { .. }
        | Command::ReplaceConnection { .. }
        | Command::RemoveConnection { .. } => {
            return None;
        }
        Command::CreateProject { .. } => "create_project",
        Command::OpenProject { .. } => "open_project",
        Command::Project => "project",
        Command::Summary { .. } => "schema_summary",
        Command::Table { .. } => "table",
        Command::Find { .. } => "find",
        Command::Relations { .. } => "relations",
        Command::Edit { .. } => "edit_schema",
        Command::Undo => "undo",
        Command::Redo => "redo",
        Command::Discard => "discard",
        Command::DiscardChange { .. } => "discard_change",
        Command::ImportDf { .. } => "import_df",
        Command::ImportDatabase => "import_database",
        Command::ExportDf { .. } => "export_df",
        Command::ExportReport { .. } => "export_report",
        Command::Commit { .. } => "commit_version",
        Command::Versions => "versions",
        Command::ObjectHistory { .. } => "object_history",
        Command::Tag { .. } => "tag_version",
        Command::Restore { .. } => "restore_version",
        Command::Compare { .. } => "compare",
        Command::PlanMigration { .. } => "plan_migration",
        Command::SaveMigration { .. } => "save_migration",
        Command::Migration { .. } => "migration",
        Command::ExportPlan { .. } => "export_plan",
        Command::ExportMigration { .. } => "export_migration",
        Command::SimulateMigration { .. } => "simulate_migration",
        Command::ApplyMigration { .. } | Command::ApplyGeneratedMigration { .. } => {
            "apply_migration"
        }
        Command::EndApply { .. } => "end_apply",
        Command::Applied => "applied_migrations",
        Command::Findings => "findings",
        Command::Fix { .. } => "fix_finding",
        Command::Forecasts => "forecasts",
        Command::Connections => "connections",
        Command::Connect { .. } => "connect",
        Command::TestConnection { .. } => "test_connection",
        Command::Disconnect => "disconnect",
        Command::ConnectionState => "connection_state",
        Command::Rows { .. } => "rows",
        Command::SearchRows { .. } => "search_rows",
        Command::Measure => "measure",
        Command::History { .. } => "history",
        Command::RunScript { .. } => "run_abl",
        Command::StoreStats => "store_stats",
    };
    Some(name)
}

/// The name of every tool, in the order of the list.
#[must_use]
pub fn tool_names() -> Vec<&'static str> {
    every_tool().map(|tool| tool.name).collect()
}

pub fn list() -> Value {
    let tools: Vec<Value> = every_tool().map(describe).collect();
    json!({ "tools": tools })
}

pub fn call(call: &Call<'_>, params: &Value) -> Result<Option<Value>, RpcError> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| RpcError::invalid_params("tools/call needs the name of a tool."))?;
    let tool = every_tool()
        .find(|tool| tool.name == name)
        .ok_or_else(|| RpcError::invalid_params(format!("There is no tool {name}.")))?;
    let empty = Map::new();
    let arguments = match params.get("arguments") {
        None | Some(Value::Null) => &empty,
        Some(Value::Object(arguments)) => arguments,
        Some(_) => {
            return Ok(Some(answer::error(
                "invalid",
                "The arguments must be an object.",
            )));
        }
    };
    if let Some(refusal) = refusal(tool.switch, call.permissions) {
        return Ok(Some(answer::error("not_allowed", &refusal)));
    }
    if let Some(message) = names::unknown(tool.name, &input_schema(tool), arguments) {
        return Ok(Some(answer::error("invalid", &message)));
    }
    let args = Args(arguments);
    let window = match window(tool, &args) {
        Ok(window) => window,
        Err(message) => return Ok(Some(answer::error("invalid", &message))),
    };
    let Some(build) = tool.build else {
        return Ok(Some(match tool.name {
            "last_abl_run" => last_run(call),
            _ => guide(&args),
        }));
    };
    if tool.name == "table" && args.present("names").is_some() {
        return Ok(shape::tables(call, &args, window));
    }
    let mut command = match build(&args) {
        Ok(command) => command,
        Err(message) => return Ok(Some(answer::error("invalid", &message))),
    };
    assert_eq!(tool_of(&command), Some(tool.name));
    let checks = [scope::check, check_database];
    for check in checks {
        match check(call, &mut command) {
            None => return Ok(None),
            Some(Ok(())) => {}
            Some(Err(message)) => return Ok(Some(answer::error("not_allowed", &message))),
        }
    }
    let Some(result) = protocol::run(call, command) else {
        return Ok(None);
    };
    let reply = match result {
        Ok(reply) => reply,
        Err(failure) => return Ok(Some(answer::failure(&failure, hint(tool.name, &failure)))),
    };
    let mut data = match answer::data(&reply) {
        Ok(data) => data,
        Err(error) => return Ok(Some(error)),
    };
    if let Err(message) = shape::adjust(tool.name, &args, &mut data) {
        return Ok(Some(answer::error("invalid", &message)));
    }
    let shaped = answer::shaped(data, tool.lists, window, tool.outside_text);
    Ok(Some(shaped))
}

/// The matches of one page of `find` when the call does not say.
const FIND_PAGE: u32 = 50;

fn window(tool: &Tool, args: &Args<'_>) -> Result<Window, String> {
    let size = |number: u32| usize::try_from(number).unwrap_or(usize::MAX);
    let offset = size(args.integer("offset", 0)?);
    if tool.name != "find" {
        return Ok(Window {
            offset,
            ..Window::ALL
        });
    }
    Ok(Window {
        offset,
        limit: size(args.integer("limit", FIND_PAGE)?.max(1)),
        found_max: Some(size(FIND_LIMIT_MAX)),
    })
}

/// Keeps an assistant to the Develop connections that the person allowed, and to the scripts
/// that the app wrote unless the programs switch is on. `None` when the client went away.
fn check_database(call: &Call<'_>, command: &mut Command) -> Option<Result<(), String>> {
    match command {
        Command::ApplyMigration {
            version,
            confirm,
            script_ran,
            plan,
        } if !call.permissions.programs => {
            *command = Command::ApplyGeneratedMigration {
                version: *version,
                confirm: std::mem::take(confirm),
                script_ran: *script_ran,
                plan: plan.take(),
            };
            Some(Ok(()))
        }
        Command::Connect { name } => {
            let Ok(Reply::Connections(connections)) = protocol::run(call, Command::Connections)?
            else {
                return Some(Err("The list of connections could not be read.".into()));
            };
            let develop = connections
                .iter()
                .any(|known| known.name == *name && known.access == Access::Develop);
            if develop && !call.develop.allows(name) {
                return Some(Err(format!(
                    "{name} is a Develop connection. Ask the person to connect to it in the \
                     window first, or to start the server with --connection {name}."
                )));
            }
            Some(Ok(()))
        }
        _ => Some(Ok(())),
    }
}

/// What the model can do about a failure.
fn hint(tool: &str, failure: &Failure) -> Option<&'static str> {
    let message = failure.message.as_str();
    match (tool, failure.kind) {
        (_, FailureKind::NoProject) => {
            Some("Ask the person to open a project, or use open_project or create_project.")
        }
        (_, FailureKind::NotConnected) => {
            Some("Use connections to see the saved names, then connect.")
        }
        ("edit_schema", _) => Some("No edit was applied."),
        ("import_df", FailureKind::Removes) => {
            Some("Nothing was imported. Ask the person, then send mode add or replace.")
        }
        ("apply_migration", FailureKind::Refused)
            if message.contains("scripts that the app did not write") =>
        {
            Some("They run only with the programs switch, which the person turns on.")
        }
        ("apply_migration", FailureKind::Refused) if message.contains("trigger programs") => {
            Some("This needs the programs switch, which the person turns on.")
        }
        ("apply_migration" | "simulate_migration", FailureKind::Refused)
            if message.contains("plan that you saw") || message.contains("may lose data") =>
        {
            Some(
                "Read the migration tool again and tell the person what the plan loses. To keep \
                 new renames, plan with them, then send the whole renames list of that plan to \
                 save_migration: it has the saved ones too. Leave the scripts out, so that they \
                 stay. Then give the digest of the plan.",
            )
        }
        ("table", FailureKind::NotFound) => Some("Use schema_summary or find to see the names."),
        (_, FailureKind::NotFound)
            if message.starts_with("There is no version")
                || message.starts_with("There is no tag") =>
        {
            Some("Use versions to see the numbers and tags.")
        }
        _ => None,
    }
}

fn refusal(switch: Switch, permissions: Permissions) -> Option<String> {
    let missing: Vec<&str> = match switch {
        Switch::Read => Vec::new(),
        Switch::Edit => vec!["edit"],
        Switch::Database => vec!["database"],
        Switch::EditAndDatabase => vec!["edit", "database"],
        Switch::Rows => vec!["rows"],
        Switch::DatabaseAndPrograms => vec!["database", "programs"],
    };
    let allowed = |word: &&str| match *word {
        "edit" => permissions.edit,
        "database" => permissions.database,
        "programs" => permissions.programs,
        _ => permissions.rows,
    };
    let missing: Vec<&str> = missing.into_iter().filter(|word| !allowed(word)).collect();
    if missing.is_empty() {
        return None;
    }
    Some(refusal_of(&missing.join(",")))
}

/// The answer to a call that needs the switches of `list`, such as `edit,database`.
pub(crate) fn refusal_of(list: &str) -> String {
    let words = list.replace(',', " and ");
    format!(
        "Not allowed. This needs the {words} switch. The person can turn it on in the \
         settings of the app, or start the server with --allow {list}."
    )
}

fn last_run(call: &Call<'_>) -> Value {
    match call.running.last_run() {
        None => answer::error("not_found", "No ABL program ran since the server started."),
        Some(Ok(reply)) => match answer::data(&reply) {
            Ok(data) => answer::shaped(data, &[], Window::ALL, true),
            Err(error) => error,
        },
        Some(Err(failure)) => answer::failure(&failure, None),
    }
}

/// The most places of the guide that a search gives.
const GUIDE_HITS_MAX: usize = 10;

fn guide(args: &Args<'_>) -> Value {
    if let Ok(Some(slug)) = args.optional_text("page") {
        return match oxabl_schema_docs::page(&slug) {
            Some(page) => answer::value(&json!({
                "slug": page.slug,
                "title": page.title,
                "markdown": page.body,
            })),
            None => answer::error("not_found", &format!("There is no page {slug}.")),
        };
    }
    if let Ok(Some(text)) = args.optional_text("search") {
        let mut found = oxabl_schema_docs::search(&text, GUIDE_HITS_MAX);
        if found.is_empty() {
            for word in text.split_whitespace().take(oxabl_schema_docs::WORDS_MAX) {
                found.extend(oxabl_schema_docs::search(word, GUIDE_HITS_MAX));
            }
            found.sort_by(|a, b| (a.slug, a.heading).cmp(&(b.slug, b.heading)));
            found.dedup_by(|a, b| a.slug == b.slug && a.heading == b.heading);
            found.sort_by_key(|hit| std::cmp::Reverse(hit.score));
            found.truncate(GUIDE_HITS_MAX);
        }
        let hits: Vec<Value> = found
            .into_iter()
            .map(|hit| {
                json!({
                    "page": hit.slug,
                    "title": hit.page_title,
                    "heading": hit.heading,
                    "text": hit.snippet,
                })
            })
            .collect();
        return answer::value(&json!({ "hits": hits }));
    }
    let pages: Vec<Value> = oxabl_schema_docs::pages()
        .iter()
        .map(|page| json!({ "page": page.slug, "title": page.title, "summary": page.summary }))
        .collect();
    answer::value(&json!({ "pages": pages }))
}

/// The schema of the arguments of a tool.
fn input_schema(tool: &Tool) -> Value {
    let mut properties = Map::new();
    let mut required = Vec::new();
    for param in tool.params {
        let mut schema = schema_of(param.kind);
        schema["description"] = json!(param.description);
        properties.insert(param.name.into(), schema);
        if param.required {
            required.push(param.name);
        }
    }
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false,
    })
}

fn describe(tool: &Tool) -> Value {
    let read_only = tool.effect == Effect::Read;
    let mut annotations = json!({
        "title": tool.title,
        "readOnlyHint": read_only,
        "openWorldHint": false,
    });
    if !read_only {
        annotations["destructiveHint"] = json!(tool.effect == Effect::Destructive);
        annotations["idempotentHint"] = json!(false);
    }
    let description = match tool.switch {
        Switch::Read => tool.description.to_string(),
        Switch::Edit => format!("{} Needs the edit switch.", tool.description),
        Switch::Database => format!("{} Needs the database switch.", tool.description),
        Switch::EditAndDatabase => {
            format!("{} Needs the edit and database switches.", tool.description)
        }
        Switch::Rows => format!("{} Needs the rows switch.", tool.description),
        Switch::DatabaseAndPrograms => format!(
            "{} Needs the database and programs switches.",
            tool.description
        ),
    };
    json!({
        "name": tool.name,
        "title": tool.title,
        "description": description,
        "inputSchema": input_schema(tool),
        "annotations": annotations,
    })
}

fn object_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "kind": { "enum": ["table", "field", "index", "sequence"] },
            "table": { "type": "string", "description": "The table of a field or an index." },
            "name": { "type": "string" },
        },
        "required": ["kind", "name"],
        "additionalProperties": false,
    })
}

const SET_TEXT: &str = "Sets one .df attribute to a plain value, such as LABEL with \"Customer \
     name\", FORMAT with \"x(8)\" or MANDATORY with no value. INITIAL with \"?\" is the unknown \
     value.";

fn edit_schema() -> Value {
    let object = object_schema();
    let variant = |edit: &str, description: &str, properties: Value, required: &[&str]| {
        let mut all = vec!["edit"];
        all.extend_from_slice(required);
        let mut properties = properties;
        properties["edit"] = json!({ "const": edit });
        json!({
            "type": "object",
            "description": description,
            "properties": properties,
            "required": all,
            "additionalProperties": false,
        })
    };
    json!({ "oneOf": [
        variant("add", "Adds the objects of .df text: ADD TABLE, FIELD, INDEX or SEQUENCE.",
            json!({ "df": { "type": "string" } }), &["df"]),
        variant("remove", "Removes an object.", json!({ "object": object }), &["object"]),
        variant("rename", "Renames an object.",
            json!({ "object": object, "new_name": { "type": "string" } }), &["object", "new_name"]),
        variant("set", SET_TEXT,
            json!({ "object": object, "attribute": {
                "type": "object",
                "properties": {
                    "keyword": { "type": "string" },
                    "value": { "type": ["string", "null"] },
                },
                "required": ["keyword"],
                "additionalProperties": false,
            } }), &["object", "attribute"]),
        variant("unset", "Removes one .df attribute.",
            json!({ "object": object, "keyword": { "type": "string" } }), &["object", "keyword"]),
        variant("replace", "Replaces a whole table or sequence by its .df text.",
            json!({ "object": object, "df": { "type": "string" } }), &["object", "df"]),
        variant("set_type", "Changes the data type of a field in place, such as integer to \
            int64. The other attributes stay when they fit the new type.",
            json!({ "object": object, "data_type": { "type": "string" } }),
            &["object", "data_type"]),
    ] })
}

fn filters_schema() -> Value {
    json!({
        "type": "array",
        "maxItems": FILTERS_MAX,
        "items": {
            "type": "object",
            "properties": {
                "field": {
                    "type": "string",
                    "description": "The field. An element of an array is Score[2].",
                },
                "op": {
                    "enum": ["equals", "begins", "contains", "greater", "less", "unknown"],
                    "description": "Default: equals. begins and contains are for text; \
                        contains finds words. unknown keeps the rows where the field is \
                        the unknown value.",
                },
                "value": {
                    "type": "string",
                    "description": "The value as a person types it, such as 2024-03-01, \
                        1.50 or yes. Not for unknown.",
                },
            },
            "required": ["field"],
            "additionalProperties": false,
        },
    })
}

fn schema_of(kind: Kind) -> Value {
    match kind {
        Kind::Text => json!({ "type": "string" }),
        Kind::Integer => json!({ "type": "integer", "minimum": 0 }),
        Kind::Version => json!({ "type": ["string", "integer"] }),
        Kind::VersionId => json!({ "type": "integer", "minimum": 1 }),
        Kind::Edits => json!({ "type": "array", "items": edit_schema(), "minItems": 1 }),
        Kind::Renames => json!({
            "type": "array",
            "items": {
                "type": "object",
                "properties": { "object": object_schema(), "new_name": { "type": "string" } },
                "required": ["object", "new_name"],
                "additionalProperties": false,
            },
        }),
        Kind::Scripts => json!({
            "type": "array",
            "items": {
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "phase": {
                        "enum": ["before", "during", "after"],
                        "description": "before: runs on the old schema, before any load \
                            (exports, checks). during: runs after the pre-deploy section and \
                            before the post-deploy one, with new fields there (copies, fills). \
                            after: runs on the new schema, after every step. The steps of the \
                            migration list the order.",
                    },
                    "abl": { "type": "string" },
                    "generated": {
                        "type": "boolean",
                        "description": "Ignored: the app works out whether it wrote a script.",
                    },
                },
                "required": ["name", "phase", "abl"],
                "additionalProperties": false,
            },
        }),
        Kind::Object => object_schema(),
        Kind::Texts => json!({ "type": "array", "items": { "type": "string" } }),
        Kind::Direction => json!({ "enum": ["next", "previous"] }),
        Kind::Flag => json!({ "type": "boolean" }),
        Kind::Level => json!({ "enum": ["hint", "warning", "problem"] }),
        Kind::Filters => filters_schema(),
    }
}

impl Args<'_> {
    pub(crate) fn present(&self, name: &str) -> Option<&Value> {
        self.0.get(name).filter(|value| !value.is_null())
    }

    pub(crate) fn text(&self, name: &str) -> Result<String, String> {
        self.optional_text(name)?
            .ok_or_else(|| format!("{name} is missing."))
    }

    pub(crate) fn optional_text(&self, name: &str) -> Result<Option<String>, String> {
        match self.present(name) {
            None => Ok(None),
            Some(Value::String(text)) => Ok(Some(text.clone())),
            Some(_) => Err(format!("{name} must be a string.")),
        }
    }

    fn integer(&self, name: &str, default: u32) -> Result<u32, String> {
        match self.present(name) {
            None => Ok(default),
            Some(value) => value
                .as_u64()
                .and_then(|number| u32::try_from(number).ok())
                .ok_or_else(|| format!("{name} must be a whole number from 0.")),
        }
    }

    fn version_id(&self, name: &str) -> Result<VersionId, String> {
        let value = self
            .present(name)
            .ok_or_else(|| format!("{name} is missing."))?;
        let number = match value {
            Value::String(text) => text.trim_start_matches(['v', 'V']).parse::<u32>().ok(),
            other => other.as_u64().and_then(|number| u32::try_from(number).ok()),
        };
        number
            .map(VersionId)
            .ok_or_else(|| {
                format!("{name} must be the number of a version, such as 3. Use versions to see the numbers.")
            })
    }

    pub(crate) fn version(&self, name: &str, default: VersionRef) -> Result<VersionRef, String> {
        match self.present(name) {
            None => Ok(default),
            Some(Value::String(text)) => Ok(version_ref(text)),
            Some(value) => value
                .as_u64()
                .and_then(|number| u32::try_from(number).ok())
                .map(|number| VersionRef::Version(VersionId(number)))
                .ok_or_else(|| format!("{name} must be {VERSION_TEXT}")),
        }
    }

    pub(crate) fn parsed<T: DeserializeOwned + Default>(&self, name: &str) -> Result<T, String> {
        match self.present(name) {
            None => Ok(T::default()),
            Some(value) => serde_json::from_value(value.clone())
                .map_err(|error| format!("{name} is not valid: {error}.")),
        }
    }

    /// Scripts as a client sends them. Whether the app wrote one is the engine's to say.
    fn scripts(&self, name: &str) -> Result<Option<Vec<MigrationScript>>, String> {
        let Some(value) = self.present(name) else {
            return Ok(None);
        };
        let mut value = value.clone();
        if let Value::Array(items) = &mut value {
            for item in items.iter_mut() {
                if let Value::Object(fields) = item {
                    fields.insert("generated".to_string(), Value::Bool(false));
                }
            }
        }
        serde_json::from_value(value)
            .map(Some)
            .map_err(|error| format!("{name} is not valid: {error}."))
    }

    fn parsed_required<T: DeserializeOwned>(&self, name: &str) -> Result<T, String> {
        let value = self
            .present(name)
            .ok_or_else(|| format!("{name} is missing."))?;
        serde_json::from_value(value.clone())
            .map_err(|error| format!("{name} is not valid: {error}."))
    }
}

/// Reads a version as a person or a model writes it.
#[must_use]
pub fn version_ref(text: &str) -> VersionRef {
    let text = text.trim();
    if let Some(path) = text.strip_prefix("file:") {
        return VersionRef::File(path.to_string());
    }
    if let Some(tag) = text.strip_prefix("tag:") {
        return VersionRef::Tag(tag.to_string());
    }
    match text.to_ascii_lowercase().as_str() {
        "draft" | "working copy" => return VersionRef::Draft,
        "head" | "newest" => return VersionRef::Head,
        "empty" => return VersionRef::Empty,
        "database" => return VersionRef::Database,
        _ => {}
    }
    let digits = text.trim_start_matches(['v', 'V']);
    if let Ok(number) = digits.parse::<u32>() {
        return VersionRef::Version(VersionId(number));
    }
    if text.to_ascii_lowercase().ends_with(".df") {
        return VersionRef::File(text.to_string());
    }
    VersionRef::Tag(text.to_string())
}
