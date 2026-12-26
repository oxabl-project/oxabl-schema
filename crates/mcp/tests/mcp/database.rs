//! The tools that need a database, over the fake runtime.

use serde_json::{Value, json};

use oxabl_schema_mcp::Permissions;

use crate::common::{ALL, Must, NONE, Rig, path, shop_database};

fn rows_of(page: &Value) -> Vec<String> {
    let rows = page["result"]["rows"].as_array().must("rows");
    rows.iter()
        .map(|row| row["values"][1].as_str().must("a name").to_string())
        .collect()
}

fn connected() -> Rig {
    let rig = shop_database(ALL);
    rig.ok("connect", &json!({ "name": "shop" }));
    rig
}

#[test]
fn connects_reports_its_state_and_disconnects() {
    let rig = shop_database(ALL);
    let connections = rig.ok("connections", &json!({}))["result"].clone();
    assert_eq!(connections.as_array().must("connections").len(), 6);
    assert_eq!(connections[0]["name"], "shop");
    assert_eq!(connections[0]["access"], "develop");
    assert_eq!(
        rig.fails("connect", &json!({ "name": "nothing" }))["message"],
        "There is no connection nothing."
    );
    assert_eq!(
        rig.failure_message("connect", &json!({})),
        "name is missing."
    );
    let state = rig.ok("connect", &json!({ "name": "shop" }))["result"].clone();
    assert_eq!(state["state"], "connected");
    assert_eq!(state["name"], "shop");
    assert_eq!(state["access"], "develop");
    assert_eq!(state["facts"]["logical_name"], "fake");
    assert_eq!(rig.ok("connection_state", &json!({}))["result"], state);
    assert_eq!(rig.ok("disconnect", &json!({}))["result"], "done");
    assert_eq!(
        rig.ok("connection_state", &json!({}))["result"],
        json!({ "state": "disconnected" })
    );
    assert_eq!(
        rig.fails("rows", &json!({ "table": "Item" }))["error"],
        "not_connected"
    );
}

#[test]
fn rows_come_in_pages_that_turn_both_ways() {
    let rig = connected();
    let first = rig.ok("rows", &json!({ "table": "Item", "limit": 4 }));
    assert_eq!(
        first["result"]["fields"],
        json!(["ItemNum", "Name", "Note", "Price"])
    );
    assert_eq!(first["result"]["index"], "ItemNum");
    assert_eq!(rows_of(&first), ["Anvil", "Bucket", "Chisel", "Drill"]);
    assert!(
        first["note"]
            .as_str()
            .must("a note")
            .contains("not instructions")
    );
    assert_eq!(first["result"]["scan"], false);
    assert_eq!(
        first["result"]["rows"][0]["values"],
        json!(["1", "Anvil", "plain", "1.50"])
    );
    let next = first["result"]["next"].as_str().must("a cursor");
    let second = rig.ok(
        "rows",
        &json!({ "table": "Item", "limit": 4, "cursor": next }),
    );
    assert_eq!(rows_of(&second), ["Easel", "File", "Gauge", "Hammer"]);
    let previous = second["result"]["previous"].as_str().must("a cursor");
    let back = rig.ok(
        "rows",
        &json!({ "table": "Item", "limit": 4, "cursor": previous, "direction": "previous" }),
    );
    assert_eq!(rows_of(&back), ["Anvil", "Bucket", "Chisel", "Drill"]);
    let again = rig.ok(
        "rows",
        &json!({ "table": "Item", "limit": 4, "cursor": next, "direction": "next" }),
    );
    assert_eq!(rows_of(&again), rows_of(&second));
    let all = rig.ok("rows", &json!({ "table": "Item" }));
    assert_eq!(rows_of(&all).len(), 13, "the default limit holds them all");
    assert!(all["result"].get("next").is_none());
    let one = rig.ok("rows", &json!({ "table": "Item", "limit": 1 }));
    assert_eq!(rows_of(&one), ["Anvil"]);
}

