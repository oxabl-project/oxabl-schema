---
title: Browse and search
summary: See the schema at a glance, find tables, fields, indexes and sequences, read their details, and jump between joined tables.
order: 5
---

Here you find your way around a schema: the table list, the tabs of a table, the details panel and the command palette.

![The command palette, finding the tables and fields named cust](images/palette-light.png)

## The Schema screen

Open **Schema** in the rail on the left, or press `Ctrl+1`.

Before you pick a table, the centre shows an overview of the schema:

- its size: tables, fields, indexes and sequences;
- the next step, when there is one: changes to review and commit, or a first version to keep;
- the main findings, the last versions and the largest tables. Click one to open it.

**Overview**, the house above the list, brings the overview back.

- The list on the left shows the tables and the sequences. Type in **Filter** above it, or press `Ctrl+F`, to narrow it by name or label.
- A letter in a box marks a table that differs from the newest version: **A** added, **M** changed, **R** renamed, **D** removed. A dot with a number counts its findings in [Health](health.md).
- The centre shows the table you picked, in five tabs: **Fields**, **Indexes**, **Triggers**, **Text** and **History**. **History** lists the versions that changed the table; see [Compare](compare.md#history-of-one-object).
- **Details** on the right shows the less used attributes of the selected row, such as the description, the help, the validation and the area.

Move in the list with the arrow keys, `Home` and `End`. `Enter` opens the table.

### Pin a table

Choose **More** above the table, then **Pin table**, or press `Ctrl+Shift+P`. Pinned tables come first in the list, with a pin on each and a thin line under the last one. The same choice, now **Unpin table**, takes the pin away. A pin is a note for you: it changes nothing in the schema. The app keeps your pins for each project in its settings, not in the project file, so a colleague who opens the same file does not see them. See [Settings](settings.md#where-things-are-kept).

In a narrow window, the list and the details open on top of the table instead. `Ctrl+B` shows or hides the list, and `Ctrl+I` the details. `Esc` closes them. **Add index**, **Rename**, **Remove** and **Details** move into **More** above the table.

## Go back and forward

**Joins**, above the tabs of a table, lists the tables that likely join it. Click one to open it. Its tooltip names the fields of the join. See [Likely joins](browse.md#likely-joins).

Once you have opened a second table, arrows beside its name go back to the table before, and forward again, like a web browser. Press `Alt+Left` and `Alt+Right` for the same.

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
- **Copy a FIND**: an ABL `FIND` of one row by the unique key of the table.
- **Copy a FOR EACH**: an ABL `FOR EACH` of the table, with a `WHERE` on the first field of an index that is not unique.

Each snippet puts a value of the right type, such as `0` or `""`, where your value goes.

## Likely joins

The schema stores no relations, so the app guesses which tables join from the field names. A field with the name of the unique index of another table is a likely join, as the `OF` phrase of ABL assumes. Each guess has a confidence from 0 to 1000. It is a hint, not a fact. See [Diagram](diagram.md).
