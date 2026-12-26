use std::collections::HashSet;

use oxabl_schema::{ObjectKind, Verb, parse_df_tree};

use crate::FILE;

/// Whether the text changes objects that it does not add.
pub(crate) fn is_delta(text: &str) -> bool {
    let tree = parse_df_tree(text, FILE);
    let mut tables = HashSet::new();
    for directive in tree.directives() {
        match (directive.verb, directive.object) {
            // What the app does not read of a database says nothing about its tables.
            (_, ObjectKind::Database | ObjectKind::Constraint) => {}
            (Verb::Update | Verb::Drop | Verb::Rename, _) => return true,
            (Verb::Add, ObjectKind::Table) => {
                if let Some(name) = directive.names.first() {
                    tables.insert(unquote(tree.token_text(*name)));
                }
            }
            (Verb::Add, ObjectKind::Field | ObjectKind::Index) => {
                let owner = directive.names.get(1).map(|n| unquote(tree.token_text(*n)));
                if owner.is_none_or(|owner| !tables.contains(&owner)) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn unquote(text: &str) -> String {
    text.trim_matches('"').to_ascii_lowercase()
}