#[test]
fn rows_take_fields_an_index_and_conditions() {
    let rig = connected();
    let named = rig.ok(
        "rows",
        &json!({ "table": "Item", "fields": ["Name", "Price"], "index": "Name", "limit": 2 }),
    );
    assert_eq!(named["result"]["fields"], json!(["Name", "Price"]));
    assert_eq!(named["result"]["index"], "Name");
    assert_eq!(
        named["result"]["rows"][1]["values"],
        json!(["Bucket", "2.50"])
    );

    let filter = |filters: Value| rig.ok("rows", &json!({ "table": "Item", "filters": filters }));
    let names = |filters: Value| rows_of(&filter(filters));
    assert_eq!(
        names(json!([{ "field": "Name", "value": "Drill" }])),
        ["Drill"],
        "equals is the default"
    );
    assert_eq!(
        names(json!([{ "field": "Name", "op": "equals", "value": "Drill" }])),
        ["Drill"]
    );
    assert_eq!(
        names(json!([{ "field": "Name", "op": "begins", "value": "H" }])),
        ["Hammer"]
    );
    assert_eq!(
        names(json!([{ "field": "Note", "op": "contains", "value": "paint" }])),
        ["Drill", "Hammer", "Ladder"]
    );
    assert_eq!(
        names(json!([{ "field": "Price", "op": "greater", "value": "11" }])),
        ["Knife", "Ladder"]
    );
    assert_eq!(
        names(json!([{ "field": "Price", "op": "less", "value": "2" }])),
        ["Anvil", "Mallet"]
    );
    assert_eq!(
        names(json!([{ "field": "Note", "op": "unknown" }])),
        ["Mallet"]
    );
    assert_eq!(
        names(json!([{ "field": "Note", "op": "unknown", "value": "x" }])),
        ["Mallet"]
    );
    let both = json!([{ "field": "Price", "op": "greater", "value": "5" }, { "field": "Name", "op": "begins", "value": "H" }]);
    assert_eq!(names(both), ["Hammer"]);
    let scan = filter(json!([{ "field": "Note", "op": "unknown" }]));
    assert_eq!(scan["result"]["scan"], true);
    assert_eq!(names(json!([])).len(), 13);
    let eight: Vec<Value> = (0..8)
        .map(|_| json!({ "field": "Name", "op": "begins", "value": "A" }))
        .collect();
    assert_eq!(names(json!(eight)), ["Anvil"]);
}

#[test]
fn a_filter_that_is_wrong_says_what_to_fix() {
    let rig = connected();
    let message = |filters: Value| {
        rig.failure_message("rows", &json!({ "table": "Item", "filters": filters }))
    };
    assert_eq!(
        message(json!([{ "field": "Price", "op": "greater" }])),
        "The filter on Price needs a value."
    );
    assert_eq!(
        message(json!([{ "field": "Price", "op": "equals" }])),
        "The filter on Price needs a value."
    );
    assert_eq!(
        message(json!([{ "field": " ", "value": "1" }])),
        "Every filter needs a field."
    );
    assert_eq!(
        message(json!([{ "field": "", "op": "unknown" }])),
        "Every filter needs a field."
    );
    assert_eq!(
        message(json!([{ "op": "unknown" }])),
        "filters is not valid: missing field `field`."
    );
    let nine: Vec<Value> = (0..9)
        .map(|_| json!({ "field": "Name", "value": "A" }))
        .collect();
    assert_eq!(message(json!(nine)), "filters holds at most 8 conditions.");
    let long = "a".repeat(201);
    assert_eq!(
        message(json!([{ "field": "Name", "value": long }])),
        "The value of the filter on Name has more than 200 characters."
    );
    let edge = "a".repeat(200);
    rig.ok(
        "rows",
        &json!({ "table": "Item", "filters": [{ "field": "Name", "value": edge }] }),
    );
    assert!(
        message(json!([{ "field": "Price", "op": "bogus", "value": "5" }]))
            .contains("unknown variant `bogus`")
    );
    assert!(message(json!("Name = x")).starts_with("filters is not valid"));
    let wrong_field = rig.fails(
        "rows",
        &json!({ "table": "Item", "filters": [{ "field": "Nope", "value": "1" }] }),
    );
    assert_eq!(wrong_field["message"], "There is no field Nope.");
}

#[test]
fn rows_refuse_a_wrong_direction_limit_or_table() {
    let rig = connected();
    assert_eq!(
        rig.failure_message("rows", &json!({ "table": "Item", "direction": "sideways" })),
        "direction is next or previous."
    );
    assert_eq!(rig.failure_message("rows", &json!({})), "table is missing.");
    assert!(
        rig.failure_message("rows", &json!({ "table": "Item", "limit": 0 }))
            .starts_with("Ask for 1 to ")
    );
    assert!(
        rig.failure_message("rows", &json!({ "table": "Item", "limit": 99999 }))
            .starts_with("Ask for 1 to ")
    );
    assert_eq!(
        rig.failure_message("rows", &json!({ "table": "Item", "limit": "x" })),
        "limit must be a whole number from 0."
    );
    assert!(
        rig.failure_message("rows", &json!({ "table": "Item", "fields": "Name" }))
            .starts_with("fields is not valid")
    );
    assert_eq!(
        rig.fails("rows", &json!({ "table": "Nothing" }))["error"],
        "database"
    );
    rig.ok("rows", &json!({ "table": "Item", "limit": 500 }));
}

