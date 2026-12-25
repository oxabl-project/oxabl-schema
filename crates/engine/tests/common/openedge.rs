//! A folder and a command that reach a real OpenEdge runtime, for the tests that run only when asked.

use std::process::Command as Process;

use crate::common::Must;
use oxabl_schema_api::{Access, Connection};

pub struct Place {
    pub exec: Vec<String>,
    pub folder: String,
    pub dlc: String,
}

impl Place {
    /// The place from the variables of `openedge.rs`, with its files in `folder` of the scratch folder.
    pub fn new(folder: &str) -> Place {
        let read = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
        let exec: Vec<String> = serde_json::from_str(&read("OXS_OPENEDGE_EXEC")).must();
        assert!(!exec.is_empty(), "OXS_OPENEDGE_EXEC names a command");
        Place {
            exec,
            folder: format!("{}/{folder}", read("OXS_OPENEDGE_SCRATCH")),
            dlc: read("OXS_OPENEDGE_DLC"),
        }
    }

    pub fn shell(&self, script: &str) {
        let mut words = self.exec.clone();
        words.extend(["sh".into(), "-c".into(), script.into()]);
        let output = Process::new(&words[0]).args(&words[1..]).output().must();
        assert!(
            output.status.success(),
            "{script}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    pub fn runtime(&self, database: &str) -> Vec<String> {
        let mut words = self.exec.clone();
        let script = format!(
            "cd {dir} && F={{program}}; head -c {{program_bytes}} > \"$F\" && {dlc}/bin/_progres -b {database} -p \"$F\"; rm -f \"$F\"",
            dir = self.folder,
            dlc = self.dlc,
        );
        words.extend(["sh".into(), "-c".into(), script]);
        words
    }

    pub fn connection(&self) -> Connection {
        Connection {
            name: "openedge".into(),
            command: self.runtime(&format!("-db {}/shop", self.folder)),
            directory: None,
            runtime_directory: Some(self.folder.clone()),
            access: Access::Develop,
            scratch_command: self.runtime(""),
        }
    }

    pub fn stop(&self) {
        self.shell(&format!(
            "cd {f} && timeout 60 {d}/bin/proshut shop -by >/dev/null; rm -rf {f}",
            f = self.folder,
            d = self.dlc
        ));
    }
}
