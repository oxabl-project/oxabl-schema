//! The public functions that need no server: switches, version words, tokens, and the list of
//! tools.

use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use oxabl_schema_api::{VersionId, VersionRef};
use oxabl_schema_mcp::{DEVELOP_MAX, Develop, Permissions, token, version_ref};
use serde_json::{Value, json};

use crate::common::{ALL, Must, NONE, TOKEN, shop};

#[test]
fn switches_are_read_from_a_list_and_written_back() {
    let only = |set: fn(&mut Permissions)| {
        let mut permissions = NONE;
        set(&mut permissions);
        permissions
    };
    assert_eq!(Permissions::parse(""), Ok(NONE));
    assert_eq!(Permissions::parse("read"), Ok(NONE));
    assert_eq!(Permissions::parse("edit"), Ok(only(|p| p.edit = true)));
    assert_eq!(
        Permissions::parse("database"),
        Ok(only(|p| p.database = true))
    );
    assert_eq!(Permissions::parse("rows"), Ok(only(|p| p.rows = true)));
    assert_eq!(
        Permissions::parse("programs"),
        Ok(only(|p| p.programs = true))
    );
    assert_eq!(
        Permissions::parse("edit, database ,rows,,programs"),
        Ok(ALL)
    );
    assert_eq!(
        Permissions::parse("read,edit,edit"),
        Ok(only(|p| p.edit = true))
    );
    assert_eq!(
        Permissions::parse("edit,write"),
        Err("write is not a switch. Use edit, database, rows or programs.".to_string())
    );
    assert!(Permissions::parse("Edit").is_err());
    assert_eq!(NONE.to_string(), "read");
    assert_eq!(ALL.to_string(), "read,edit,database,rows,programs");
    let database_rows = only(|p| {
        p.database = true;
        p.rows = true;
    });
    assert_eq!(database_rows.to_string(), "read,database,rows");
    assert_eq!(only(|p| p.edit = true).to_string(), "read,edit");
    assert_eq!(Permissions::default(), NONE);
    for text in ["", "edit", "database,rows", "edit,database,rows,programs"] {
        let permissions = Permissions::parse(text).must("switches");
        assert_eq!(
            Permissions::parse(&permissions.to_string()),
            Ok(permissions)
        );
    }
}

#[test]
fn a_version_is_read_as_a_person_or_a_model_writes_it() {
    let number = |number: u32| VersionRef::Version(VersionId(number));
    for (text, wanted) in [
        ("draft", VersionRef::Draft),
        ("Draft", VersionRef::Draft),
        (" working copy ", VersionRef::Draft),
        ("head", VersionRef::Head),
        ("NEWEST", VersionRef::Head),
        ("empty", VersionRef::Empty),
        ("database", VersionRef::Database),
        ("3", number(3)),
        ("v3", number(3)),
        ("V12", number(12)),
        ("0", number(0)),
        ("file:/tmp/a.df", VersionRef::File("/tmp/a.df".into())),
        ("a.df", VersionRef::File("a.df".into())),
        ("A.DF", VersionRef::File("A.DF".into())),
        ("tag:release-1", VersionRef::Tag("release-1".into())),
        ("release-1", VersionRef::Tag("release-1".into())),
        ("v1.2", VersionRef::Tag("v1.2".into())),
        ("99999999999", VersionRef::Tag("99999999999".into())),
    ] {
        assert_eq!(version_ref(text), wanted, "{text:?}");
    }
}

fn folder(name: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("token-{name}"));
    std::fs::remove_dir_all(&path).ok();
    std::fs::create_dir_all(&path).must("a folder");
    path
}

#[test]
fn a_token_is_64_hexadecimal_characters_and_never_the_same_twice() {
    let first = token::generate().must("a token");
    let second = token::generate().must("a token");
    assert_ne!(first, second);
    for token in [&first, &second] {
        assert_eq!(token.len(), 64);
        assert_eq!(token.len(), token::TOKEN_CHARS);
        assert!(token::is_valid(token));
        assert!(
            token
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        );
    }
    assert!(token::is_valid(TOKEN));
    assert!(token::is_valid(&TOKEN.to_uppercase()));
    assert!(!token::is_valid(""));
    assert!(!token::is_valid(&TOKEN[..63]));
    assert!(!token::is_valid(&format!("{TOKEN}0")));
    assert!(!token::is_valid(&format!("{}g", &TOKEN[..63])));
}