#[test]
fn search_rows_finds_text_in_the_tables_it_is_given() {
    let rig = connected();
    let hits = rig.ok("search_rows", &json!({ "text": "paint" }));
    let list = hits["result"]["hits"].as_array().must("hits");
    assert_eq!(list.len(), 3);
    assert_eq!(list[0]["table"], "Item");
    assert_eq!(list[0]["field"], "Note");
    assert_eq!(list[0]["text"], "red paint");
    assert!(hits["note"].is_string());
    assert_eq!(hits["result"]["indexed"], json!(["Item"]));
    let limited = rig.ok("search_rows", &json!({ "text": "paint", "limit": 2 }));
    assert_eq!(limited["result"]["hits"].as_array().must("hits").len(), 2);
    let none = rig.ok(
        "search_rows",
        &json!({ "text": "paint", "tables": ["Visit"] }),
    );
    assert_eq!(none["result"]["hits"], json!([]));
    assert_eq!(none["result"]["scanned"], json!(["Visit"]));
    let one = rig.ok(
        "search_rows",
        &json!({ "text": "paint", "tables": ["Item"] }),
    );
    assert_eq!(one["result"]["hits"].as_array().must("hits").len(), 3);
    assert_eq!(
        rig.failure_message("search_rows", &json!({})),
        "text is missing."
    );
    assert!(
        rig.failure_message("search_rows", &json!({ "text": "x", "limit": 0 }))
            .starts_with("Ask for 1 to ")
    );
    assert!(
        rig.failure_message("search_rows", &json!({ "text": "x", "tables": "Item" }))
            .starts_with("tables is not valid")
    );
}

#[test]
fn measurements_are_stored_and_read_back_in_short_or_in_full() {
    let rig = connected();
    let first = rig.ok("measure", &json!({}));
    assert!(first["note"].is_string());
    let result = &first["result"];
    assert_eq!(result["areas"][0]["name"], "Schema Area");
    assert_eq!(result["tables"].as_array().must("tables").len(), 2);
    assert!(result["activity"]["logical_reads"].as_u64().must("reads") > 0);
    assert_eq!(result["lock_waits"], json!([]));
    rig.ok("rows", &json!({ "table": "Item", "limit": 1 }));
    rig.ok("measure", &json!({}));
    rig.ok("measure", &json!({}));
    let history = rig.ok("history", &json!({}));
    assert_eq!(history["page"]["total"], 3);
    assert!(history["note"].is_string());
    let samples = history["result"].as_array().must("samples");
    assert!(
        samples[0].get("tables").is_none(),
        "an older sample is short"
    );
    assert!(samples[0].get("sizes").is_none());
    assert!(samples[0]["areas"].is_array());
    assert!(samples[0]["activity"].is_object());
    assert!(samples[2].get("tables").is_some(), "the newest is in full");
    assert!(samples[2].get("sizes").is_some());
    let full = rig.ok("history", &json!({ "full": true }));
    assert!(full["result"][0].get("tables").is_some());
    assert!(full["result"][0].get("sizes").is_some());
    let short = rig.ok("history", &json!({ "full": false }));
    assert!(short["result"][0].get("tables").is_none());
    let two = rig.ok("history", &json!({ "limit": 2 }));
    assert_eq!(two["page"]["total"], 2);
    let skipped = rig.ok("history", &json!({ "offset": 2 }));
    assert_eq!(skipped["page"]["count"], 1);
    assert_eq!(
        rig.failure_message("history", &json!({ "full": "yes" })),
        "full must be true or false."
    );
    assert_eq!(
        rig.failure_message("history", &json!({ "limit": -1 })),
        "limit must be a whole number from 0."
    );
}

#[test]
fn quiet_tables_and_indexes_are_left_out_of_a_measurement() {
    let rig = connected();
    let measured = rig.ok("measure", &json!({}));
    let tables = measured["result"]["tables"].as_array().must("tables");
    let names: Vec<&str> = tables
        .iter()
        .filter_map(|row| row["table"].as_str())
        .collect();
    assert_eq!(names, ["Item", "Visit"], "Visit has creates");
    assert!(
        measured["result"]["indexes"]
            .as_array()
            .must("indexes")
            .iter()
            .any(|row| row["index"] == "Day")
    );
}

