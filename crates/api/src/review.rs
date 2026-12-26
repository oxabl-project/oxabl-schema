use serde::{Deserialize, Serialize};

use crate::{ObjectName, RenameHint, VersionId, VersionRef};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingLevel {
    Hint,
    Warning,
    Problem,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    /// A stable code, such as `IX002`.
    pub code: String,
    pub level: FindingLevel,
    pub object: Option<ObjectName>,
    pub title: String,
    pub advice: String,
    /// Whether the finding comes from measurements of the database.
    pub measured: bool,
    /// Edits that resolve the finding.
    pub fix: Vec<crate::Edit>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskLevel {
    Safe,
    Caution,
    DataLoss,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Risk {
    /// A stable code, such as `MG003`.
    pub code: String,
    pub level: RiskLevel,
    pub object: ObjectName,
    pub title: String,
    pub online: bool,
    pub recompile: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SectionKind {
    PreDeploy,
    Trigger,
    PostDeploy,
    Offline,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationSection {
    pub kind: SectionKind,
    pub df: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScriptPhase {
    /// On the old schema, ahead of any load: exports and checks.
    Before,
    /// After the pre-deploy section, ahead of the post-deploy section: copies
    /// and fills of new fields.
    During,
    /// After every other step.
    After,
}

/// What one step of a migration does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum StepAction {
    Load {
        section: SectionKind,
    },
    /// Runs the script of this name.
    Script {
        name: String,
    },
    /// Builds an index that a section added inactive.
    ActivateIndex {
        table: String,
        index: String,
    },
    /// Moves a table, or an index when `index` is set, to another area.
    Move {
        table: String,
        index: Option<String>,
        area: String,
    },
    /// Something that no tool of the app can do. The text says what.
    ForPerson {
        text: String,
    },
}

/// One step of a migration, in the order of [`Migration::steps`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationStep {
    pub name: String,
    pub action: StepAction,
}

/// An ABL program that moves or fills data around a schema change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationScript {
    pub name: String,
    pub phase: ScriptPhase,
    pub abl: String,
    /// Whether the app wrote the script and no person changed it.
    pub generated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Migration {
    pub from: VersionRef,
    pub to: VersionRef,
    pub renames: Vec<RenameHint>,
    /// The whole delta, in an order that loads.
    pub up: String,
    /// The reverse delta. It does not bring data back.
    pub down: Option<String>,
    pub sections: Vec<MigrationSection>,
    pub scripts: Vec<MigrationScript>,
    pub risks: Vec<Risk>,
    /// Changes that no `.df` directive can make.
    pub blockers: Vec<String>,
    /// Every step in the order that it runs. The app, the files of a bundle
    /// and every client follow this order.
    #[serde(default)]
    pub steps: Vec<MigrationStep>,
    /// Names this plan. Simulate and Apply take it, and refuse to run another plan.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimulationStep {
    pub name: String,
    pub passed: bool,
    pub elapsed_ms: u64,
    pub message: Option<String>,
    /// The version whose migration the step belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<VersionId>,
    /// What a person does for a step that the app cannot run where it is,
    /// such as the exact `proutil` line. Apply again when it is done: the app
    /// reads the database, sees the step done, and goes on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub todo: Option<String>,
}

/// How a refusal of Simulate begins when it waits for a person to let the
/// scripts that the app did not write run.
pub const ASK_RUN_SCRIPTS: &str = "Simulate runs scripts that the app did not write";

/// How a refusal of Apply ends when it waits for a person to say whether a
/// script that started before the app stopped ran.
pub const ASK_SCRIPT_RAN: &str = "say whether it ran";

/// A migration that ran in a database made for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Simulation {
    pub passed: bool,
    pub steps: Vec<SimulationStep>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForecastPoint {
    pub at_ms: i64,
    pub value: u64,
}

/// A measured series and when it meets its limit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Forecast {
    pub title: String,
    pub object: Option<ObjectName>,
    pub measured: Vec<ForecastPoint>,
    pub limit: Option<u64>,
    pub limit_at_ms: Option<i64>,
}

/// What a migration did to the database of one saved connection.
///
/// The app writes it as each step ends, so a migration that stopped in the
/// middle shows where.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedMigration {
    pub connection: String,
    /// The version that the database was at before. `None` for an empty one.
    pub from: Option<VersionId>,
    pub to: VersionId,
    /// Milliseconds since 1970 in UTC.
    pub started_ms: i64,
    pub updated_ms: i64,
    pub steps: Vec<SimulationStep>,
    /// Whether every step passed.
    pub done: bool,
    /// The digest of the schema that the database had when the migration was done.
    pub schema_digest: Option<String>,
}
