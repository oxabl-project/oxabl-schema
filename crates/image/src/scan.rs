//! A reading of the objects of a `.df` text and the attribute keywords of each, with the rules of
//! `oxabl_schema::parse_df_tree` and none of its allocations.

use std::borrow::Cow;
use std::collections::HashMap;
use std::hash::{BuildHasher, BuildHasherDefault, Hash, Hasher};

use oxabl_schema::{ObjectKind, attribute_keywords};

use crate::attribute;

/// An object of a directive: its kind, its owner table (empty for a table or a sequence) and its
/// name, compared with ASCII case folded.
#[derive(Debug)]
pub(crate) struct Key<'t> {
    kind: ObjectKind,
    owner: Cow<'t, str>,
    name: Cow<'t, str>,
}

impl PartialEq for Key<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self.owner.eq_ignore_ascii_case(&other.owner)
            && self.name.eq_ignore_ascii_case(&other.name)
    }
}

impl Eq for Key<'_> {}

impl Hash for Key<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.kind.hash(state);
        for part in [&self.owner, &self.name] {
            for chunk in part.as_bytes().chunks(8) {
                let word = chunk.iter().fold(0u64, |word, byte| {
                    word << 8 | u64::from(byte.to_ascii_lowercase())
                });
                state.write_u64(word);
            }
            state.write_usize(part.len());
        }
    }
}

/// A hash of words, for keys of a text the person chose.
#[derive(Default)]
struct Mix(u64);

impl Hasher for Mix {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.write_u64(u64::from(*byte));
        }
    }

    fn write_u64(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

/// The name in a quoted token, as `attribute::unquote` reads it.
fn unquoted(raw: &str) -> Cow<'_, str> {
    let inner = raw
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'));
    match inner {
        Some(inner) if !inner.contains('"') => Cow::Borrowed(inner),
        _ => Cow::Owned(attribute::unquote(raw)),
    }
}

/// The attribute keywords of one object: bit `n` is keyword `n` of `attribute_keywords(kind)`.
pub(crate) type Keywords = u64;

const VERBS: [&str; 5] = ["ADD", "UPDATE", "DROP", "RENAME", "CHANGE"];
const MODIFIERS: [&str; 3] = ["UNIQUE", "PRIMARY", "INACTIVE"];
const KINDS: [ObjectKind; 4] = [
    ObjectKind::Table,
    ObjectKind::Field,
    ObjectKind::Index,
    ObjectKind::Sequence,
];
const NAMES_MAX: usize = 2;
/// The start of a line where a long text is cut into pieces.
const CUT: &[u8] = b"\nADD ";
const PIECES_MAX: usize = 8;
/// The fewest bytes of a piece that a thread of its own reads.
const PIECE_BYTES_MIN: usize = 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Word,
    Quoted,
    Annotation,
    Dot,
    Other,
}

#[derive(Clone, Copy)]
struct Token<'t> {
    kind: Kind,
    text: &'t str,
    line_start: bool,
    /// Whether a comment stands between this token and the one before.
    after_comment: bool,
}

struct Tokens<'t> {
    text: &'t str,
    position: usize,
    at_line_start: bool,
    /// Whether a string or a comment runs to the end of the text with no end of its own.
    cut: bool,
    comment: bool,
}