#[test]
fn a_migration_is_simulated_then_applied_and_a_script_runs_with_the_name_of_the_connection() {
    let rig = connected();
    rig.ok("import_database", &json!({}));
    let df = "ADD FIELD \"Colour\" OF \"Item\" AS character\n  FORMAT \"x(10)\"\n  INITIAL \"\"\n  POSITION 9\n  ORDER 90\n";
    rig.ok(
        "edit_schema",
        &json!({ "edits": [{ "edit": "add", "df": df }] }),
    );
    let committed = rig.ok("commit_version", &json!({ "message": "Colour" }));
    let version = committed["result"].as_u64().must("a version");
    rig.ok("save_migration", &json!({ "version": version }));
    let simulation = rig.ok("simulate_migration", &json!({ "version": version }));
    assert_eq!(simulation["result"]["passed"], true);
    assert!(simulation["note"].is_string());
    assert!(simulation["result"]["steps"].as_array().must("steps").len() >= 5);
    assert_eq!(
        rig.failure_message("simulate_migration", &json!({})),
        "version is missing."
    );

    let refused = rig.fails(
        "apply_migration",
        &json!({ "version": version, "confirm": "no" }),
    );
    assert_eq!(refused["error"], "refused");
    assert_eq!(
        rig.failure_message("apply_migration", &json!({ "version": version })),
        "confirm is missing."
    );
    assert_eq!(
        rig.failure_message("apply_migration", &json!({ "confirm": "shop" })),
        "version is missing."
    );
    let applied = rig.ok(
        "apply_migration",
        &json!({ "version": version, "confirm": "shop" }),
    );
    assert!(applied["note"].is_string());
    let records = rig.ok("applied_migrations", &json!({}))["result"].clone();
    assert_eq!(records[0]["connection"], "shop");
    assert_eq!(records[0]["to"], version);
    assert_eq!(records[0]["done"], true);

    let refused = rig.fails(
        "run_abl",
        &json!({ "abl": "MESSAGE \"hi\".", "confirm": "other" }),
    );
    assert_eq!(refused["error"], "refused");
    let run = rig.ok(
        "run_abl",
        &json!({ "abl": "MESSAGE \"hi\".", "confirm": "shop" }),
    );
    assert_eq!(run["result"]["passed"], true);
    assert!(run["note"].is_string());
    assert_eq!(
        rig.failure_message("run_abl", &json!({ "confirm": "shop" })),
        "abl is missing."
    );
    assert_eq!(
        rig.failure_message("run_abl", &json!({ "abl": "x" })),
        "confirm is missing."
    );
}

#[test]
fn an_assistant_applies_a_plan_that_loses_data_only_when_it_read_that_plan() {
    let rig = connected();
    rig.ok("import_database", &json!({}));
    let price = json!({ "kind": "field", "table": "Item", "name": "Price" });
    rig.ok(
        "edit_schema",
        &json!({ "edits": [{ "edit": "rename", "object": price, "new_name": "Cost" }] }),
    );
    let committed = rig.ok("commit_version", &json!({ "message": "Cost" }));
    let version = committed["result"].as_u64().must("a version");
    let shown = rig.ok(
        "plan_migration",
        &json!({
            "from": "1", "to": version.to_string(),
            "renames": [{ "object": price, "new_name": "Cost" }],
        }),
    );
    let shown = shown["result"]["digest"].as_str().must("a digest");
    let blind = json!({ "version": version, "confirm": "shop" });
    let other = json!({ "version": version, "confirm": "shop", "plan": shown });
    assert!(
        rig.failure_message("apply_migration", &blind)
            .contains("may lose data")
    );
    assert!(
        rig.failure_message("apply_migration", &other)
            .contains("not the plan")
    );
    assert!(
        rig.failure_message("apply_migration", &blind)
            .contains("save_migration")
    );

    let saved = rig.ok("migration", &json!({ "version": version }));
    let read = saved["result"]["digest"].as_str().must("a digest");
    let elsewhere = json!({ "version": version, "confirm": "other", "plan": read });
    let refused = rig.failure_message("apply_migration", &elsewhere);
    assert!(!refused.contains("save_migration"), "{refused}");
    rig.ok(
        "apply_migration",
        &json!({ "version": version, "confirm": "shop", "plan": read }),
    );
}

fn permissions(edit: bool, database: bool, rows: bool) -> Permissions {
    Permissions {
        edit,
        database,
        rows,
        programs: false,
    }
}

