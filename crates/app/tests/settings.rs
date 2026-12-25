//! What the app keeps for each project, through the file of the settings.

use std::path::PathBuf;

use oxabl_schema_api::{FilterOp, RowFilter};
use oxabl_schema_app::settings::{PINS_MAX, PROJECTS_MAX, SAVED_MAX, Settings};

fn file(test: &str) -> PathBuf {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(test);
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
