---
title: Quick start
summary: Open a schema from a .df file, change a field, and keep your first version in five minutes.
order: 2
---

You need a `.df` file. Dump one from your database with the Data Dictionary, or use a copy that your team keeps.

## 1. Make a project

1. Start oxabl schema.
2. Choose **New from .df** and pick your file.

You can also drop a `.df` or `.oxs` file on the window.

The app saves the project next to your file, with the same name and the ending `.oxs`. It shows the tables on the left. The first version is already in the project.

## 2. Look around

- Type in the filter box to narrow the table list.
- Press `Ctrl+K` to find any table, field, index or sequence by name, label or description.
- Click a table to see its fields, indexes and triggers.

See [Browse and search](browse.md).

## 3. Change something

1. Open a table and click the **Label** cell of a field.
2. Type a new label.
3. Press `Enter` to accept it.

The change is in your working copy. Press `Ctrl+Z` to undo it. See [Edit](edit.md).

## 4. Keep a version

1. Choose **Commit** in the title bar. It is off until you have changed something.
2. Write a short message. Add a tag if you want one, such as `release-12`.
3. Confirm.

The version is saved in the project file. See [Versions and tags](versions.md).

## 5. See what changed

Open **Changes** to see the difference between your working copy and the newest version. Open **Versions** to compare any two. See [Compare](compare.md).

## Next

- Plan a database change: [Migrations](migrations.md).
- Read from a live database: [Database connection](database.md).
- Let an assistant help: [AI assistants](assistants.md).
