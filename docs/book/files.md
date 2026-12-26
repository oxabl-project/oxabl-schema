---
title: Project files
summary: What a .oxs project file holds, how to keep it safe, and how to share a schema with people who do not use the app.
order: 24
---

Here you learn what a project file holds, how to keep it safe and how to share a schema. A project is one file that ends in `.oxs`.

## What is in it

- Every version of the schema, with its message, author, time and tags.
- Your working copy.
- The migrations and scripts that you saved.
- The measurements that the app took.
- A record of each migration that the app applied to a database, and where a stopped one stands.

A version stores only what changed since the one before. An object that did not change is stored once, so a project with hundreds of versions stays small.

## Keep it safe

- The file is written so that a crash or a power loss does not lose a committed version.
- When a file is damaged or lost its end, the app opens it with every whole version before the damage and says how many there are. It first copies the file as it was beside the project, under a name that ends in `.cut-at-` and a number. If versions are missing, open a backup. A command on the command line that only reads leaves a damaged file as it is, and stops; see [A damaged project](command-line.md#a-damaged-project). An assistant that opens a damaged project gets the same message, and the window shows it.
- A full disk or a failed write does not harm the file. The app tries again; see [When a save fails](files.md#when-a-save-fails).
- Back it up like any other file. It is fine to keep it in a Git repository, but only one person can have it open at a time and a merge of two copies is not possible.
- One window at a time can open a project. A second one is told: The project is open in another window. A backup or a copy program can still read the file while it is open.

## When a save fails

The app saves your working copy two seconds after each change. When the disk is full, a network drive is gone or the file cannot be written, the save fails and nothing in the file is harmed.

- A red line under the title bar says so and stays until a save works. The app tries again every two seconds, so freeing space or bringing the drive back is enough.
- To keep your changes another way, choose **Export .df** on that line to write the working copy as a `.df` file.
- **Close project**, opening another project and starting a new one ask first. Choose to leave and the app goes on without the changes that were not saved. An assistant that closes or opens a project is refused each time: only you can give the changes up.
- Quitting or closing the window asks first too. The app saves before it quits, and asks when that save fails. It asks as well while an apply runs, also one that an assistant started.

## Share a schema

- To give a `.df` file, [export](open-a-schema.md) a version.
- To give a migration, [export](migrations.md) it to a folder.
- To give the project, send the `.oxs` file.