#[test]
fn a_token_is_kept_in_a_file_that_only_the_person_reads() {
    let folder = folder("keep");
    let file = folder.join("nested").join("mcp-token");
    let first = token::load_or_create(&file).must("a new token");
    assert!(token::is_valid(&first));
    assert_eq!(std::fs::read_to_string(&file).must("the file"), first);
    assert_eq!(token::load_or_create(&file).must("the same token"), first);
    std::fs::write(&file, format!("  {first}\n")).must("spaces around");
    assert_eq!(
        token::load_or_create(&file).must("the same token"),
        first,
        "spaces do not count"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&file)
            .must("metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    let second = token::renew(&file).must("a new token");
    assert_ne!(second, first);
    assert_eq!(std::fs::read_to_string(&file).must("the file"), second);
    assert!(!folder.join("nested").join("mcp-token.new").exists());
    std::fs::write(folder.join("nested").join("mcp-token.new"), "left over")
        .must("a left-over file");
    let third = token::renew(&file).must("a new token");
    assert_ne!(third, second);
    assert!(!folder.join("nested").join("mcp-token.new").exists());

    std::fs::write(&file, "not a token").must("a bad file");
    let fresh = token::load_or_create(&file).must("a new token for a bad file");
    assert!(token::is_valid(&fresh));
    assert_eq!(std::fs::read_to_string(&file).must("the file"), fresh);
    std::fs::write(&file, format!("{first}{}", "0".repeat(2000))).must("a long file");
    assert_ne!(token::load_or_create(&file).must("a new token"), first);
    std::fs::write(&file, "").must("an empty file");
    assert!(token::is_valid(
        &token::load_or_create(&file).must("a new token")
    ));

    let bare = PathBuf::from("bare-token-file");
    let in_current_folder = token::renew(&folder.join(&bare)).must("a token");
    assert!(token::is_valid(&in_current_folder));
    let blocked = folder.join("blocked");
    std::fs::write(&blocked, "a file, not a folder").must("a file");
    assert!(token::load_or_create(&blocked.join("mcp-token")).is_err());
    assert!(token::renew(&blocked.join("mcp-token")).is_err());
}

const PROBE: &str = "OXS_PROBE_TOKEN_PATH";

#[test]
fn token_path_probe() {
    if std::env::var_os(PROBE).is_none() {
        return;
    }
    match token::default_path() {
        Some(path) => println!("PATH={}", path.display()),
        None => println!("PATH=none"),
    }
}

fn default_path_with(vars: &[(&str, &str)]) -> String {
    let exe = std::env::current_exe().must("the test program");
    let mut command = Command::new(exe);
    command
        .args(["unit::token_path_probe", "--exact", "--nocapture"])
        .env(PROBE, "1")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("HOME")
        .env_remove("APPDATA");
    for (name, value) in vars {
        command.env(name, value);
    }
    let output = command.output().must("the probe runs");
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    let line = text
        .lines()
        .find_map(|line| line.split_once("PATH="))
        .must("a path line")
        .1;
    line.to_string()
}

#[test]
#[cfg(unix)]
fn the_token_file_is_in_the_configuration_folder() {
    let both = default_path_with(&[("XDG_CONFIG_HOME", "/xdg"), ("HOME", "/home/x")]);
    assert_eq!(both, "/xdg/oxabl-schema/mcp-token");
    let home = default_path_with(&[("HOME", "/home/x")]);
    assert_eq!(home, "/home/x/.config/oxabl-schema/mcp-token");
    let empty = default_path_with(&[("XDG_CONFIG_HOME", ""), ("HOME", "/home/x")]);
    assert_eq!(empty, "/home/x/.config/oxabl-schema/mcp-token");
    assert_eq!(default_path_with(&[]), "none");
    assert_eq!(default_path_with(&[("HOME", "")]), "none");
}

const EDIT_TOOLS: [&str; 17] = [
    "export_report",
    "edit_schema",
    "undo",
    "redo",
    "discard",
    "discard_change",
    "commit_version",
    "tag_version",
    "restore_version",
    "import_df",
    "export_df",
    "save_migration",
    "export_plan",
    "export_migration",
    "fix_finding",
    "open_project",
    "create_project",
];
const READ_TOOLS: [&str; 21] = [
    "project",
    "schema_summary",
    "table",
    "find",
    "relations",
    "versions",
    "compare",
    "plan_migration",
    "migration",
    "object_history",
    "applied_migrations",
    "findings",
    "forecasts",
    "history",
    "connection_state",
    "store_stats",
    "guide",
    "connections",
    "rows",
    "search_rows",
    "last_abl_run",
];
const DESTRUCTIVE_TOOLS: [&str; 12] = [
    "export_report",
    "end_apply",
    "edit_schema",
    "discard",
    "restore_version",
    "import_df",
    "export_df",
    "export_plan",
    "export_migration",
    "import_database",
    "apply_migration",
    "run_abl",
];
const DATABASE_TOOLS: [&str; 8] = [
    "connections",
    "connect",
    "disconnect",
    "measure",
    "simulate_migration",
    "apply_migration",
    "run_abl",
    "last_abl_run",
];

fn tools_of(rig: &crate::common::Rig) -> Vec<Value> {
    let listed = rig.message("tools/list", &json!({}))["result"]["tools"].clone();
    listed.as_array().must("tools").clone()
}

fn switch_words(name: &str) -> &'static str {
    if EDIT_TOOLS.contains(&name) {
        " Needs the edit switch."
    } else if ["import_database", "end_apply"].contains(&name) {
        " Needs the edit and database switches."
    } else if ["rows", "search_rows"].contains(&name) {
        " Needs the rows switch."
    } else if ["run_abl", "last_abl_run"].contains(&name) {
        " Needs the database and programs switches."
    } else if DATABASE_TOOLS.contains(&name) {
        " Needs the database switch."
    } else {
        ""
    }
}

