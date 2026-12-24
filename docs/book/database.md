---
title: Database connection
summary: Connect the app to a database on this machine, in a container or on Windows, with read-only or develop access.
order: 9
---

A connection lets the app read the schema, page through data, measure the database and, if you allow it, load a migration. Without a connection, the rest of the app still works.

## How it connects

The app starts an OpenEdge session in the background, with your database connected, and talks to a small program that it runs there. The machine where the session runs needs an OpenEdge installation, the one that `DLC` names.

## Add a connection

1. Open **Settings**.
2. Add a connection and give it a name.
3. Tell the app where OpenEdge is, which database to use and, if you have one, the host, port and user.
4. Check the command that the app builds. Change it if you need to.
5. Save it, then connect.

The status bar shows `Connected to` and the name. It shows `Not connected` otherwise.

### On this machine

Give the path of your OpenEdge installation and of the database. For a database that a server runs, give the host and the port.

### In a container

Give the name of the container. The app reaches the runtime with `docker exec`.

The container needs no folder that it shares with the app. The app sends its program on the standard input of the session, and every result comes back the same way.

### On Windows

Give the path of the OpenEdge installation, such as the one under `C:\Progress`, and the path of the database.

### The command

The command is a list of words. Four kinds of word are replaced when the app starts it:

- `{program}` is the file of the program that the app runs in the session.
- `{program_bytes}` is the size of the program. When the command holds it, the app first writes the program on the standard input, so the command can save it as `{program}`. This is how a container gets the program.
- `{directory}` is the folder of the program, as the session sees it.
- `{env:NAME}` is the value of the variable `NAME` in the environment of the app.

A second command starts the session with no database. The app uses it to make the scratch database of a [simulation](migrations.md). If you leave it empty, the app uses the first command without its database options.

### User and password

Never type a password into a connection. Put it in an environment variable and use `{env:NAME}` where the command needs it. The app reads the variable when it connects. The password is not saved in the connection file, in a log or in an error message.

## Read-only or develop

Each connection has an access level.

- **Read-only** is the default. The app can read the schema, the data and the measurements.
- **Develop** lets the app also load a migration and run a script.

The app refuses to load or run anything on a read-only connection. Use **Develop** only for databases where you can afford a mistake.

## What the app finds out

When it connects, the app reads the OpenEdge version, the block size, the code page, the collation, and the table and index ranges that the server measures.

If a statistic of a table is outside the range that the server measures, the app shows it as unknown. It never shows 0 for it.

## Where connections are kept

In `connections.json` in the `oxabl-schema` folder of your user configuration folder: `~/.config` on Linux and `%APPDATA%` on Windows. Only you can read it. It holds no passwords.
