//! What the app keeps for each project, through the file of the settings.

use std::path::PathBuf;

use oxabl_schema_api::{FilterOp, RowFilter};
use oxabl_schema_app::settings::{
    FOLDERS_MAX, Keeper, PINS_MAX, PROJECTS_MAX, SAVED_MAX, Settings,
};
use oxabl_schema_app::theme::Appearance;

fn file(test: &str) -> PathBuf {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(test);
    if folder.exists() {
        std::fs::remove_dir_all(&folder).unwrap_or_else(|error| panic!("a clean folder: {error}"));
    }
    std::fs::create_dir_all(&folder).unwrap_or_else(|error| panic!("a folder: {error}"));
    folder.join("settings.json")
}

fn name_filter(text: &str) -> RowFilter {
    RowFilter {
        field: "Name".into(),
        op: FilterOp::Begins,
        value: Some(text.into()),
    }
}

#[test]
fn pins_and_saved_filters_are_kept_for_each_project_and_stay_in_bounds() {
    let path = file("settings-kept");
    let mut settings = Settings::default();
    let prefs = settings.project_mut("/work/shop.oxs");
    prefs.toggle_pin("Item");
    prefs.toggle_pin("Order");
    prefs.toggle_pin("item");
    assert!(prefs.save_filter("Item", "Parts", &[name_filter("Part")]));
    assert!(prefs.save_filter("Item", "Parts", &[name_filter("Bolt")]));
    assert!(prefs.rename_filter("Item", "Parts", "Bolts"));
    settings.project_mut("/work/other.oxs").toggle_pin("Visit");
    settings.save(Some(&path));

    let back = Settings::load(Some(&path));
    let shop = back.project("/work/shop.oxs").map(|p| p.pinned.clone());
    assert_eq!(shop, Some(vec!["Order".to_string()]));
    let kept: Vec<_> = back
        .project("/work/shop.oxs")
        .map(|p| p.filters_of("item").cloned().collect())
        .unwrap_or_default();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].name, "Bolts");
    assert_eq!(kept[0].conditions, [name_filter("Bolt")]);
    assert_eq!(
        back.project("/work/other.oxs").map(|p| p.pinned.len()),
        Some(1)
    );

    let mut crowded = Settings::default();
    for project in 0..PROJECTS_MAX + 5 {
        let prefs = crowded.project_mut(&format!("/work/{project}.oxs"));
        for table in 0..PINS_MAX + 5 {
            prefs.toggle_pin(&format!("T{table}"));
        }
        for saved in 0..SAVED_MAX + 5 {
            prefs.save_filter("T", &format!("F{saved}"), &[name_filter("x")]);
        }
    }
    crowded.save(Some(&path));
    let back = Settings::load(Some(&path));
    assert_eq!(back.projects.len(), PROJECTS_MAX);
    assert!(back.projects.iter().all(|p| p.pinned.len() == PINS_MAX));
    assert!(back.projects.iter().all(|p| p.filters.len() == SAVED_MAX));
}

fn pins(settings: &Settings, project: &str) -> Vec<String> {
    settings
        .project(project)
        .map(|prefs| prefs.pinned.clone())
        .unwrap_or_default()
}

#[test]
fn two_runs_keep_each_others_changes_and_a_removal_stays_removed() {
    let path = file("settings-two-runs");
    let mut start = Settings::default();
    let prefs = start.project_mut("/work/shop.oxs");
    prefs.toggle_pin("Item");
    prefs.toggle_pin("Order");
    prefs.save_filter("Item", "Parts", &[name_filter("Part")]);
    start.save(Some(&path));

    let (first, mut mine) = Keeper::open(path.clone());
    let (second, mut theirs) = Keeper::open(path.clone());

    mine.project_mut("/work/shop.oxs").toggle_pin("Item");
    mine.project_mut("/work/shop.oxs")
        .save_filter("Item", "Bolts", &[name_filter("Bolt")]);
    first.write(1, &mine);

    theirs.appearance = Appearance::Dark;
    theirs.project_mut("/work/other.oxs").toggle_pin("Visit");
    theirs.project_mut("/work/shop.oxs").toggle_pin("Part");
    second.write(1, &theirs);

    let back = Settings::load(Some(&path));
    assert_eq!(back.appearance, Appearance::Dark);
    assert_eq!(pins(&back, "/work/shop.oxs"), ["Order", "Part"]);
    assert_eq!(pins(&back, "/work/other.oxs"), ["Visit"]);
    let names: Vec<_> = back
        .project("/work/shop.oxs")
        .map(|prefs| prefs.filters.iter().map(|f| f.name.clone()).collect())
        .unwrap_or_default();
    assert_eq!(names, ["Parts", "Bolts"]);

    mine.appearance = Appearance::Light;
    first.write(2, &mine);
    let back = Settings::load(Some(&path));
    assert_eq!(back.appearance, Appearance::Light);
    assert_eq!(pins(&back, "/work/shop.oxs"), ["Order", "Part"]);
    assert_eq!(pins(&back, "/work/other.oxs"), ["Visit"]);
}