#[test]
fn a_tool_that_only_reads_says_so_and_the_others_say_how_far_they_reach() {
    let tools = tools_of(&shop(NONE));
    assert_eq!(tools.len(), 46);
    let read_only: Vec<&str> = tools
        .iter()
        .filter(|tool| tool["annotations"]["readOnlyHint"] == true)
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    assert_eq!(read_only.len(), READ_TOOLS.len());
    for tool in &tools {
        let name = tool["name"].as_str().must("a name");
        let annotations = &tool["annotations"];
        assert_eq!(annotations["openWorldHint"], false, "{name}");
        if READ_TOOLS.contains(&name) {
            assert_eq!(annotations["readOnlyHint"], true, "{name}");
            assert!(annotations.get("destructiveHint").is_none(), "{name}");
            assert!(annotations.get("idempotentHint").is_none(), "{name}");
        } else {
            assert_eq!(annotations["readOnlyHint"], false, "{name}");
            assert_eq!(annotations["idempotentHint"], false, "{name}");
            assert_eq!(
                annotations["destructiveHint"],
                DESTRUCTIVE_TOOLS.contains(&name),
                "{name}"
            );
        }
    }
}

#[test]
fn a_description_names_the_switch_that_the_tool_needs() {
    for tool in &tools_of(&shop(NONE)) {
        let name = tool["name"].as_str().must("a name");
        let description = tool["description"].as_str().must("a description");
        let words = switch_words(name);
        assert!(description.ends_with('.'), "{name}: {description}");
        assert!(description.ends_with(words), "{name}: {description}");
        assert_eq!(
            description.contains("Needs the"),
            !words.is_empty(),
            "{name}"
        );
        assert!(tool["annotations"]["title"].as_str().must("a title").len() > 2);
        assert_eq!(tool["title"], tool["annotations"]["title"]);
    }
}

#[test]
fn every_argument_is_described_and_the_required_ones_exist() {
    let tools = tools_of(&shop(NONE));
    for tool in &tools {
        let name = tool["name"].as_str().must("a name");
        let schema = &tool["inputSchema"];
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["additionalProperties"], false);
        let properties = schema["properties"].as_object().must("properties");
        for required in schema["required"].as_array().must("required") {
            assert!(
                properties.contains_key(required.as_str().must("a name")),
                "{name}"
            );
        }
        for (key, property) in properties {
            assert!(
                property["description"].as_str().must("a description").len() > 5,
                "{name}.{key}"
            );
        }
    }
    let required = |name: &str| {
        let tool = tools.iter().find(|tool| tool["name"] == name).must(name);
        tool["inputSchema"]["required"].clone()
    };
    assert_eq!(required("schema_summary"), json!([]));
    assert_eq!(required("table"), json!([]));
    assert_eq!(required("find"), json!(["text"]));
    assert_eq!(required("apply_migration"), json!(["version", "confirm"]));
    assert_eq!(required("rows"), json!(["table"]));
    let guide = tools
        .iter()
        .find(|tool| tool["name"] == "guide")
        .must("guide");
    assert_eq!(
        guide["inputSchema"]["properties"]
            .as_object()
            .must("properties")
            .len(),
        2
    );
}

fn property(tools: &[Value], tool: &str, name: &str) -> Value {
    let tool = tools
        .iter()
        .find(|candidate| candidate["name"] == tool)
        .must(tool);
    tool["inputSchema"]["properties"][name].clone()
}

