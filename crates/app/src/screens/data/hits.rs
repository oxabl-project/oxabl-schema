//! The record of each hit: its key values, read as the hit comes into view.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::Context;
use oxabl_schema_api::{Command, PageDirection, Reply, RowQuery, SearchHit, TableView, VersionRef};
use oxabl_schema_link::HITS_MAX;

use super::DataScreen;

/// The most records read at the same time.
const IN_FLIGHT_MAX: usize = 4;
/// The most key fields shown for a record.
const KEY_FIELDS_MAX: usize = 3;
/// Characters kept before the found text, so that it shows in a short cell.
const BEFORE_CHARS: usize = 24;

#[derive(Default)]
pub(super) struct Keys {
    /// The key values of a record, by row id.
    known: HashMap<String, String>,
    asked: HashSet<String>,
    /// The table views, by table; `None` while one is read.
    views: HashMap<String, Option<Rc<TableView>>>,
    in_flight: usize,
}

impl Keys {
    pub(super) fn of(&self, rowid: &str) -> Option<&str> {
        self.known.get(rowid).map(String::as_str)
    }
}

/// The fields that name a record: those of the primary index, or the first field.
fn key_fields(view: &TableView) -> Vec<String> {
    let index = view
        .indexes
        .iter()
        .find(|i| i.primary && !i.word && !i.fields.is_empty())
        .or_else(|| {
            view.indexes
                .iter()
                .find(|i| i.unique && !i.fields.is_empty())
        });
    match index {
        Some(index) => index
            .fields
            .iter()
            .take(KEY_FIELDS_MAX)
            .map(|f| f.name.clone())
            .collect(),
        None => view.fields.iter().take(1).map(|f| f.name.clone()).collect(),
    }
}

/// The text cut to start a little before `needle`, split around its first match.
pub(super) fn marked(text: &str, needle: &str) -> (String, String, String) {
    let lower = text.to_lowercase();
    let found = (!needle.is_empty())
        .then(|| lower.find(&needle.to_lowercase()))
        .flatten()
        .filter(|at| text.is_char_boundary(*at) && text.is_char_boundary(at + needle.len()));
    let Some(at) = found else {
        return (text.to_string(), String::new(), String::new());
    };
    let before: Vec<char> = text[..at].chars().collect();
    let skip = before.len().saturating_sub(BEFORE_CHARS);
    let mut head: String = before[skip..].iter().collect();
    if skip > 0 {
        head.insert(0, '…');
    }
    let end = at + needle.len();
    (head, text[at..end].to_string(), text[end..].to_string())
}

impl DataScreen {
    /// Reads the records of the hits from `first` to `last` that are not known yet.
    pub(super) fn want_keys(&mut self, hits: &[SearchHit], cx: &mut Context<Self>) {
        for hit in hits {
            if self.search.keys.in_flight >= IN_FLIGHT_MAX
                || self.search.keys.known.len() >= HITS_MAX as usize
            {
                return;
            }
            match self.search.keys.views.get(&hit.table) {
                None => self.read_view(&hit.table, cx),
                Some(None) => {}
                Some(Some(view)) => {
                    if !self.search.keys.asked.contains(&hit.rowid) {
                        let fields = key_fields(view);
                        self.read_key(hit, fields, cx);
                    }
                }
            }
        }
    }

    fn read_view(&mut self, table: &str, cx: &mut Context<Self>) {
        self.search.keys.views.insert(table.to_string(), None);
        let id = self.search.id;
        let name = table.to_string();
        let this = cx.entity().downgrade();
        let command = Command::Table {
            version: VersionRef::Draft,
            name: name.clone(),
        };
        self.session.update(cx, |session, cx| {
            session.send_cancellable(command, cx, move |_, answer, cx| {
                this.update(cx, |screen, cx| {
                    if let (true, Ok(Reply::Table(view))) = (screen.search.id == id, answer) {
                        screen.search.keys.views.insert(name, Some(Rc::from(view)));
                        cx.notify();
                    }
                })
                .ok();
            });
        });
    }

    /// The row before the hit, then the hit's own row: a page starts after its cursor.
    fn read_key(&mut self, hit: &SearchHit, fields: Vec<String>, cx: &mut Context<Self>) {
        self.search.keys.asked.insert(hit.rowid.clone());
        self.search.keys.in_flight += 1;
        let id = self.search.id;
        let rowid = hit.rowid.clone();
        let mut query = RowQuery {
            table: hit.table.clone(),
            fields,
            index: None,
            cursor: Some(hit.rowid.clone()),
            direction: PageDirection::Previous,
            limit: 1,
        };
        let this = cx.entity().downgrade();
        self.session.update(cx, |session, cx| {
            session.send_cancellable(
                Command::Rows {
                    query: query.clone(),
                },
                cx,
                move |session, answer, cx| {
                    let Ok(Reply::Rows(before)) = answer else {
                        this.update(cx, |screen, _| screen.key_read(id, &rowid, None))
                            .ok();
                        return;
                    };
                    query.cursor = before.rows.first().map(|r| r.rowid.clone());
                    query.direction = PageDirection::Next;
                    session.send_cancellable(Command::Rows { query }, cx, move |_, answer, cx| {
                        let text = match answer {
                            Ok(Reply::Rows(page)) => {
                                page.rows.first().filter(|r| r.rowid == rowid).map(|row| {
                                    page.fields
                                        .iter()
                                        .zip(&row.values)
                                        .map(|(f, v)| {
                                            format!("{f} {}", v.as_deref().unwrap_or("?"))
                                        })
                                        .collect::<Vec<_>>()
                                        .join(", ")
                                })
                            }
                            _ => None,
                        };
                        this.update(cx, |screen, cx| {
                            screen.key_read(id, &rowid, text);
                            cx.notify();
                        })
                        .ok();
                    });
                },
            );
        });
    }

    fn key_read(&mut self, id: u64, rowid: &str, text: Option<String>) {
        if id != self.search.id {
            return;
        }
        self.search.keys.in_flight = self.search.keys.in_flight.saturating_sub(1);
        self.search
            .keys
            .known
            .insert(rowid.to_string(), text.unwrap_or_default());
    }
}
