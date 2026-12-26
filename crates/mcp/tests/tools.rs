//! Every command has a tool, and random calls of every tool over an engine in
//! memory answer within the bound.

use oxabl_schema_api::Command;
use oxabl_schema_engine::synthetic::{MemoryWorld, Rng, memory_parts, schema_df};
use oxabl_schema_engine::{Client, MemoryShelf};
use oxabl_schema_mcp::{
    ANSWER_BYTES_MAX, Endpoint, LEFT_OUT, Permissions, SHARED_TOOLS, ServerOptions, tool_names,
};
use serde_json::{Value, json};

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const CALLS: u64 = 600;
const WORDS: [&str; 16] = [
    "tab00001",
    "tab00002",
    "fld001",
    "fld002",
    "pk",
    "seq0",
    "draft",
    "head",
    "empty",
    "1",
    "2",
    "Customer",
    "",
    "?",
    "x(8)",
    "file:big.df",
];

/// The names of the commands, from the message of serde for an unknown one.
fn command_names() -> Vec<String> {
    let error = match serde_json::from_value::<Command>(json!({ "command": "no_such" })) {
        Ok(command) => panic!("{command:?} is not a command"),
        Err(error) => error.to_string(),
    };
    let list = error.split("expected one of ").nth(1).unwrap_or_default();
    list.split(", ")
        .map(|name| name.trim_matches(|c: char| c == '`' || c.is_whitespace()))
        .map(|name| name.split('`').next().unwrap_or_default().to_string())
        .collect()
}

#[test]
fn every_command_has_a_tool_or_is_left_out_on_purpose() {
    let names = command_names();
    assert!(names.len() > 30, "{names:?}");
    for left in LEFT_OUT {
        assert!(
            names.iter().any(|name| name == left),
            "{left} is not a command"
        );
    }
    let tools_with_a_command = tool_names().len() - 2;
    for shared in SHARED_TOOLS {
        assert!(
            names.iter().any(|name| name == shared),
            "{shared} is not a command"
        );
    }
    assert_eq!(
        names.len(),
        tools_with_a_command + LEFT_OUT.len() + SHARED_TOOLS.len(),
        "{names:?}"
    );
}

fn endpoint() -> Endpoint {
    let world = MemoryWorld::new();
    world.put("big.df", schema_df(1500, 4, 7).as_bytes());
    let shelf = MemoryShelf::new();
    let client = Client::start(memory_parts(&world, &shelf));
    let create = Command::CreateProject {
        path: "big.oxs".into(),
        df: Some("big.df".into()),
    };
    if let Err(failure) = client.call(create) {
        panic!("the project: {failure}");
    }
    let options = ServerOptions {
        port: 7431,
        token: TOKEN.into(),
        permissions: Permissions {
            edit: true,
            database: true,
            rows: true,
            programs: true,
        },
    };
    match Endpoint::new(client, options) {
        Ok(endpoint) => endpoint,
        Err(error) => panic!("the endpoint: {error}"),
    }
}

fn ask(endpoint: &Endpoint, method: &str, params: &Value) -> Value {
    let message = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    let Some(bytes) = endpoint.answer_json(message.to_string().as_bytes()) else {
        panic!("{method} gave no answer");
    };
    match serde_json::from_slice(&bytes) {
        Ok(answer) => answer,
        Err(error) => panic!("{method}: {error}"),
    }
}

