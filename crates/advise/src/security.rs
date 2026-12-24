use oxabl_schema::{Field, Table};
use oxabl_schema_api::Finding;

use crate::rule::{SC001, SC002, field_object, table_object};
use crate::text::{
    API, CARD, CARD_WORD, COUNT_WORD, CREDIT, KEY, PASSWORD, PRIVATE, TAX, TAX_WORD, TOKEN,
    name_bits,
};

pub(crate) fn check(table: &Table, out: &mut Vec<Finding>) {
    secret_fields(table, out);
    frozen(table, out);
}

fn kind_of(field: &Field) -> Option<&'static str> {
    let bits = name_bits(&field.display_name);
    if bits == 0 {
        return None;
    }
    let has = |wanted: u32| bits & wanted != 0;
    if has(PASSWORD) {
        return Some("a password");
    }
    if has(TOKEN) || (has(API) && has(KEY)) || (has(PRIVATE) && has(KEY)) {
        return Some("a token or key");
    }
    if has(CARD_WORD) || (has(CARD) && has(COUNT_WORD)) || (has(CREDIT) && has(CARD)) {
        return Some("a card number");
    }
    if has(TAX_WORD) || (has(TAX) && has(COUNT_WORD)) {
        return Some("a tax id");
    }
    None
}

fn secret_fields(table: &Table, out: &mut Vec<Finding>) {
    if table.encryption == Some(true) {
        return;
    }
    for field in table.fields.iter().filter(|field| !field.case_sensitive) {
        if let Some(kind) = kind_of(field) {
            let note = format!("{} looks like {kind}.", field.display_name);
            let object = field_object(&table.display_name, &field.display_name);
            out.push(SC001.finding(Some(object), Some(note)));
        }
    }
}

fn frozen(table: &Table, out: &mut Vec<Finding>) {
    if table.frozen {
        out.push(SC002.finding(Some(table_object(&table.display_name)), None));
    }
}
