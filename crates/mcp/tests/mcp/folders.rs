//! Where an assistant may read and write files, and what it never learns about a connection.

use std::path::PathBuf;

use serde_json::{Value, json};

use crate::common::{ALL, Must, Rig, empty, path, shop, shop_database};

/// A folder next to the folder of the rig, with a `.df` file in it.
fn elsewhere(rig: &Rig) -> PathBuf {
    let name = rig
        .folder
        .file_name()
        .must("a name")
        .to_string_lossy()
        .into_owned();
    let folder = rig.folder.with_file_name(format!("{name}-elsewhere"));
    std::fs::remove_dir_all(&folder).ok();
    std::fs::create_dir_all(&folder).must("a folder");
    std::fs::write(folder.join("other.df"), crate::common::SHOP).must("a file");
    folder
}

fn refused(rig: &Rig, tool: &str, arguments: &Value) -> String {
    let failure = rig.fails(tool, arguments);
    assert_eq!(failure["error"], "not_allowed", "{tool} {arguments}");
    failure["message"].as_str().must("a message").to_string()
}

#[test]
fn a_file_is_written_only_in_the_folder_of_the_project_or_a_folder_that_was_allowed() {
    let rig = shop(ALL);
    let outside = elsewhere(&rig);
    let target = path(&outside, "out.df");
    let message = refused(&rig, "export_df", &json!({ "path": target }));
    let folder = oxabl_schema_mcp::real_path(&rig.folder).must("the folder");
    assert!(
        message.starts_with(&format!(
            "{target} is outside the folders that an assistant may use."
        )),
        "{message}"
    );
    assert!(
        message.contains(&format!("inside {}.", folder.display())),
        "{message}"
    );
    assert!(message.ends_with(
        "The person can allow a folder in Settings, or start the server with --allow-folder DIR."
    ));
    assert!(!outside.join("out.df").exists());

    let page = path(&outside, "out.html");
    refused(&rig, "export_report", &json!({ "path": page }));
    assert!(!outside.join("out.html").exists());

    let inside = path(&rig.folder, "in.df");
    rig.ok("export_df", &json!({ "path": inside }));
    assert!(rig.folder.join("in.df").exists());
    rig.ok("export_df", &json!({ "path": "relative.df" }));
    assert!(
        rig.folder.join("relative.df").exists(),
        "a short path is in the folder of the project"
    );
    rig.ok("export_df", &json!({ "path": "new/deeper.df" }));
    assert!(rig.folder.join("new/deeper.df").exists());

    assert!(rig.server.folders().is_empty());
    rig.server.set_folders(vec![outside.clone()]);
    assert_eq!(rig.server.folders(), vec![outside.clone()]);
    rig.ok("export_df", &json!({ "path": target }));
    assert!(outside.join("out.df").exists());
    let message = refused(
        &rig,
        "export_df",
        &json!({ "path": path(&rig.folder, "../third.df") }),
    );
    assert!(
        message.contains(
            &oxabl_schema_mcp::real_path(&outside)
                .must("a folder")
                .display()
                .to_string()
        ),
        "{message}"
    );
    assert!(message.contains(" or "), "{message}");
    rig.server.set_folders(Vec::new());
    refused(&rig, "export_df", &json!({ "path": target }));
    std::fs::remove_dir_all(&outside).ok();
}

#[test]
fn a_path_cannot_climb_out_with_dots() {
    let rig = shop(ALL);
    let outside = elsewhere(&rig);
    let name = outside
        .file_name()
        .must("a name")
        .to_string_lossy()
        .into_owned();
    refused(
        &rig,
        "export_df",
        &json!({ "path": format!("../{name}/up.df") }),
    );
    refused(
        &rig,
        "export_df",
        &json!({ "path": path(&rig.folder, &format!("../{name}/up.df")) }),
    );
    rig.ok("export_df", &json!({ "path": "missing/../x.df" }));
    assert!(rig.folder.join("x.df").exists());
    assert!(!rig.folder.join("missing").exists());
    assert!(!outside.join("up.df").exists());
    rig.ok("export_df", &json!({ "path": "./dot.df" }));
    rig.ok(
        "export_df",
        &json!({ "path": path(&rig.folder, "a/../b.df") }),
    );
    assert!(rig.folder.join("b.df").exists());
    let deep = format!("{}/x.df", "../".repeat(300));
    refused(&rig, "export_df", &json!({ "path": deep }));
    std::fs::remove_dir_all(&outside).ok();
}

