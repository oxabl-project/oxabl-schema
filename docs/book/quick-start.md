---
title: Quick start
summary: Open a schema from a .df file, change a field, and keep your first version in five minutes.
order: 3
---

Here you make a project from a `.df` file, change a field and keep the change as a version. You need a `.df` file: dump one from your database with the Data Dictionary, or take a copy that your team keeps.

![The start screen](images/start-light.png)

## 1. Make a project

1. Start oxabl schema.
2. Choose **New from .df** (`Ctrl+N`) and pick your file. You can also drop the file on the window.

The app makes the project next to your file, with the same name and the ending `.oxs`, and opens it. The tables are in the list on the left. The schema of the file is the first version.

## 2. Look around

- Type in the filter box above the list to narrow it.
- Press `Ctrl+K` to find any table, field, index or sequence by its name, label or description.
- Click a table to see its fields, indexes, triggers and `.df` text.

See [Browse and search](browse.md).

## 3. Change something

1. Click a table, then double-click the **Label** cell of a field.
2. Type a new label.
3. Press `Enter`.

The change is in your working copy. The title bar now counts one change. Press `Ctrl+Z` to undo it and `Ctrl+Shift+Z` to redo it. See [Edit](edit.md).

## 4. Keep a version

1. Choose **Commit** in the title bar, or press `Ctrl+S`.
2. Write a short message. Add a tag if you want one, such as `v2`.
3. Choose **Commit**.

A note names the new version. It is saved in the project file. See [Versions and tags](versions.md).

## 5. See what changed

Open **Changes** (`Ctrl+2`) to see what differs between the working copy and the newest version. Pick other sides at the top to compare any two versions. See [Compare](compare.md).

## Next

- Plan the change of a database: [Migrations](migrations.md).
- Read a live database: [Database connection](database.md).
- Let an assistant help: [AI assistants](assistants.md).
- Press `F1` on any screen to open its page of this guide beside it.
