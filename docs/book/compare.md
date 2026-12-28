---
title: Compare
summary: See what differs between two versions, a file, the working copy or a database, tell the app about renames, discard a change and follow one object.
order: 8
---

Here you see what changed between two schemas, decide which changes are renames, put back what you did not mean to change, and share the changes for a review. Open **Changes** in the rail, or press `Ctrl+2`. It starts with the newest version against the working copy.

![The Changes screen](images/changes-light.png)

## Pick the two sides

**From** and **To** at the top can each be:

- The working copy.
- The newest version, one of the 30 newest versions, or a tag.
- The schema of the connected database.
- An empty database.
- A `.df` file.

A file that holds [attributes the app does not keep](open-a-schema.md#what-the-app-does-not-keep) says so above the list, and a difference in those is not shown. A change of an attribute that [a database does not store](compare.md#what-a-database-stores) is not a difference either. The app names them above the list, so that you know why a changed table has no change to show. The swap button between them switches the sides. The comparison runs again on its own when the project changes.

## Read the result

The tree lists each table and sequence that was added, removed, renamed or changed, with its fields and indexes below it. A letter in a box marks each one: **A** added, **M** changed, **R** renamed, **D** removed. A change of storage only, such as the area of a table, is marked `storage`.

- Type in **Filter changes** to keep only the objects whose name holds the text.
- `F8` and `Shift+F8` go to the next and the previous change, from any screen.

Pick an object to read it:

- **Fields** lists each attribute that changed, with the value before and after. A value that is not set shows as `none`.
- **Text** shows the old and the new `.df` text. Choose **Side by side** or **Unified**.
- **History** lists every version that changed this object. See [History of one object](compare.md#history-of-one-object).

## Renames

A `.df` file cannot tell a rename from a drop and an add. A drop loses the data, so the difference matters.

When a removed object and an added object are almost the same, the app asks, for example "Same table? State → Province".

- Choose **Yes, renamed** to treat the pair as a rename. It moves to **Renames**.
- Choose **No** to keep them as a drop and an add.
- **Not a rename** on an accepted rename undoes your answer.

The comparison and any [migration](migrations.md) use your answers. The app never decides a rename on its own.

## Discard a change

When **To** is the working copy, **Discard** puts back the object as the newest version has it, in one undo step.

- On a field or an index, only that field or index goes back. The other changes of its table stay.
- On a table or a sequence, the whole object goes back.

The app refuses a discard that would leave an index with a field that is not there. Discard the index first.

## Share the changes

- **Copy for review** puts the changes on the clipboard as Markdown, ready for a pull request or a chat.
- **Copy the .df delta** puts the change as a `.df` file on the clipboard, in an order that loads, with your renames.
- **Save for review** writes `changes.md` and a page `changes.html` beside it. The page has no script and follows the light or dark theme of the reader.

## Plan a migration

Choose **Plan migration** to open the [migration](migrations.md) between the same two sides, with your renames.

## Compare with the database

Pick **Database** as one side to see how a database differs from a version. This is how you check that a database is what you think it is before you apply a migration. You need a [connection](database.md). When the comparison fails, the list says why; **Retry** compares again.

## History of one object

The **History** tab lists the versions that changed the object you picked, newest first. Each entry has the version, the time, the message, the author and each attribute that changed. Choose **Older versions** to read further back.

A table or a field that a saved migration renamed is followed under its old name. A rename that no migration saved ends the history there, and the object shows as added.

## What a database stores

OpenEdge changes a schema a little when it loads it. After one load and one dump the text stays the same. The app compares two schemas as a database stores them, so a `.df` file and a database that was made from it have no difference:

- **Values that the file leaves out** are those that OpenEdge fills in: the `FORMAT`, `INITIAL` and `MAX-WIDTH` of the data type, `LOB-BYTES` of a large object, the area `Schema Area`, and the `POSITION` of a field.
- **Attributes that an object cannot have** are dropped: `DECIMALS` on a field that is not a decimal, `LENGTH` on a field that is not a character, and `LOB-AREA` and `LOB-SIZE` on a field that is no `BLOB` or `CLOB`. A database does not store `CATEGORY`, `CAN-READ` and `CAN-WRITE` on any object.
- **`LOB-BYTES` on a field that is no large object** sets its `MAX-WIDTH`. The finding `FD014` on the [Health](health.md) screen names such fields.
- **Empty texts** such as `HELP ""` and `DESCRIPTION ""` are no text. An empty `LABEL` or `COLUMN-LABEL` is kept. `LABEL ?` is no label.
- **An empty `INITIAL`** is `0` for a number, `no` for a logical and `?` for a date.
