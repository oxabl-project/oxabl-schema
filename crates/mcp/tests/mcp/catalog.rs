//! The resources and the prompts.

use serde_json::{Value, json};

use crate::common::{ALL, Must, NONE, add_big_table, empty, scratch_lock, scratch_writes, shop};

fn temporary_folders() -> usize {
    let prefix = format!("oxabl-schema-{}-", std::process::id());
    let entries = std::fs::read_dir(std::env::temp_dir()).must("the temporary folder");
    entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(&prefix))
        .count()
}

fn texts(result: &Value) -> Vec<String> {
    let contents = result["contents"].as_array().must("contents");
    contents
        .iter()
        .map(|content| content["text"].as_str().must("text").to_string())
        .collect()
}

#[test]
fn lists_the_project_the_schema_and_every_page_of_the_guide() {
    let rig = shop(NONE);
    let result = rig.message("resources/list", &json!({}))["result"].clone();
    let list = result["resources"].as_array().must("resources");
    let pages = oxabl_schema_docs::pages();
    assert_eq!(list.len(), 3 + pages.len());
    let uri = |at: usize| list[at]["uri"].as_str().must("a uri").to_string();
    assert_eq!(uri(0), "oxabl-schema://project");
    assert_eq!(uri(1), "oxabl-schema://schema/draft.df");
    assert_eq!(uri(2), "oxabl-schema://schema/head.df");
    assert_eq!(list[0]["mimeType"], "application/json");
    assert_eq!(list[1]["mimeType"], "text/plain");
    for resource in &list[..3] {
        assert!(resource["name"].is_string());
        assert!(resource["title"].is_string());
        assert!(resource["description"].is_string());
    }
    for (at, page) in pages.iter().enumerate() {
        let resource = &list[3 + at];
        assert_eq!(
            resource["uri"],
            format!("oxabl-schema://guide/{}", page.slug)
        );
        assert_eq!(resource["name"], page.slug);
        assert_eq!(resource["title"], page.title);
        assert_eq!(resource["description"], page.summary);
        assert_eq!(resource["mimeType"], "text/markdown");
    }
}

#[test]
fn reads_a_page_of_the_guide_with_its_title() {
    let rig = shop(NONE);
    for page in oxabl_schema_docs::pages().iter().take(3) {
        let uri = format!("oxabl-schema://guide/{}", page.slug);
        let result = rig.message("resources/read", &json!({ "uri": uri }))["result"].clone();
        let content = &result["contents"][0];
        assert_eq!(content["uri"], uri);
        assert_eq!(content["mimeType"], "text/markdown");
        assert_eq!(
            content["text"],
            format!("# {}\n\n{}", page.title, page.body)
        );
    }
    let missing = rig.message(
        "resources/read",
        &json!({ "uri": "oxabl-schema://guide/none" }),
    );
    assert_eq!(missing["error"]["code"], -32602);
    assert_eq!(
        missing["error"]["message"],
        "There is no resource oxabl-schema://guide/none."
    );
}

#[test]
fn reads_the_project_and_the_schema_as_text() {
    let _alone = scratch_lock();
    let before = temporary_folders();
    let rig = shop(ALL);
    let read = |uri: &str| rig.message("resources/read", &json!({ "uri": uri }))["result"].clone();
    let project = read("oxabl-schema://project");
    assert_eq!(project["contents"][0]["mimeType"], "application/json");
    let parsed: Value = serde_json::from_str(&texts(&project)[0]).must("JSON");
    assert_eq!(parsed["table_count"], 2);
    assert_eq!(parsed["name"], "project");

    let draft = read("oxabl-schema://schema/draft.df");
    assert_eq!(draft["contents"][0]["mimeType"], "text/plain");
    assert_eq!(
        draft["contents"][0]["uri"],
        "oxabl-schema://schema/draft.df"
    );
    assert!(texts(&draft)[0].contains("ADD TABLE \"Item\""));
    let head = read("oxabl-schema://schema/head.df");
    assert!(texts(&head)[0].contains("ADD TABLE \"Visit\""));

    let remove = json!({ "edits": [{ "edit": "remove",
        "object": { "kind": "table", "name": "Visit" } }] });
    rig.ok("edit_schema", &remove);
    assert!(!texts(&read("oxabl-schema://schema/draft.df"))[0].contains("ADD TABLE \"Visit\""));
    assert!(texts(&read("oxabl-schema://schema/head.df"))[0].contains("ADD TABLE \"Visit\""));

    let wrong = rig.message(
        "resources/read",
        &json!({ "uri": "oxabl-schema://nothing" }),
    );
    assert_eq!(wrong["error"]["code"], -32602);
    let none = rig.message("resources/read", &json!({}));
    assert_eq!(none["error"]["message"], "resources/read needs a uri.");

    let nothing = empty(NONE);
    let message = nothing.message(
        "resources/read",
        &json!({ "uri": "oxabl-schema://schema/draft.df" }),
    );
    assert_eq!(message["error"]["code"], -32603, "{message}");
    assert!(message["error"]["message"].is_string());
    let project = nothing.message(
        "resources/read",
        &json!({ "uri": "oxabl-schema://project" }),
    );
    assert_eq!(texts(&project["result"])[0], "null");
    assert_eq!(
        temporary_folders(),
        before,
        "the scratch folders are removed"
    );
}