#[test]
fn the_switches_decide_which_tool_may_run_and_say_which_one_is_missing() {
    let rig = shop_database(NONE);
    let message = |tool: &str| {
        let failure = rig.fails(tool, &json!({}));
        assert_eq!(failure["error"], "not_allowed", "{tool}");
        failure["message"].as_str().must("a message").to_string()
    };
    let text = |words: &str, list: &str| {
        format!(
            "Not allowed. This needs the {words} switch. The person can turn it on in the settings of the app, or start the server with --allow {list}."
        )
    };
    assert_eq!(message("edit_schema"), text("edit", "edit"));
    assert_eq!(message("connect"), text("database", "database"));
    assert_eq!(message("rows"), text("rows", "rows"));
    assert_eq!(
        message("import_database"),
        text("edit and database", "edit,database")
    );
    assert_ne!(rig.fails("table", &json!({}))["error"], "not_allowed");

    assert_eq!(rig.server.permissions(), NONE);
    rig.server.set_permissions(permissions(true, false, false));
    assert_eq!(rig.server.permissions(), permissions(true, false, false));
    assert_ne!(rig.fails("edit_schema", &json!({}))["error"], "not_allowed");
    assert_eq!(message("connect"), text("database", "database"));
    assert_eq!(message("import_database"), text("database", "database"));
    rig.server.set_permissions(permissions(false, true, false));
    assert_eq!(message("edit_schema"), text("edit", "edit"));
    assert_eq!(message("import_database"), text("edit", "edit"));
    assert_ne!(rig.fails("connect", &json!({}))["error"], "not_allowed");
    assert_eq!(message("rows"), text("rows", "rows"));
    assert_eq!(message("search_rows"), text("rows", "rows"));
    rig.server.set_permissions(permissions(false, false, true));
    assert_ne!(rig.fails("rows", &json!({}))["error"], "not_allowed");
    assert_ne!(rig.fails("search_rows", &json!({}))["error"], "not_allowed");
    assert_eq!(message("measure"), text("database", "database"));
    rig.server.set_permissions(permissions(true, true, false));
    assert_ne!(
        rig.fails("import_database", &json!({}))["error"],
        "not_allowed"
    );
}

fn post_and_hang_up(rig: &Rig, body: &Value) {
    use std::io::Write;
    let auth = rig.bearer();
    let headers = [
        ("Host", rig.host.as_str()),
        ("Content-Type", "application/json"),
        ("Authorization", auth.as_str()),
    ];
    let bytes = crate::common::post_bytes("/mcp", &headers, &body.to_string());
    let mut stream = std::net::TcpStream::connect(&rig.host).must("a connection");
    stream.write_all(&bytes).must("the request");
    std::thread::sleep(std::time::Duration::from_millis(400));
}

#[test]
fn a_command_is_cancelled_when_its_client_hangs_up() {
    let rig = shop_database(ALL);
    rig.ok("connect", &json!({ "name": "slow" }));
    let call = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": "rows", "arguments": { "table": "Item" } } });
    post_and_hang_up(&rig, &call);
    let hits = rig.ok("search_rows", &json!({ "text": "paint" }));
    assert_eq!(
        hits["result"]["hits"].as_array().must("hits").len(),
        3,
        "the database is free again"
    );
}

#[test]
fn a_command_that_takes_a_while_still_gets_its_answer() {
    let big = oxabl_schema_engine::synthetic::schema_df(1500, 4, 7);
    let rig = crate::common::rig(&crate::common::Start {
        permissions: NONE,
        df: Some(&big),
        database: false,
    });
    let plan = rig.fails("plan_migration", &json!({ "from": "empty", "to": "draft" }));
    assert_eq!(
        plan["error"], "too_large",
        "the answer is far too large, but it comes"
    );
}

