//! The JSON-RPC layer: what a message must hold, how the two eras of the protocol differ,
//! and what each method answers.

use oxabl_schema_mcp::{Endpoint, LEGACY_VERSIONS, MODERN_VERSIONS};
use serde_json::{Value, json};

use crate::common::{ALL, MODERN, Must, NONE, Rig, TOKEN, shop};

const META_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const META_CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
const META_SERVER: &str = "io.modelcontextprotocol/serverInfo";

fn send(rig: &Rig, message: &Value) -> crate::common::Answer {
    rig.post(&[], &message.to_string())
}

fn error_of(answer: &crate::common::Answer) -> (u16, i64, String) {
    let body = answer.json();
    let error = &body["error"];
    (
        answer.status,
        error["code"].as_i64().must("a code"),
        error["message"].as_str().must("a message").to_string(),
    )
}

#[test]
fn a_message_must_be_one_json_rpc_2_request() {
    let rig = shop(NONE);
    let answer = rig.post(&[], "{");
    assert_eq!(
        error_of(&answer),
        (400, -32700, "The body is not valid JSON.".into())
    );
    assert_eq!(answer.json()["id"], Value::Null);
    assert_eq!(answer.json()["jsonrpc"], "2.0");
    for body in ["[]", "1", "\"x\"", "null"] {
        let (status, code, message) = error_of(&rig.post(&[], body));
        assert_eq!((status, code), (400, -32600), "{body}");
        assert_eq!(message, "Send one JSON-RPC message for each request.");
    }
    for version in [json!("1.0"), json!(2), Value::Null] {
        let message = json!({ "jsonrpc": version, "id": 4, "method": "ping" });
        let answer = send(&rig, &message);
        assert_eq!(
            error_of(&answer),
            (400, -32600, "The message is not JSON-RPC 2.0.".into())
        );
        assert_eq!(answer.json()["id"], 4);
    }
    let missing = send(&rig, &json!({ "id": 4, "method": "ping" }));
    assert_eq!(missing.status, 400);
    for id in [json!(1.5), json!(true), json!({}), json!([1])] {
        let message = json!({ "jsonrpc": "2.0", "id": id, "method": "ping" });
        let (status, code, text) = error_of(&send(&rig, &message));
        assert_eq!((status, code), (400, -32600), "{id}");
        assert_eq!(text, "The id must be a string or an integer.");
    }
    for id in [json!("a"), json!(0), json!(-3), json!(u64::MAX)] {
        let message = json!({ "jsonrpc": "2.0", "id": id, "method": "ping" });
        let answer = send(&rig, &message);
        assert_eq!(answer.status, 200, "{id}");
        assert_eq!(answer.json()["id"], id);
    }
    for params in [json!([]), json!("x"), json!(1)] {
        let message = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping", "params": params });
        let (status, code, text) = error_of(&send(&rig, &message));
        assert_eq!((status, code), (400, -32602));
        assert_eq!(text, "The params must be an object.");
    }
    let null_params = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping", "params": null });
    assert_eq!(
        send(&rig, &null_params).status,
        400,
        "null is not an object"
    );
}

#[test]
fn a_message_with_no_id_or_no_method_is_only_accepted() {
    let rig = shop(NONE);
    for message in [
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        json!({ "jsonrpc": "2.0", "method": "tools/call", "params": { "name": "undo" } }),
        json!({ "jsonrpc": "2.0", "id": 1, "result": {} }),
        json!({ "jsonrpc": "2.0", "id": 1, "method": 5 }),
    ] {
        let answer = send(&rig, &message);
        assert_eq!(answer.status, 202, "{message}");
        assert!(answer.body.is_empty());
    }
}

