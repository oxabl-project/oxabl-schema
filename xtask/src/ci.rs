//! `cargo xtask ci`: run the CI jobs, all of them or those of the changed paths.

use crate::changed::{self, Selection};
use crate::workspace::Workspace;
use crate::{Context, Failure, jobs, runner};
use std::path::Path;

struct Request<'a> {
    list: bool,
    plan: bool,
    verbose: bool,
    changed: bool,
    base: String,
    wanted: Vec<&'a str>,
}

fn parse(arguments: &[String]) -> Result<Request<'_>, Failure> {
    let mut request = Request {
        list: false,
        plan: false,
        verbose: std::env::var_os("GITHUB_ACTIONS").is_some(),
        changed: false,
        base: crate::DEFAULT_BASE.to_owned(),
        wanted: Vec::new(),
    };
    let mut base_given = false;
    let mut iterator = arguments.iter();
    while let Some(argument) = iterator.next() {
        match argument.as_str() {
            "--list" => request.list = true,
            "--plan" => request.plan = true,
            "--verbose" => request.verbose = true,
            "--changed" => request.changed = true,
            "--base" => {
                let base = iterator
                    .next()
                    .ok_or_else(|| Failure::Usage("--base needs a ref".into()))?;
                request.base.clone_from(base);
                base_given = true;
            }
            flag if flag.starts_with('-') => {
                return Err(Failure::Usage(format!("unknown flag {flag}")));
            }
            name if jobs::NAMES.contains(&name) => request.wanted.push(name),
            name => {
                return Err(Failure::Usage(format!(
                    "unknown job {name}; jobs: {}",
                    jobs::NAMES.join(", ")
                )));
            }
        }
    }
    if base_given && !request.changed {
        return Err(Failure::Usage("--base needs --changed".into()));
    }
    Ok(request)
}

pub fn run(root: &Path, arguments: &[String]) -> Result<(), Failure> {
    let request = parse(arguments)?;
    let workspace = Workspace::load(root).map_err(Failure::Failed)?;
    let selection = if request.changed {
        let paths = changed::changed_paths(root, &request.base)
            .map_err(|message| Failure::Failed(format!("cannot read the changes: {message}")))?;
        eprintln!("{} changed path(s) since {}", paths.len(), request.base);
        changed::select(&workspace, &paths, jobs::NAMES)
    } else {
        Selection::everything(jobs::NAMES)
    };
    let all = jobs::all(&selection, &workspace.simulated(), &crate::target_dir(root));
    if request.list || request.plan {
        for job in &all {
            println!("{}", job.name);
            if request.plan {
                print_steps(job);
            }
        }
        return Ok(());
    }
    let selected: Vec<&jobs::Job> = all
        .iter()
        .filter(|job| wanted(&request, job.name))
        .collect();
    if selected.is_empty() {
        println!("No job to run.");
        return Ok(());
    }
    let context = Context {
        root: root.to_path_buf(),
        verbose: request.verbose,
        log_dir: crate::target_dir(root).join("xtask-ci"),
    };
    if runner::run(&context, &selected) {
        Ok(())
    } else {
        Err(Failure::Failed("CI failed".into()))
    }
}

/// Named jobs run as named. With `--changed` and no name, a local run leaves the heavy jobs to CI.
fn wanted(request: &Request<'_>, name: &str) -> bool {
    if !request.wanted.is_empty() {
        return request.wanted.contains(&name);
    }
    let local = std::env::var_os("GITHUB_ACTIONS").is_none();
    if request.changed && local && jobs::HEAVY.contains(&name) {
        println!("Left to CI: {name} (name it to run it here)");
        return false;
    }
    true
}

fn print_steps(job: &jobs::Job) {
    for step in &job.steps {
        match &step.action {
            jobs::Action::Run(command) => {
                println!(
                    "    {}: {} {}",
                    step.name,
                    command.program,
                    command.args.join(" ")
                );
            }
            jobs::Action::Check(_) => println!("    {}", step.name),
        }
    }
}
