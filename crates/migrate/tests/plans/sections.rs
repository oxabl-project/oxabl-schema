use oxabl_schema_api::{ObjectKind, ScriptPhase, SectionKind, StepAction};

use super::*;

use SectionKind::{Offline, PostDeploy, PreDeploy, Trigger};

#[test]
fn a_rename_keeps_its_data_when_a_staged_index_takes_the_new_name() {
    let from = [
        table("T", ""),
        field("T", "Amount", INTEGER, 10, ""),
        field("T", "Code", CHARACTER, 20, ""),
        index("T", "Sku", &[], &["Amount"]),
    ]
    .concat();
    let to = [
        table("T", ""),
        field("T", "Amount", CHARACTER, 10, ""),
        field("T", "Sku", CHARACTER, 20, "  CASE-SENSITIVE\n"),
        index("T", "Sku", &[], &["Amount"]),
    ]
    .concat();
    let migration = planned(&from, &to, &[renamed(ObjectKind::Field, "Code", "Sku")]);
    assert!(
        migration
            .up
            .contains("RENAME FIELD \"Code\" OF \"T\" TO \"Sku\""),
        "{}",
        migration.up
    );
    assert!(
        !migration.up.contains("DROP FIELD \"Code\""),
        "{}",
        migration.up
    );
}

#[test]
fn an_index_stays_renamed_when_a_staged_field_takes_its_new_name() {
    let from = [
        table("T", ""),
        field("T", "Price", INTEGER, 10, ""),
        field("T", "Code", CHARACTER, 20, ""),
        index("T", "ByCode", &[], &["Code"]),
    ]
    .concat();
    let to = [
        table("T", ""),
        field("T", "Price", CHARACTER, 10, ""),
        field("T", "Code", CHARACTER, 20, ""),
        index("T", "Price", &[], &["Code"]),
    ]
    .concat();
    let migration = planned(&from, &to, &[renamed(ObjectKind::Index, "ByCode", "Price")]);
    assert!(
        migration
            .up
            .contains("RENAME INDEX \"ByCode\" TO \"Price\""),
        "{}",
        migration.up
    );
    assert!(
        !migration.up.contains("DROP INDEX \"ByCode\""),
        "{}",
        migration.up
    );
}

/// `A` becomes `B`, `C` takes the name `A`, and a new field takes the name `C`. The index
/// `i1` becomes `i2`, a new index takes its name, and another is on the new `C`.
#[test]
fn a_chain_of_renames_keeps_each_object_apart() {
    let from = [
        table("T", ""),
        field("T", "A", INTEGER, 10, ""),
        field("T", "C", CHARACTER, 20, ""),
        index("T", "i1", &[], &["A"]),
    ]
    .concat();
    let to = [
        table("T", ""),
        field("T", "B", INTEGER, 10, ""),
        field("T", "A", CHARACTER, 20, ""),
        field("T", "C", "logical", 30, ""),
        field("T", "N", "date", 40, ""),
        index("T", "i2", &[], &["B"]),
        index("T", "i1", &[], &["A"]),
        index("T", "i3", &[], &["C"]),
    ]
    .concat();
    let renames = [
        renamed(ObjectKind::Field, "A", "B"),
        renamed(ObjectKind::Field, "C", "A"),
        renamed(ObjectKind::Index, "i1", "i2"),
    ];
    let migration = planned(&from, &to, &renames);
    let post = section(&migration, PostDeploy);
    assert!(
        post.contains("RENAME FIELD \"A\" OF \"T\" TO \"B\""),
        "{post}"
    );
    let offline = section(&migration, Offline);
    assert!(
        offline.contains("RENAME FIELD \"C\" OF \"T\" TO \"A\""),
        "{offline}"
    );
    for added in ["ADD FIELD \"C\"", "ADD INDEX \"i1\"", "ADD INDEX \"i3\""] {
        assert!(offline.contains(added), "{added}: {offline}");
    }
    let pre = section(&migration, PreDeploy);
    assert!(pre.contains("ADD FIELD \"N\""), "{pre}");
    assert!(!pre.contains("ADD INDEX"), "{pre}");
    assert!(!migration.up.contains("DROP FIELD"), "{}", migration.up);
}