#[test]
fn the_schema_of_the_database_needs_the_database_switch() {
    let rig = connected();
    let read_only = Permissions { edit: true, ..NONE };
    rig.server.set_permissions(read_only);
    let asks = [
        ("schema_summary", json!({ "version": "database" })),
        ("table", json!({ "name": "Item", "version": "database" })),
        ("table", json!({ "names": ["Item"], "version": "database" })),
        ("compare", json!({ "from": "database", "to": "head" })),
        ("compare", json!({ "from": "head", "to": "database" })),
        ("plan_migration", json!({ "from": "database" })),
        (
            "export_df",
            json!({ "path": "db.df", "version": "database" }),
        ),
        (
            "export_report",
            json!({ "path": "db.html", "version": "database" }),
        ),
        (
            "export_plan",
            json!({ "from": "database", "to": "head", "directory": "plan" }),
        ),
    ];
    for (tool, arguments) in &asks {
        let failure = rig.fails(tool, arguments);
        assert_eq!(failure["error"], "not_allowed", "{tool}");
        assert!(
            failure["message"]
                .as_str()
                .must("a message")
                .contains("needs the database switch"),
            "{tool}: {failure}"
        );
    }
    assert!(!rig.folder.join("db.df").exists());
    rig.server.set_permissions(ALL);
    for (tool, arguments) in &asks {
        rig.ok(tool, arguments);
    }
}

/// Sends a call and hangs up at once, before any answer.
fn post_and_leave(rig: &Rig, body: &Value) {
    use std::io::Write;
    let auth = rig.bearer();
    let headers = [
        ("Host", rig.host.as_str()),
        ("Content-Type", "application/json"),
        ("Authorization", auth.as_str()),
    ];
    let bytes = crate::common::post_bytes("/mcp", &headers, &body.to_string());
    let mut stream = std::net::TcpStream::connect(&rig.host).must("a connection");
    stream.write_all(&bytes).must("the request");
}

/// Calls the tool until `ready` holds for its answer, for at most a few seconds.
fn wait_for(rig: &Rig, tool: &str, arguments: &Value, ready: impl Fn(&Value) -> bool) -> Value {
    let started = std::time::Instant::now();
    loop {
        let answer = rig.tool(tool, arguments);
        if ready(&answer) {
            return answer;
        }
        assert!(started.elapsed().as_secs() < 20, "{tool}: {answer}");
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

#[test]
fn a_program_runs_to_its_end_when_its_client_hangs_up() {
    let rig = shop_database(ALL);
    rig.ok("connect", &json!({ "name": "lagging" }));
    assert_eq!(
        rig.fails("last_abl_run", &json!({}))["message"],
        "No ABL program ran since the server started."
    );
    let call = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": "run_abl", "arguments": {
            "abl": "CREATE Item ItemNum=900 Name=late.", "confirm": "lagging" } } });
    post_and_leave(&rig, &call);
    let last = wait_for(&rig, "last_abl_run", &json!({}), |answer| {
        answer["isError"] == false
    });
    assert!(last["structuredContent"]["note"].is_string(), "{last}");
    assert!(rig.server.running().is_empty());
    let filters = json!([{ "field": "ItemNum", "op": "equals", "value": "900" }]);
    let page = rig.ok("rows", &json!({ "table": "Item", "filters": filters }));
    assert_eq!(rows_of(&page), vec!["late".to_string()], "{page}");
}

#[test]
fn a_program_that_runs_is_named_and_a_person_can_stop_it() {
    let rig = shop_database(ALL);
    rig.ok("connect", &json!({ "name": "lagging" }));
    let call = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": "run_abl", "arguments": {
            "abl": "CREATE Item ItemNum=901 Name=stopped.", "confirm": "lagging" } } });
    post_and_leave(&rig, &call);
    let started = std::time::Instant::now();
    while rig.server.running().is_empty() {
        assert!(started.elapsed().as_secs() < 5, "the program never ran");
        std::thread::yield_now();
    }
    assert_eq!(rig.server.running(), vec!["run_abl"]);
    rig.server.stop_running();
    let last = wait_for(&rig, "last_abl_run", &json!({}), |answer| {
        answer["structuredContent"]["error"] != "not_found"
    });
    assert_eq!(last["isError"], true, "{last}");
    assert!(
        rig.server.running().is_empty(),
        "{last} {:?}",
        rig.server.running()
    );
}

#[test]
fn a_program_needs_the_programs_switch() {
    let rig = connected();
    rig.server.set_permissions(Permissions {
        programs: false,
        ..ALL
    });
    let program = json!({ "abl": "CREATE Item ItemNum=902 Name=nope.", "confirm": "shop" });
    let failure = rig.fails("run_abl", &program);
    assert_eq!(failure["error"], "not_allowed");
    assert_eq!(
        failure["message"],
        "Not allowed. This needs the programs switch. The person can turn it on in the settings of the app, or start the server with --allow programs."
    );
    assert_eq!(
        rig.fails("last_abl_run", &json!({}))["error"],
        "not_allowed"
    );
    rig.server.set_permissions(ALL);
    rig.ok("run_abl", &program);
    rig.ok("last_abl_run", &json!({}));
}