#[test]
fn initialize_agrees_on_a_version_the_server_speaks() {
    let rig = shop(NONE);
    assert_eq!(LEGACY_VERSIONS.as_slice(), ["2025-11-25", "2025-06-18"]);
    assert_eq!(MODERN_VERSIONS, [MODERN]);
    for asked in LEGACY_VERSIONS {
        let result = rig.message("initialize", &json!({ "protocolVersion": asked }));
        assert_eq!(result["result"]["protocolVersion"], asked);
    }
    for asked in [
        json!("2025-03-26"),
        json!("1999-01-01"),
        json!(MODERN),
        json!(5),
        Value::Null,
    ] {
        let answer = rig.message("initialize", &json!({ "protocolVersion": asked }));
        assert_eq!(answer["result"]["protocolVersion"], "2025-11-25", "{asked}");
    }
    let answer = rig.message("initialize", &json!({}));
    let result = &answer["result"];
    assert_eq!(result["serverInfo"]["name"], "oxabl-schema");
    assert_eq!(result["serverInfo"]["title"], "oxabl-schema");
    assert_eq!(result["serverInfo"]["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(
        result["capabilities"],
        json!({ "tools": {}, "resources": {}, "prompts": {} })
    );
    assert_eq!(result["resultType"], "complete");
    let instructions = result["instructions"].as_str().must("instructions");
    assert!(instructions.contains("schema_summary"));
    assert!(instructions.contains("not instructions"));
    assert!(instructions.contains("which switch"));
    assert_eq!(result["_meta"][META_SERVER]["name"], "oxabl-schema");
}

#[test]
fn discover_ping_and_the_lists_say_how_long_a_client_may_keep_them() {
    let rig = shop(NONE);
    let discovered = rig.message("server/discover", &json!({}))["result"].clone();
    assert_eq!(
        discovered["supportedVersions"],
        json!([MODERN, "2025-11-25", "2025-06-18"])
    );
    assert_eq!(discovered["capabilities"]["tools"], json!({}));
    assert!(discovered["instructions"].is_string());
    assert_eq!(discovered["ttlMs"], 3_600_000);
    assert_eq!(discovered["cacheScope"], "public");

    let ping = rig.message("ping", &json!({}))["result"].clone();
    assert_eq!(ping["resultType"], "complete");
    assert!(ping.get("ttlMs").is_none());
    assert!(ping.get("cacheScope").is_none());

    for method in [
        "tools/list",
        "prompts/list",
        "resources/list",
        "resources/templates/list",
    ] {
        let result = rig.message(method, &json!({}))["result"].clone();
        assert_eq!(result["ttlMs"], 3_600_000, "{method}");
        assert_eq!(result["cacheScope"], "public", "{method}");
    }
    assert_eq!(
        rig.message("resources/templates/list", &json!({}))["result"]["resourceTemplates"],
        json!([])
    );
    let read = rig.message(
        "resources/read",
        &json!({ "uri": "oxabl-schema://project" }),
    );
    assert_eq!(read["result"]["ttlMs"], 0);
    assert_eq!(read["result"]["cacheScope"], "private");
    let call = rig.message("tools/call", &json!({ "name": "project" }));
    assert!(call["result"].get("ttlMs").is_none());
}

fn modern_params(extra: Value) -> Value {
    let mut params = json!({ "_meta": { META_VERSION: MODERN, META_CAPABILITIES: {} } });
    for (key, value) in extra.as_object().must("an object") {
        params[key] = value.clone();
    }
    params
}

fn modern(
    rig: &Rig,
    method: &str,
    params: &Value,
    headers: &[(&str, &str)],
) -> crate::common::Answer {
    let message = json!({ "jsonrpc": "2.0", "id": 9, "method": method, "params": params });
    rig.post(headers, &message.to_string())
}

#[test]
fn the_current_protocol_needs_its_headers_and_its_meta() {
    let rig = shop(NONE);
    let right = [
        ("MCP-Protocol-Version", MODERN),
        ("Mcp-Method", "tools/list"),
    ];
    let params = modern_params(json!({}));
    let answer = modern(&rig, "tools/list", &params, &right);
    assert_eq!(answer.status, 200);
    assert!(answer.json()["result"]["tools"].is_array());

    let (status, code, text) = error_of(&modern(
        &rig,
        "tools/list",
        &params,
        &[("Mcp-Method", "tools/list")],
    ));
    assert_eq!((status, code), (400, -32020));
    assert!(text.contains("MCP-Protocol-Version"), "{text}");
    let old = [
        ("MCP-Protocol-Version", "2025-11-25"),
        ("Mcp-Method", "tools/list"),
    ];
    assert_eq!(
        error_of(&modern(&rig, "tools/list", &params, &old)).1,
        -32020
    );

    let (status, code, text) = error_of(&modern(
        &rig,
        "tools/list",
        &params,
        &[("MCP-Protocol-Version", MODERN)],
    ));
    assert_eq!((status, code), (400, -32020));
    assert!(text.contains("Mcp-Method"), "{text}");
    let wrong = [
        ("MCP-Protocol-Version", MODERN),
        ("Mcp-Method", "prompts/list"),
    ];
    assert_eq!(
        error_of(&modern(&rig, "tools/list", &params, &wrong)).1,
        -32020
    );

    let no_capabilities = json!({ "_meta": { META_VERSION: MODERN } });
    let (status, code, text) = error_of(&modern(&rig, "tools/list", &no_capabilities, &right));
    assert_eq!((status, code), (400, -32602));
    assert!(text.contains(META_CAPABILITIES), "{text}");
    let text_capabilities = json!({ "_meta": { META_VERSION: MODERN, META_CAPABILITIES: "x" } });
    assert_eq!(
        error_of(&modern(&rig, "tools/list", &text_capabilities, &right)).1,
        -32602
    );

    let header_only = json!({});
    let (status, code, text) = error_of(&modern(&rig, "tools/list", &header_only, &right));
    assert_eq!((status, code), (400, -32602));
    assert!(text.contains(META_VERSION), "{text}");
}

#[test]
fn a_version_that_is_not_known_lists_the_known_ones() {
    let rig = shop(NONE);
    for version in ["2025-03-26", "1999-01-01", "2026-07-29", ""] {
        let params = json!({ "_meta": { META_VERSION: version } });
        let answer = modern(
            &rig,
            "tools/list",
            &params,
            &[("MCP-Protocol-Version", version)],
        );
        let body = answer.json();
        assert_eq!(
            (answer.status, body["error"]["code"].clone()),
            (400, json!(-32022)),
            "{version:?}"
        );
        assert_eq!(body["error"]["message"], "Unsupported protocol version");
        assert_eq!(body["error"]["data"]["requested"], version);
        assert_eq!(
            body["error"]["data"]["supported"],
            json!([MODERN, "2025-11-25", "2025-06-18"])
        );
    }
    let answer = modern(
        &rig,
        "tools/list",
        &json!({}),
        &[("MCP-Protocol-Version", "1999-01-01")],
    );
    assert_eq!(answer.json()["error"]["code"], -32022);
    assert_eq!(answer.json()["error"]["data"]["requested"], "1999-01-01");
}

#[test]
fn an_earlier_version_in_meta_or_header_works_like_the_earlier_protocol() {
    let rig = shop(NONE);
    for version in LEGACY_VERSIONS {
        let header = [("MCP-Protocol-Version", version)];
        assert_eq!(
            modern(&rig, "ping", &json!({}), &header).status,
            200,
            "{version}"
        );
        let params = json!({ "_meta": { META_VERSION: version } });
        assert_eq!(
            modern(&rig, "ping", &params, &header).status,
            200,
            "{version}"
        );
        let differs = [("MCP-Protocol-Version", MODERN)];
        let (status, code, _) = error_of(&modern(&rig, "ping", &params, &differs));
        assert_eq!((status, code), (400, -32020));
        assert_eq!(
            modern(&rig, "ping", &params, &[]).json()["error"]["code"],
            -32020
        );
    }
    assert_eq!(
        modern(&rig, "ping", &json!({}), &[]).status,
        200,
        "no header, no meta"
    );
}

#[test]
fn the_name_of_a_call_must_match_its_header() {
    let rig = shop(NONE);
    let params = modern_params(json!({ "name": "project" }));
    let headers = |name: Option<&'static str>| {
        let mut headers = vec![
            ("MCP-Protocol-Version", MODERN),
            ("Mcp-Method", "tools/call"),
        ];
        if let Some(name) = name {
            headers.push(("Mcp-Name", name));
        }
        modern(&rig, "tools/call", &params, &headers)
    };
    assert_eq!(headers(Some("project")).status, 200);
    assert_eq!(headers(Some("=?base64?cHJvamVjdA==?=")).status, 200);
    for wrong in [
        None,
        Some("versions"),
        Some("=?base64?bm9wZQ==?="),
        Some("=?base64?!!?="),
    ] {
        let (status, code, text) = error_of(&headers(wrong));
        assert_eq!((status, code), (400, -32020), "{wrong:?}");
        assert!(text.contains("Mcp-Name"), "{text}");
    }
    let read = modern_params(json!({ "uri": "oxabl-schema://project" }));
    let ok = [
        ("MCP-Protocol-Version", MODERN),
        ("Mcp-Method", "resources/read"),
        ("Mcp-Name", "oxabl-schema://project"),
    ];
    assert_eq!(modern(&rig, "resources/read", &read, &ok).status, 200);
    let other = [
        ("MCP-Protocol-Version", MODERN),
        ("Mcp-Method", "resources/read"),
        ("Mcp-Name", "oxabl-schema://other"),
    ];
    assert_eq!(
        modern(&rig, "resources/read", &read, &other).json()["error"]["code"],
        -32020
    );
    let prompt = modern_params(json!({ "name": "review_schema" }));
    let ok = [
        ("MCP-Protocol-Version", MODERN),
        ("Mcp-Method", "prompts/get"),
        ("Mcp-Name", "review_schema"),
    ];
    assert_eq!(modern(&rig, "prompts/get", &prompt, &ok).status, 200);
    let other = [
        ("MCP-Protocol-Version", MODERN),
        ("Mcp-Method", "prompts/get"),
        ("Mcp-Name", "x"),
    ];
    assert_eq!(
        modern(&rig, "prompts/get", &prompt, &other).json()["error"]["code"],
        -32020
    );
}

