//! Saved connections: a new one, and a change of one that may rename it.

use oxabl_schema_api::{
    AppliedMigration, Connection, ConnectionState, Failure, FailureKind, Reply,
};

use crate::database::CONNECTIONS_MAX;
use crate::{Saved, Shared};

/// The most earlier names that one connection remembers.
pub(crate) const EARLIER_NAMES_MAX: usize = 16;

fn invalid(message: impl Into<String>) -> Failure {
    Failure::new(FailureKind::Invalid, message)
}

pub(crate) fn world(message: String) -> Failure {
    Failure::new(FailureKind::Storage, message)
}

fn checked(mut connection: Connection) -> Result<Connection, Failure> {
    connection.name = connection.name.trim().to_string();
    if connection.name.is_empty() || connection.command.is_empty() {
        return Err(invalid("A connection needs a name and a command."));
    }
    Ok(connection)
}

fn in_use(name: &str) -> Failure {
    invalid(format!(
        "There is a connection named {name} already. Pick another name."
    ))
}

fn same_name(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// Refuses `name` when another connection holds it as an earlier name: the
/// apply records of projects that are not open may still carry it.
pub(crate) fn not_earlier(list: &[Saved], name: &str, own: Option<usize>) -> Result<(), Failure> {
    let holder = list.iter().enumerate().find(|(at, saved)| {
        Some(*at) != own
            && saved
                .earlier_names
                .iter()
                .any(|earlier| same_name(earlier, name))
    });
    match holder {
        Some((_, saved)) => Err(invalid(format!(
            "{name} is an earlier name of the connection {}. Pick another name.",
            saved.connection.name
        ))),
        None => Ok(()),
    }
}

pub(crate) fn add(shared: &Shared, connection: Connection) -> Result<Reply, Failure> {
    let connection = checked(connection)?;
    let mut list = shared.world().saved().map_err(world)?;
    if list
        .iter()
        .any(|old| same_name(&old.connection.name, &connection.name))
    {
        return Err(in_use(&connection.name));
    }
    not_earlier(&list, &connection.name, None)?;
    if list.len() >= CONNECTIONS_MAX {
        return Err(invalid("There are too many connections."));
    }
    list.push(Saved {
        connection,
        earlier_names: Vec::new(),
    });
    shared.world().keep_saved(&list).map_err(world)?;
    Ok(Reply::Done)
}

pub(crate) fn replace(
    shared: &Shared,
    name: &str,
    connection: Connection,
) -> Result<Reply, Failure> {
    let connection = checked(connection)?;
    let mut list = shared.world().saved().map_err(world)?;
    let Some(at) = list.iter().position(|old| old.connection.name == name) else {
        return Err(Failure::new(
            FailureKind::NotFound,
            format!("There is no connection {name}."),
        ));
    };
    if connection.name != name {
        if list
            .iter()
            .enumerate()
            .any(|(other, old)| other != at && same_name(&old.connection.name, &connection.name))
        {
            return Err(in_use(&connection.name));
        }
        not_earlier(&list, &connection.name, Some(at))?;
        if holds(&shared.state(), name) {
            return Err(invalid(format!(
                "Disconnect {name} before you change its name."
            )));
        }
        let earlier = &mut list[at].earlier_names;
        earlier.retain(|old| !same_name(old, &connection.name));
        if earlier.len() >= EARLIER_NAMES_MAX {
            return Err(invalid(format!(
                "{name} has been renamed too often. Save it as a new connection."
            )));
        }
        earlier.push(name.to_string());
    }
    list[at].connection = connection;
    shared.world().keep_saved(&list).map_err(world)?;
    Ok(Reply::Done)
}

fn holds(state: &ConnectionState, name: &str) -> bool {
    match state {
        ConnectionState::Connecting { name: held }
        | ConnectionState::Connected { name: held, .. } => held == name,
        ConnectionState::Disconnected | ConnectionState::Failed { .. } => false,
    }
}

/// Whether the record is the mark that an older version of the app left in
/// the place of a record that it moved to another name.
pub(crate) fn is_moved_away(record: &AppliedMigration) -> bool {
    record.to == oxabl_schema_api::VersionId(0) && record.steps.is_empty() && !record.done
}

/// The newest record of each saved connection under its current name, found
/// under the connection's name or any earlier name of it, and the records of
/// no saved connection as they are.
pub(crate) fn by_connection(
    list: &[Saved],
    records: Vec<AppliedMigration>,
) -> Vec<AppliedMigration> {
    let mut newest: Vec<Option<AppliedMigration>> = vec![None; list.len()];
    let mut rest = Vec::new();
    for record in records.into_iter().filter(|record| !is_moved_away(record)) {
        let held = |saved: &Saved| saved.connection.name == record.connection;
        let at = list.iter().position(held).or_else(|| {
            list.iter()
                .position(|saved| saved.earlier_names.contains(&record.connection))
        });
        let Some(at) = at else {
            rest.push(record);
            continue;
        };
        let current = &list[at].connection.name;
        let wins = newest[at].as_ref().is_none_or(|old| {
            record.updated_ms > old.updated_ms
                || (record.updated_ms == old.updated_ms && record.connection == *current)
        });
        if wins {
            newest[at] = Some(AppliedMigration {
                connection: current.clone(),
                ..record
            });
        }
    }
    rest.extend(newest.into_iter().flatten());
    rest
}
