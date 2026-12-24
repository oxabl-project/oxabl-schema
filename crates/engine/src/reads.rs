use std::collections::HashMap;
use std::sync::Arc;

use oxabl_schema_advise::Evidence;
use oxabl_schema_api::{
    ChangeKind, Failure, FailureKind, Finding, ObjectKind, RenameHint, Reply, SchemaSummary,
    Telemetry, VersionRef,
};
use oxabl_schema_image::{Image, ObjectKey};

use crate::catalog::Parsed;
use crate::find::FIND_TEXT_MAX;
use crate::project::count;
use crate::schema::{Answer, HISTORY_READ_MAX, SchemaSide, storage};
use crate::views;

/// The most measurements of one `History` answer.
pub const HISTORY_MAX: u32 = 10_000;

fn change_of(head: &Image, draft: &Image, key: &ObjectKey) -> Option<ChangeKind> {
    match (head.object(key), draft.object(key)) {
        (None, Some(_)) => Some(ChangeKind::Added),
        (Some(_), None) => Some(ChangeKind::Removed),
        (Some(old), Some(new)) if old.digest() != new.digest() => Some(ChangeKind::Changed),
        _ => None,
    }
}

fn findings_by_table(findings: &[Finding]) -> HashMap<String, u32> {
    let mut counts = HashMap::new();
    for finding in findings {
        let Some(object) = &finding.object else {
            continue;
        };
        let table = match object.kind {
            ObjectKind::Table => &object.name,
            ObjectKind::Field | ObjectKind::Index => match &object.table {
                Some(table) => table,
                None => continue,
            },
            ObjectKind::Sequence => continue,
        };
        *counts.entry(table.to_ascii_lowercase()).or_insert(0) += 1;
    }
    counts
}

impl SchemaSide {
    pub fn summary(&mut self, version: &VersionRef) -> Answer {
        let image = self.resolve(version)?;
        let draft = *version == VersionRef::Draft;
        let head = if draft {
            self.work()?.head_image.clone()
        } else {
            image.clone()
        };
        let counts = if draft {
            findings_by_table(&self.findings()?)
        } else {
            HashMap::new()
        };
        let mut summary = SchemaSummary::default();
        let removed = head.objects().filter(|o| image.object(o.key()).is_none());
        let objects: Vec<_> = image.objects().chain(removed).cloned().collect();
        self.caches.catalog.prepare(objects.iter());
        for object in objects {
            let changed = change_of(&head, &image, object.key());
            match self.caches.catalog.get(&object).as_deref() {
                Some(Parsed::Table(table)) => {
                    summary.field_count += count(table.fields.len());
                    summary.index_count += count(table.indexes.len());
                    let findings = counts.get(object.key().name()).copied().unwrap_or(0);
                    let view = views::table_summary(table, changed, findings);
                    summary.tables.push(view);
                }
                Some(Parsed::Sequence(sequence)) => {
                    summary
                        .sequences
                        .push(views::sequence_view(sequence, changed));
                }
                None => {}
            }
        }
        Ok(Reply::Summary(summary))
    }

    pub fn table(&mut self, version: &VersionRef, name: &str) -> Answer {
        let image = self.resolve(version)?;
        let object = image
            .object(&ObjectKey::table(name))
            .ok_or_else(|| {
                Failure::new(FailureKind::NotFound, format!("There is no table {name}."))
            })?
            .clone();
        let parsed = self.caches.catalog.table(&object);
        let Some(Parsed::Table(table)) = parsed.as_deref() else {
            return Err(
                Failure::new(FailureKind::NotFound, format!("There is no table {name}.")).into(),
            );
        };
        Ok(Reply::Table(Box::new(views::table_view(
            table,
            object.text(),
        ))))
    }

    pub fn find(&mut self, text: &str, limit: u32) -> Answer {
        if text.len() > FIND_TEXT_MAX {
            return Err(Failure::new(FailureKind::Invalid, "The search text is too long.").into());
        }
        let draft = self.work()?.draft.clone();
        let caches = &mut self.caches;
        let found = caches.finder.find(&draft, &mut caches.catalog, text, limit);
        Ok(Reply::Matches(found))
    }

    pub fn relations(&mut self, table: Option<&str>) -> Answer {
        let draft = self.work()?.draft.clone();
        let digest = draft.digest();
        let all = match &self.caches.relations {
            Some((cached, list)) if *cached == digest => Arc::clone(list),
            _ => {
                let list = Arc::new(oxabl_schema_advise::relations(&draft));
                self.caches.relations = Some((digest, Arc::clone(&list)));
                list
            }
        };
        let list = all
            .iter()
            .filter(|relation| {
                table.is_none_or(|table| {
                    relation.parent.eq_ignore_ascii_case(table)
                        || relation.child.eq_ignore_ascii_case(table)
                })
            })
            .cloned()
            .collect();
        Ok(Reply::Relations(list))
    }

    /// The measurements that the rules read, oldest first.
    fn measurements(&mut self) -> Result<Arc<Vec<Telemetry>>, Failure> {
        if let Some((measures, list)) = &self.caches.history {
            if *measures == self.measures {
                return Ok(Arc::clone(list));
            }
        }
        let list = Arc::new(
            self.work_mut()?
                .store
                .history(HISTORY_READ_MAX)
                .map_err(storage)?,
        );
        self.caches.history = Some((self.measures, Arc::clone(&list)));
        Ok(list)
    }

    pub fn findings(&mut self) -> Result<Arc<Vec<Finding>>, Failure> {
        let draft = self.work()?.draft.clone();
        let digest = draft.digest();
        if let Some((cached, measures, list)) = &self.caches.findings {
            if *cached == digest && *measures == self.measures {
                return Ok(Arc::clone(list));
            }
        }
        let history = self.measurements()?;
        let facts = self.shared.connected().map(|connected| connected.facts);
        let evidence = Evidence {
            image: &draft,
            facts: facts.as_ref(),
            history: &history,
        };
        let list = Arc::new(oxabl_schema_advise::findings(evidence));
        self.caches.findings = Some((digest, self.measures, Arc::clone(&list)));
        Ok(list)
    }

    pub fn forecasts(&mut self) -> Answer {
        let draft = self.work()?.draft.clone();
        let history = self.measurements()?;
        let facts = self.shared.connected().map(|connected| connected.facts);
        let evidence = Evidence {
            image: &draft,
            facts: facts.as_ref(),
            history: &history,
        };
        Ok(Reply::Forecasts(oxabl_schema_advise::forecasts(evidence)))
    }

    pub fn history(&mut self, limit: u32) -> Answer {
        let limit = limit.min(HISTORY_MAX);
        let list = self.work_mut()?.store.history(limit).map_err(storage)?;
        Ok(Reply::History(list))
    }

    pub fn compare(
        &mut self,
        from: &VersionRef,
        to: &VersionRef,
        renames: &[RenameHint],
    ) -> Answer {
        let from = self.resolve(from)?;
        let to = self.resolve(to)?;
        Ok(Reply::Changes(oxabl_schema_migrate::changes(
            &from, &to, renames,
        )))
    }

    pub fn export_df(&mut self, version: &VersionRef, path: &str) -> Answer {
        let image = self.resolve(version)?;
        let bytes = crate::codepage::encode(&image.to_df(), image.codepage())?;
        self.shared
            .world()
            .write(std::path::Path::new(path), &bytes)
            .map_err(|message| Failure::new(FailureKind::Storage, message))?;
        Ok(Reply::Done)
    }
}
