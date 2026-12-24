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

The columns are Name, Type, Format, Label, Initial, Mandatory and Extent. The data type comes from a list. A new type keeps the other attributes of the field that fit it; a format or an initial value that does not fit becomes the default of the type. Type values as you want to see them, without quotes: `x(8)`, not `"x(8)"`. Mandatory is a yes or no cell: press `Space` to switch it. The other attributes, such as the description, the help text and the validation, are in the details panel on the right. Open it with `Ctrl+I`.

## Add, rename and remove

Use the buttons above the table, or the command palette (`Ctrl+K`):

- **Add field** and **Add index** for the table that is open.
- **Add table** and **Add sequence** above the list on the left.
- **Rename** and **Remove** for what is selected.

To add or change a whole table in one step, use the **Text** tab. Change the `.df` text and choose **Apply**. **Revert** drops what you typed.

A removed table or field is gone from the working copy. Undo brings it back.

## Edit an index

Open the **Indexes** tab. For each index you can:

- Add a field, remove it, or move it up or down to change the order.
- Set each field to ascending or descending.
- Switch **Primary**, **Unique**, **Word** and **Inactive**.

## Undo and redo

`Ctrl+Z` undoes the last edit. `Ctrl+Shift+Z` or `Ctrl+Y` redoes it. The title bar has buttons for both. A group of edits that you make in one step, such as a fix from [Health](health.md), is one undo step.

The app keeps up to 1,000 steps.

## Check before you commit

Open **Changes** to see exactly what you changed. See [Compare](compare.md).
