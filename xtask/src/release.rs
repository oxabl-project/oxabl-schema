//! Versions, the changelog and the release archives.

use crate::workspace::{APP, Workspace};
use crate::{Failure, checks};
use std::path::{Path, PathBuf};

const COMMIT_COUNT_MAX: usize = 10_000;
/// The package of the console program, which Windows needs beside the window program.
const CLI_PACKAGE: &str = "oxabl_schema_cli";
const CHANGELOG: &str = "CHANGELOG.md";
const CHANGELOG_TITLE: &str = "# Changelog\n";
/// Conventional commit types that go in the changelog, with their headings.
const SECTIONS: &[(&str, &str)] = &[
    ("feat", "Features"),
    ("fix", "Fixes"),
    ("perf", "Performance"),
];

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct Version {
    major: u64,
    minor: u64,
    patch: u64,
}

impl Version {
    fn parse(text: &str) -> Result<Version, String> {
        let parts: Vec<&str> = text.split('.').collect();
        let number = |part: &str| {
            let plain = !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
            let canonical = part == "0" || !part.starts_with('0');
            part.parse::<u64>()
                .ok()
                .filter(|_| plain && canonical)
                .ok_or_else(|| format!("{text} is not a version like 0.2.0"))
        };
        match parts.as_slice() {
            [major, minor, patch] => Ok(Version {
                major: number(major)?,
                minor: number(minor)?,
                patch: number(patch)?,
            }),
            _ => Err(format!("{text} is not a version like 0.2.0")),
        }
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// Refuse a version that the owner has not cleared for release.
pub fn cleared(version: &str) -> Result<(), String> {
    let parsed = Version::parse(version)?;
    if parsed.major > checks::MAJOR_MAX {
        return Err(format!(
            "version {version} is not cleared: releases stay below 1.0.0 until the owner says so"
        ));
    }
    Ok(())
}

/// The `version` of `[workspace.package]` in the root manifest.
pub fn workspace_version(root: &Path) -> Result<String, String> {
    let text = std::fs::read_to_string(root.join("Cargo.toml"))
        .map_err(|error| format!("Cargo.toml: {error}"))?;
    let (_, line) = workspace_version_line(&text)?;
    let value = line
        .split('"')
        .nth(1)
        .ok_or("the workspace version is not a quoted string")?;
    Ok(value.to_owned())
}

/// The index and text of the `version = "..."` line of `[workspace.package]`.
fn workspace_version_line(text: &str) -> Result<(usize, &str), String> {
    let mut inside = false;
    for (index, line) in text.lines().enumerate() {
        if line.starts_with('[') {
            inside = line.trim() == "[workspace.package]";
        } else if inside && line.trim_start().starts_with("version") && line.contains('=') {
            return Ok((index, line));
        }
    }
    Err("Cargo.toml has no version in [workspace.package]".into())
}

/// `cargo xtask version <x.y.z>`: set the version everywhere and add the changelog section.
pub fn version(root: &Path, arguments: &[String]) -> Result<(), Failure> {
    let [argument] = arguments else {
        return Err(Failure::Usage("version takes one argument".into()));
    };
    let current = workspace_version(root).map_err(Failure::Failed)?;
    if argument == "--print" {
        println!("{current}");
        return Ok(());
    }
    if argument == "--check" {
        return cleared(&current).map_err(Failure::Failed);
    }
    let next = Version::parse(argument).map_err(Failure::Usage)?;
    let now = Version::parse(&current).map_err(Failure::Failed)?;
    cleared(argument).map_err(Failure::Failed)?;
    if next <= now {
        return Err(Failure::Failed(format!(
            "{next} is not above the current version {now}"
        )));
    }
    let workspace = Workspace::load(root).map_err(Failure::Failed)?;
    let notes = release_notes(root, &current).map_err(Failure::Failed)?;
    set_manifest_version(root, &next.to_string()).map_err(Failure::Failed)?;
    set_lock_versions(root, &workspace, &current, &next.to_string()).map_err(Failure::Failed)?;
    add_changelog(root, &next.to_string(), &notes).map_err(Failure::Failed)?;
    println!("Version {next}: Cargo.toml, both lock files and {CHANGELOG} are updated.");
    Ok(())
}

fn set_manifest_version(root: &Path, version: &str) -> Result<(), String> {
    let path = root.join("Cargo.toml");
    let text = std::fs::read_to_string(&path).map_err(|error| error.to_string())?;
    let (index, _) = workspace_version_line(&text)?;
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    lines[index] = format!("version = \"{version}\"");
    let mut joined = lines.join("\n");
    joined.push('\n');
    std::fs::write(&path, joined).map_err(|error| error.to_string())
}

/// Moves the versions in both lock files: the fuzz crate is a workspace of its own.
fn set_lock_versions(
    root: &Path,
    workspace: &Workspace,
    old: &str,
    new: &str,
) -> Result<(), String> {
    let moved = move_lock(&root.join("Cargo.lock"), workspace, old, new)?;
    if moved != workspace.packages.len() {
        return Err(format!(
            "Cargo.lock names {moved} of the {} workspace packages at {old}; run cargo check first",
            workspace.packages.len()
        ));
    }
    let fuzz = root.join("fuzz").join("Cargo.lock");
    if fuzz.exists() {
        move_lock(&fuzz, workspace, old, new)?;
    }
    Ok(())
}

/// Moves each workspace package that the lock file names, and gives their count.
fn move_lock(path: &Path, workspace: &Workspace, old: &str, new: &str) -> Result<usize, String> {
    let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let mut moved = 0_usize;
    for index in 1..lines.len() {
        let name = lines[index - 1]
            .strip_prefix("name = \"")
            .and_then(|r| r.strip_suffix('"'));
        let ours = name.is_some_and(|name| workspace.packages.iter().any(|p| p.name == name));
        if ours && lines[index] == format!("version = \"{old}\"") {
            lines[index] = format!("version = \"{new}\"");
            moved += 1;
        }
    }
    let mut joined = lines.join("\n");
    joined.push('\n');
    std::fs::write(path, joined).map_err(|error| error.to_string())?;
    Ok(moved)
}

/// The changelog text of the commits since the tag of `current`, or of every commit when the
/// tag does not exist yet.
fn release_notes(root: &Path, current: &str) -> Result<String, String> {
    let tag = format!("v{current}");
    let range =
        if crate::output_of(root, "git", &["rev-parse", "--verify", "--quiet", &tag]).is_ok() {
            format!("{tag}..HEAD")
        } else {
            "HEAD".to_owned()
        };
    let log = crate::output_of(
        root,
        "git",
        &["log", "--no-merges", "--format=%s%x1f%b%x1e", &range],
    )?;
    let mut entries: Vec<(&str, String)> = Vec::new();
    for record in log.split('\u{1e}').take(COMMIT_COUNT_MAX) {
        let mut fields = record.trim_start_matches('\n').split('\u{1f}');
        let subject = fields.next().unwrap_or_default();
        let body = fields.next().unwrap_or_default();
        if let Some(entry) = changelog_entry(subject, body) {
            entries.push(entry);
        }
    }
    let mut text = String::new();
    for (kind, heading) in SECTIONS {
        let lines: Vec<&String> = entries
            .iter()
            .filter(|(k, _)| k == kind)
            .map(|(_, line)| line)
            .collect();
        if !lines.is_empty() {
            text.push_str(&format!("\n### {heading}\n\n"));
            for line in lines {
                text.push_str(&format!("- {line}\n"));
            }
        }
    }
    Ok(text)
}

/// `feat(store): keep tags` gives `("feat", "store: keep tags")`. A breaking change is marked.
fn changelog_entry<'a>(subject: &str, body: &str) -> Option<(&'a str, String)> {
    let (head, message) = subject.split_once(": ")?;
    let breaking = head.ends_with('!') || body.contains("BREAKING CHANGE");
    let head = head.trim_end_matches('!');
    let (kind, scope) = match head.split_once('(') {
        Some((kind, scope)) => (kind, scope.strip_suffix(')')),
        None => (head, None),
    };
    let (kind, _) = SECTIONS.iter().find(|(k, _)| *k == kind)?;
    let mut line = match scope {
        Some(scope) => format!("{scope}: {message}"),
        None => message.to_owned(),
    };
    if breaking {
        line.insert_str(0, "**Breaking:** ");
    }
    Some((kind, line))
}

fn add_changelog(root: &Path, version: &str, notes: &str) -> Result<(), String> {
    let path = root.join(CHANGELOG);
    let old = std::fs::read_to_string(&path).unwrap_or_default();
    let rest = old
        .strip_prefix(CHANGELOG_TITLE)
        .unwrap_or(&old)
        .trim_start();
    let notes = if notes.is_empty() {
        "\nNo user-visible change.\n"
    } else {
        notes
    };
    let text = format!("{CHANGELOG_TITLE}\n## {version}\n{notes}\n{rest}");
    std::fs::write(&path, text.trim_end().to_owned() + "\n").map_err(|error| error.to_string())
}

/// `cargo xtask changelog <x.y.z>`: print the changelog section of a version.
pub fn changelog(root: &Path, arguments: &[String]) -> Result<(), Failure> {
    let [version] = arguments else {
        return Err(Failure::Usage("changelog takes one version".into()));
    };
    let text = std::fs::read_to_string(root.join(CHANGELOG))
        .map_err(|error| Failure::Failed(format!("{CHANGELOG}: {error}")))?;
    let heading = format!("## {version}");
    let mut lines = text.lines().skip_while(|line| line.trim_end() != heading);
    if lines.next().is_none() {
        return Err(Failure::Failed(format!(
            "{CHANGELOG} has no section {version}"
        )));
    }
    let section: Vec<&str> = lines.take_while(|line| !line.starts_with("## ")).collect();
    println!("{}", section.join("\n").trim());
    Ok(())
}

/// `cargo xtask sha256 <file>`: print the digest as `sha256sum` does.
pub fn sha256(arguments: &[String]) -> Result<(), Failure> {
    let [file] = arguments else {
        return Err(Failure::Usage("sha256 takes one file".into()));
    };
    let line = checksum_line(Path::new(file)).map_err(Failure::Failed)?;
    print!("{line}");
    Ok(())
}

fn checksum_line(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok(format!("{}  {name}\n", crate::sha256::hex(&bytes)))
}

struct PackageRequest {
    target: Option<String>,
    deb: bool,
    out: Option<PathBuf>,
}

fn parse_package(arguments: &[String]) -> Result<PackageRequest, Failure> {
    let mut request = PackageRequest {
        target: None,
        deb: false,
        out: None,
    };
    let mut iterator = arguments.iter();
    while let Some(argument) = iterator.next() {
        let mut value = || {
            iterator
                .next()
                .cloned()
                .ok_or_else(|| Failure::Usage(format!("{argument} needs a value")))
        };
        match argument.as_str() {
            "--target" => request.target = Some(value()?),
            "--out" => request.out = Some(PathBuf::from(value()?)),
            "--deb" => request.deb = true,
            other => return Err(Failure::Usage(format!("unknown argument {other}"))),
        }
    }
    Ok(request)
}

/// `cargo xtask package`: build the app with the `dist` profile and pack it with its files.
pub fn package(root: &Path, arguments: &[String]) -> Result<(), Failure> {
    let request = parse_package(arguments)?;
    let version = workspace_version(root).map_err(Failure::Failed)?;
    cleared(&version).map_err(Failure::Failed)?;
    let windows = request
        .target
        .as_deref()
        .map_or(cfg!(windows), |t| t.contains("windows"));
    let mut build: Vec<String> = ["build", "--locked", "--profile", "dist", "-p", APP]
        .map(str::to_owned)
        .to_vec();
    if windows {
        build.extend(["-p".to_owned(), CLI_PACKAGE.to_owned()]);
    }
    if let Some(target) = &request.target {
        build.extend(["--target".to_owned(), target.clone()]);
    }
    crate::run_program(root, "cargo", &build, &[])?;
    let mut directory = crate::target_dir(root);
    if let Some(target) = &request.target {
        directory.push(target);
    }
    directory.push("dist");
    let names: &[&str] = if windows {
        &["oxabl-schema.exe", "oxabl-schema-cli.exe"]
    } else {
        &["oxabl-schema"]
    };
    let binaries: Vec<PathBuf> = names.iter().map(|name| directory.join(name)).collect();
    let out = request
        .out
        .unwrap_or_else(|| crate::target_dir(root).join("package"));
    let files = Packing {
        root,
        binaries: &binaries,
        out: &out,
        version: &version,
    };
    let archives = if windows {
        vec![files.zip().map_err(Failure::Failed)?]
    } else {
        let mut list = vec![files.tar().map_err(Failure::Failed)?];
        if request.deb {
            list.push(files.deb().map_err(Failure::Failed)?);
        }
        list
    };
    if windows {
        console_stays_small(&binaries).map_err(Failure::Failed)?;
    }
    for archive in &archives {
        let line = checksum_line(archive).map_err(Failure::Failed)?;
        let mut sum = archive.as_os_str().to_owned();
        sum.push(".sha256");
        std::fs::write(&sum, line).map_err(|error| Failure::Failed(error.to_string()))?;
        println!("{}", archive.display());
    }
    Ok(())
}

/// The console program has no GPU code: a bigger one has linked the window by mistake.
fn console_stays_small(binaries: &[PathBuf]) -> Result<(), String> {
    const CONSOLE_BYTES_MAX: u64 = 16 * 1024 * 1024;
    for binary in binaries
        .iter()
        .filter(|b| b.ends_with("oxabl-schema-cli.exe"))
    {
        let size = std::fs::metadata(binary)
            .map_err(|error| format!("{}: {error}", binary.display()))?
            .len();
        if size > CONSOLE_BYTES_MAX {
            return Err(format!(
                "{} has {size} bytes, more than {CONSOLE_BYTES_MAX}: does it link the window?",
                binary.display()
            ));
        }
    }
    Ok(())
}

struct Packing<'a> {
    root: &'a Path,
    /// The programs: the window program first.
    binaries: &'a [PathBuf],
    out: &'a Path,
    version: &'a str,
}

