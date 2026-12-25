//! The resources and the prompts of the server.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use oxabl_schema_api::{Command, Reply, VersionRef};
use serde_json::{Value, json};

use crate::protocol::{self, Call, RpcError};
use crate::token;

/// The most bytes of the `.df` text of a resource.
pub const RESOURCE_BYTES_MAX: u64 = 16 * 1024 * 1024;

const GUIDE: &str = "oxabl-schema://guide/";
const PROJECT: &str = "oxabl-schema://project";
const DRAFT_DF: &str = "oxabl-schema://schema/draft.df";
const HEAD_DF: &str = "oxabl-schema://schema/head.df";

struct Prompt {
    name: &'static str,
    title: &'static str,
    description: &'static str,
    argument: Option<(&'static str, &'static str)>,
    text: &'static str,
}

const PROMPTS: [Prompt; 7] = [
    Prompt {
        name: "review_schema",
        title: "Review the design of this schema",
        description: "Review the tables, keys, relations and names of the working copy.",
        argument: None,
        text: "Review the design of the schema of the open project. Start with schema_summary, \
               relations, and findings with codes IX, FD, NM and SQ. Read the tables that \
               matter with table, several names at once. Report, most important first: tables \
               without a natural or unique key, joins with no index behind them, fields that \
               repeat or hold two things, integer keys that may run out, and names, labels and \
               descriptions that mislead. Give the edit that fixes each. Change nothing.",
    },
    Prompt {
        name: "review_storage_areas",
        title: "Review the storage areas",
        description: "Check where tables, indexes and large objects are kept, and what fills up.",
        argument: None,
        text: "Review the storage areas of the schema. Read findings with codes AR and US, and \
               forecasts. If a database was measured, read history: the areas with their \
               blocks, records per block and cluster size, and the record count of each table. \
               Say which tables and indexes should move to an area of their own, which areas \
               fill up and when, and which areas have records per block or cluster sizes that \
               do not fit their tables. A move is a migration that needs the database offline; \
               say so. Change nothing.",
    },
    Prompt {
        name: "review_security",
        title: "Review the security of this schema",
        description: "Find fields that hold secrets or personal data, and risky settings.",
        argument: None,
        text: "Review the security of the schema. Read findings with code SC, and the tables \
               with fields that may hold passwords, card numbers, personal data or free text. \
               Check connection_state: a Develop connection lets the app change the database. \
               Report what should be hashed, encrypted, hidden from SQL or kept out of logs \
               and dumps, and what an assistant should not read. Read no rows. Change nothing.",
    },
    Prompt {
        name: "check_migration_safety",
        title: "Check a migration before it runs",
        description: "Check the risks, blockers and scripts of a migration, and how to run it.",
        argument: Some((
            "version",
            "The version that the migration leads to. Default: draft.",
        )),
        text: "Check the migration to version {version}. Plan it with plan_migration, or read \
               the saved one with migration. List each risk with its code and what it means: \
               data loss, an offline step, a recompile. Say whether every blocker has a way \
               around it, whether each data script is safe to run twice and on many rows, and \
               whether the migration was simulated (applied_migrations, simulate_migration). \
               End with the order to run it in and the backup to take first. Change nothing.",
    },
    Prompt {
        name: "find_performance_problems",
        title: "Find performance problems",
        description: "Find indexes and tables that slow the database, from the schema and its use.",
        argument: None,
        text: "Find performance problems of the schema. Read findings with codes IX and US, and \
               forecasts. If a database was measured, read history: compare the newest \
               measurement with an older one to get reads and writes per second for each table \
               and index, and look at lock waits, long transactions and buffer hits. Look for \
               tables without a good unique index, joins without an index, indexes that nothing \
               reads, indexes that repeat others, tables read far more than written, and areas \
               that grow toward their limit. Say what to change, what it costs, and how sure \
               you are. Change nothing.",
    },
    Prompt {
        name: "write_migration_scripts",
        title: "Write the data scripts for this migration",
        description: "Write the ABL scripts that move data for a migration.",
        argument: Some((
            "version",
            "The version that the migration leads to. Default: draft.",
        )),
        text: "Plan the migration to version {version} with plan_migration. For each change that \
               needs data moved or filled (a new mandatory field, a changed type, a split or \
               joined table), write an ABL script. Pick its phase from the steps of the plan: \
               before scripts run on the old schema ahead of any load (exports, checks), during \
               scripts after the pre-deploy section with the new fields there (copies, fills), \
               after scripts on the new schema after every step. Keep each script small and \
               safe to run twice. Show the steps, the scripts and the risks; save them with \
               save_migration only when I agree.",
    },
    Prompt {
        name: "explain_changes",
        title: "Explain what changed",
        description: "Explain the changes between two versions in plain words.",
        argument: Some(("from", "The version to compare from. Default: head.")),
        text: "Compare version {from} with the working copy using compare. Explain what changed \
               and why it matters for the programs that use the database: which changes can \
               lose data, which need a recompile, and which need the database offline.",
    },
];

