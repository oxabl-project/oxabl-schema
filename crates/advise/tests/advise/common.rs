use oxabl_schema::{DfEdit, ObjectRef};
use oxabl_schema_advise::{Evidence, findings};
use oxabl_schema_api::{Edit, Finding, ObjectKind, ObjectName};
use oxabl_schema_image::{Image, ObjectKey, attribute_text};

pub fn load(text: &str) -> Image {
    let Ok(loaded) = Image::from_df(text) else {
        panic!("the text is in the limits")
    };
    assert_eq!(loaded.problems, Vec::<String>::new());
    loaded.image
}

pub fn schema_findings(image: &Image) -> Vec<Finding> {
    findings(Evidence {
        image,
        facts: None,
        history: &[],
    })
}

/// A `.df` text that is built from small parts.
#[derive(Default)]
pub struct Df(pub String);

impl Df {
    pub fn sequence(&mut self, name: &str, attributes: &str) {
        self.0
            .push_str(&format!("ADD SEQUENCE \"{name}\"\n{attributes}\n\n"));
    }

    pub fn table(&mut self, name: &str, attributes: &str) {
        self.0
            .push_str(&format!("ADD TABLE \"{name}\"\n{attributes}\n\n"));
    }

    pub fn field(&mut self, table: &str, name: &str, kind: &str, attributes: &str) {
        self.0.push_str(&format!(
            "ADD FIELD \"{name}\" OF \"{table}\" AS {kind} \n{attributes}\n\n"
        ));
    }

    pub fn index(&mut self, table: &str, name: &str, attributes: &str, fields: &[&str]) {
        self.0.push_str(&format!(
            "ADD INDEX \"{name}\" ON \"{table}\" \n{attributes}\n"
        ));
        for field in fields {
            self.0
                .push_str(&format!("  INDEX-FIELD \"{field}\" ASCENDING \n"));
        }
        self.0.push('\n');
    }

    pub fn image(&self) -> Image {
        load(&self.0)
    }
}

fn quoted(text: &str) -> Option<&str> {
    let start = text.find('"')? + 1;
    let end = start + text[start..].find('"')?;
    Some(&text[start..end])
}

/// New indexes of a table go after its last field, which every index can name.
fn after_last_field(image: &Image, df: &str) -> Option<ObjectRef> {
    let (_, after_on) = df.split_once(" ON ")?;
    let table = quoted(after_on)?;
    let object = image.object(&ObjectKey::table(table))?;
    let last = object
        .text()
        .lines()
        .rfind(|line| line.starts_with("ADD FIELD"))?;
    let field = quoted(last)?;
    Some(ObjectRef::field(table, field))
}

fn reference(object: &ObjectName) -> ObjectRef {
    let table = object.table.as_deref().unwrap_or_default();
    match object.kind {
        ObjectKind::Table => ObjectRef::table(&object.name),
        ObjectKind::Sequence => ObjectRef::sequence(&object.name),
        ObjectKind::Field => ObjectRef::field(table, &object.name),
        ObjectKind::Index => ObjectRef::index(table, &object.name),
    }
}

/// The edits of the image crate for the edits of the api.
pub fn df_edits(image: &Image, edits: &[Edit]) -> Vec<DfEdit> {
    let mut out = Vec::new();
    for edit in edits {
        match edit {
            Edit::Add { df } => out.push(DfEdit::AddDirective {
                after: after_last_field(image, df),
                directive: df.clone(),
            }),
            Edit::Remove { object } => out.push(DfEdit::RemoveDirective {
                object: reference(object),
            }),
            Edit::Rename { object, new_name } => out.push(DfEdit::Rename {
                object: reference(object),
                new_name: new_name.clone(),
            }),
            Edit::Set { object, attribute } => {
                let object = reference(object);
                let attribute =
                    attribute_text(object.kind, &attribute.keyword, attribute.value.as_deref())
                        .unwrap_or_else(|problem| panic!("a fix sets a valid value: {problem}"));
                out.push(DfEdit::SetAttribute { object, attribute });
            }
            Edit::Unset { object, keyword } => out.push(DfEdit::RemoveAttribute {
                object: reference(object),
                keyword: keyword.clone(),
            }),
            Edit::Replace { object, df } => {
                out.push(DfEdit::RemoveDirective {
                    object: reference(object),
                });
                out.push(DfEdit::AddDirective {
                    after: None,
                    directive: df.clone(),
                });
            }
            Edit::SetType { .. } => panic!("no fix changes a data type"),
        }
    }
    out
}
