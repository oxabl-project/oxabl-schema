---
title: Browse and search
summary: Find tables, fields, indexes and sequences, read their details, and jump between the tables you use most.
order: 5
---

Here you find your way around a schema: the table list, the tabs of a table, the details panel and the command palette.

![The command palette, finding the tables and fields named cust](images/palette-light.png)

## The Schema screen

Open **Schema** in the rail on the left, or press `Ctrl+1`.

- The list on the left shows the tables and the sequences. Type in **Filter** above it, or press `Ctrl+F`, to narrow it by name or label.
- A letter in a box marks a table that differs from the newest version: **A** added, **M** changed, **R** renamed, **D** removed. A dot with a number counts its findings in [Health](health.md).
- The centre shows the table you picked, in five tabs: **Fields**, **Indexes**, **Triggers**, **Text** and **History**. **History** lists the versions that changed the table; see [Compare](compare.md#history-of-one-object).
- **Details** on the right shows the less used attributes of the selected row, such as the description, the help, the validation and the area.

Move in the list with the arrow keys, `Home` and `End`. `Enter` opens the table.

In a narrow window, the list and the details open on top of the table instead. `Ctrl+B` shows or hides the list, and `Ctrl+I` the details. `Esc` closes them.

## Find anything

Press `Ctrl+K`, or click **Find** in the title bar. Type part of a name, a label or a description. The palette lists tables, fields, indexes and sequences, best match first. Press `Enter` to go to the one you picked.

A few letters of a name, in order, are enough: `cstord` finds `cust-order`. A match on the name ranks above a match on a label or a description.

Before you type, the palette lists the last tables you opened, up to eight.

The same box runs actions. Every action of the app is in it, with its shortcut.

## Read a table as text

Open the **Text** tab to see the table as `.df` text, as a file holds it. You can select and copy it. You can edit it there too; see [Edit](edit.md).

**More** above the table copies it to the clipboard:

- **Copy as .df**: the `.df` text of the table.
- **Copy as temp-table**: an ABL `DEFINE TEMP-TABLE` with the same fields and indexes.
- **Copy as JSON**: the table, its fields and its indexes as JSON.

## Likely joins

The schema stores no relations, so the app guesses which tables join from the field names. A field with the name of the unique index of another table is a likely join, as the `OF` phrase of ABL assumes. Each guess has a confidence from 0 to 1000. It is a hint, not a fact. See [Diagram](diagram.md).