#[test]
fn simple_arguments_have_a_type_a_client_can_check() {
    let tools = tools_of(&shop(NONE));
    let property = |tool: &str, name: &str| property(&tools, tool, name);
    assert_eq!(property("find", "limit")["type"], "integer");
    assert_eq!(property("find", "limit")["minimum"], 0);
    assert_eq!(property("migration", "version")["type"], "integer");
    assert_eq!(property("migration", "version")["minimum"], 1);
    assert_eq!(
        property("schema_summary", "version")["type"],
        json!(["string", "integer"])
    );
    assert_eq!(property("table", "include_df")["type"], "boolean");
    assert_eq!(property("table", "names")["items"]["type"], "string");
    assert_eq!(
        property("findings", "level")["enum"],
        json!(["hint", "warning", "problem"])
    );
    assert_eq!(
        property("rows", "direction")["enum"],
        json!(["next", "previous"])
    );
    assert_eq!(property("rows", "fields")["type"], "array");
    let filters = property("rows", "filters");
    assert_eq!(filters["maxItems"], 8);
    assert_eq!(filters["items"]["required"], json!(["field"]));
    let ops = json!(["equals", "begins", "contains", "greater", "less", "unknown"]);
    assert_eq!(filters["items"]["properties"]["op"]["enum"], ops);
}

#[test]
fn objects_edits_and_scripts_are_described_in_full() {
    let tools = tools_of(&shop(NONE));
    let property = |tool: &str, name: &str| property(&tools, tool, name);
    assert_eq!(
        property("compare", "renames")["items"]["required"],
        json!(["object", "new_name"])
    );
    let object = property("discard_change", "object");
    assert_eq!(object["required"], json!(["kind", "name"]));
    let kinds = json!(["table", "field", "index", "sequence"]);
    assert_eq!(object["properties"]["kind"]["enum"], kinds);
    let edits = property("edit_schema", "edits");
    assert_eq!(edits["minItems"], 1);
    let variants = edits["items"]["oneOf"].as_array().must("variants");
    let kinds: Vec<&Value> = variants
        .iter()
        .map(|variant| &variant["properties"]["edit"]["const"])
        .collect();
    assert_eq!(
        kinds,
        [
            "add", "remove", "rename", "set", "unset", "replace", "set_type"
        ]
    );
    for variant in variants {
        assert_eq!(variant["additionalProperties"], false);
        assert_eq!(variant["required"][0], "edit");
        assert!(variant["description"].as_str().must("a description").len() > 10);
    }
    let scripts = property("save_migration", "scripts");
    assert_eq!(
        scripts["items"]["required"],
        json!(["name", "phase", "abl"])
    );
    let phases = json!(["before", "during", "after"]);
    assert_eq!(scripts["items"]["properties"]["phase"]["enum"], phases);
}

