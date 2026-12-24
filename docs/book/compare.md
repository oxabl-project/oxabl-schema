---
title: Compare
summary: See what differs between two versions, a file, the working copy or a database, and tell the app about renames.
order: 7
---

Open **Changes** to compare the working copy with the newest version. Open **Versions** to pick any other pair.

## What you can compare

Each side can be:

- The working copy.
- The newest version.
- Any earlier version, or a tag.
- A `.df` file.
- The schema of the connected database.
- An empty database.

## Read the result

The list shows each table and sequence that was added, removed, renamed or changed. Open one to see its fields and indexes, and each attribute that changed, with the old value and the new value.

For a changed table you can also see the old and the new `.df` text side by side.

A change of storage only, such as the area of a table, is marked as physical.

## Renames

A `.df` comparison cannot tell a rename from a drop and an add. A drop loses the data, so the difference matters.

The app suggests a rename when a removed object and an added object are almost the same. You decide. It never applies a rename by itself.

1. Open the suggestion.
2. Accept it to treat the pair as a rename.
3. The comparison and any [migration](migrations.md) then use it.

A rename that names an object that is not there is listed as a problem.

## Compare with the database

Pick **Database** as one side to find out how a database differs from a version. This is how you check that a database is what you think it is before you [apply a migration](migrations.md).

You need a [connection](database.md) for it.
