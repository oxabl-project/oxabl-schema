//! Paths worked out on their text alone, with no call to the file system, in the form of Unix
//! or of Windows on any system.

/// The most parts of a path.
pub const PARTS_MAX: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flavor {
    Unix,
    Windows,
}

impl Flavor {
    /// The form of the paths of this system.
    #[must_use]
    pub const fn native() -> Flavor {
        if cfg!(windows) {
            Flavor::Windows
        } else {
            Flavor::Unix
        }
    }
}

/// Where an absolute path starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Root {
    /// `/` on Unix.
    Slash,
    /// `C:\`, with the letter in upper case.
    Drive(char),
    /// `\\server\share\`, also written `\\?\UNC\server\share\`.
    Share { server: String, share: String },
    /// `\\?\` or `\\.\` and the name that follows it, such as `?\C:` or `.\pipe`.
    Device(String),
}

/// An absolute path with `.` and `..` worked out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextPath {
    pub flavor: Flavor,
    pub root: Root,
    pub parts: Vec<String>,
}

/// Why a path cannot be worked out on its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    /// A short path with no folder to start from.
    NoBase,
    /// `C:folder` or `\folder` on Windows: it depends on the current folder of a drive.
    NoDrive,
    /// `\\server` with no share.
    NoShare,
    /// A `..` above the root.
    AboveRoot,
    /// A name with a `:`, which Windows reads as a stream or a drive.
    Colon,
    /// A name that ends with a dot or a space, which Windows drops.
    Trailing,
    TooLong,
}

fn is_separator(flavor: Flavor, ch: char) -> bool {
    ch == '/' || (flavor == Flavor::Windows && ch == '\\')
}

/// The root of `text` and the text after it, or `None` for a short path.
fn split_root(text: &str, flavor: Flavor) -> Result<Option<(Root, &str)>, Problem> {
    let separator = |ch: char| is_separator(flavor, ch);
    if flavor == Flavor::Unix {
        return Ok(text.strip_prefix('/').map(|rest| (Root::Slash, rest)));
    }
    let mut chars = text.chars();
    let (first, second) = (chars.next(), chars.next());
    match (first, second) {
        (Some(a), Some(b)) if separator(a) && separator(b) => split_share(&text[2..], flavor),
        (Some(a), _) if separator(a) => Err(Problem::NoDrive),
        (Some(letter), Some(':')) if letter.is_ascii_alphabetic() => {
            let rest = &text[2..];
            match rest.chars().next() {
                Some(ch) if separator(ch) => {
                    Ok(Some((Root::Drive(letter.to_ascii_uppercase()), rest)))
                }
                _ => Err(Problem::NoDrive),
            }
        }
        _ => Ok(None),
    }
}

/// The root of the text after `\\`.
fn split_share(text: &str, flavor: Flavor) -> Result<Option<(Root, &str)>, Problem> {
    let mut words = text.splitn(3, |ch| is_separator(flavor, ch));
    let first = words.next().unwrap_or_default();
    let second = words.next();
    let rest = words.next().unwrap_or_default();
    if first == "?" || first == "." {
        let name = second
            .filter(|name| !name.is_empty())
            .ok_or(Problem::NoShare)?;
        if first == "?" && name.eq_ignore_ascii_case("UNC") {
            return split_share(rest, flavor);
        }
        return Ok(Some((Root::Device(format!("{first}\\{name}")), rest)));
    }
    match second {
        Some(share) if !first.is_empty() && !share.is_empty() => {
            let root = Root::Share {
                server: first.to_string(),
                share: share.to_string(),
            };
            Ok(Some((root, rest)))
        }
        _ => Err(Problem::NoShare),
    }
}

fn check_name(name: &str, flavor: Flavor) -> Result<(), Problem> {
    if flavor == Flavor::Unix {
        return Ok(());
    }
    if name.contains(':') {
        return Err(Problem::Colon);
    }
    if name.ends_with(['.', ' ']) {
        return Err(Problem::Trailing);
    }
    Ok(())
}

/// The absolute path that `text` names, with a short path taken from `base`.
///
/// # Errors
///
/// The [`Problem`] of a path that the text alone cannot place.
pub fn absolute(text: &str, base: Option<&TextPath>, flavor: Flavor) -> Result<TextPath, Problem> {
    let (root, rest, mut parts) = match split_root(text, flavor)? {
        Some((root, rest)) => (root, rest, Vec::new()),
        None => {
            let base = base.ok_or(Problem::NoBase)?;
            assert_eq!(base.flavor, flavor);
            (base.root.clone(), text, base.parts.clone())
        }
    };
    for name in rest.split(|ch| is_separator(flavor, ch)) {
        match name {
            "" | "." => {}
            ".." => {
                parts.pop().ok_or(Problem::AboveRoot)?;
            }
            name => {
                check_name(name, flavor)?;
                if parts.len() == PARTS_MAX {
                    return Err(Problem::TooLong);
                }
                parts.push(name.to_string());
            }
        }
    }
    Ok(TextPath {
        flavor,
        root,
        parts,
    })
}

fn same_name(flavor: Flavor, a: &str, b: &str) -> bool {
    match flavor {
        Flavor::Unix => a == b,
        Flavor::Windows => a == b || a.to_lowercase() == b.to_lowercase(),
    }
}

fn same_root(flavor: Flavor, a: &Root, b: &Root) -> bool {
    match (a, b) {
        (
            Root::Share { server, share },
            Root::Share {
                server: s,
                share: t,
            },
        ) => same_name(flavor, server, s) && same_name(flavor, share, t),
        (Root::Device(a), Root::Device(b)) => same_name(flavor, a, b),
        (a, b) => a == b,
    }
}

impl TextPath {
    /// The parts of this path below `folder`, when it is inside it or is it.
    #[must_use]
    pub fn below<'p>(&'p self, folder: &TextPath) -> Option<&'p [String]> {
        if self.flavor != folder.flavor || !same_root(self.flavor, &self.root, &folder.root) {
            return None;
        }
        let head = self.parts.get(..folder.parts.len())?;
        let inside = head
            .iter()
            .zip(&folder.parts)
            .all(|(a, b)| same_name(self.flavor, a, b));
        inside.then(|| &self.parts[folder.parts.len()..])
    }

    /// The path in the form that a person types.
    #[must_use]
    pub fn text(&self) -> String {
        let (start, separator) = match (&self.root, self.flavor) {
            (Root::Slash, _) => ("/".to_string(), "/"),
            (Root::Drive(letter), _) => (format!("{letter}:\\"), "\\"),
            (Root::Share { server, share }, _) => (format!("\\\\{server}\\{share}\\"), "\\"),
            (Root::Device(name), _) => (format!("\\\\{name}\\"), "\\"),
        };
        start + &self.parts.join(separator)
    }
}