#[test]
fn windows_paths_are_placed_on_their_text_alone() {
    use oxabl_schema_mcp::{Flavor, Problem, text_path};
    let windows = |text: &str| text_path(text, None, Flavor::Windows);
    let place = |text: &str| windows(text).map(|path| path.text());
    assert_eq!(place(r"C:\Users\me\a.df"), Ok(r"C:\Users\me\a.df".into()));
    assert_eq!(
        place("c:/Users/me/../you/./b.df"),
        Ok(r"C:\Users\you\b.df".into())
    );
    assert_eq!(place(r"\\host\share\x.df"), Ok(r"\\host\share\x.df".into()));
    assert_eq!(place("//host/share/x.df"), Ok(r"\\host\share\x.df".into()));
    assert_eq!(
        place(r"\\?\UNC\host\share\x.df"),
        Ok(r"\\host\share\x.df".into())
    );
    assert_eq!(place(r"\\?\C:\x.df"), Ok(r"\\?\C:\x.df".into()));
    assert_eq!(place(r"\\.\pipe\x"), Ok(r"\\.\pipe\x".into()));
    assert_eq!(place(r"C:x.df"), Err(Problem::NoDrive));
    assert_eq!(
        place(r"1:\x.df"),
        Err(Problem::NoBase),
        "a drive is a letter"
    );
    assert_eq!(place("C:"), Err(Problem::NoDrive));
    assert_eq!(place(r"\x.df"), Err(Problem::NoDrive));
    assert_eq!(place(r"\\host"), Err(Problem::NoShare));
    assert_eq!(place(r"\\host\"), Err(Problem::NoShare));
    assert_eq!(place(r"\\?\"), Err(Problem::NoShare));
    assert_eq!(place(r"C:\..\x.df"), Err(Problem::AboveRoot));
    assert_eq!(place(r"C:\a\x.df:stream"), Err(Problem::Colon));
    assert_eq!(place(r"C:\a\x.df."), Err(Problem::Trailing));
    assert_eq!(place(r"C:\a\x.df "), Err(Problem::Trailing));
    assert_eq!(place(r"C:\a\... \x.df"), Err(Problem::Trailing));
    assert_eq!(place("a.df"), Err(Problem::NoBase));
}

#[test]
fn a_windows_path_is_inside_a_folder_by_its_drive_or_share_and_its_names() {
    use oxabl_schema_mcp::{Flavor, Problem, Root, text_path};
    let windows = |text: &str| text_path(text, None, Flavor::Windows);
    let folder = windows(r"C:\Work\Schemas").must("a folder");
    let below = |text: &str| {
        let path = text_path(text, Some(&folder), Flavor::Windows).must("a path");
        path.below(&folder).map(<[String]>::to_vec)
    };
    assert_eq!(below("a.df"), Some(vec!["a.df".to_string()]));
    assert_eq!(
        below(r"c:\work\SCHEMAS\b\a.df"),
        Some(vec!["b".into(), "a.df".into()])
    );
    assert_eq!(below(r"..\Other\a.df"), None);
    assert_eq!(below(r"\\host\share\a.df"), None);
    assert_eq!(below(r"D:\Work\Schemas\a.df"), None);
    assert_eq!(below(r"C:\Work\SchemasX\a.df"), None);
    let share = windows(r"\\Host\Share\team").must("a share");
    let on_share = windows(r"\\?\UNC\host\share\TEAM\a.df").must("a path");
    assert_eq!(on_share.below(&share), Some(&["a.df".to_string()][..]));
    let other_share = windows(r"\\host\other\team\a.df").must("a path");
    assert_eq!(
        other_share.below(&share),
        None,
        "the share is part of the root"
    );
    let other_server = windows(r"\\elsewhere\share\team\a.df").must("a path");
    assert_eq!(other_server.below(&share), None);
    assert_eq!(
        share.root,
        Root::Share {
            server: "Host".into(),
            share: "Share".into()
        }
    );
    let unix = text_path("/Work/Schemas/a.df", None, Flavor::Unix).must("a path");
    assert_eq!(unix.below(&folder), None);
    let unix_folder = text_path("/work/schemas", None, Flavor::Unix).must("a folder");
    assert_eq!(unix.below(&unix_folder), None, "Unix names keep their case");
    assert_eq!(
        text_path(r"\\host\share\x.df", None, Flavor::Unix).map(|path| path.text()),
        Err(Problem::NoBase)
    );
    assert_eq!(
        text_path("//host/share/x.df", None, Flavor::Unix).map(|path| path.text()),
        Ok("/host/share/x.df".into())
    );
}

#[test]
fn a_full_list_of_develop_connections_takes_no_more_names() {
    let name = |number: usize| format!("develop{number}");
    let develop = Develop::default();
    for _ in 0..DEVELOP_MAX {
        develop.allow(&name(0));
    }
    let names: Vec<String> = (1..DEVELOP_MAX).map(name).collect();
    for name in &names {
        develop.allow(name);
    }
    assert!(
        names.iter().all(|name| develop.allows(name)),
        "a name given again takes no place"
    );
    develop.allow(&name(DEVELOP_MAX));
    assert!(!develop.allows(&name(DEVELOP_MAX)));
    assert!(develop.allows(&name(0)));
}

#[test]
fn a_server_writes_the_address_that_a_bridge_reads() {
    let mut rig = shop(NONE);
    let file = rig.folder.join("mcp-address");
    rig.server.publish_address(file.clone()).must("the address");
    assert_eq!(token::read_address(&file), Some(rig.server.url()));
}

#[test]
fn a_second_server_leaves_the_address_of_the_first_and_takes_over_when_it_ends() {
    let mut first = shop(NONE);
    let mut second = shop(NONE);
    let file = second.folder.join("mcp-address");
    let gone = TcpListener::bind("127.0.0.1:0").must("a port");
    let stale = format!("http://{}/mcp", gone.local_addr().must("an address"));
    drop(gone);
    std::fs::write(&file, stale).must("the address of a server that crashed");
    first.server.publish_address(file.clone()).must("the file");
    assert_eq!(token::read_address(&file), Some(first.server.url()));
    second.server.publish_address(file.clone()).must("the file");
    assert_eq!(token::read_address(&file), Some(first.server.url()));
    drop(first);
    let deadline = Instant::now() + Duration::from_secs(20);
    while token::read_address(&file) != Some(second.server.url()) {
        assert!(Instant::now() < deadline, "nobody can find the second one");
        std::thread::sleep(Duration::from_millis(50));
    }
}