#[test]
fn files_are_read_only_from_allowed_folders_and_only_regular_ones() {
    let rig = shop(ALL);
    let outside = elsewhere(&rig);
    let other = path(&outside, "other.df");
    refused(&rig, "import_df", &json!({ "path": other }));
    refused(
        &rig,
        "create_project",
        &json!({ "path": path(&rig.folder, "b.oxs"), "df": other }),
    );
    refused(&rig, "open_project", &json!({ "path": other }));
    for version in [format!("file:{other}"), other.clone()] {
        refused(&rig, "compare", &json!({ "from": version, "to": "head" }));
        refused(&rig, "compare", &json!({ "from": "head", "to": version }));
        refused(&rig, "plan_migration", &json!({ "from": version }));
        refused(&rig, "schema_summary", &json!({ "version": version }));
        refused(
            &rig,
            "table",
            &json!({ "name": "Item", "version": version }),
        );
        refused(
            &rig,
            "table",
            &json!({ "names": ["Item"], "version": version }),
        );
        refused(
            &rig,
            "export_df",
            &json!({ "path": "x.df", "version": version }),
        );
        let plan = json!({ "from": version, "to": "head", "directory": "plan" });
        refused(&rig, "export_plan", &plan);
    }
    let here = path(&rig.folder, "schema.df");
    rig.ok(
        "compare",
        &json!({ "from": format!("file:{here}"), "to": "head" }),
    );
    rig.ok("compare", &json!({ "from": "schema.df", "to": "head" }));
    rig.ok("schema_summary", &json!({ "version": "schema.df" }));
    rig.ok(
        "table",
        &json!({ "names": ["Item"], "version": "schema.df" }),
    );
    rig.ok("import_df", &json!({ "path": "schema.df" }));

    rig.server.set_folders(vec![outside.clone()]);
    rig.ok("compare", &json!({ "from": other, "to": "head" }));
    rig.ok("import_df", &json!({ "path": other }));

    let message = refused(
        &rig,
        "import_df",
        &json!({ "path": path(&rig.folder, "none.df") }),
    );
    assert!(
        message.ends_with("is not a file that can be read."),
        "{message}"
    );
    refused(&rig, "import_df", &json!({ "path": path(&rig.folder, "") }));
    let folder = refused(&rig, "import_df", &json!({ "path": " " }));
    assert_eq!(folder, "The path is empty.");
    std::fs::remove_dir_all(&outside).ok();
}

#[cfg(unix)]
#[test]
fn a_link_does_not_lead_out_of_the_allowed_folders() {
    use std::os::unix::fs::symlink;
    let rig = shop(ALL);
    let outside = elsewhere(&rig);
    symlink(&outside, rig.folder.join("door")).must("a link to a folder");
    symlink(outside.join("other.df"), rig.folder.join("file.df")).must("a link to a file");
    refused(&rig, "export_df", &json!({ "path": "door/x.df" }));
    refused(&rig, "export_df", &json!({ "path": "door/deeper/x.df" }));
    refused(
        &rig,
        "export_plan",
        &json!({ "from": "empty", "to": "head", "directory": "door/plan" }),
    );
    refused(&rig, "import_df", &json!({ "path": "file.df" }));
    refused(&rig, "export_df", &json!({ "path": "file.df" }));
    refused(&rig, "compare", &json!({ "from": "file.df", "to": "head" }));
    assert!(!outside.join("x.df").exists());
    assert!(!outside.join("plan").exists());

    rig.server.set_folders(vec![outside.clone()]);
    rig.ok("export_df", &json!({ "path": "door/x.df" }));
    assert!(outside.join("x.df").exists());
    rig.ok("import_df", &json!({ "path": "file.df" }));

    let inside = rig.folder.join("real");
    std::fs::create_dir_all(&inside).must("a folder");
    symlink(&inside, rig.folder.join("shortcut")).must("a link inside");
    rig.server.set_folders(Vec::new());
    rig.ok("export_df", &json!({ "path": "shortcut/y.df" }));
    assert!(inside.join("y.df").exists());
    std::fs::remove_dir_all(&outside).ok();
}

