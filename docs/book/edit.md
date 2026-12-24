---
title: Edit
summary: Add, change, rename and remove tables, fields, indexes and sequences, with undo and redo.
order: 5
---

Edits change the working copy. The newest version stays as it is until you [commit](versions.md).

The app saves your working copy in the project file soon after each edit and when you close it. You can quit at any time.

## Change a field

1. Open the table and its **Fields** tab.
2. Click a cell, or move to it with the arrow keys and press `Enter`.
3. Type the new value and press `Enter`. Press `Tab` to move to the next cell.
4. Press `Esc` to cancel the cell.

The data type comes from a list. Less used attributes, such as validation, are in the right panel.

## Add and remove

Use the command palette (`Ctrl+K`):

- Add or remove a field, an index, a table or a sequence.
- Rename any of them.

To add a table in one step, paste its `.df` text in the **Text** tab.

A removed table or field is gone from the working copy. Undo brings it back.

## Edit an index

Open the **Indexes** tab. For each index you can:

- Change which fields it has and in which order.
- Set each field to ascending or descending.
- Make it unique, make it a word index, or make it inactive.
- Make it the primary index.

## Undo and redo

`Ctrl+Z` undoes the last edit. Redo is in the command palette, with its shortcut. A group of edits that you make in one step, such as a fix from [Health](health.md), is one undo step.

The app keeps up to 1,000 steps.

## Discard

**Discard changes** makes the working copy equal to the newest version again. All edits since that version are dropped. It is one step, so `Ctrl+Z` brings them back.

## Check before you commit

Open **Changes** to see exactly what you changed. See [Compare](compare.md).
