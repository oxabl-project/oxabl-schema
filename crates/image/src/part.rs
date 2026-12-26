use std::collections::HashSet;

use crate::{Image, Loaded, OBJECTS_MAX, ObjectKey};

/// The most bytes of a text that is read over a part of the image.
const TEXT_BYTES_MAX: usize = 64 * 1024;

impl Image {
    /// The image after `text`, read over only the objects that `text` can name.
    ///
    /// `None` leaves the text to a load over every object: a text that is large or has a problem.
    /// A name in another spelling is a problem too, because its object is not in the part.
    pub(crate) fn apply_to_part(&self, text: &str) -> Option<Loaded> {
        if text.len() > TEXT_BYTES_MAX {
            return None;
        }
        let named = Image {
            objects: self.named_in(text).collect(),
            codepage: self.codepage.clone(),
        };
        if named.len() == self.len() {
            return None;
        }
        let mut loaded = named.apply_to_all(text).ok()?;
        if !loaded.problems.is_empty() {
            return None;
        }
        let mut image = self.clone();
        for key in named.objects.keys() {
            image.objects.remove(key);
        }
        for (key, object) in std::mem::take(&mut loaded.image.objects) {
            if image.objects.insert(key, object).is_some() {
                return None;
            }
        }
        image.codepage = loaded.image.codepage.take();
        let whole = image.len() <= OBJECTS_MAX;
        whole.then_some(Loaded { image, ..loaded })
    }

    /// The objects whose name stands in `text` between quotes or as a word.
    fn named_in(
        &self,
        text: &str,
    ) -> impl Iterator<Item = (ObjectKey, std::sync::Arc<crate::Object>)> {
        let text = text.to_ascii_lowercase();
        let words: HashSet<String> = text
            .split('"')
            .chain(text.split_ascii_whitespace())
            .map(|word| word.trim_matches(|c: char| c.is_ascii_whitespace() || c == '"'))
            .map(str::to_owned)
            .collect();
        self.objects
            .iter()
            .filter(move |(key, _)| words.contains(key.name()))
            .map(|(key, object)| (key.clone(), object.clone()))
    }
}