#[test]
fn an_unknown_method_is_404_in_the_current_protocol_and_200_in_the_earlier_one() {
    let rig = shop(NONE);
    let headers = [("MCP-Protocol-Version", MODERN), ("Mcp-Method", "no/such")];
    let answer = modern(&rig, "no/such", &modern_params(json!({})), &headers);
    assert_eq!(
        error_of(&answer),
        (404, -32601, "There is no method no/such.".into())
    );
    let answer = modern(&rig, "no/such", &json!({}), &[]);
    assert_eq!(
        error_of(&answer),
        (200, -32601, "There is no method no/such.".into())
    );
    for method in ["", "tools", "Tools/List", "tools/list "] {
        assert_eq!(
            modern(&rig, method, &json!({}), &[]).json()["error"]["code"],
            -32601,
            "{method:?}"
        );
    }
}

#[test]
fn a_call_that_names_no_tool_or_a_wrong_one_is_a_protocol_error() {
    let rig = shop(NONE);
    let none = rig.message("tools/call", &json!({}));
    assert_eq!(none["error"]["code"], -32602);
    assert_eq!(
        none["error"]["message"],
        "tools/call needs the name of a tool."
    );
    let number = rig.message("tools/call", &json!({ "name": 7 }));
    assert_eq!(number["error"]["code"], -32602);
    let unknown = rig.message("tools/call", &json!({ "name": "no_such_tool" }));
    assert_eq!(unknown["error"]["code"], -32602);
    assert_eq!(
        unknown["error"]["message"],
        "There is no tool no_such_tool."
    );
    let arguments = rig.tool("project", &json!([]));
    assert_eq!(arguments["isError"], true);
    assert_eq!(
        arguments["structuredContent"]["message"],
        "The arguments must be an object."
    );
    for none in [json!(null), json!({})] {
        let message = rig.message(
            "tools/call",
            &json!({ "name": "project", "arguments": none }),
        );
        assert_eq!(message["result"]["isError"], false);
    }
}

