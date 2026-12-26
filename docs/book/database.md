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
5. Choose **Test** to try it. The result shows in the dialog, such as "Connected to sports, OpenEdge 12.8, UTF-8". **Stop** ends a test that takes too long. If it fails, the dialog says what failed and what to do; **Details** shows what OpenEdge printed, and **Copy details** copies it.
6. Choose **Connect**, or **Save** to keep it for later.

A name that another connection has, or had before a new name, is refused, and the dialog says so. A new name for a saved connection keeps its migration records in every project, so an apply that stopped under the old name is still asked about. Disconnect first to change the name. **Remove** asks before it forgets a connection.

The status bar then shows `Connected to` and the name. Click it to open the dialog again. **Settings** lists every saved connection, with **Connect**, **Disconnect**, **Change** and **Remove**.

When you connect to another saved connection, the one before stays connected until the new one works. If the new one fails, you keep the old one.

## When a connection fails

The status bar always says how the connection stands:

- `Could not connect to` and the name: the connection did not start. **Retry** tries again. Click the name to open the connection with its failure.
- `Lost` and the name: the connection worked, then ended, for example because the database stopped. **Reconnect** connects again.

**Settings** shows the same next to the connection, and Health offers the same button. A slow answer or a failed read after the connection, such as reading the schema, does not end the connection: the message offers **Retry**.

The message names the cause in one sentence, for example:

- the OpenEdge folder or the program is not on this computer;
- SSH does not know the key of the host, or refuses the login;
- there is no container of that name, or it is not running;
- no database server answers on that host and port;
- the server on that port serves another database;
- the database refused the user or the password;
- OpenEdge did not answer in time.

See [Troubleshooting](troubleshooting.md) for what to do in each case.

### This computer

Give the **OpenEdge folder**, such as `/usr/dlc` or `C:\Progress\OpenEdge`, and the path of the **Database**. Tick **OpenEdge is installed on Windows** when it is. **User** and **Password from variable** are optional.

### Container

Give the name of the **Container**, the **OpenEdge folder** inside it and the path of the **Database** there. The app reaches the session with `docker exec`. The container needs no folder that it shares with the app: the app sends its program on the standard input of the session.

### Server

Give the **Database** name, the **Host** and the **Port** of the database server, as for a client connection with `-H` and `-S`. OpenEdge must be installed on this computer.

The port is the one that the database broker listens on: the `-S` of `proserve`, such as `20500`, or a service name from the services file. The database name is the name that the server serves, such as `sports`, not a path. The app checks nothing more before it connects: if no server answers there, the message says so.

### A database on another machine over SSH

When OpenEdge runs only on another machine, or in a container there, start the session there with `ssh`. Choose **Command** and type, for example:

```
ssh -T ana@db1 "docker exec -i -e DLC=/usr/dlc oe-db sh -c 'cd /tmp && F={program}; head -c {program_bytes} > $F && $DLC/bin/_progres -b -db /db/sports -p $F; rm -f $F'"
```

Without a container, run `_progres` on the machine itself in the same way. The program comes over the standard input, so the machine needs no shared folder.

SSH must log in with a key, without a password. The app adds `-o BatchMode=yes`, so `ssh` never waits for a password that nobody can type. Run `ssh ana@db1` once in a terminal first, to accept the key of the host.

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

When OpenEdge runs on this computer, also when a script of yours starts it, the app gives each password to it in a parameter file (`-pf`) that only your user may read, and removes the file once the session has started. So the list of processes does not show it. A password with a line break cannot go that way, and the app refuses it. In a container, the command that the dialog builds does the same inside the container. A **Command** that you type yourself over SSH or Docker puts `{env:NAME}` in its words as they are: there, the list of processes of the machine that runs the command shows the password.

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
