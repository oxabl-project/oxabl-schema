use oxabl_schema_image::{Digest, ObjectKey};

pub(crate) const NAME_BYTES_MAX: usize = 4096;

#[derive(Debug)]
pub(crate) struct Bad;

#[derive(Default)]
pub(crate) struct Writer {
    bytes: Vec<u8>,
}

impl Writer {
    pub(crate) fn u8(&mut self, value: u8) {
        self.bytes.push(value);
    }

    pub(crate) fn u32(&mut self, value: u32) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    pub(crate) fn u64(&mut self, value: u64) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    pub(crate) fn i64(&mut self, value: i64) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    pub(crate) fn len(&mut self, count: usize) {
        let Ok(count) = u32::try_from(count) else {
            panic!("a count fits in u32")
        };
        self.u32(count);
    }

    pub(crate) fn str(&mut self, text: &str) {
        self.len(text.len());
        self.bytes.extend_from_slice(text.as_bytes());
    }

    pub(crate) fn digest(&mut self, digest: &Digest) {
        self.bytes.extend_from_slice(digest.as_bytes());
    }

    pub(crate) fn key(&mut self, key: &ObjectKey) {
        self.u8(u8::from(key.is_table()));
        self.str(key.name());
    }

    pub(crate) fn finish(self) -> Vec<u8> {
        self.bytes
    }
}

pub(crate) struct Reader<'b> {
    bytes: &'b [u8],
    at: usize,
}

impl<'b> Reader<'b> {
    pub(crate) fn new(bytes: &'b [u8]) -> Reader<'b> {
        Reader { bytes, at: 0 }
    }

    fn take(&mut self, count: usize) -> Result<&'b [u8], Bad> {
        let end = self.at.checked_add(count).ok_or(Bad)?;
        let part = self.bytes.get(self.at..end).ok_or(Bad)?;
        self.at = end;
        Ok(part)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], Bad> {
        self.take(N)?.try_into().map_err(|_| Bad)
    }

    pub(crate) fn u8(&mut self) -> Result<u8, Bad> {
        Ok(self.array::<1>()?[0])
    }

    pub(crate) fn u32(&mut self) -> Result<u32, Bad> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    pub(crate) fn u64(&mut self) -> Result<u64, Bad> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    pub(crate) fn i64(&mut self) -> Result<i64, Bad> {
        Ok(i64::from_le_bytes(self.array()?))
    }

    /// A count of items that each take at least `item_bytes`.
    pub(crate) fn count(&mut self, item_bytes: usize, max: usize) -> Result<usize, Bad> {
        assert!(item_bytes > 0);
        let count = usize::try_from(self.u32()?).map_err(|_| Bad)?;
        let left = self.bytes.len() - self.at;
        if count > max || count > left / item_bytes {
            return Err(Bad);
        }
        Ok(count)
    }

    pub(crate) fn str(&mut self, max: usize) -> Result<&'b str, Bad> {
        let count = usize::try_from(self.u32()?).map_err(|_| Bad)?;
        if count > max {
            return Err(Bad);
        }
        std::str::from_utf8(self.take(count)?).map_err(|_| Bad)
    }

    pub(crate) fn digest(&mut self) -> Result<Digest, Bad> {
        Ok(Digest::from_bytes(self.array()?))
    }

    pub(crate) fn key(&mut self) -> Result<ObjectKey, Bad> {
        let table = self.u8()?;
        let name = self.str(NAME_BYTES_MAX)?;
        let key = match table {
            0 => ObjectKey::sequence(name),
            1 => ObjectKey::table(name),
            _ => return Err(Bad),
        };
        if name.is_empty() || key.name() != name {
            return Err(Bad);
        }
        Ok(key)
    }

    pub(crate) fn end(&self) -> Result<(), Bad> {
        if self.at == self.bytes.len() {
            Ok(())
        } else {
            Err(Bad)
        }
    }
}
