---
title: Database connection
summary: Connect the app to a database on this computer, in a container or on a server, with read-only or develop access.
order: 10
---

Here you connect the app to a database. A connection lets the app read the schema, show the data, measure the database and, if you allow it, test and apply a migration. Without one, the rest of the app still works.

![The connection dialog](images/connect-light.png)

## What the app needs

The app starts an OpenEdge session in the background, with your database connected, and runs a small ABL program there. So the computer or the container where the session runs needs an OpenEdge installation that can run ABL, such as a client or a development licence.

## Add a connection

Open the connection dialog in any of these ways:

- Click `Not connected` in the status bar.
- Choose **Connect** on the start screen.
- Choose **Connect to a database** in the command palette.
- Choose **Add connection** in **Settings**.

Then:

1. Give the connection a name, such as `sports-test`.
2. Under **OpenEdge runs on**, pick **This computer**, **Container**, **Server** or **Command**.
3. Fill in the fields. The app shows the command it builds below them, before you save.
4. Pick the **Access**: **Read-only** or **Develop**.
5. Choose **Test** to try it. The result shows in the dialog, such as "Connected to sports, OpenEdge 12.8, UTF-8". **Stop** ends a test that takes too long.
6. Choose **Connect**, or **Save** to keep it for later.

The status bar then shows `Connected to` and the name. Click it to open the dialog again. **Settings** lists every saved connection, with **Connect**, **Disconnect**, **Change** and **Remove**.

### This computer

Give the **OpenEdge folder**, such as `/usr/dlc` or `C:\Progress\OpenEdge`, and the path of the **Database**. Tick **OpenEdge is installed on Windows** when it is. **User** and **Password from variable** are optional.

### Container

Give the name of the **Container**, the **OpenEdge folder** inside it and the path of the **Database** there. The app reaches the session with `docker exec`. The container needs no folder that it shares with the app: the app sends its program on the standard input of the session.

### Server

Give the **Database** name, the **Host** and the **Port** of the database server, as for a client connection with `-H` and `-S`. OpenEdge must be installed on this computer.

### Command

Type the command that starts the OpenEdge session. Words in quotes stay together. When you switch to **Command**, the app fills in the command it built from the other fields, so you can start from it.

The app replaces these words when it starts the command:

- `{program}` is the file of the program that the app runs in the session.
- `{program_bytes}` is the size of that program. When the command holds it, the app writes the program on the standard input first, so the command can save it as `{program}`. This is how a container gets the program.
- `{directory}` is the folder of the program, as the session sees it.
- `{env:NAME}` is the value of the variable `NAME` in the environment of the app.

For the scratch database of a [simulation](migrations.md), the app starts the same command without its database options.

## User and password

Never type a password into a connection. Put it in an environment variable and give the name of the variable under **Password from variable**, such as `OE_PASSWORD`. The app reads the variable when it connects. The password is never saved, logged or shown in a message. The dialog refuses a password in that field.

## Read-only or develop

Each connection has an access level.

- **Read-only** is the default. The app reads the schema, the data and the measurements.
- **Develop** also lets the app load a migration and run a script.

The app refuses to load or run anything on a read-only connection. Use **Develop** only for databases where you can afford a mistake.

## What the app reads when it connects

The OpenEdge version, the block size, the code page, the collation, and the range of tables and indexes that the server counts statistics for.

If a table or an index is outside that range, the app shows its statistics as not measured. It never shows 0 for them. See [Read the measurements](measurements.md).

## Disconnect

Choose **Disconnect** in **Settings** or in the command palette. A connection that is still starting stops at once.

## Where connections are kept

In `connections.json` in the `oxabl-schema` folder of your user configuration folder: `~/.config` on Linux and `%APPDATA%` on Windows. It holds no passwords.