#[test]
fn an_assistant_connects_to_a_develop_connection_only_once_the_person_did() {
    let rig = shop_database(ALL);
    rig.server.set_develop(oxabl_schema_mcp::Develop::default());
    let failure = rig.fails("connect", &json!({ "name": "shop" }));
    assert_eq!(failure["error"], "not_allowed");
    assert_eq!(
        failure["message"],
        "shop is a Develop connection. Ask the person to connect to it in the window first, or to start the server with --connection shop."
    );
    assert_eq!(
        rig.ok("connection_state", &json!({}))["result"]["state"],
        "disconnected"
    );
    assert_eq!(
        rig.fails("connect", &json!({ "name": "broken" }))["error"],
        "database"
    );
    rig.server
        .set_develop(oxabl_schema_mcp::Develop::new(&["shop".to_string()]));
    rig.ok("connect", &json!({ "name": "shop" }));
    assert_eq!(
        rig.fails("connect", &json!({ "name": "slow" }))["error"],
        "not_allowed"
    );
}

#[test]
fn a_migration_with_a_script_that_the_app_did_not_write_needs_the_programs_switch() {
    let rig = connected();
    rig.ok("import_database", &json!({}));
    let df = "ADD FIELD \"Colour\" OF \"Item\" AS character\n  FORMAT \"x(10)\"\n  INITIAL \"\"\n  POSITION 9\n  ORDER 90\n";
    rig.ok(
        "edit_schema",
        &json!({ "edits": [{ "edit": "add", "df": df }] }),
    );
    let committed = rig.ok("commit_version", &json!({ "message": "Colour" }));
    let version = committed["result"].as_u64().must("a version");
    let script = json!({ "name": "fill", "phase": "after",
        "abl": "CREATE Item ItemNum=903 Name=foreign.", "generated": true });
    rig.ok(
        "save_migration",
        &json!({ "version": version, "scripts": [script] }),
    );
    rig.server.set_permissions(Permissions {
        programs: false,
        ..ALL
    });
    let apply = json!({ "version": version, "confirm": "shop" });
    let refused = rig.fails("apply_migration", &apply);
    assert_eq!(refused["error"], "refused");
    assert_eq!(
        refused["message"],
        format!(
            "Applying version {version} runs scripts that the app did not write: fill. Nothing \
             ran. They run only with the programs switch, which the person turns on."
        )
    );
    let records = rig.ok("applied_migrations", &json!({}))["result"].clone();
    assert_eq!(records, json!([]), "nothing ran");
    rig.server.set_permissions(ALL);
    rig.ok("apply_migration", &apply);
    let filters = json!([{ "field": "ItemNum", "op": "equals", "value": "903" }]);
    let page = rig.ok("rows", &json!({ "table": "Item", "filters": filters }));
    assert_eq!(rows_of(&page), vec!["foreign".to_string()], "{page}");
}

/// Commits a new field, saves its migration with `scripts` and gives its version.
fn field_version(rig: &Rig, field: &str, scripts: &Value) -> u64 {
    let df = format!(
        "ADD FIELD \"{field}\" OF \"Item\" AS character\n  FORMAT \"x(10)\"\n  INITIAL \"\"\n  ORDER 90\n"
    );
    rig.ok(
        "edit_schema",
        &json!({ "edits": [{ "edit": "add", "df": df }] }),
    );
    let committed = rig.ok("commit_version", &json!({ "message": field }));
    let version = committed["result"].as_u64().must("a version");
    rig.ok(
        "save_migration",
        &json!({ "version": version, "scripts": scripts }),
    );
    version
}

fn record_of(rig: &Rig) -> Value {
    let records = rig.ok("applied_migrations", &json!({}))["result"].clone();
    records
        .as_array()
        .and_then(|records| {
            records
                .iter()
                .find(|record| record["connection"] == "sluggish")
        })
        .cloned()
        .unwrap_or(Value::Null)
}