impl Packing<'_> {
    /// A fresh directory below `out` with the binary and the files that go with it.
    fn stage(&self, name: &str, extra: &[&str]) -> Result<PathBuf, String> {
        let directory = self.out.join(name);
        if directory.exists() {
            std::fs::remove_dir_all(&directory).map_err(|error| error.to_string())?;
        }
        std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
        for binary in self.binaries {
            let name = binary.file_name().ok_or("a program has no name")?;
            copy(binary, &directory.join(name))?;
        }
        for file in ["LICENSE", "README.md"].iter().chain(extra) {
            let source = self.root.join(file);
            let name = source.file_name().ok_or("a file has no name")?;
            copy(&source, &directory.join(name))?;
        }
        Ok(directory)
    }

    fn tar(&self) -> Result<PathBuf, String> {
        let name = format!("oxabl-schema-{}-x86_64-linux", self.version);
        let extra = [
            checks::PACKAGING_FILES[0],
            checks::PACKAGING_FILES[1],
            checks::PACKAGING_FILES[2],
        ];
        self.stage(&name, &extra)?;
        let archive = self.out.join(format!("{name}.tar.gz"));
        let archive_text = archive.to_string_lossy().into_owned();
        let out_text = self.out.to_string_lossy().into_owned();
        crate::output_of(
            self.root,
            "tar",
            &["-czf", &archive_text, "-C", &out_text, &name],
        )?;
        Ok(archive)
    }

    /// Windows has `tar` (bsdtar), which writes a zip file when the name ends in `.zip`.
    fn zip(&self) -> Result<PathBuf, String> {
        let name = format!("oxabl-schema-{}-x86_64-windows", self.version);
        self.stage(&name, &[])?;
        let archive = self.out.join(format!("{name}.zip"));
        let archive_text = archive.to_string_lossy().into_owned();
        let out_text = self.out.to_string_lossy().into_owned();
        crate::output_of(
            self.root,
            "tar",
            &["-a", "-cf", &archive_text, "-C", &out_text, &name],
        )?;
        Ok(archive)
    }

    fn deb(&self) -> Result<PathBuf, String> {
        let window = self.binaries.first().ok_or("no program to pack")?;
        let name = format!("oxabl-schema_{}_amd64", self.version);
        let directory = self.out.join(&name);
        if directory.exists() {
            std::fs::remove_dir_all(&directory).map_err(|error| error.to_string())?;
        }
        let places = [
            (window.clone(), "usr/bin/oxabl-schema"),
            (
                self.root.join(checks::PACKAGING_FILES[0]),
                "usr/share/applications/oxabl-schema.desktop",
            ),
            (
                self.root.join(checks::PACKAGING_FILES[1]),
                "usr/share/icons/hicolor/scalable/apps/oxabl-schema.svg",
            ),
            (
                self.root.join(checks::PACKAGING_FILES[2]),
                "usr/share/icons/hicolor/256x256/apps/oxabl-schema.png",
            ),
            (
                self.root.join("LICENSE"),
                "usr/share/doc/oxabl-schema/copyright",
            ),
        ];
        for (source, place) in &places {
            let destination = directory.join(place);
            if let Some(parent) = destination.parent() {
                std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            copy(source, &destination)?;
        }
        let control = self.root.join("packaging/debian/control");
        let control = std::fs::read_to_string(&control)
            .map_err(|error| format!("{}: {error}", control.display()))?;
        std::fs::create_dir_all(directory.join("DEBIAN")).map_err(|error| error.to_string())?;
        let control = control.replace("@VERSION@", self.version);
        std::fs::write(directory.join("DEBIAN/control"), control)
            .map_err(|error| error.to_string())?;
        let archive = self.out.join(format!("{name}.deb"));
        let directory_text = directory.to_string_lossy().into_owned();
        let archive_text = archive.to_string_lossy().into_owned();
        crate::output_of(
            self.root,
            "dpkg-deb",
            &[
                "--root-owner-group",
                "--build",
                &directory_text,
                &archive_text,
            ],
        )?;
        Ok(archive)
    }
}

fn copy(source: &Path, destination: &Path) -> Result<(), String> {
    std::fs::copy(source, destination)
        .map(|_| ())
        .map_err(|error| format!("cannot copy {}: {error}", source.display()))
}