#[test]
fn two_runs_keep_each_others_allowed_folders_and_a_removed_one_stays_removed() {
    let path = file("settings-folders");
    let mut start = Settings::default();
    assert!(start.allow_folder("/work/shop"));
    assert!(start.allow_folder("/work/old"));
    assert!(!start.allow_folder("/work/shop"));
    start.save(Some(&path));

    let (first, mut mine) = Keeper::open(path.clone());
    let (second, mut theirs) = Keeper::open(path.clone());
    mine.mcp_folders.retain(|folder| folder != "/work/old");
    assert!(mine.allow_folder("/work/mine"));
    first.write(1, &mine);
    assert!(theirs.allow_folder("/work/theirs"));
    second.write(1, &theirs);

    let back = Settings::load(Some(&path));
    assert_eq!(
        back.mcp_folders,
        ["/work/shop", "/work/mine", "/work/theirs"]
    );

    let mut crowded = Settings::default();
    for at in 0..FOLDERS_MAX + 5 {
        crowded.allow_folder(&format!("/work/{at}"));
    }
    assert_eq!(crowded.mcp_folders.len(), FOLDERS_MAX);
    assert!(!crowded.allow_folder("/work/one-more"));
}

#[test]
fn writes_in_a_burst_leave_a_whole_file_with_the_last_state() {
    let path = file("settings-burst");
    let (keeper, mut settings) = Keeper::open(path.clone());
    let mut snapshots = Vec::new();
    for count in 1..=40_u64 {
        let prefs = settings.project_mut("/work/shop.oxs");
        prefs.toggle_pin(&format!("Table{count}"));
        if count % 3 == 0 {
            prefs.toggle_pin(&format!("Table{}", count - 1));
        }
        snapshots.push((count, settings.clone()));
    }
    let threads: Vec<_> = snapshots
        .into_iter()
        .rev()
        .map(|(count, snapshot)| {
            let keeper = std::sync::Arc::clone(&keeper);
            std::thread::spawn(move || keeper.write(count, &snapshot))
        })
        .collect();
    for thread in threads {
        thread.join().unwrap_or_else(|_| panic!("a writer ended"));
    }
    let back = Settings::load(Some(&path));
    assert_eq!(
        pins(&back, "/work/shop.oxs"),
        pins(&settings, "/work/shop.oxs")
    );
    let leftovers = std::fs::read_dir(path.parent().unwrap_or(&path))
        .map(|entries| entries.flatten().count())
        .unwrap_or_default();
    assert_eq!(leftovers, 1, "only settings.json is left");
}

#[test]
fn a_file_that_does_not_read_is_kept_aside_and_the_person_is_told_once() {
    let path = file("settings-broken");
    let folder = path.parent().unwrap_or(&path).to_path_buf();
    std::fs::create_dir_all(&folder).unwrap_or_else(|error| panic!("a folder: {error}"));
    std::fs::write(&path, b"{\"scale\": 1} tail of an older file")
        .unwrap_or_else(|error| panic!("{error}"));

    let (keeper, mut settings) = Keeper::open(path.clone());
    let notice = keeper.notice().unwrap_or_default();
    assert!(notice.contains("settings.json.bad"), "{notice}");
    assert_eq!(settings, Settings::default());
    assert!(!path.exists());

    settings.project_mut("/work/shop.oxs").toggle_pin("Item");
    keeper.write(1, &settings);
    let kept = std::fs::read(folder.join("settings.json.bad")).unwrap_or_default();
    assert_eq!(kept, b"{\"scale\": 1} tail of an older file");
    assert_eq!(
        pins(&Settings::load(Some(&path)), "/work/shop.oxs"),
        ["Item"]
    );

    let (again, _) = Keeper::open(path);
    assert_eq!(again.notice(), None);
}