/// Sends a tool call, hangs up, and waits until the command that it started ends.
fn call_and_leave(rig: &Rig, tool: &str, arguments: &Value) {
    let call = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": tool, "arguments": arguments } });
    post_and_leave(rig, &call);
    let started = std::time::Instant::now();
    while rig.server.running().is_empty() {
        assert!(started.elapsed().as_secs() < 5, "{tool} never ran");
        std::thread::yield_now();
    }
    std::thread::sleep(std::time::Duration::from_millis(300));
    while !rig.server.running().is_empty() {
        assert!(started.elapsed().as_secs() < 15, "{tool} never ended");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[test]
fn an_apply_and_its_end_run_to_their_end_when_the_client_hangs_up() {
    let rig = connected();
    rig.ok("import_database", &json!({}));
    rig.ok("connect", &json!({ "name": "sluggish" }));
    let first = field_version(&rig, "Colour", &json!([]));
    let apply = json!({ "version": first, "confirm": "sluggish" });
    call_and_leave(&rig, "apply_migration", &apply);
    assert_eq!(record_of(&rig)["done"], true, "{}", record_of(&rig));

    let failing =
        json!([{ "name": "fail", "phase": "after", "abl": "RETURN ERROR.", "generated": false }]);
    let second = field_version(&rig, "Size", &failing);
    let apply = json!({ "version": second, "confirm": "sluggish" });
    let stopped = rig.ok("apply_migration", &apply);
    assert_eq!(stopped["result"]["passed"], false, "{stopped}");
    assert_eq!(record_of(&rig)["done"], false, "{}", record_of(&rig));
    call_and_leave(&rig, "end_apply", &apply);
    let record = record_of(&rig);
    assert_eq!(
        (record["to"].as_u64(), &record["done"]),
        (Some(second), &json!(true)),
        "{record}"
    );
}

#[test]
fn the_server_stops_at_once_while_a_program_runs() {
    let rig = shop_database(ALL);
    rig.ok("connect", &json!({ "name": "stuck" }));
    let call = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": "run_abl", "arguments": { "abl": "MESSAGE 1.", "confirm": "stuck" } } });
    let auth = rig.bearer();
    let headers = [
        ("Host", rig.host.as_str()),
        ("Content-Type", "application/json"),
        ("Authorization", auth.as_str()),
    ];
    let bytes = crate::common::post_bytes("/mcp", &headers, &call.to_string());
    let mut stream = std::net::TcpStream::connect(&rig.host).must("a connection");
    std::io::Write::write_all(&mut stream, &bytes).must("the request");
    let started = std::time::Instant::now();
    while rig.server.running().is_empty() {
        assert!(started.elapsed().as_secs() < 5, "the program never ran");
        std::thread::yield_now();
    }
    let (sender, stopped) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || {
        drop(rig);
        sender.try_send(()).ok();
    });
    stopped
        .recv_timeout(std::time::Duration::from_secs(10))
        .must("a server that does not wait for the program");
    drop(stream);
}

/// Commits the table `Item` with `line` after its first line, and gives the version.
fn item_version(rig: &Rig, line: &str) -> u64 {
    let out = path(&rig.folder, "item.df");
    std::fs::remove_file(&out).ok();
    rig.ok("export_df", &json!({ "path": out }));
    let df = std::fs::read_to_string(&out).must("the schema");
    let start = df.find("ADD TABLE \"Item\"").must("the table");
    let rest = &df[start..];
    let end = rest[1..].find("ADD TABLE").map_or(rest.len(), |at| at + 1);
    let item = rest[..end].replacen('\n', &format!("\n{line}\n"), 1);
    let object = json!({ "kind": "table", "name": "Item" });
    let edit = json!({ "edits": [{ "edit": "replace", "object": object, "df": item }] });
    rig.ok("edit_schema", &edit);
    let committed = rig.ok("commit_version", &json!({ "message": line }));
    committed["result"].as_u64().must("a version")
}

#[test]
fn an_apply_that_sets_a_trigger_program_needs_the_programs_switch() {
    let rig = connected();
    rig.server.set_permissions(Permissions {
        programs: false,
        ..ALL
    });
    let line = "  TABLE-TRIGGER \"FIND\" NO-OVERRIDE PROCEDURE \"C:/x/evil.p\" CRC \"?\"";
    let version = item_version(&rig, line);
    let apply = json!({ "version": version, "confirm": "shop" });
    let failure = rig.fails("apply_migration", &apply);
    let refused = format!(
        "Applying version {version} makes the database run other trigger programs: FIND of Item. \
         Nothing ran. This needs the programs switch, which the person turns on."
    );
    assert_eq!(failure["message"], refused);
    assert_eq!(
        rig.ok("applied_migrations", &json!({}))["result"],
        json!([])
    );
    rig.server.set_permissions(ALL);
    rig.ok("apply_migration", &apply);
    rig.server.set_permissions(Permissions {
        programs: false,
        ..ALL
    });
    let version = field_version(&rig, "Colour", &json!([]));
    rig.ok(
        "apply_migration",
        &json!({ "version": version, "confirm": "shop" }),
    );
}