impl<'t> Tokens<'t> {
    fn new(text: &'t str) -> Tokens<'t> {
        let position = if text.starts_with('\u{feff}') { 3 } else { 0 };
        Tokens {
            text,
            position,
            at_line_start: true,
            cut: false,
            comment: false,
        }
    }

    fn skip_while(&mut self, keep: impl Fn(u8) -> bool) {
        let bytes = self.text.as_bytes();
        let rest = bytes.get(self.position..).unwrap_or_default();
        let length = rest.iter().position(|byte| !keep(*byte));
        self.position = length.map_or(bytes.len(), |length| self.position + length);
    }

    fn block_comment(&mut self) {
        let bytes = self.text.as_bytes();
        let rest = bytes.get(self.position + 2..).unwrap_or_default();
        let length = rest.windows(2).position(|pair| pair == b"*/");
        self.cut |= length.is_none();
        let end = length.map_or(bytes.len(), |length| self.position + 2 + length + 2);
        self.newlines_to(end);
    }

    /// A string to its closing quote; a doubled quote inside is one quote.
    fn quoted(&mut self) {
        let bytes = self.text.as_bytes();
        let mut end = self.position + 1;
        let mut closed = false;
        for _ in 0..bytes.len() {
            let rest = bytes.get(end..).unwrap_or_default();
            let Some(length) = rest.iter().position(|byte| *byte == b'"') else {
                break;
            };
            end += length + 1;
            if bytes.get(end) != Some(&b'"') {
                closed = true;
                break;
            }
            end += 1;
        }
        if !closed {
            self.cut = true;
            end = bytes.len();
        }
        self.newlines_to(end);
    }

    fn newlines_to(&mut self, end: usize) {
        let skipped = self.text.as_bytes().get(self.position..end);
        if skipped.is_some_and(|bytes| bytes.contains(&b'\n')) {
            self.at_line_start = true;
        }
        self.position = end;
    }

    fn token(&mut self, start: usize, kind: Kind, line_start: bool) -> Token<'t> {
        let text = self.text.get(start..self.position).unwrap_or_default();
        let after_comment = std::mem::take(&mut self.comment);
        Token {
            kind,
            text,
            line_start,
            after_comment,
        }
    }
}

impl<'t> Tokens<'t> {
    /// Reads past one token or one run of what is not a token, and says which token it was.
    fn step(&mut self, byte: u8) -> Option<Kind> {
        let start = self.position;
        match byte {
            b'\n' => {
                self.position += 1;
                self.at_line_start = true;
                None
            }
            b'#' => {
                self.skip_while(|byte| byte != b'\n');
                self.comment = true;
                None
            }
            b'/' if self.text.as_bytes().get(start + 1) == Some(&b'*') => {
                self.block_comment();
                self.comment = true;
                None
            }
            b'"' => {
                self.at_line_start = false;
                self.quoted();
                Some(Kind::Quoted)
            }
            b'@' | b'.' | b'(' | b')' | b'=' | b',' => {
                self.position += 1;
                Some(match byte {
                    b'@' => Kind::Annotation,
                    b'.' => Kind::Dot,
                    _ => Kind::Other,
                })
            }
            _ => {
                self.skip_while(|byte| !b" \t\r\n\"'()=,.#".contains(&byte));
                if self.position == start {
                    self.position += 1;
                    return None;
                }
                Some(Kind::Word)
            }
        }
    }
}

impl<'t> Iterator for Tokens<'t> {
    type Item = Token<'t>;

    fn next(&mut self) -> Option<Token<'t>> {
        let bytes = self.text.as_bytes();
        for _ in 0..bytes.len() {
            let start = self.position;
            let byte = *bytes.get(start)?;
            let line_start = self.at_line_start;
            let kind = self.step(byte);
            assert!(self.position > start, "each step takes a byte");
            let Some(kind) = kind else {
                continue;
            };
            if kind != Kind::Quoted {
                self.at_line_start = false;
            }
            return Some(self.token(start, kind, line_start));
        }
        None
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Ignored,
    Modifiers,
    FirstName,
    Header,
    HeaderName,
    TypeWord,
    Attributes,
}

/// The directive that the reading is in.
struct Directive<'t> {
    add_or_update: bool,
    kind: ObjectKind,
    step: Step,
    names: [&'t str; NAMES_MAX],
    names_count: usize,
    reading: Reading,
    keywords: Keywords,
    attribute: Option<Attribute>,
    /// Whether it says something that no load reads: an attribute that is no keyword of the
    /// kind, or an object of another kind.
    unread: bool,
}

/// What the keywords of an object hold.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reading {
    /// The keywords of the attributes whose value says something.
    Said,
    /// The keywords of every attribute.
    All,
}