#[test]
fn a_change_of_case_is_a_rename_that_goes_out_after_the_deploy() {
    let from = [table("T", ""), field("T", "code", CHARACTER, 10, "")].concat();
    let to = [table("T", ""), field("T", "Code", CHARACTER, 10, "")].concat();
    let migration = planned(&from, &to, &[]);
    assert_eq!(kinds(&migration), [PostDeploy], "{}", migration.up);
    assert_eq!(codes(&migration), ["MG009"]);
    let migration = planned(&table("note", ""), &table("Note", ""), &[]);
    assert!(
        codes(&migration).contains(&"MG010"),
        "{:?}",
        migration.risks
    );
}

/// A unique index that stops being unique, next to a dropped one, has no steps that load,
/// so the whole change is one offline delta that drops and adds each retyped field.
fn all_offline() -> (String, String) {
    let from = [
        table("T", ""),
        field("T", "Id", INTEGER, 10, ""),
        field("T", "Since", "date", 20, ""),
        field("T", "Amount", INTEGER, 30, ""),
        field("T", "Total", INTEGER, 40, ""),
        field("T", "Name", CHARACTER, 50, "  INITIAL ?\n"),
        index("T", "d", &["UNIQUE", "PRIMARY"], &["Id"]),
        index("T", "b", &[], &["Since"]),
    ]
    .concat();
    let to = [
        table("T", ""),
        field("T", "Id", INTEGER, 10, ""),
        field("T", "Since", "date", 20, ""),
        field("T", "Amount", CHARACTER, 30, ""),
        field("T", "Total", "int64", 40, ""),
        field("T", "Name", CHARACTER, 50, "  INITIAL ?\n  MANDATORY\n"),
        index("T", "d", &["PRIMARY"], &["Id"]),
        field("T", "Added", CHARACTER, 60, "  MANDATORY\n"),
    ]
    .concat();
    (from, to)
}

#[test]
fn a_plan_that_runs_all_offline_exports_the_data_that_it_drops() {
    let (from, to) = all_offline();
    let migration = planned(&from, &to, &[]);
    assert_eq!(kinds(&migration), [Offline]);
    let found = codes(&migration);
    assert!(found.contains(&"MG000"), "{found:?}");
    let title = "A new mandatory field. No script fills the rows that are there.";
    assert!(migration.risks.iter().any(|r| r.title == title));
    for dropped in ["Amount", "Total"] {
        let lost = |r: &oxabl_schema_api::Risk| r.code == "MG016" && r.object.name == dropped;
        assert!(migration.risks.iter().any(lost), "{:?}", migration.risks);
    }
    assert!(
        !found.contains(&"MG015") && !found.contains(&"MG017"),
        "{found:?}"
    );
    for dropped in ["Amount", "Total"] {
        let line = format!("DROP FIELD \"{dropped}\" OF \"T\"");
        assert!(migration.up.contains(&line), "{}", migration.up);
    }
    assert_eq!(
        script_names(&migration),
        ["export-t-amount", "export-t-total", "fill-t-name"]
    );
    assert!(
        migration
            .scripts
            .iter()
            .all(|s| s.phase == ScriptPhase::Before)
    );
}

#[test]
fn an_inactive_index_on_a_retyped_field_is_built_offline() {
    let from = [
        table("T", ""),
        field("T", "Code", INTEGER, 10, ""),
        index("T", "p", &["PRIMARY"], &["Code"]),
        index("T", "x", &["INACTIVE"], &["Code"]),
    ]
    .concat();
    let to = [
        table("T", ""),
        field("T", "Code", CHARACTER, 10, ""),
        index("T", "p", &["PRIMARY"], &["Code"]),
        index("T", "x", &[], &["Code"]),
    ]
    .concat();
    let migration = planned(&from, &to, &[]);
    assert!(
        !migration
            .steps
            .iter()
            .any(|s| matches!(s.action, StepAction::ActivateIndex { .. }))
    );
    assert!(!codes(&migration).contains(&"MG005"));
}

#[test]
fn a_reshaped_index_keeps_its_old_form_until_the_offline_step() {
    let from = [
        table("T", ""),
        field("T", "Id", INTEGER, 10, ""),
        field("T", "Code", CHARACTER, 20, ""),
        index("T", "p", &["PRIMARY"], &["Id"]),
        index("T", "x", &[], &["Code"]),
    ]
    .concat();
    let to = [
        table("T", ""),
        field("T", "Id", INTEGER, 10, ""),
        field("T", "Code", CHARACTER, 20, ""),
        index("T", "p", &["PRIMARY"], &["Id"]),
        index("T", "x", &["UNIQUE", "DESCRIPTION \"Codes\""], &["Code"]),
    ]
    .concat();
    let migration = planned(&from, &to, &[]);
    assert_eq!(kinds(&migration), [Offline], "{}", migration.up);
}