#[cfg(unix)]
#[test]
fn a_pipe_is_never_opened() {
    let rig = shop(ALL);
    let pipe = rig.folder.join("pipe.df");
    let made = std::process::Command::new("mkfifo")
        .arg(&pipe)
        .status()
        .must("mkfifo runs");
    assert!(made.success());
    let given = pipe.display().to_string();
    let message = |tool: &str, arguments: Value| {
        let failure = rig.fails(tool, &arguments);
        failure["message"].as_str().must("a message").to_string()
    };
    assert!(
        message("import_df", json!({ "path": given })).ends_with("is not a file that can be read.")
    );
    assert!(
        message("compare", json!({ "from": given, "to": "head" }))
            .ends_with("is not a file that can be read.")
    );
    assert!(message("export_df", json!({ "path": given })).ends_with("is not a file."));
    refused(
        &rig,
        "compare",
        &json!({ "from": "file:/dev/null", "to": "head" }),
    );
    let again = rig.ok("project", &json!({}));
    assert_eq!(again["result"]["table_count"], 2, "the engine is not stuck");
}

#[test]
fn the_project_file_is_not_a_place_to_export_to() {
    let rig = shop(ALL);
    let project = path(&rig.folder, "project.oxs");
    let message = refused(&rig, "create_project", &json!({ "path": project }));
    assert_eq!(
        message,
        format!("{project} is the project file. Give another path.")
    );
    refused(
        &rig,
        "create_project",
        &json!({ "path": "./sub/../project.oxs" }),
    );
    let message = refused(&rig, "export_df", &json!({ "path": "project.oxs" }));
    assert_eq!(message, "Give a .df file in place of project.oxs.");
    rig.ok("open_project", &json!({ "path": "project.oxs" }));
    assert_eq!(rig.ok("project", &json!({}))["result"]["table_count"], 2);
}

#[test]
fn a_folder_of_files_is_a_folder_and_a_file_is_a_file() {
    let rig = shop(ALL);
    let target = path(&rig.folder, "dir.df");
    let plan = json!({ "from": "empty", "to": "head", "directory": target });
    rig.ok("export_plan", &plan);
    assert!(rig.folder.join("dir.df/up.df").exists());
    let message = refused(&rig, "export_df", &json!({ "path": target }));
    assert!(message.ends_with("is not a file."), "{message}");
    let file = path(&rig.folder, "schema.df");
    let message = refused(
        &rig,
        "export_plan",
        &json!({ "from": "empty", "to": "head", "directory": file }),
    );
    assert!(message.ends_with("is not a folder."), "{message}");
    let migration = refused(
        &rig,
        "export_migration",
        &json!({ "version": 1, "directory": file }),
    );
    assert!(migration.ends_with("is not a folder."));
    let elsewhere = path(&rig.folder.with_file_name("not-here"), "migration");
    refused(
        &rig,
        "export_migration",
        &json!({ "version": 1, "directory": elsewhere }),
    );
}

#[test]
fn with_no_project_open_only_an_allowed_folder_will_do() {
    let rig = empty(ALL);
    let message = refused(&rig, "export_df", &json!({ "path": "x.df" }));
    assert_eq!(
        message,
        "x.df cannot be used: no folder is allowed. Open a project first. The person can allow a folder in Settings, or start the server with --allow-folder DIR."
    );
    let absolute = path(&rig.folder, "x.df");
    let message = refused(&rig, "create_project", &json!({ "path": absolute }));
    assert!(message.contains("no folder is allowed"), "{message}");
    rig.server.set_folders(vec![rig.folder.clone()]);
    std::fs::write(rig.folder.join("a.df"), crate::common::SHOP).must("a file");
    rig.ok(
        "create_project",
        &json!({ "path": "made.oxs", "df": "a.df" }),
    );
    assert_eq!(rig.ok("project", &json!({}))["result"]["name"], "made");
    assert_eq!(rig.ok("project", &json!({}))["result"]["table_count"], 2);
}

