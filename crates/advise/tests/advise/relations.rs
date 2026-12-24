use oxabl_schema_advise::{RELATIONS_MAX, relations};

use crate::common::load;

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
