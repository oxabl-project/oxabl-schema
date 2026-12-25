use oxabl_schema_advise::{RELATIONS_MAX, relations};

use crate::common::{Df, load};

#[test]
fn joins_of_a_real_schema_are_found_by_key_names() {
    let image = load(include_str!("../../../image/tests/fixtures/sp2k.df"));
    let found = relations(&image);
    assert!(found.len() >= 20, "{} relations", found.len());
    let find = |parent: &str, child: &str| {
        found
            .iter()
            .find(|relation| relation.parent == parent && relation.child == child)
    };
    let order = find("Customer", "Order");
    assert!(order.is_some_and(|r| r.fields == ["CustNum"] && r.confidence >= 500));
    assert!(find("Order", "OrderLine").is_some());
    assert!(find("Employee", "TimeSheet").is_some());
    assert!(find("OrderLine", "Customer").is_none());
    assert!(found.iter().all(|r| r.parent != r.child));
    assert!(found.iter().all(|r| r.confidence <= 1_000));
    let confidences: Vec<u32> = found.iter().map(|r| r.confidence).collect();
    let mut sorted = confidences.clone();
    sorted.sort_by(|a, b| b.cmp(a));
    assert_eq!(confidences, sorted);
    assert!(found.len() <= RELATIONS_MAX);
}

#[test]
fn an_empty_image_has_no_relations() {
    assert_eq!(relations(&oxabl_schema_image::Image::default()), Vec::new());
}

#[test]
fn one_reading_answers_like_the_functions() {
    use oxabl_schema_advise::{Evidence, Reading, findings};

    let image = load(include_str!("../../../image/tests/fixtures/sp2k.df"));
    let reading = Reading::new(&image);
    assert_eq!(reading.relations(), relations(&image));
    let evidence = Evidence {
        image: &image,
        facts: None,
        history: &[],
    };
    assert_eq!(reading.findings(None, &[]), findings(evidence));
}

fn keyed(df: &mut Df, table: &str, fields: &[(&str, &str)], indexes: &[(&str, &str, &[&str])]) {
    df.table(table, "  AREA \"Data\"");
    for (name, kind) in fields {
        let format = if *kind == "character" {
            "x(8)"
        } else {
            "->,>>>,>>9"
        };
        df.field(
            table,
            name,
            kind,
            &format!("  FORMAT \"{format}\"\n  MAX-WIDTH 8"),
        );
    }
    for (name, attributes, parts) in indexes {
        df.index(table, name, &format!("  AREA \"Idx\"{attributes}"), parts);
    }
}

fn lines(df: &Df) -> Vec<String> {
    relations(&df.image())
        .iter()
        .map(|r| {
            let fields = r.fields.join(",");
            format!("{} -> {} by {fields}: {}", r.parent, r.child, r.confidence)
        })
        .collect()
}

#[test]
fn a_join_is_scored_by_its_parts_its_index_its_names_and_the_of_join() {
    const UNIQUE: &str = "\n  UNIQUE\n  PRIMARY";
    let mut df = Df::default();
    keyed(
        &mut df,
        "Customer",
        &[("CustNum", "integer")],
        &[
            ("Pk", UNIQUE, &["CustNum"]),
            ("PkAgain", "\n  UNIQUE", &["CustNum"]),
        ],
    );
    keyed(
        &mut df,
        "Order",
        &[
            ("OrderNum", "integer"),
            ("SubNum", "integer"),
            ("CustNum", "integer"),
        ],
        &[
            ("Pk", UNIQUE, &["OrderNum", "SubNum"]),
            ("ByCust", "", &["CustNum"]),
        ],
    );
    keyed(
        &mut df,
        "Line",
        &[
            ("OrderNum", "integer"),
            ("SubNum", "integer"),
            ("Qty", "integer"),
        ],
        &[("ByOrder", "", &["OrderNum", "SubNum"])],
    );
    keyed(
        &mut df,
        "Note",
        &[("CustNum", "integer"), ("Text", "character")],
        &[("Pk", UNIQUE, &["Text"])],
    );
    keyed(
        &mut df,
        "Wide",
        &[("CustNum", "int64")],
        &[("ByCust", "", &["CustNum"])],
    );
    keyed(
        &mut df,
        "Text",
        &[("CustNum", "character")],
        &[("ByCust", "", &["CustNum"])],
    );
    assert_eq!(
        lines(&df),
        [
            "Order -> Line by OrderNum,SubNum: 800",
            "Customer -> Order by CustNum: 550",
            "Customer -> Wide by CustNum: 550",
            "Customer -> Note by CustNum: 400",
        ]
    );
}