/// The attribute that the reading is in.
struct Attribute {
    /// Whether it is a word that is no keyword of the kind.
    unread: bool,
    keyword: Keywords,
    can: bool,
    values: u8,
    /// Whether the one value so far says what an object has when it says nothing: `?`, or `"*"`
    /// for a `CAN-` attribute, with no comment before it.
    nothing: bool,
}

impl<'t> Directive<'t> {
    /// A directive that starts with the verb `verb` of [`VERBS`], or none when it starts with
    /// something else.
    fn start(verb: Option<usize>, reading: Reading) -> Directive<'t> {
        let step = match verb {
            Some(_) => Step::Modifiers,
            None => Step::Ignored,
        };
        Directive {
            add_or_update: matches!(verb, Some(0 | 1)),
            kind: ObjectKind::Unknown,
            step,
            names: [""; NAMES_MAX],
            names_count: 0,
            reading,
            keywords: 0,
            attribute: None,
            unread: false,
        }
    }

    fn name(&mut self, token: Token<'t>) {
        if self.names_count < NAMES_MAX {
            self.names[self.names_count] = token.text;
        }
        self.names_count += 1;
    }

    fn feed(&mut self, token: Token<'t>) {
        let word = |text: &str| token.kind == Kind::Word && token.text.eq_ignore_ascii_case(text);
        self.step = match self.step {
            Step::Ignored => Step::Ignored,
            Step::Modifiers if MODIFIERS.iter().any(|modifier| word(modifier)) => Step::Modifiers,
            Step::Modifiers => self.object(token),
            Step::FirstName | Step::HeaderName if token.kind == Kind::Quoted => {
                self.name(token);
                Step::Header
            }
            Step::TypeWord if token.kind == Kind::Word => Step::Header,
            Step::Header | Step::HeaderName | Step::TypeWord
                if ["OF", "ON", "TO"].iter().any(|keyword| word(keyword)) =>
            {
                Step::HeaderName
            }
            Step::Header | Step::HeaderName | Step::TypeWord
                if ["AS", "TYPE"].iter().any(|keyword| word(keyword)) =>
            {
                Step::TypeWord
            }
            Step::FirstName
            | Step::Header
            | Step::HeaderName
            | Step::TypeWord
            | Step::Attributes => {
                self.attribute(token);
                Step::Attributes
            }
        };
    }

    fn object(&mut self, token: Token<'t>) -> Step {
        let kind = KINDS.into_iter().find(|kind| {
            token.kind == Kind::Word && token.text.eq_ignore_ascii_case(kind.keyword())
        });
        match kind {
            Some(kind) => {
                self.kind = kind;
                Step::FirstName
            }
            None => {
                self.unread = self.add_or_update;
                Step::Ignored
            }
        }
    }

    /// A word that starts a line or is a keyword of the kind starts an attribute, and the
    /// tokens after it are its value.
    fn attribute(&mut self, token: Token<'t>) {
        let is_word = token.kind == Kind::Word;
        let index = attribute_keywords(self.kind).position(|k| token.text.eq_ignore_ascii_case(k));
        let index = index.filter(|_| is_word);
        if is_word && (token.line_start || index.is_some()) {
            self.close();
            let can = token
                .text
                .get(..4)
                .is_some_and(|start| start.eq_ignore_ascii_case("CAN-"));
            self.attribute = Some(Attribute {
                unread: index.is_none()
                    && token.text.starts_with(|c: char| c.is_ascii_alphabetic()),
                keyword: index.map_or(0, |index| 1 << index),
                can,
                values: 0,
                nothing: false,
            });
        } else if let Some(attribute) = &mut self.attribute {
            attribute.values = attribute.values.saturating_add(1);
            let nothing = match token.kind {
                Kind::Word => token.text == "?",
                Kind::Quoted => attribute.can && token.text == "\"*\"",
                _ => false,
            };
            attribute.nothing = attribute.values == 1 && nothing && !token.after_comment;
        }
    }

    fn close(&mut self) {
        let Some(attribute) = self.attribute.take() else {
            return;
        };
        let nothing = attribute.values == 1 && attribute.nothing;
        if self.reading == Reading::All || !nothing {
            self.keywords |= attribute.keyword;
            self.unread |= attribute.unread;
        }
    }

    /// The object of an `ADD` or `UPDATE` of a table, a field, an index or a sequence, with its
    /// keywords.
    fn finish(&mut self) -> Option<(Key<'t>, Keywords)> {
        self.close();
        if !self.add_or_update {
            return None;
        }
        let owned = matches!(self.kind, ObjectKind::Field | ObjectKind::Index);
        let needed = if owned { 2 } else { 1 };
        if self.names_count < needed {
            return None;
        }
        let owner = if owned {
            unquoted(self.names[1])
        } else {
            Cow::Borrowed("")
        };
        let key = Key {
            kind: self.kind,
            owner,
            name: unquoted(self.names[0]),
        };
        Some((key, self.keywords))
    }
}