pub fn resources() -> Value {
    let mut list = vec![
        json!({
            "uri": PROJECT,
            "name": "project",
            "title": "Open project",
            "description": "The open project, its newest version and its changes.",
            "mimeType": "application/json",
        }),
        json!({
            "uri": DRAFT_DF,
            "name": "draft.df",
            "title": "Working copy as .df",
            "description": "The schema of the working copy as a .df file.",
            "mimeType": "text/plain",
        }),
        json!({
            "uri": HEAD_DF,
            "name": "head.df",
            "title": "Newest version as .df",
            "description": "The schema of the newest version as a .df file.",
            "mimeType": "text/plain",
        }),
    ];
    list.extend(oxabl_schema_docs::pages().iter().map(|page| {
        json!({
            "uri": format!("{GUIDE}{}", page.slug),
            "name": page.slug,
            "title": page.title,
            "description": page.summary,
            "mimeType": "text/markdown",
        })
    }));
    json!({ "resources": list })
}

pub fn read(call: &Call<'_>, params: &Value) -> Result<Option<Value>, RpcError> {
    let uri = params
        .get("uri")
        .and_then(Value::as_str)
        .ok_or_else(|| RpcError::invalid_params("resources/read needs a uri."))?;
    let content = |mime: &str, text: String| {
        Some(json!({ "contents": [{ "uri": uri, "mimeType": mime, "text": text }] }))
    };
    if let Some(slug) = uri.strip_prefix(GUIDE) {
        let page = oxabl_schema_docs::page(slug).ok_or_else(|| not_found(uri))?;
        return Ok(content(
            "text/markdown",
            format!("# {}\n\n{}", page.title, page.body),
        ));
    }
    let version = match uri {
        PROJECT => {
            let Some(answer) = protocol::run(call, Command::Project) else {
                return Ok(None);
            };
            let project = match answer.map_err(|failure| failure_error(&failure))? {
                Reply::Project(project) => project,
                _ => None,
            };
            let text = serde_json::to_string_pretty(&project).unwrap_or_default();
            return Ok(content("application/json", text));
        }
        DRAFT_DF => VersionRef::Draft,
        HEAD_DF => VersionRef::Head,
        _ => return Err(not_found(uri)),
    };
    let Some(text) = export(call, version)? else {
        return Ok(None);
    };
    Ok(content("text/plain", text))
}

pub fn prompts() -> Value {
    let list: Vec<Value> = PROMPTS
        .iter()
        .map(|prompt| {
            let arguments: Vec<Value> = prompt
                .argument
                .iter()
                .map(|(name, description)| {
                    json!({ "name": name, "description": description, "required": false })
                })
                .collect();
            json!({
                "name": prompt.name,
                "title": prompt.title,
                "description": prompt.description,
                "arguments": arguments,
            })
        })
        .collect();
    json!({ "prompts": list })
}

pub fn prompt(params: &Value) -> Result<Value, RpcError> {
    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
    let prompt = PROMPTS
        .iter()
        .find(|prompt| prompt.name == name)
        .ok_or_else(|| RpcError::invalid_params(format!("There is no prompt {name}.")))?;
    let mut text = prompt.text.to_string();
    if let Some((argument, _)) = prompt.argument {
        let given = params
            .pointer(&format!("/arguments/{argument}"))
            .and_then(Value::as_str)
            .filter(|given| !given.is_empty());
        let fallback = if argument == "from" { "head" } else { "draft" };
        text = text.replace(&format!("{{{argument}}}"), given.unwrap_or(fallback));
    }
    Ok(json!({
        "description": prompt.description,
        "messages": [{ "role": "user", "content": { "type": "text", "text": text } }],
    }))
}

fn not_found(uri: &str) -> RpcError {
    RpcError::invalid_params(format!("There is no resource {uri}."))
}

fn failure_error(failure: &oxabl_schema_api::Failure) -> RpcError {
    RpcError::new(200, -32603, failure.message.clone())
}

/// The `.df` text of a version, through a file in a private directory.
fn export(call: &Call<'_>, version: VersionRef) -> Result<Option<String>, RpcError> {
    let directory = private_directory().map_err(|error| internal(&error))?;
    let path = directory.join("schema.df");
    let command = Command::ExportDf {
        version,
        path: path.to_string_lossy().into_owned(),
    };
    let answer = protocol::run(call, command);
    let text = match answer {
        Some(Ok(_)) => read_bounded(&path).map(Some),
        Some(Err(failure)) => Err(failure_error(&failure)),
        None => Ok(None),
    };
    std::fs::remove_dir_all(&directory).ok();
    text
}

fn read_bounded(path: &Path) -> Result<String, RpcError> {
    let file = std::fs::File::open(path).map_err(|error| internal(&error))?;
    let mut text = String::new();
    file.take(RESOURCE_BYTES_MAX + 1)
        .read_to_string(&mut text)
        .map_err(|error| internal(&error))?;
    if text.len() as u64 > RESOURCE_BYTES_MAX {
        return Err(RpcError::new(
            200,
            -32603,
            "The schema is too large for a resource. Use export_df.",
        ));
    }
    Ok(text)
}

fn internal(error: &std::io::Error) -> RpcError {
    RpcError::new(200, -32603, error.to_string())
}

fn private_directory() -> std::io::Result<PathBuf> {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    let random = token::generate()?;
    let name = format!(
        "oxabl-schema-{}-{count}-{}",
        std::process::id(),
        &random[..16]
    );
    let path = std::env::temp_dir().join(name);
    create_private(&path)?;
    Ok(path)
}

#[cfg(unix)]
fn create_private(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().mode(0o700).create(path)
}

#[cfg(not(unix))]
fn create_private(path: &Path) -> std::io::Result<()> {
    std::fs::DirBuilder::new().create(path)
}
