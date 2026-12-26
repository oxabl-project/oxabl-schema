//! Where the exports of a migration go: a lasting folder of the person for
//! an apply, and the scratch folder for a simulation. Each version has a
//! folder of its own, because two versions may export the same file name.

use oxabl_schema_api::VersionId;

/// The longest connection name in a folder name.
const NAME_MAX: usize = 64;

/// The most applies to one connection in the same second that get a folder each.
const SAME_SECOND_MAX: u32 = 99;

/// The folder of the exports of one run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Exports {
    /// A folder of its own below the data folder of the person, on the side
    /// of the runtime: `oxabl-schema/exports/<name>`, the same name and the
    /// number of the apply in its second.
    Apply(String, u32),
    /// A folder in the scratch database's folder, which goes with it.
    Simulate,
}

impl Exports {
    /// The folder of an apply to `connection` that starts at `now_ms`, after
    /// the apply that made `last`.
    pub fn apply(connection: &str, now_ms: i64, last: Option<&Exports>) -> Exports {
        let safe: String = connection
            .chars()
            .map(|ch| {
                if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                    ch
                } else {
                    '-'
                }
            })
            .take(NAME_MAX)
            .collect();
        let name = format!("{safe}-{}", utc_text(now_ms));
        let number = match last {
            Some(Exports::Apply(before, number)) if *before == name => {
                (number + 1).min(SAME_SECOND_MAX)
            }
            _ => 1,
        };
        Exports::Apply(name, number)
    }

    /// The ABL that sets `cOxsFolder` to the folder of `version`, makes it,
    /// and stops the program when it cannot.
    fn setup(&self, version: VersionId) -> String {
        let find = match self {
            Exports::Apply(name, number) => format!(
                "IF OPSYS = \"WIN32\" THEN cOxsFolder = OS-GETENV(\"LOCALAPPDATA\").\n\
                 ELSE DO:\n\
                 \x20 cOxsFolder = OS-GETENV(\"XDG_DATA_HOME\").\n\
                 \x20 IF cOxsFolder = ? OR NOT cOxsFolder BEGINS \"/\" THEN\n\
                 \x20   cOxsFolder = OS-GETENV(\"HOME\") + \"/.local/share\".\n\
                 END.\n\
                 cOxsPath = \"oxabl-schema/exports/{name}{suffix}/v{version}\".\n",
                version = version.0,
                suffix = if *number > 1 {
                    format!("-{number}")
                } else {
                    String::new()
                },
            ),
            Exports::Simulate => format!(
                "cOxsFolder = PDBNAME(\"scratch\").\n\
                 IF cOxsFolder <> ? THEN cOxsFolder = REPLACE(cOxsFolder, \"~\\\", \"/\").\n\
                 IF cOxsFolder <> ? THEN cOxsFolder = SUBSTRING(cOxsFolder, 1, R-INDEX(cOxsFolder, \"/\") - 1).\n\
                 cOxsPath = \"exports/v{}\".\n",
                version.0
            ),
        };
        let mut abl = String::from(
            "DEFINE VARIABLE cOxsFolder AS CHARACTER NO-UNDO.\n\
             DEFINE VARIABLE cOxsPath AS CHARACTER NO-UNDO.\n\
             DEFINE VARIABLE cOxsPart AS CHARACTER NO-UNDO.\n\
             DEFINE VARIABLE iOxsPart AS INTEGER NO-UNDO.\n",
        );
        abl.push_str(&find);
        abl.push_str(
            "IF cOxsFolder = ? OR cOxsFolder = \"\" OR INDEX(cOxsFolder, \"'\") > 0 THEN\n\
             \x20 UNDO, THROW NEW Progress.Lang.AppError(\"The app finds no folder for the export.\", 550).\n\
             cOxsFolder = RIGHT-TRIM(REPLACE(cOxsFolder, \"~\\\", \"/\"), \"/\") + \"/\" + cOxsPath.\n\
             cOxsPart = ENTRY(1, cOxsFolder, \"/\").\n\
             DO iOxsPart = 2 TO NUM-ENTRIES(cOxsFolder, \"/\"):\n\
             \x20 cOxsPart = cOxsPart + \"/\" + ENTRY(iOxsPart, cOxsFolder, \"/\").\n\
             \x20 OS-CREATE-DIR VALUE(cOxsPart).\n\
             \x20 IF OPSYS <> \"WIN32\" AND cOxsPart MATCHES \"*/oxabl-schema/exports\" THEN\n\
             \x20   OS-COMMAND SILENT VALUE(\"chmod 700 '\" + cOxsPart + \"'\").\n\
             END.\n\
             FILE-INFO:FILE-NAME = cOxsFolder.\n\
             IF FILE-INFO:FULL-PATHNAME = ? OR INDEX(FILE-INFO:FILE-TYPE, \"D\") = 0 THEN\n\
             \x20 UNDO, THROW NEW Progress.Lang.AppError(\"The folder \" + cOxsFolder + \" could not be made.\", 550).\n",
        );
        abl
    }

    /// `abl` with its export written into the folder of `version`. The first run never writes over
    /// a file; a repeat run replaces the file of the run before. A script that does not export the
    /// way the app writes it stays as it is.
    pub fn place(&self, abl: &str, version: VersionId, repeat: bool) -> String {
        const NAMED: &str = "cFile = ";
        const THROWS: &str = "BLOCK-LEVEL ON ERROR UNDO, THROW.";
        if !abl.lines().any(|line| line == THROWS) {
            return abl.to_string();
        }
        let mut names = abl.lines().filter(|line| line.starts_with(NAMED));
        let (Some(line), None) = (names.next(), names.next()) else {
            return abl.to_string();
        };
        let Some(file) = line
            .strip_prefix(NAMED)
            .and_then(|rest| rest.strip_suffix('.'))
        else {
            return abl.to_string();
        };
        let plain = file.len() > 2
            && file.starts_with('"')
            && file.ends_with('"')
            && file[1..file.len() - 1]
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.#$%&".contains(&b));
        if !plain {
            return abl.to_string();
        }
        let path = format!("cOxsFolder + \"/\" + {file}");
        let check = if repeat {
            String::new()
        } else {
            format!(
                "FILE-INFO:FILE-NAME = {path}.\n\
                 IF FILE-INFO:FULL-PATHNAME <> ? THEN\n\
                 \x20 UNDO, THROW NEW Progress.Lang.AppError({path} + \" is there already. Nothing was written.\", 550).\n"
            )
        };
        let named = format!("{}{check}{NAMED}{path}.", self.setup(version));
        abl.replace(line, &named)
    }
}

/// `20261225-130405`, the UTC time of `ms` since 1970.
fn utc_text(ms: i64) -> String {
    let seconds = ms.div_euclid(1_000);
    let (days, of_day) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let of_era = shifted.rem_euclid(146_097);
    let year_of_era = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_shifted = (5 * of_year + 2) / 153;
    let day = of_year - (153 * month_shifted + 2) / 5 + 1;
    let month = if month_shifted < 10 {
        month_shifted + 3
    } else {
        month_shifted - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}-{:02}{:02}{:02}",
        of_day / 3_600,
        of_day % 3_600 / 60,
        of_day % 60
    )
}
