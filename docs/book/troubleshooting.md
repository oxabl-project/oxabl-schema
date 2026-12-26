---
title: Troubleshooting
summary: What to check when a project will not open, a connection fails, a migration is refused or a result looks wrong.
order: 25
---

Here you find what to check when something does not work.

## The window stays black

On Ubuntu 22.04 with no graphics card, such as a virtual machine, the graphics driver for software rendering can fail. Start the app with OpenGL instead:

```sh
VK_ICD_FILENAMES=/nonexistent oxabl-schema
```

## A project will not open

- **The project is open in another window.** Close it there, or stop the `oxabl-schema serve` that has it, then open it again.
- **The project file was damaged.** The app opened it with the versions before the damage, and kept a copy of the file as it was. The message says how many versions there are and names the copy. If versions are missing, open a backup. The window shows this message when an assistant opened the project, too.
- **A command says the project file is damaged and left it as it is.** `log`, `check` and the other commands that only read never repair a file. Open the project in the app, or run `import`, `commit` or `serve` on it: they repair it and keep a copy.
- **The file cannot be written.** Check the folder and your permissions. The app needs to write to open a project.

## A `.df` file shows odd characters

The file names its code page in its last lines, the trailer. When the app says that a file has no trailer, the dump was probably cut short: compare it with the original before you commit. If that is wrong or missing, text with accents can look wrong. Fix the end of the file, or dump it again from the Data Dictionary with the right code page.

A character that the code page lacks, such as the euro sign in `ISO8859-1`, is named when you import it, and refused by name when the app writes or loads the text. Take the character out, or move the project to UTF-8.

## The connection fails

Read the message in the connection dialog, in **Settings**, or under the status bar's `Could not connect to`. It names what failed. **Details** shows what OpenEdge printed, and **Copy details** copies it for a colleague. It never shows a password.

| The message says | What to do |
| --- | --- |
| There is no OpenEdge folder, or the folder has no OpenEdge runtime | Check the **OpenEdge folder**. On this computer it holds `bin/_progres` (`bin\_progres.exe` on Windows). If OpenEdge runs elsewhere, pick **Container**, **Server** or **Command**. |
| The program is not on this computer | Install the program that the command starts, such as `ssh` or `docker`, or fix the command. |
| OpenEdge is not at a folder where the command runs | The OpenEdge folder of the container or of the other machine is wrong. Check `DLC` in the command. |
| There is no database | Check the path of the database. In a container, it is the path inside the container. |
| No database server answers at a host and port | Start the database server, or check the **Port**. It is the `-S` of the broker. |
| The database server cannot be reached | Check the **Host**, and that no firewall blocks the port. |
| The server serves another database | The port belongs to another database. Check the **Database** name and the port. |
| A database server holds the database | The database runs as a server. Connect to it as a **Server** with a host and a port. |
| The database refused the user or the password | Check the **User**, and the variable that you named under **Password from variable**. Set it before you start the app. |
| The database takes no user and password | Leave **User** and **Password from variable** empty. |
| The SSH key of the host is not known yet | Run `ssh` to that host once in a terminal and accept its key. |
| The host refused the SSH login | Set up an SSH key for that host. The app cannot type a password. |
| There is no container, or it is not running | Check the name with `docker ps`, and start the container. |
| OpenEdge did not answer in time | Check that the database is up. Over SSH, check that the login needs no password. |

Try the command of the connection in a terminal. If it does not work there, it will not work in the app.

## The connection was lost

The status bar says `Lost` and the name when a connection ended after it worked, for example because the database stopped or the network dropped. Choose **Reconnect** in the status bar, in Health, or **Connect** in **Settings**.

A request that takes too long, such as reading the schema of a very large database over a slow network, does not end the connection. The message offers **Retry**.

## Apply is refused

- The connection is read-only. Change it to **Develop** in **Settings**.
- The name that you typed is not the name of the connection.
- The database is not where the migration starts. The message lists the first differences. Compare with **Database** on the Changes screen, then plan from the database as it is.
- The database is already at that version.
- A run stopped in a version. Apply that version, or a later one, to finish it.
- A version in between has no saved migration, and its plan may lose data. Open that version on **Migration**, read its plan and apply that version by itself first.

See [Migrations](migrations.md).

## A search of the data stops early

A limit ended it, and the result says **Partial**. Search fewer tables, or use more exact words.

## Health shows "not measured"

The server counts statistics only for a range of tables and indexes. The line at the top of Health names the startup parameters to raise. See [Read the measurements](measurements.md).

## A finding looks wrong

Findings are advice. Read the advice, and for a finding about use, how long the app measured. See [Health](health.md). If a rule is wrong for your schema, open an issue on the GitHub page of the project.

## The assistant cannot connect

- Check that **Run the MCP server** is on in **Settings**, and that the status bar says `MCP on`.
- Check the address. It is port 7431 unless that port was taken when the server started.
- Copy the line again after **New token**: the old token no longer works.

See [AI assistants](assistants.md).