/// The objects of a piece of a text, in the order of the text, with their keywords.
#[derive(Default)]
struct Piece<'t> {
    objects: Vec<(Key<'t>, Keywords)>,
    /// Whether the piece ends with the trailer, after which a load reads nothing.
    trailer: bool,
    cut: bool,
}

impl<'t> Piece<'t> {
    /// Keeps the object of a directive that ended, or gives `None` when no load reads all of it.
    fn take(&mut self, directive: Option<Directive<'t>>) -> Option<()> {
        if let Some(mut directive) = directive {
            self.objects.extend(directive.finish());
            if directive.unread {
                return None;
            }
        }
        Some(())
    }
}

/// The objects of the `ADD` and `UPDATE` directives of `text`, or `None` for a text with an
/// annotation or with something that no load reads.
fn objects(text: &str, reading: Reading) -> Option<Piece<'_>> {
    let mut piece = Piece::default();
    let mut directive: Option<Directive> = None;
    let mut tokens = Tokens::new(text);
    for token in tokens.by_ref() {
        match token.kind {
            Kind::Annotation => return None,
            Kind::Dot if token.line_start => {
                piece.trailer = true;
                break;
            }
            _ => {}
        }
        let verb = (token.kind == Kind::Word && token.line_start).then(|| verb_of(token.text));
        match (&mut directive, verb.flatten()) {
            (Some(current), None) => current.feed(token),
            (_, verb) => {
                piece.take(directive.replace(Directive::start(verb, reading)))?;
            }
        }
    }
    piece.take(directive)?;
    piece.cut = tokens.cut;
    Some(piece)
}

/// The place in [`VERBS`] of a word that starts a directive.
fn verb_of(word: &str) -> Option<usize> {
    VERBS
        .iter()
        .position(|verb| word.eq_ignore_ascii_case(verb))
}

/// The text cut before lines that start with a verb, in pieces of about the same size.
fn pieces(text: &str) -> Vec<&str> {
    let count = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(PIECES_MAX)
        .min(text.len() / PIECE_BYTES_MIN)
        .max(1);
    let mut pieces = Vec::with_capacity(count);
    let mut start = 0;
    for number in 1..count {
        let target = (text.len() / count * number).max(start);
        let Some(cut) = verb_line_after(text, target) else {
            break;
        };
        let line = text.as_bytes().get(cut - 1..cut - 1 + CUT.len());
        assert!(line == Some(CUT), "a piece starts a line with a verb");
        pieces.push(text.get(start..cut).unwrap_or_default());
        start = cut;
    }
    pieces.push(text.get(start..).unwrap_or_default());
    pieces
}

/// The first line after `from` that starts with `ADD `, where a piece of a long text may start.
fn verb_line_after(text: &str, from: usize) -> Option<usize> {
    let rest = text.as_bytes().get(from..)?;
    let at = rest.windows(CUT.len()).position(|bytes| bytes == CUT)?;
    Some(from + at + 1)
}

