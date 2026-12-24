---
title: Troubleshooting
summary: What to check when a project will not open, a connection fails, a migration is refused or a result looks wrong.
order: 25
---

Here you find what to check when something does not work.

## A project will not open

- **The project is open in another window.** Close it there, or stop the `oxabl-schema serve` that has it, then open it again.
- **The file is damaged.** The message says where. Open a backup copy. The versions before the damage may still be fine.
- **The file cannot be written.** Check the folder and your permissions. The app needs to write to open a project.

## A `.df` file shows odd characters

The file names its code page in its last lines. If that is wrong or missing, text with accents can look wrong. Fix the end of the file, or dump it again from the Data Dictionary with the right code page.

## The connection fails

- Read the message under **Test** in the connection dialog. It names what failed.
- Check the **OpenEdge folder**, and that the database is up.
- For a server, check the host and the port.
- For a container, check its name, and that the database path is the path inside the container.
- The message of a failed connection never shows a password. If the database needs one, check the variable that you named under **Password from variable**.

Try the command of the connection in a terminal. If it does not work there, it will not work in the app.

## Apply is refused

- The connection is read-only. Change it to **Develop** in **Settings**.
- The name that you typed is not the name of the connection.
- The database is not where the migration starts. The message lists the first differences. Compare with **Database** on the Changes screen, then plan from the database as it is.
- The database is already at that version.
- A run stopped in a version. Apply that version, or a later one, to finish it.
- A version in between has no saved migration, and its plan may lose data. Save a migration for that version first.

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