#[test]
fn at_most_sixty_four_folders_count() {
    let rig = shop(ALL);
    let outside = elsewhere(&rig);
    let mut folders: Vec<PathBuf> = (0..64)
        .map(|at| rig.folder.join(format!("f{at}")))
        .collect();
    folders.push(outside.clone());
    rig.server.set_folders(folders);
    assert_eq!(rig.server.folders().len(), 64);
    refused(
        &rig,
        "export_df",
        &json!({ "path": path(&outside, "late.df") }),
    );
    std::fs::remove_dir_all(&outside).ok();
}

#[test]
fn a_connection_is_known_by_its_name_and_its_access_only() {
    let rig = shop_database(ALL);
    let listed = rig.ok("connections", &json!({}))["result"].clone();
    assert_eq!(
        listed,
        json!([
            { "name": "shop", "access": "develop" },
            { "name": "broken", "access": "read_only" },
            { "name": "slow", "access": "develop" },
            { "name": "lagging", "access": "develop" },
            { "name": "sluggish", "access": "develop" },
            { "name": "stuck", "access": "develop" },
        ])
    );
    let failed = rig.fails("connect", &json!({ "name": "broken" }));
    assert_eq!(failed["error"], "database");
    let state = rig.ok("connection_state", &json!({}))["result"].clone();
    assert_eq!(state["state"], "failed");
    assert_eq!(state["name"], "broken");
    rig.ok("connect", &json!({ "name": "shop" }));
    rig.ok("connection_state", &json!({}));
    rig.ok(
        "run_abl",
        &json!({ "abl": "MESSAGE \"hi\".", "confirm": "shop" }),
    );
    rig.fails(
        "apply_migration",
        &json!({ "version": 1, "confirm": "shop" }),
    );
    rig.ok("measure", &json!({}));
    rig.ok("applied_migrations", &json!({}));
    for uri in ["oxabl-schema://project", "oxabl-schema://schema/draft.df"] {
        let read = rig.message("resources/read", &json!({ "uri": uri }));
        assert!(!read.to_string().contains(crate::common::SECRET));
    }
    let tools = rig.message("tools/list", &json!({}));
    assert!(!tools.to_string().contains(crate::common::SECRET));
}

#[test]
fn hidden_files_and_folders_are_never_used() {
    let rig = shop(ALL);
    std::fs::create_dir_all(rig.folder.join(".ssh")).must("a folder");
    for given in [".ssh/keys.df", ".bashrc", ".hidden.df", "sub/.x/y.df"] {
        let message = refused(&rig, "export_df", &json!({ "path": given }));
        assert_eq!(
            message,
            format!(
                "{given} has a part that starts with a dot. An assistant may not use hidden files."
            )
        );
    }
    std::fs::write(rig.folder.join(".ssh/keys.df"), crate::common::SHOP).must("a file");
    refused(&rig, "import_df", &json!({ "path": ".ssh/keys.df" }));
    refused(
        &rig,
        "compare",
        &json!({ "from": "file:.ssh/keys.df", "to": "head" }),
    );
    refused(
        &rig,
        "export_plan",
        &json!({ "from": "empty", "to": "head", "directory": ".plan" }),
    );
    assert!(!rig.folder.join(".ssh/keys.df.html").exists());
    assert!(!rig.folder.join(".plan").exists());
}

#[cfg(unix)]
#[test]
fn a_link_to_a_hidden_file_is_refused() {
    use std::os::unix::fs::symlink;
    let rig = shop(ALL);
    std::fs::write(rig.folder.join(".secret"), "hello").must("a file");
    symlink(rig.folder.join(".secret"), rig.folder.join("open.df")).must("a link");
    let message = refused(&rig, "export_df", &json!({ "path": "open.df" }));
    assert!(message.contains("starts with a dot"), "{message}");
    assert_eq!(
        std::fs::read_to_string(rig.folder.join(".secret")).must("the file"),
        "hello"
    );
}