/// The objects of `text`, read in pieces at the same time, with the answer of a reading of the
/// whole. `None` for a text with an annotation.
fn read(text: &str, reading: Reading) -> Option<Vec<Piece<'_>>> {
    let pieces = pieces(text);
    if pieces.len() > 1 {
        let read: Vec<Option<Piece>> = std::thread::scope(|scope| {
            let handles: Vec<_> = pieces
                .iter()
                .map(|piece| scope.spawn(move || objects(piece, reading)))
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().ok().flatten())
                .collect()
        });
        if let Some(read) = joined(read) {
            return Some(read);
        }
    }
    objects(text, reading).map(|piece| vec![piece])
}

/// The pieces up to the trailer, when each one but the last ends where a token ends.
fn joined(read: Vec<Option<Piece<'_>>>) -> Option<Vec<Piece<'_>>> {
    let count = read.len();
    let mut kept = Vec::with_capacity(count);
    for (number, piece) in read.into_iter().enumerate() {
        let piece = piece?;
        let last = piece.trailer || number + 1 == count;
        if piece.cut && !last {
            return None;
        }
        kept.push(piece);
        if last {
            break;
        }
    }
    Some(kept)
}

type Shard<'t> = HashMap<&'t Key<'t>, Keywords, BuildHasherDefault<Mix>>;

fn shard_of(key: &Key<'_>, count: usize) -> usize {
    let hash = BuildHasherDefault::<Mix>::default().hash_one(key);
    usize::try_from(hash % u64::try_from(count).unwrap_or(1)).unwrap_or(0)
}

/// The keywords of each object of `pieces`, in shards by the hash of the key, made at the same
/// time.
fn shards<'p, 't>(pieces: &'p [Piece<'t>]) -> Vec<Shard<'p>> {
    let count = pieces.len();
    let objects = || pieces.iter().flat_map(|piece| &piece.objects);
    let capacity = objects().count() / count + 1;
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..count)
            .map(|number| {
                scope.spawn(move || {
                    let mut shard =
                        Shard::with_capacity_and_hasher(capacity, BuildHasherDefault::default());
                    for (key, keywords) in
                        objects().filter(|(key, _)| shard_of(key, count) == number)
                    {
                        *shard.entry(key).or_default() |= keywords;
                    }
                    shard
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().unwrap_or_default())
            .collect()
    })
}

