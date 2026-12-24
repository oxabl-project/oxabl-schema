---
title: Database connection
summary: Connect the app to a database on this machine, in a container or on Windows, with read-only or develop access.
order: 9
---

A connection lets the app read the schema, page through data, measure the database and, if you allow it, load a migration. Without a connection, the rest of the app still works.

## How it connects

The app starts an OpenEdge session in the background, with your database connected, and talks to a small program that it runs there. It needs an OpenEdge installation (the `DLC` directory) on the machine where the session runs. It does not need a license beyond what that installation has.

## Add a connection

1. Open **Settings** and choose **Connections**.
2. Choose **Add**.
3. Give it a name.
4. Fill in what the form asks for, below.
5. Choose **Connect**.

### On this machine

Give the path of your OpenEdge installation and of the database. For a database that a server runs, give the host and the port instead.

### In a container

Give the command that runs a program in the container. The app runs that command, so a command such as `docker exec -i` and the name of your container is enough.

The app and the container must both see one folder, because large results go through files. Give the folder as the app sees it and as the container sees it. The two paths can differ.

### On Windows

Give the path of the OpenEdge installation, such as the one under `C:\Progress`, and the path of the database.

### The command

The form fills in the command for you. You can edit it. Two words are replaced when the app starts it:

- `{program}` is the program that the app runs in the session.
- `{directory}` is the shared folder.

### User and password

Never type a password in the form. Give the name of an environment variable that holds it. The app reads the variable when it connects. The password is not saved in the connection file, in a log or in an error message.

## Read-only or develop

Each connection has an access level.

- **Read-only** is the default. The app can read the schema, the data and the measurements.
- **Develop** lets the app also load a migration and run a script.

The app refuses to load or run anything on a read-only connection. Use **Develop** only for databases where you can afford a mistake.

## Check the connection

When it connects, the status bar shows the connection. **Settings** shows what the app found out about the database: its OpenEdge version, block size, code page, collation, and the table and index ranges that the server measures.

If a statistic of a table is outside the range that the server measures, the app shows it as unknown. It never shows 0 for it.

Disconnect from the status bar or the command palette.

## Where connections are kept

In your user configuration folder, in a file that only you can read. See [Settings](settings.md).
