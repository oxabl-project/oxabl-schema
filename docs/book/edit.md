---
title: Edit
summary: Add, change, rename and remove tables, fields, indexes and sequences, paste fields from a spreadsheet, with undo and redo.
order: 6
---

Here you change the schema. Edits change the working copy. The newest version stays as it is until you [commit](versions.md).

The app saves the working copy in the project file two seconds after an edit, and at once when you close the project or the window. You can quit at any time.

![Editing a label in the field grid](images/edit-light.png)

## Change a field

1. Open the table and its **Fields** tab.
2. Double-click a cell, or move to it with the arrow keys and press `Enter` or `F2`. Typing a letter also starts the edit.
3. Type the new value and press `Enter`. `Tab` accepts it and edits the next cell.
4. `Esc` cancels the cell.

The columns are Name, Type, Format, Label, Initial, Mandatory and Extent.

- Type values as you want to see them, without quotes: `x(8)`, not `"x(8)"`.
- **Type** opens a list. Pick a type with the arrow keys and `Enter`, or click it. A new type keeps the other attributes that fit it. A format or an initial value that does not fit becomes the default of the new type.
- **Mandatory** is a yes or no cell. Press `Space` to switch it.

The other attributes are in **Details** on the right: the description, the help, the column label, the validation, the order, the area and more. Change one and press `Enter`, or click away. `Ctrl+I` shows or hides the panel.

## Add, rename and remove

- **Add table** and **Add sequence** are above the list on the left.
- **Add field** and **Add index** are above the table. A new field starts with its name in edit.
- The pencil and the bin above the table name the table that they rename or remove. `Delete` removes the field, the index or the table that has the focus, and does nothing when none has.
- `Ctrl+D`, or **More**, then **Duplicate table**, copies the open table as `name-copy`, with its fields and indexes.

Every action is also in the command palette (`Ctrl+K`), with its shortcut. See [Keyboard shortcuts](shortcuts.md).

A removed table or field is gone from the working copy. `Ctrl+Z` brings it back.

## Change several fields at once

Choose fields with `Shift+Up` and `Shift+Down`, or with `Ctrl+Space` on each one. `Ctrl+A` chooses every field.

- Edit a cell of a chosen field, other than its name, and the same value goes to every chosen field, in one undo step.
- `Alt+Up` and `Alt+Down` move the chosen fields up or down in the order of the table. **More** has **Move fields up** and **Move fields down** too.
- `Ctrl+C`, or **More**, then **Copy fields**, copies them as rows of a spreadsheet. Paste them into another table.

## Paste fields from a spreadsheet

You can add many fields at once from a spreadsheet or a text file with tabs.

1. Make one row per field. The columns are the name, the type, the format and the label. Only the name is needed; the type is `character` when you leave it out.
2. Copy the rows.
3. Open the table and press `Ctrl+V` in the field grid, or choose **More**, then **Paste fields**.

You can paste up to 500 fields at a time. If a row is not a field, the app names the row and adds nothing.

## Edit the text of a table

Open the **Text** tab to change the `.df` text of the table in one go. Choose **Apply** to use it, or **Revert** to drop what you typed. When the app refuses the text, it stays, and still counts as not applied. The text stays for its table while you look at other tables, for up to 256 tables; after that, the app lets go of the text for the next one and says so. **Close project**, opening another project and quitting ask before they drop text that you did not apply.

When the table changed after you typed, whoever changed it (an assistant, an import, an undo, or you on another tab), the Text tab shows a mark, and **Apply** asks: **Cancel** keeps your text, **Replace** applies it and undoes that change. When the table is removed or has another name, the app lets go of your text for it and says so.

## Edit an index

Open the **Indexes** tab. For each index you can:

- Switch **Primary**, **Unique**, **Word** and **Inactive**.
- Add a field, remove it, or move it up or down to change the order.
- Set each field to **Ascending** or **Descending**.

Each change is one undo step. To choose the indexes a table needs, see [Choose indexes](indexes.md).

## Undo and redo

`Ctrl+Z` undoes the last edit. `Ctrl+Shift+Z` or `Ctrl+Y` redoes it. The title bar has buttons for both. A group of edits that you make in one step, such as pasted fields or a fix from [Health](health.md), is one undo step.

The app keeps up to 1,000 steps while the project is open.

## Check before you commit

Open **Changes** to see exactly what you changed, and to discard one change. See [Compare](compare.md).
