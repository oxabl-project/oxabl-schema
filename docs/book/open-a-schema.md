---
title: Open a schema
summary: Start a project from a .df file, from a database, or from a project file you made earlier, and bring in a newer file.
order: 4
---

Here you start a project, open one again, or bring a newer `.df` file into it. A project is one file that ends in `.oxs`. It holds your versions and your working copy. See [Project files](files.md).

## From a .df file

1. On the start screen, choose **New from .df**, or press `Ctrl+N`.
2. Pick the file.

The app makes the project next to the file, with the same name and the ending `.oxs`. If that file is already there, the app says so: open it with **Open** instead.

The app keeps the code page that the file names, so a file that you export later has the same code page.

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

- A whole schema replaces the working copy.
- A file that holds only changes is applied over the working copy. That is a file with `UPDATE`, `DROP` or `RENAME` statements, or with `ADD FIELD` for a table that it does not define.

Nothing is lost: `Ctrl+Z` brings the old working copy back. See [Edit](edit.md).

## Export a .df file

Open **Versions**, pick a version and choose **Export .df**. The app writes the file in the code page that the schema came with. See [Versions and tags](versions.md).

An export never replaces a project: the app refuses a name that ends in `.oxs` and any file that is a project, also through a link. The app reads only plain files, so a version from a file cannot name a pipe or a device.

## Close a project

Choose **Close project** in the command palette. The app saves the working copy first.