#[test]
fn lists_seven_prompts_with_their_arguments() {
    let rig = shop(NONE);
    let result = rig.message("prompts/list", &json!({}))["result"].clone();
    let prompts = result["prompts"].as_array().must("prompts");
    let names: Vec<&str> = prompts
        .iter()
        .filter_map(|prompt| prompt["name"].as_str())
        .collect();
    assert_eq!(
        names,
        [
            "review_schema",
            "review_storage_areas",
            "review_security",
            "check_migration_safety",
            "find_performance_problems",
            "write_migration_scripts",
            "explain_changes",
        ]
    );
    for prompt in prompts {
        assert!(prompt["title"].as_str().must("a title").len() > 5);
        assert!(prompt["description"].as_str().must("a description").len() > 20);
    }
    assert_eq!(prompts[0]["arguments"], json!([]));
    let argument = &prompts[3]["arguments"][0];
    assert_eq!(argument["name"], "version");
    assert_eq!(argument["required"], false);
    assert!(
        argument["description"]
            .as_str()
            .must("a description")
            .contains("draft")
    );
    assert_eq!(prompts[5]["arguments"][0]["name"], "version");
    assert_eq!(prompts[6]["arguments"][0]["name"], "from");
}

#[test]
fn a_prompt_fills_in_its_argument_or_its_default() {
    let rig = shop(NONE);
    let text = |name: &str, params: Value| {
        let mut all = json!({ "name": name });
        for (key, value) in params.as_object().must("an object") {
            all[key] = value.clone();
        }
        let result = rig.message("prompts/get", &all)["result"].clone();
        assert_eq!(result["messages"][0]["role"], "user");
        assert_eq!(result["messages"][0]["content"]["type"], "text");
        assert!(result["description"].is_string());
        result["messages"][0]["content"]["text"]
            .as_str()
            .must("a text")
            .to_string()
    };
    let plain = text("review_schema", json!({}));
    assert!(plain.contains("schema_summary"));
    assert!(!plain.contains('{'));
    assert!(
        text("check_migration_safety", json!({}))
            .starts_with("Check the migration to version draft.")
    );
    let given = json!({ "arguments": { "version": "release-3" } });
    assert!(
        text("check_migration_safety", given.clone())
            .starts_with("Check the migration to version release-3.")
    );
    assert!(text("write_migration_scripts", given).contains("migration to version release-3 with"));
    assert!(text("explain_changes", json!({})).starts_with("Compare version head with"));
    let from = json!({ "arguments": { "from": "v2" } });
    assert!(text("explain_changes", from).starts_with("Compare version v2 with"));
    let empty_argument = json!({ "arguments": { "from": "" } });
    assert!(text("explain_changes", empty_argument).starts_with("Compare version head with"));
    let other_argument = json!({ "arguments": { "version": "x" } });
    assert!(text("explain_changes", other_argument).starts_with("Compare version head with"));
    let number = json!({ "arguments": { "from": 4 } });
    assert!(text("explain_changes", number).starts_with("Compare version head with"));

    let unknown = rig.message("prompts/get", &json!({ "name": "nothing" }));
    assert_eq!(unknown["error"]["code"], -32602);
    assert_eq!(unknown["error"]["message"], "There is no prompt nothing.");
    let none = rig.message("prompts/get", &json!({}));
    assert_eq!(none["error"]["message"], "There is no prompt .");
}

#[test]
fn the_scratch_folder_of_a_resource_is_for_the_person_only() {
    let _alone = scratch_lock();
    let before = scratch_writes().len();
    let rig = shop(NONE);
    rig.message(
        "resources/read",
        &json!({ "uri": "oxabl-schema://schema/draft.df" }),
    );
    let writes = scratch_writes();
    assert_eq!(writes.len(), before + 1, "one file in one folder");
    let (folder, mode) = &writes[before];
    assert_eq!(folder.parent(), Some(std::env::temp_dir().as_path()));
    #[cfg(unix)]
    assert_eq!(*mode, Some(0o700));
    #[cfg(not(unix))]
    assert_eq!(*mode, None);
    assert!(!folder.exists(), "and gone afterwards");
}

#[test]
fn a_schema_that_is_too_large_for_a_resource_is_not_read_whole() {
    let _alone = scratch_lock();
    let before = temporary_folders();
    let rig = shop(ALL);
    for table in 0..6 {
        add_big_table(&rig, &format!("Big{table}"), 100);
    }
    let draft = rig.message(
        "resources/read",
        &json!({ "uri": "oxabl-schema://schema/draft.df" }),
    );
    assert_eq!(draft["error"]["code"], -32603);
    assert_eq!(
        draft["error"]["message"],
        "The schema is too large for a resource. Use export_df."
    );
    let head = rig.message(
        "resources/read",
        &json!({ "uri": "oxabl-schema://schema/head.df" }),
    );
    assert!(texts(&head["result"])[0].contains("ADD TABLE \"Item\""));
    let exported = crate::common::path(&rig.folder, "big.df");
    rig.ok("export_df", &json!({ "path": exported }));
    assert!(std::fs::metadata(&exported).must("the export").len() > 16 * 1024 * 1024);
    assert_eq!(temporary_folders(), before);
}

#[test]
fn a_schema_of_some_size_is_a_resource() {
    let _alone = scratch_lock();
    let rig = crate::common::sports(NONE);
    let draft = rig.message(
        "resources/read",
        &json!({ "uri": "oxabl-schema://schema/draft.df" }),
    );
    let text = &texts(&draft["result"])[0];
    assert!(text.len() > 50_000, "{}", text.len());
    assert!(text.contains("ADD TABLE \"Warehouse\""));
}
