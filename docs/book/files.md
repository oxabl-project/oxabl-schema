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

- The file is written so that a crash or a power loss does not lose a committed version. When a write was cut short, the app drops that last partial write the next time it opens the file and keeps every version before it.
- If the app finds damage in the middle of the file, it tells you at which byte and does not show a wrong schema.
- Back it up like any other file. It is fine to keep it in a Git repository, but only one person can have it open at a time and a merge of two copies is not possible.
- One window at a time can open a project. A second one is told: The project is open in another window.

## Share a schema

- To give a `.df` file, [export](open-a-schema.md) a version.
- To give a migration, [export](migrations.md) it to a folder.
- To give the project, send the `.oxs` file.
