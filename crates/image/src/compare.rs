use std::collections::BTreeSet;

use oxabl_schema::{RenameHints, Schema, SchemaDiff, diff};

use crate::{Image, ObjectKey, schema_of};

/// The difference of two images, with the two schemas that it was made of.
///
/// The schemas hold only the objects that differ.
#[derive(Debug, Clone)]
pub struct Compared {
    pub from: Schema,
    pub to: Schema,
    pub diff: SchemaDiff,
}

impl Image {
    /// The objects that are not equal in `other`, in the order of keys.
    #[must_use]
    pub fn changed_keys(&self, other: &Image) -> Vec<ObjectKey> {
        let keys: BTreeSet<&ObjectKey> = self.objects.keys().chain(other.objects.keys()).collect();
        keys.into_iter()
            .filter(|key| {
                let from = self.objects.get(*key).map(|object| object.digest());
                let to = other.objects.get(*key).map(|object| object.digest());
                from != to
            })
            .cloned()
            .collect()
    }

    /// The changes that turn this image into `other`.
    #[must_use]
    pub fn compare(&self, other: &Image, hints: &RenameHints) -> Compared {
        let changed = self.changed_keys(other);
        let from = self.schema_of_keys(&changed);
        let to = other.schema_of_keys(&changed);
        let diff = diff(&from, &to, hints);
        Compared { from, to, diff }
    }

    fn schema_of_keys(&self, keys: &[ObjectKey]) -> Schema {
        schema_of(
            keys.iter()
                .filter_map(|key| self.objects.get(key))
                .map(|object| object.text()),
        )
    }
}