#[cfg(unix)]
#[test]
fn a_link_that_leads_nowhere_and_a_folder_that_cannot_be_read_are_refused() {
    use std::os::unix::fs::{PermissionsExt as _, symlink};
    let rig = shop(ALL);
    let outside = elsewhere(&rig);
    symlink(outside.join("new.df"), rig.folder.join("nowhere.df")).must("a link");
    refused(&rig, "export_df", &json!({ "path": "nowhere.df" }));
    assert!(!outside.join("new.df").exists());

    let closed = rig.folder.join("closed");
    std::fs::create_dir_all(&closed).must("a folder");
    std::fs::write(closed.join("notes.txt"), "mine").must("a file");
    let mode = |bits| std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(bits));
    mode(0o300).must("a folder that nobody lists");
    let plan = json!({ "from": "empty", "to": "head", "directory": "closed" });
    let answer = rig.fails("export_plan", &plan);
    mode(0o700).must("a folder that opens again");
    assert_eq!(answer["message"], "closed is a folder that cannot be read.");
    assert!(!closed.join("up.df").exists());
    std::fs::remove_dir_all(&outside).ok();
}

#[test]
fn each_tool_writes_and_reads_only_its_own_kind_of_file() {
    let rig = shop(ALL);
    for (tool, given, wanted) in [
        ("export_df", "notes.txt", ".df"),
        ("export_df", "page.html", ".df"),
        ("export_df", "df", ".df"),
        ("export_report", "out.df", ".html or .htm"),
        ("create_project", "new.df", ".oxs"),
    ] {
        let message = refused(&rig, tool, &json!({ "path": given }));
        assert_eq!(
            message,
            format!("Give a {wanted} file in place of {given}.")
        );
        assert!(!rig.folder.join(given).exists());
    }
    rig.ok("export_report", &json!({ "path": "page.HTML" }));
    rig.ok("export_report", &json!({ "path": "page.htm" }));
    std::fs::write(rig.folder.join("notes.txt"), crate::common::SHOP).must("a file");
    refused(&rig, "import_df", &json!({ "path": "notes.txt" }));
    refused(&rig, "open_project", &json!({ "path": "schema.df" }));
    refused(
        &rig,
        "compare",
        &json!({ "from": "file:notes.txt", "to": "head" }),
    );
}

#[test]
fn a_file_or_a_folder_that_the_app_did_not_write_is_not_replaced() {
    let rig = shop(ALL);
    std::fs::write(rig.folder.join("mine.df"), "hello\nssh-ed25519 AAAA").must("a file");
    std::fs::write(rig.folder.join("mine.html"), "<p>notes</p>").must("a file");
    let message = refused(&rig, "export_df", &json!({ "path": "mine.df" }));
    assert_eq!(
        message,
        "mine.df is there already, and the app did not write it. Give a new name."
    );
    refused(&rig, "export_report", &json!({ "path": "mine.html" }));
    assert_eq!(
        std::fs::read_to_string(rig.folder.join("mine.df")).must("the file"),
        "hello\nssh-ed25519 AAAA"
    );
    rig.ok("export_df", &json!({ "path": "schema.df" }));
    rig.ok("export_df", &json!({ "path": "schema.df" }));
    rig.ok("export_report", &json!({ "path": "page.html" }));
    rig.ok("export_report", &json!({ "path": "page.html" }));
    std::fs::write(rig.folder.join("empty.df"), "").must("a file");
    rig.ok("export_df", &json!({ "path": "empty.df" }));

    let plan = json!({ "from": "empty", "to": "head", "directory": "plan" });
    rig.ok("export_plan", &plan);
    rig.ok("export_plan", &plan);
    std::fs::create_dir_all(rig.folder.join("papers")).must("a folder");
    std::fs::write(rig.folder.join("papers/notes.txt"), "mine").must("a file");
    let message = refused(
        &rig,
        "export_plan",
        &json!({ "from": "empty", "to": "head", "directory": "papers" }),
    );
    assert_eq!(
        message,
        "papers holds files that the app did not write. Give a new folder."
    );
    std::fs::create_dir_all(rig.folder.join("blank")).must("a folder");
    rig.ok(
        "export_plan",
        &json!({ "from": "empty", "to": "head", "directory": "blank" }),
    );
}

