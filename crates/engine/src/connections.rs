//! Saved connections: a new one, and a change of one that may rename it.

use oxabl_schema_api::{Connection, ConnectionState, Failure, FailureKind, Reply};

use crate::database::CONNECTIONS_MAX;
use crate::schema::{Work, storage};
use crate::{Shared, lock};

fn invalid(message: impl Into<String>) -> Failure {
    Failure::new(FailureKind::Invalid, message)
}

fn world(message: String) -> Failure {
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

pub(crate) fn add(shared: &Shared, connection: Connection) -> Result<Reply, Failure> {
    let connection = checked(connection)?;
    let mut list = shared.world().connections().map_err(world)?;
    if list
        .iter()
        .any(|old| same_name(&old.name, &connection.name))
    {
        return Err(in_use(&connection.name));
    }
    if list.len() >= CONNECTIONS_MAX {
        return Err(invalid("There are too many connections."));
    }
    list.push(connection);
    shared.world().save_connections(&list).map_err(world)?;
    Ok(Reply::Done)
}

pub(crate) fn replace(
    shared: &Shared,
    work: Option<&Work>,
    name: &str,
    connection: Connection,
) -> Result<Reply, Failure> {
    let connection = checked(connection)?;
    let mut list = shared.world().connections().map_err(world)?;
    let Some(at) = list.iter().position(|old| old.name == name) else {
        return Err(Failure::new(
            FailureKind::NotFound,
            format!("There is no connection {name}."),
        ));
    };
    let renamed = connection.name != name;
    if renamed {
        if list
            .iter()
            .enumerate()
            .any(|(other, old)| other != at && same_name(&old.name, &connection.name))
        {
            return Err(in_use(&connection.name));
        }
        if holds(&shared.state(), name) {
            return Err(invalid(format!(
                "Disconnect {name} before you change its name."
            )));
        }
        if let Some(work) = work {
            move_records(work, name, &connection.name)?;
        }
    }
    list[at] = connection;
    shared.world().save_connections(&list).map_err(world)?;
    Ok(Reply::Done)
}

fn holds(state: &ConnectionState, name: &str) -> bool {
    match state {
        ConnectionState::Connecting { name: held }
        | ConnectionState::Connected { name: held, .. } => held == name,
        ConnectionState::Disconnected | ConnectionState::Failed { .. } => false,
    }
}

/// Keeps the records of the project under the new name, so that a migration
/// that stopped is still asked about.
fn move_records(work: &Work, from: &str, to: &str) -> Result<(), Failure> {
    let mut store = lock(&work.store);
    let records = store.applied().map_err(storage)?;
    for mut record in records
        .into_iter()
        .filter(|record| record.connection == from)
    {
        record.connection = to.to_string();
        store.record_applied(&record).map_err(storage)?;
    }
    Ok(())
}