/// Whether the shards hold every keyword of each of `objects` whose key they hold.
fn held(objects: &[(Key<'_>, Keywords)], shards: &[Shard<'_>]) -> bool {
    objects.iter().all(|(key, keywords)| {
        let shard = &shards[shard_of(key, shards.len())];
        shard.get(key).is_none_or(|kept| keywords & !kept == 0)
    })
}

/// Whether every attribute of every object of `text` is in the object of the same key in
/// `kept`, or `None` when the reading cannot tell.
pub(crate) fn all_held(text: &str, kept: &str) -> Option<bool> {
    assert!(
        KINDS
            .into_iter()
            .all(|kind| attribute_keywords(kind).count() <= Keywords::BITS as usize),
        "the keywords of a kind fit the bits of a set"
    );
    let (source, after) = std::thread::scope(|scope| {
        let after = scope.spawn(|| read(kept, Reading::All));
        (read(text, Reading::Said), after.join().ok().flatten())
    });
    let (source, after) = (source?, after?);
    let shards = shards(&after);
    let all = std::thread::scope(|scope| {
        let handles: Vec<_> = source
            .iter()
            .map(|piece| scope.spawn(|| held(&piece.objects, &shards)))
            .collect();
        handles
            .into_iter()
            .all(|handle| handle.join().unwrap_or(false))
    });
    Some(all)
}

#[cfg(test)]
mod tests {
    //! The reading of this file decides alone that a text needs no note, so it must agree with the
    //! reading of the whole syntax tree on every text, which only the crate can compare.

    use oxabl_schema::attribute_keywords;

    use super::all_held;
    use crate::kept::listed;
    use crate::{Image, NotKept};

    const SPORTS: &str = include_str!("../tests/fixtures/sp2k.df");
    const FINDINGS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fuzz/findings/df");
    const TABLE: &str = "ADD TABLE \"Customer\"\n";
    const FIELD: &str = "UPDATE FIELD \"Name\" OF \"Customer\"";

    /// Whether the full reading lists nothing, after a check that the reading of this file says
    /// the same, or that it cannot tell for a text with what no load reads. Without `exact`, it
    /// may also send the text to the full reading, as for a text with an annotation.
    fn agrees(text: &str, exact: bool) -> bool {
        let Ok(loaded) = Image::from_df(text) else {
            panic!("the text is in the limits")
        };
        let kept = loaded.image.to_df();
        let list = listed(text, &kept);
        let none = list.is_empty();
        let fast = all_held(text, &kept);
        let unread = |entry: &NotKept| {
            !attribute_keywords(entry.kind).any(|keyword| keyword == entry.keyword)
        };
        if list.iter().any(unread) {
            assert_eq!(fast, None, "{text}");
        } else if exact {
            assert_eq!(fast, Some(none), "{text}");
        } else if fast == Some(true) {
            assert!(none, "{text}");
        }
        none
    }

    /// The sample without what a load leaves out: a buffer pool and a constraint.
    fn sports() -> String {
        let kept = SPORTS.replace("  BUFFER-POOL \"Alternate\"\n", "");
        let (before, rest) = kept.split_once("ADD CONSTRAINT").unwrap_or_default();
        let (_, after) = rest.split_once("\n\n").unwrap_or_default();
        format!("{before}{after}")
    }

    /// The sample with `insert` among the attributes of the table Customer.
    fn after_table(insert: &str) -> String {
        sports().replacen(TABLE, &format!("{TABLE}{insert}"), 1)
    }

    /// The sample with directives of `insert` before the sequences.
    fn before_sequences(insert: &str) -> String {
        sports().replacen("ADD SEQUENCE", &format!("{insert}ADD SEQUENCE"), 1)
    }

    #[test]
    fn a_real_schema_and_its_export() {
        assert!(!agrees(SPORTS, true));
        assert!(agrees(&sports(), true));
        let Ok(loaded) = Image::from_df(SPORTS) else {
            panic!("the sample loads")
        };
        assert!(agrees(&loaded.image.to_df(), true));
        let marked = sports().replace(TABLE, "\u{feff}ADD TABLE \"Customer\"\n");
        assert!(!agrees(&marked, true));
    }

    #[test]
    fn an_attribute_that_is_not_kept_is_found_wherever_it_stands() {
        for insert in [
            "  CAN-WRITE \"x\"\n",
            "  can-write \"x\"\n",
            "  AREA \"Schema Area\" CAN-WRITE \"x\"\n",
            "  DESCRIPTION \"two\nlines\" CAN-WRITE \"x\"\n",
            "  /* a\ncomment */ CAN-WRITE \"x\"\n",
            "  # a comment\n  LABEL-SA \"R\"\n",
            "  LABEL \"a \"\"quoted\"\" word\" VALMSG-SA \"R\"\n",
            "  LABEL \"a/b\" /c VALMSG-SA \"R\"\n",
            "  LABEL-SA \"*\"\n",
            "  CAN-READ \"*\" ,\n",
            "  LABEL \"x\" ADD\n  CAN-WRITE \"y\"\n",
        ] {
            assert!(!agrees(&after_table(insert), true), "{insert}");
        }
        let field = "ADD FIELD \"Name\" OF \"Customer\" AS character \n";
        let text = sports().replacen(field, &format!("{field}  NOT-CASE-SENSITIVE\n"), 1);
        assert!(!agrees(&text, true));
        let index = "ADD INDEX \"Name\" ON \"Customer\" \n";
        let text = sports().replacen(index, &format!("{index}  BUFFER-POOL \"Alternate\"\n"), 1);
        assert!(!agrees(&text, true));
        for insert in [
            "UPDATE TABLE \"customer\"\n  CAN-READ \"x\"\n\n".to_string(),
            "ADD UNIQUE INDEX \"ByCity\" ON \"Customer\"\n  AREA \"Schema Area\"\n  \
             BUFFER-POOL \"Alternate\"\n  INDEX-FIELD \"City\" ASCENDING\n\n"
                .to_string(),
            format!("{FIELD} TO \"Other\"\n  NOT-CASE-SENSITIVE\n\n"),
        ] {
            assert!(!agrees(&before_sequences(&insert), true), "{insert}");
        }
        let dotted = before_sequences("UPDATE TABLE \"Customer\" .\n  CAN-READ \"x\"\n\n");
        assert!(!agrees(&dotted, true));
    }

    /// Texts that a load reads in a way of its own, where only the same rules give the same
    /// answer.
    #[test]
    fn odd_texts_agree() {
        for insert in [
            format!("  DESCRIPTION \"a\nb\" {FIELD} LABEL-SA \"x\"\n"),
            format!("  /* a\nb */ {FIELD} LABEL-SA \"x\"\n"),
            "  /* @ */ LABEL \"x\"\n".to_string(),
        ] {
            agrees(&after_table(&insert), true);
        }
        for insert in [
            format!("{FIELD} AS NOT-CASE-SENSITIVE\n\n"),
            format!("{FIELD} TYPE NOT-CASE-SENSITIVE\n\n"),
            format!("{FIELD} OF NOT-CASE-SENSITIVE\n\n"),
            format!("{FIELD}\n  CAN-WRITE \"admin\"\n  CAN-WRITE \"*\"\n\n"),
            "UPDATE FIELD \"Name\" OF Customer\n  NOT-CASE-SENSITIVE\n\n".to_string(),
            "UPDATE TABLE Customer\n  CAN-WRITE \"x\"\n\n".to_string(),
            "UPDATE FIELD \"Name\" AS \"x\" OF \"Customer\"\n  NOT-CASE-SENSITIVE\n\n".to_string(),
            "CHANGE TABLE \"Customer\"\n  CAN-WRITE \"x\"\n\n".to_string(),
            "RENAME FIELD \"Name\" OF \"Customer\" TO \"Other\"\n\n".to_string(),
            "ADD TABLE\n\n".to_string(),
            "ADD FIELD \"Lone\"\n  NOT-CASE-SENSITIVE\n\n".to_string(),
            "ADD\n\n".to_string(),
        ] {
            agrees(&before_sequences(&insert), true);
        }
    }

    #[test]
    fn words_in_strings_comments_and_after_the_trailer_are_not_attributes() {
        for insert in [
            "  DESCRIPTION \"one\n  CAN-WRITE \"\"x\"\"\nADD TABLE \"\"Fake\"\"\"\n",
            "  # CAN-WRITE \"x\"\n",
            "/*\n  CAN-WRITE \"x\"\nADD TABLE \"Fake\"\n*/\n",
            "  CAN-READ \"*\"\n",
            "  CAN-READ \"*\" # a comment\n",
            "  CAN-READ\n  \"*\"\n",
            "  can-read \"*\"\n",
        ] {
            assert!(agrees(&after_table(insert), true), "{insert}");
        }
        for insert in [
            "  CAN-READ /* a comment */ \"*\"\n",
            "  CAN-READ \"*\" \"x\"\n",
            "  CAN-READ\n  ?\n",
        ] {
            assert!(!agrees(&after_table(insert), true), "{insert}");
        }
        agrees(&after_table("  LABEL 'x'\n"), true);
        let late = "UPDATE TABLE \"Customer\"\n  CAN-WRITE \"x\"\n";
        let ended = sports().replacen(".\nPSC", &format!(".\n{late}.\nPSC"), 1);
        assert!(agrees(&ended, true));
        let text = sports();
        let body = text.split(".\nPSC").next().unwrap_or_default();
        let open = format!("{body}{late}  DESCRIPTION \"no end");
        assert!(!agrees(&open, true));
    }

    #[test]
    fn a_text_with_what_no_load_reads_goes_to_the_full_reading() {
        let texts = [
            after_table("  COLOUR \"red\"\n"),
            after_table("  colour\n"),
            before_sequences("UPDATE DATABASE \"?\"\n  FOREIGN-NAME \"x\"\n\n"),
            before_sequences("ADD CONSTRAINT \"c\" PRIMARY INDEX \"i\" ON \"Item\"\n\n"),
        ];
        for text in texts {
            assert!(!agrees(&text, true), "{text}");
        }
    }

    #[test]
    fn a_text_with_an_annotation_goes_to_the_full_reading() {
        let text = format!("@note.\n{}", sports());
        assert!(agrees(&text, false));
        let kept = Image::from_df(&text).map(|loaded| loaded.image.to_df());
        assert_eq!(kept.map(|kept| all_held(&text, &kept)), Ok(None));
    }

    /// Tables whose attributes differ from one to the next, so that a key that finds another
    /// object finds other keywords.
    fn tables(from: usize, count: usize) -> String {
        (from..from + count)
            .map(|number| {
                let said = if number % 2 == 0 {
                    "LABEL"
                } else {
                    "DESCRIPTION"
                };
                let help = if number % 3 == 0 {
                    "HELP"
                } else {
                    "COLUMN-LABEL"
                };
                format!(
                    "ADD TABLE \"t{number}\"\n  AREA \"Schema Area\"\n  {said} \"t\"\n  \
                     DUMP-NAME \"t{number}\"\n\nADD FIELD \"f\" OF \"t{number}\" AS character\n  \
                     FORMAT \"x(8)\"\n  INITIAL \"\"\n  POSITION 2\n  {help} \"h\"\n  ORDER 10\n\n"
                )
            })
            .collect()
    }

    /// A text that is read in pieces at the same time: a schema of many tables, and a string
    /// and a comment of many lines across the cuts.
    #[test]
    fn a_long_text_read_in_pieces_agrees() {
        let plain = tables(0, 16_000);
        assert!(plain.len() > 2 * super::PIECE_BYTES_MIN);
        assert!(agrees(&plain, true));
        let late = format!("{plain}UPDATE TABLE \"t15999\"\n  CAN-DUMP \"x\"\n");
        assert!(!agrees(&late, true));
        let ghosts: String = (0..2_000)
            .map(|number| format!("UPDATE TABLE \"ghost{number}\"\n  CAN-WRITE \"x\"\n\n"))
            .collect();
        assert!(agrees(&format!("{plain}{ghosts}"), true));
        let after = "ADD TABLE \"t3\"\n  CAN-DUMP \"x\"\n".repeat(80_000);
        let ended = format!("{}.\n{after}", tables(0, 10));
        assert!(ended.len() > 2 * super::PIECE_BYTES_MIN);
        assert!(agrees(&ended, true));
        let fake = "\nADD TABLE \"\"t5\"\"\n  CAN-WRITE \"\"x\"\"".repeat(80_000);
        let across = format!(
            "{}  DESCRIPTION \"{fake}\"\n\n{}",
            tables(0, 10),
            tables(10, 10)
        );
        assert!(across.len() > 2 * super::PIECE_BYTES_MIN);
        assert!(agrees(&across, true));
        let fake = "\nADD TABLE \"t5\"\n  CAN-WRITE \"x\"".repeat(80_000);
        let across = format!("{}/*{fake}\n*/\n{}", tables(0, 10), tables(10, 10));
        assert!(across.len() > 2 * super::PIECE_BYTES_MIN);
        assert!(agrees(&across, true));
    }

    #[test]
    fn every_finding_agrees() {
        let entries = std::fs::read_dir(FINDINGS).unwrap_or_else(|error| panic!("{error}"));
        for entry in entries.take(1_000) {
            let path = entry.unwrap_or_else(|error| panic!("{error}")).path();
            let bytes = std::fs::read(&path).unwrap_or_else(|error| panic!("{error}"));
            if let Ok(text) = std::str::from_utf8(&bytes) {
                agrees(text, false);
            }
        }
    }
}
