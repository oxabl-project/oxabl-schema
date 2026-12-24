---
title: Open a schema
summary: Start a project from a .df file, from a database, or from a project file you made earlier.
order: 3
---

A project is one file that ends in `.oxs`. It holds your versions and your working copy. See [Project files](files.md).

## From a .df file

1. On the start screen, choose **New from .df**.
2. Pick the file.

The app saves the project next to the file, with the same name and the ending `.oxs`.

The app reads the code page that the file names and keeps it, so a file that you export later has the same code page.

You can also drop a `.df` file on the window.

## From a database

1. Save a [database connection](database.md) and connect.
2. On the start screen, choose **New from database**.
3. Choose where to save the project.

The app reads the schema through the connection. It changes nothing in the database.

## From a project file

Choose **Open** and pick a `.oxs` file, or pick one of the **Recent** projects. You can also drop the file on the window.

Only one window can have a project open at a time. A second one that opens the same file is told that the project is open in another window.

## Bring in a newer file

In an open project you can replace the working copy with a `.df` file. Drop the file on the window, or choose **New project from a .df file** in the command palette.

A file that holds only changes is applied over the working copy instead. That is a file with `UPDATE`, `DROP` or `RENAME` statements, or with `ADD FIELD` for a table that it does not define.

Nothing is lost: undo brings the old working copy back. See [Edit](edit.md).

## Export

Choose **Export .df file** and pick any version, the working copy or the connected database. The app writes the file in the code page that the schema came with.
