---
title: Open a schema
summary: Start a project from a .df file, from a database, or from a project file you made earlier, and bring in a newer file.
order: 4
---

Here you start a project, open one again, or bring a newer `.df` file into it. A project is one file that ends in `.oxs`. It holds your versions and your working copy. See [Project files](files.md).

## From a .df file

1. On the start screen, choose **New from .df**, or press `Ctrl+N`.
2. Pick the file.

The app makes the project next to the file, with the same name and the ending `.oxs`. If that file is already there, the app asks. **Open and load** opens the project and puts the new file in its working copy, so you see what changed. **Only open** leaves the working copy as it is.

The app keeps the code page that the file names, so a file that you export later has the same code page. A file that names none is read as UTF-8 or, when it is not UTF-8, as 1252, and the app says so. A delta never changes the code page of the project. When an import brings a character that the code page of the project lacks, such as the euro sign in `ISO8859-1`, the import works and the app names the first such character, where it is and the code page.

You can also drop a `.df` file on the start screen, or start the app with the file: `oxabl-schema schema.df`.

## From a database

1. [Connect to the database](database.md). The start screen has **Connect**.
2. Choose **New from database**. Without a connection, this opens the connection dialog first.
3. Choose where to save the project.

The app reads the schema through the connection. It changes nothing in the database.

## From a project file

Choose **Open** (`Ctrl+O`) and pick a `.oxs` file, or pick one of the **Recent** projects on the start screen. You can also drop the file on the window.

Only one window can have a project open. Another window, or a command in a terminal, that opens the same file is told that the project is open in another window.

## Bring in a newer file

With a project open, drop a `.df` file on the window, or choose **New project from a .df file** in the command palette. The file goes into the working copy:

- A whole schema replaces the working copy. When it would remove a table, a sequence, or a field or an index of a table that both have, the app names them and asks. **Add** removes no object that the file does not name: the objects of the file go beside the others, and a table that both have keeps the fields, indexes and triggers that the file does not name (what the file names wins, and a primary index that it names is the only one). When a new field has the position or the order of a field that stays, it gets the next free number. **Replace** makes the working copy equal to the file. A file with only `ADD` statements for one table is such a file, so the question protects the other tables.
- A file that holds only changes is applied over the working copy. That is a file with `UPDATE`, `DROP` or `RENAME` statements, or with `ADD FIELD` for a table that it does not define.

Nothing is lost: `Ctrl+Z` brings the old working copy back. See [Edit](edit.md).

## What the app does not keep

The app does not keep the `CAN-` attributes, `LABEL-SA` and `VALMSG-SA` of a table, or the `BUFFER-POOL` of an index. When a file or a database has them, the app says which, in the window, on the error stream of the command line and in the answer to an assistant, and an export leaves them out. A migration does not touch them in the database, but a table that it drops and adds again comes back without them.

## Export a .df file

Open **Versions**, pick a version and choose **Export .df**. The app writes the file in the code page that the schema came with. See [Versions and tags](versions.md).

An export never replaces a project: the app refuses a name that ends in `.oxs` and any file that is a project, also through a link. The app reads only plain files, so a version from a file cannot name a pipe or a device. An export over a file that is there keeps its permissions (on Windows, only the read-only flag; the new file takes the access of its folder).

## Export a report

A report is the whole schema as one web page that you can read, print or send to someone who does not use the app. Choose **Export** in the title bar, then **Report of the schema…**, or **Report with the findings…** to add the [findings](health.md). The same two choices are in the command palette. Pick where to save the file.

The page holds a table of contents, then each table with its fields, its indexes and the tables that likely join it. It has no script and loads nothing from the network, so it opens offline and nothing in it can run. It follows the light or dark setting of the browser and prints cleanly. Every name, label and description from the schema is shown as plain text, also when it holds markup.

A report holds up to 5,000 tables. For more, the app says so and writes nothing. Like an export of a `.df` file, a report never replaces a project: the app refuses a name that ends in `.oxs` and any file that is a project.

## Close a project

Choose **Close project** in the command palette. The app saves the working copy first. When it cannot, it asks before it closes without it.
