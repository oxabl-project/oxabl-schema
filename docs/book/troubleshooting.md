---
title: Troubleshooting
summary: What to check when a project will not open, a connection fails, a migration is refused or a result looks wrong.
order: 19
---

## A project will not open

- **The project is open in another window.** Close it there, then open it again.
- **The file is damaged.** The message says where. Open a backup copy. Versions before the damage may still be fine.
- **The file cannot be written.** Check the folder and your permissions. The app needs to write to open a project.

## A `.df` file shows odd characters

The file has a code page in its last lines. If it is wrong or missing, text with accents can look wrong. Fix the trailer of the file, or re-export it from the Data Dictionary with the right code page.

## The connection fails

- Check that the path of the OpenEdge installation is right.
- Check that the database is up and that the host and port are right.
- In a container, check that the shared folder is the same folder on both sides, and that both paths are right.
- The message of a failed connection never shows a password. If the database needs one, check the environment variable that you named.

Try the command of the connection in a terminal. If it does not work there, it will not work in the app.

## Apply is refused

- The connection is read-only. Change it to **Develop**.
- The name that you typed is not the one that the app asked for.
- The database schema differs from the one the migration starts from. The message lists the differences. See [Migrations](migrations.md).

## A search of the data stops early

A limit ended it. The result says so. Search fewer tables or use more exact words.

## A finding looks wrong

Findings are advice. Read the advice and the window of a measured one. See [Health](health.md). If a rule is wrong for your schema, tell us in the issue tracker of the project.

## The assistant cannot connect

Check the address and the token in **Settings**. The address changes when the app starts, unless you fixed the port. See [AI assistants](assistants.md).