#[test]
fn a_table_is_frozen_late_and_its_triggers_go_in_their_own_section() {
    let plain = [table("T", ""), field("T", "Id", INTEGER, 10, "")].concat();
    let frozen = [table("T", "  FROZEN\n"), field("T", "Id", INTEGER, 10, "")].concat();
    let migration = planned(&plain, &frozen, &[]);
    assert_eq!(kinds(&migration), [PostDeploy], "{}", migration.up);
    let guarded = [
        table(
            "T",
            "  TABLE-TRIGGER \"CREATE\" NO-OVERRIDE PROCEDURE \"t.p\" CRC \"?\"\n",
        ),
        field("T", "Id", INTEGER, 10, ""),
    ]
    .concat();
    let migration = planned(&plain, &guarded, &[]);
    assert_eq!(kinds(&migration), [Trigger], "{}", migration.up);
}

fn field_trigger(program: &str) -> String {
    format!("  FIELD-TRIGGER \"ASSIGN\" NO-OVERRIDE PROCEDURE \"{program}\" CRC \"?\"\n")
}

#[test]
fn field_triggers_change_in_the_trigger_section_and_not_before() {
    let from = [
        table("T", ""),
        field("T", "Id", INTEGER, 10, &field_trigger("old.p")),
    ]
    .concat();
    let to = [
        table("T", ""),
        field("T", "Id", INTEGER, 10, &field_trigger("new.p")),
        field("T", "Extra", INTEGER, 20, &field_trigger("extra.p")),
    ]
    .concat();
    let migration = planned(&from, &to, &[]);
    let pre = section(&migration, PreDeploy);
    assert!(pre.contains("ADD FIELD \"Extra\""), "{pre}");
    assert!(!pre.contains("TRIGGER"), "{pre}");
    let trigger = section(&migration, Trigger);
    assert!(
        trigger.contains("new.p") && trigger.contains("extra.p"),
        "{trigger}"
    );
    assert_eq!(kinds(&migration), [PreDeploy, Trigger], "{}", migration.up);
}

/// Which sections drop an index, when a table goes from one set of indexes to another.
fn drop_sections(from: &[(&str, &[&str])], to: &[(&str, &[&str])]) -> Vec<SectionKind> {
    let build = |indexes: &[(&str, &[&str])]| {
        let mut text = table("T", "");
        text.push_str(&field("T", "Id", INTEGER, 10, ""));
        text.push_str(&field("T", "Code", CHARACTER, 20, ""));
        for (name, flags) in indexes {
            let part = if flags.contains(&"WORD") || *name == "z" {
                "Code"
            } else {
                "Id"
            };
            text.push_str(&index("T", name, flags, &[part]));
        }
        text
    };
    let migration = planned(&build(from), &build(to), &[]);
    let found = migration.sections.iter();
    found
        .filter(|s| s.df.contains("DROP INDEX"))
        .map(|s| s.kind)
        .collect()
}

#[test]
fn an_index_is_dropped_online_only_while_another_one_stays() {
    let primary: (&str, &[&str]) = ("p", &["PRIMARY"]);
    let plain: (&str, &[&str]) = ("n", &[]);
    let other: (&str, &[&str]) = ("m", &[]);
    let word: (&str, &[&str]) = ("w", &["WORD"]);
    let new: (&str, &[&str]) = ("z", &[]);
    assert_eq!(drop_sections(&[primary, plain], &[primary]), [PostDeploy]);
    assert_eq!(drop_sections(&[word, plain], &[word, new]), [Offline]);
    assert_eq!(drop_sections(&[plain, other], &[new]), [Offline]);
    let moved: (&str, &[&str]) = ("n", &["PRIMARY"]);
    assert_eq!(drop_sections(&[primary, plain], &[moved]), [Offline]);
}

#[test]
fn the_way_back_from_int64_is_one_delta_when_it_can_be_written() {
    let from = [table("T", ""), field("T", "d", INTEGER, 10, "")].concat();
    let to = [
        table("T", ""),
        field("T", "d", "int64", 10, ""),
        field("T", "e", INTEGER, 20, ""),
    ]
    .concat();
    let migration = planned(&from, &to, &[]);
    let down = migration.down.as_deref().unwrap_or_default();
    assert!(down.contains("DROP FIELD \"d\""), "{down}");
    assert!(
        down.contains("ADD FIELD \"d\" OF \"T\" AS integer"),
        "{down}"
    );
    assert!(!down.contains("UPDATE FIELD \"d\""), "{down}");
}