/// The real file system, with a list of every path that the checks looked at.
struct Recorder(std::sync::Arc<std::sync::Mutex<Vec<PathBuf>>>);

impl Recorder {
    fn note(&self, path: &std::path::Path) {
        let mut seen = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        seen.push(path.to_path_buf());
    }
}

impl oxabl_schema_mcp::Disk for Recorder {
    fn real_path(&self, path: &std::path::Path) -> std::io::Result<PathBuf> {
        self.note(path);
        oxabl_schema_mcp::RealDisk.real_path(path)
    }

    fn kind(&self, path: &std::path::Path) -> Option<oxabl_schema_mcp::Kind> {
        self.note(path);
        oxabl_schema_mcp::RealDisk.kind(path)
    }

    fn head(&self, path: &std::path::Path, buffer: &mut [u8]) -> std::io::Result<usize> {
        self.note(path);
        oxabl_schema_mcp::RealDisk.head(path, buffer)
    }

    fn names(
        &self,
        path: &std::path::Path,
        limit: usize,
    ) -> std::io::Result<Vec<std::ffi::OsString>> {
        self.note(path);
        oxabl_schema_mcp::RealDisk.names(path, limit)
    }
}

/// What a refusal says of a path that is outside. On Windows, a path from the root of no drive is
/// refused before it is placed.
fn refusal_outside(path: &str) -> &'static str {
    if cfg!(windows) && path.starts_with('/') && !path.starts_with("//") {
        "with its drive"
    } else {
        "is outside the folders"
    }
}

#[test]
fn a_path_outside_is_never_looked_at() {
    use oxabl_schema_mcp::Disk as _;
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let start = crate::common::Start {
        permissions: ALL,
        df: Some(crate::common::SHOP),
        database: false,
    };
    let rig = crate::common::rig_on(&start, Box::new(Recorder(seen.clone())));
    let outside = elsewhere(&rig);
    let name = outside
        .file_name()
        .must("a name")
        .to_string_lossy()
        .into_owned();
    let other = path(&outside, "other.df");
    let given = [
        other.clone(),
        format!("../{name}/other.df"),
        format!("{}/../{name}/other.df", rig.folder.display()),
        "//host/share/x.df".to_string(),
        "/net/host/share/x.df".to_string(),
        "/dev/null".to_string(),
        format!("{}x.df", "../".repeat(40)),
    ];
    for path in &given {
        let refusal = refused(&rig, "import_df", &json!({ "path": path }));
        refused(&rig, "export_df", &json!({ "path": path }));
        refused(
            &rig,
            "schema_summary",
            &json!({ "version": format!("file:{path}") }),
        );
        assert!(refusal.contains(refusal_outside(path)), "{refusal}");
    }
    let missing = refused(
        &rig,
        "import_df",
        &json!({ "path": path(&outside, "none.df") }),
    );
    let there = refused(&rig, "import_df", &json!({ "path": other }));
    assert_eq!(
        missing.replace("none.df", ""),
        there.replace("other.df", ""),
        "the refusal does not say whether the file is there"
    );
    let inside = oxabl_schema_mcp::RealDisk
        .real_path(&rig.folder)
        .must("the folder");
    let seen = seen
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let outside_real = oxabl_schema_mcp::RealDisk
        .real_path(&outside)
        .must("the folder");
    for path in seen.iter() {
        assert!(
            !path.starts_with(&outside) && !path.starts_with(&outside_real),
            "{} was looked at",
            path.display()
        );
        assert!(
            path.starts_with(&rig.folder)
                || path.starts_with(&inside)
                || path.ends_with("oxabl-schema"),
            "{} was looked at",
            path.display()
        );
    }
    std::fs::remove_dir_all(&outside).ok();
}
