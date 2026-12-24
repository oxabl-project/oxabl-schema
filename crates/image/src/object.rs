use std::fmt;

/// The BLAKE3 digest of a canonical text.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Digest([u8; 32]);

impl Digest {
    #[must_use]
    pub fn of(bytes: &[u8]) -> Digest {
        Digest(*blake3::hash(bytes).as_bytes())
    }

    pub(crate) fn of_parts<'p>(parts: impl Iterator<Item = &'p [u8]>) -> Digest {
        let mut hasher = blake3::Hasher::new();
        for part in parts {
            hasher.update(part);
        }
        Digest(*hasher.finalize().as_bytes())
    }

    #[must_use]
    pub const fn from_bytes(bytes: [u8; 32]) -> Digest {
        Digest(bytes)
    }

    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Debug for Digest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in &self.0[..6] {
            write!(formatter, "{byte:02x}")?;
        }
        Ok(())
    }
}

/// The identity of a table or a sequence: its name with ASCII case folded.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ObjectKey {
    Sequence(String),
    Table(String),
}

impl ObjectKey {
    #[must_use]
    pub fn table(name: &str) -> ObjectKey {
        ObjectKey::Table(name.to_ascii_lowercase())
    }

    #[must_use]
    pub fn sequence(name: &str) -> ObjectKey {
        ObjectKey::Sequence(name.to_ascii_lowercase())
    }

    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            ObjectKey::Sequence(name) | ObjectKey::Table(name) => name,
        }
    }

    #[must_use]
    pub const fn is_table(&self) -> bool {
        matches!(self, ObjectKey::Table(_))
    }
}

/// A table with its fields and indexes, or a sequence, as canonical `.df` text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Object {
    key: ObjectKey,
    text: Box<str>,
    digest: Digest,
}

impl Object {
    /// `text` must be the canonical text of the object that `key` names.
    #[must_use]
    pub fn new(key: ObjectKey, text: String) -> Object {
        assert!(!key.name().is_empty(), "an object has a name");
        assert!(
            text.starts_with("ADD "),
            "the text of an object starts with ADD"
        );
        let digest = Digest::of(text.as_bytes());
        Object {
            key,
            text: text.into_boxed_str(),
            digest,
        }
    }

    #[must_use]
    pub const fn key(&self) -> &ObjectKey {
        &self.key
    }

    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    #[must_use]
    pub const fn digest(&self) -> &Digest {
        &self.digest
    }
}
