//! The packages of the workspace and their links, from `cargo metadata`.

use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;

const PACKAGE_COUNT_MAX: usize = 256;

/// The package of the desktop app: the one crate that builds the GUI.
pub const APP: &str = "oxabl-schema";
/// The test target that runs a seeded simulation, in the crates that have one.
pub const SIMULATION_TEST: &str = "simulation";

pub struct Package {
    pub name: String,
    /// The directory of the package, relative to the checkout, with `/` separators.
    pub directory: String,
    pub version: String,
    /// The workspace packages it depends on, of any kind.
    pub dependencies: BTreeSet<String>,
    /// The names of its integration test targets.
    pub tests: BTreeSet<String>,
}

pub struct Workspace {
    pub packages: Vec<Package>,
}

impl Workspace {
    pub fn load(root: &Path) -> Result<Workspace, String> {
        let text = crate::output_of(
            root,
            "cargo",
            &[
                "metadata",
                "--format-version",
                "1",
                "--no-deps",
                "--offline",
            ],
        )?;
        let value: Value =
            serde_json::from_str(&text).map_err(|error| format!("cargo metadata: {error}"))?;
        let root_text = value["workspace_root"]
            .as_str()
            .ok_or("cargo metadata has no workspace_root")?;
        let packages = value["packages"]
            .as_array()
            .ok_or("cargo metadata has no packages")?;
        if packages.len() > PACKAGE_COUNT_MAX {
            return Err(format!("more than {PACKAGE_COUNT_MAX} packages"));
        }
        let names: BTreeSet<String> = packages
            .iter()
            .filter_map(|package| package["name"].as_str().map(str::to_owned))
            .collect();
        let packages = packages
            .iter()
            .map(|package| read_package(package, Path::new(root_text), &names))
            .collect::<Result<Vec<Package>, String>>()?;
        Ok(Workspace { packages })
    }

    pub fn by_directory(&self, path: &str) -> Option<&Package> {
        self.packages.iter().find(|package| {
            path.strip_prefix(&package.directory)
                .is_some_and(|rest| rest.starts_with('/'))
        })
    }

    /// The packages and every workspace package that depends on one of them.
    pub fn with_dependents(&self, start: &BTreeSet<String>) -> BTreeSet<String> {
        let mut found = start.clone();
        for _ in 0..=self.packages.len() {
            let before = found.len();
            for package in &self.packages {
                if package.dependencies.iter().any(|name| found.contains(name)) {
                    found.insert(package.name.clone());
                }
            }
            if found.len() == before {
                return found;
            }
        }
        unreachable!("each round adds a package, and there are a bounded number of them")
    }

    /// The packages that have a simulation test.
    pub fn simulated(&self) -> BTreeSet<String> {
        self.packages
            .iter()
            .filter(|package| package.tests.contains(SIMULATION_TEST))
            .map(|package| package.name.clone())
            .collect()
    }
}

fn read_package(value: &Value, root: &Path, names: &BTreeSet<String>) -> Result<Package, String> {
    let name = value["name"].as_str().ok_or("a package has no name")?;
    let manifest = value["manifest_path"]
        .as_str()
        .ok_or("a package has no manifest_path")?;
    let directory = Path::new(manifest)
        .parent()
        .and_then(|directory| directory.strip_prefix(root).ok())
        .ok_or_else(|| format!("{name} is outside the workspace"))?;
    let directory = directory.to_string_lossy().replace('\\', "/");
    let dependencies = value["dependencies"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|dependency| dependency["name"].as_str())
                .filter(|dependency| names.contains(*dependency))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let tests = value["targets"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter(|target| {
                    target["kind"]
                        .as_array()
                        .is_some_and(|k| k.contains(&"test".into()))
                })
                .filter_map(|target| target["name"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    Ok(Package {
        name: name.to_owned(),
        directory,
        version: value["version"].as_str().unwrap_or_default().to_owned(),
        dependencies,
        tests,
    })
}