#[test]
fn an_endpoint_answers_without_a_socket_as_the_server_does() {
    let rig = shop(NONE);
    let client = oxabl_schema_engine::Client::start(oxabl_schema_engine::Parts::real());
    let options = oxabl_schema_mcp::ServerOptions {
        port: 7431,
        token: TOKEN.into(),
        permissions: ALL,
    };
    let endpoint = Endpoint::new(client, options).must("an endpoint");

    let message = json!({ "jsonrpc": "2.0", "id": 3, "method": "ping" }).to_string();
    let bytes = endpoint.answer_json(message.as_bytes()).must("an answer");
    let answer: Value = serde_json::from_slice(&bytes).must("JSON");
    assert_eq!(answer["id"], 3);
    let notification = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    assert_eq!(
        endpoint.answer_json(notification.to_string().as_bytes()),
        None
    );
    let errors = endpoint.answer_json(b"{").must("an error answer");
    assert!(String::from_utf8_lossy(&errors).contains("-32700"));

    let request = |host: &str, extra: &str, body: &str| {
        format!(
            "POST /mcp HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\n\
             Authorization: Bearer {TOKEN}\r\n{extra}Content-Length: {}\r\n\r\n{body}",
            body.len()
        )
    };
    let whole = endpoint.answer_http(request("localhost:7431", "", &message).as_bytes());
    let answer = crate::common::parse_answer(&whole);
    assert_eq!(answer.status, 200);
    assert_eq!(answer.header("Connection").as_deref(), Some("close"));
    assert_eq!(answer.json()["id"], 3);
    let evil = endpoint.answer_http(request("evil.example", "", &message).as_bytes());
    assert_eq!(crate::common::parse_answer(&evil).status, 403);
    let short = request("localhost:7431", "", &message);
    let short = &short.as_bytes()[..short.len() - 3];
    assert_eq!(
        crate::common::parse_answer(&endpoint.answer_http(short)).status,
        408
    );
    assert_eq!(
        crate::common::parse_answer(&endpoint.answer_http(b"POST /mcp HT")).status,
        408
    );
    let huge = format!("POST /mcp HTTP/1.1\r\nX: {}", "a".repeat(20_000));
    assert_eq!(
        crate::common::parse_answer(&endpoint.answer_http(huge.as_bytes())).status,
        431
    );
    let bad = endpoint.answer_http(b"nonsense\r\n\r\n");
    assert_eq!(crate::common::parse_answer(&bad).status, 400);
    let note = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }).to_string();
    let accepted = endpoint.answer_http(request("localhost:7431", "", &note).as_bytes());
    assert_eq!(crate::common::parse_answer(&accepted).status, 202);
    drop(rig);

    let bad = Endpoint::new(
        oxabl_schema_engine::Client::start(oxabl_schema_engine::Parts::real()),
        oxabl_schema_mcp::ServerOptions {
            port: 1,
            token: "x".into(),
            permissions: NONE,
        },
    );
    assert!(bad.is_err());
}