fn pick<'a>(rng: &mut Rng, list: &'a [&'a str]) -> &'a str {
    let count = u64::try_from(list.len()).unwrap_or(1);
    list[usize::try_from(rng.below(count)).unwrap_or(0)]
}

fn random_object(rng: &mut Rng) -> Value {
    let kind = pick(rng, &["table", "field", "index", "sequence"]);
    json!({ "kind": kind, "table": pick(rng, &WORDS), "name": pick(rng, &WORDS) })
}

fn random_edit(rng: &mut Rng) -> Value {
    let object = random_object(rng);
    match rng.below(6) {
        0 => json!({ "edit": "set", "object": object,
            "attribute": { "keyword": pick(rng, &["LABEL", "FORMAT", "MANDATORY", "INITIAL"]),
                "value": pick(rng, &WORDS) } }),
        1 => json!({ "edit": "rename", "object": object, "new_name": pick(rng, &WORDS) }),
        2 => json!({ "edit": "remove", "object": object }),
        3 => json!({ "edit": "set_type", "object": object,
            "data_type": pick(rng, &["int64", "character", "decimal", "blob"]) }),
        4 => json!({ "edit": "add", "df": format!(
            "ADD TABLE \"{}\"\n  AREA \"Data\"\n", pick(rng, &WORDS)) }),
        _ => json!({ "edit": "unset", "object": object, "keyword": "LABEL" }),
    }
}

fn random_value(rng: &mut Rng, schema: &Value) -> Value {
    if schema["type"] == "array" {
        let count = rng.below(3) + 1;
        let items = &schema["items"];
        return (0..count).map(|_| random_value(rng, items)).collect();
    }
    if schema.get("oneOf").is_some() {
        return random_edit(rng);
    }
    if schema.pointer("/properties/kind").is_some() {
        return random_object(rng);
    }
    if schema.get("properties").is_some() {
        return json!({ "object": random_object(rng), "new_name": pick(rng, &WORDS),
            "name": "s", "phase": "after", "abl": "MESSAGE 1.", "generated": false });
    }
    match rng.below(4) {
        0 => json!(rng.below(5000)),
        1 => json!(pick(rng, &WORDS).repeat(usize::try_from(rng.below(3)).unwrap_or(1))),
        _ => json!(pick(rng, &WORDS)),
    }
}

fn random_arguments(rng: &mut Rng, tool: &Value) -> Value {
    let mut arguments = serde_json::Map::new();
    let Some(properties) = tool["inputSchema"]["properties"].as_object() else {
        return Value::Object(arguments);
    };
    for (name, schema) in properties {
        if rng.below(4) > 0 {
            arguments.insert(name.clone(), random_value(rng, schema));
        }
    }
    Value::Object(arguments)
}

#[test]
fn random_calls_of_every_tool_stay_within_the_bound() {
    let endpoint = endpoint();
    let listed = ask(&endpoint, "tools/list", &json!({}));
    let tools = listed["result"]["tools"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert_eq!(tools.len(), tool_names().len());
    let summary = ask(
        &endpoint,
        "tools/call",
        &json!({ "name": "schema_summary" }),
    );
    let page = &summary["result"]["structuredContent"]["page"];
    assert!(
        page["next_offset"].is_u64(),
        "1500 tables take more than one page: {summary}"
    );
    let mut rng = Rng::new(11);
    let mut errors = 0_u64;
    for _ in 0..CALLS {
        let count = u64::try_from(tools.len()).unwrap_or(1);
        let tool = &tools[usize::try_from(rng.below(count)).unwrap_or(0)];
        let arguments = random_arguments(&mut rng, tool);
        let params = json!({ "name": tool["name"], "arguments": arguments });
        let answer = ask(&endpoint, "tools/call", &params);
        let result = &answer["result"];
        assert!(result["isError"].is_boolean(), "{params}: {answer}");
        let structured = result["structuredContent"].to_string();
        assert!(
            structured.len() <= ANSWER_BYTES_MAX,
            "{params}: {} bytes",
            structured.len()
        );
        let text = result["content"][0]["text"].as_str().unwrap_or_default();
        assert!(text.len() <= ANSWER_BYTES_MAX, "{params}");
        errors += u64::from(result["isError"] == true);
    }
    assert!(errors < CALLS, "some calls work");
}

fn call_tool(endpoint: &Endpoint, name: &str, arguments: &Value) -> Value {
    let answer = ask(
        endpoint,
        "tools/call",
        &json!({ "name": name, "arguments": arguments }),
    );
    assert_eq!(answer["result"]["isError"], false, "{name}: {answer}");
    answer["result"]["structuredContent"].clone()
}

#[test]
fn a_saved_script_is_generated_only_when_the_app_wrote_its_text() {
    let cases = concat!(env!("CARGO_MANIFEST_DIR"), "/../migrate/tests/cases/");
    let read = |name: &str| match std::fs::read(format!("{cases}{name}")) {
        Ok(bytes) => bytes,
        Err(error) => panic!("{name}: {error}"),
    };
    let world = MemoryWorld::new();
    world.put("base.df", &read("base.df"));
    world.put("next.df", &read("type-change.df"));
    let shelf = MemoryShelf::new();
    let client = Client::start(memory_parts(&world, &shelf));
    let commands = [
        Command::CreateProject {
            path: "shop.oxs".into(),
            df: Some("base.df".into()),
        },
        Command::ImportDf {
            path: "next.df".into(),
            mode: oxabl_schema_api::ImportMode::Ask,
        },
        Command::Commit {
            message: "next".into(),
            tag: None,
        },
    ];
    for command in commands {
        if let Err(failure) = client.call(command) {
            panic!("{failure}");
        }
    }
    let options = ServerOptions {
        port: 7432,
        token: TOKEN.into(),
        permissions: Permissions {
            edit: true,
            database: false,
            rows: false,
            programs: false,
        },
    };
    let endpoint = match Endpoint::new(client, options) {
        Ok(endpoint) => endpoint,
        Err(error) => panic!("the endpoint: {error}"),
    };
    let scripts = |endpoint: &Endpoint| {
        let planned = call_tool(endpoint, "migration", &json!({ "version": 2 }));
        planned["result"]["scripts"].clone()
    };
    let mut script = scripts(&endpoint)[0].clone();
    assert_eq!(script["generated"], true, "{script}");
    let abl = script["abl"].as_str().unwrap_or_default().to_string();
    let mut edited = script.clone();
    edited["abl"] = json!(abl.replace("STRING(bWrite.Price)", "STRING(bWrite.Price * 2)"));
    let saved = json!({ "version": 2, "scripts": [edited] });
    call_tool(&endpoint, "save_migration", &saved);
    assert_eq!(scripts(&endpoint)[0]["generated"], false);
    script["generated"] = json!(false);
    call_tool(
        &endpoint,
        "save_migration",
        &json!({ "version": 2, "scripts": [script] }),
    );
    assert_eq!(scripts(&endpoint)[0]["generated"], true);
}
