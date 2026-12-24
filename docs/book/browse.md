---
title: Browse and search
summary: Find tables, fields, indexes and sequences, and read their details.
order: 4
---

## The schema screen

Open **Schema** in the rail on the left.

- The left list shows tables and sequences. Type in the filter box to narrow it.
- A mark on a table means that its working copy differs from the newest version. A dot means that [Health](health.md) has a finding for it.
- The centre shows the table you picked, in four tabs: **Fields**, **Indexes**, **Triggers** and **Text**.
- The panel on the right shows the less used attributes of the selected row.

**Text** shows the table as `.df` text, as it is written in a file.

In a narrow window the side panels open on top of the centre instead.

## Find anything

Press `Ctrl+K`. Type part of a name, a label or a description. The list shows tables, fields, indexes and sequences, best match first, with the matching letters marked. Press `Enter` to go to the one you picked.

The same box runs commands. Every action in the app is in it, with its shortcut.

Typing a few letters in order is enough. `cstord` finds `cust-order`.

## Likely relations

The app guesses which tables join, from the field names. A field that has the name of the unique index of another table is a likely join. The guess has a confidence between 0 and 1000. It is a hint, not a fact: the schema does not store relations. See [Diagram](diagram.md).

## Read a table's `.df` text

Open the **Text** tab. You can select and copy the text. You can also edit it there. See [Edit](edit.md).
