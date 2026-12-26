---
title: Data
summary: Scroll through the rows of a table in the order of an index, copy them, and search the data of the connected database.
order: 11
---

Here you read the rows of the connected database and search them. Open **Data** in the rail, or press `Ctrl+5`. You need a [connection](database.md). Without one, the screen says why and offers **Connect…**, **Retry** or **Reconnect**. Reading never locks a row and never changes one.

![The Data screen](images/data-light.png)

## Read a table

1. Pick a table in **Table**. Type to narrow the list.
2. Pick the order in **Order by**: the primary index, or any other index that is not a word index. When a filter makes the database read by another index, the first choice says so, such as **Read by Name**.
3. Choose **Columns** to pick the fields to show. At least one stays.

Scroll, or use the arrow keys, `Page Up`, `Page Down`, `Home` and `End`. The app reads the rows a page at a time as you go, so a place far into a big table is as quick as the start. A table with no unique index works too.

- `Enter` shows the whole row beside the grid, with every field. `Esc` closes it.
- `Ctrl+C` copies the cell, and `Ctrl+Shift+C` copies the row, with tabs between the values. The buttons at the bottom do the same.

## Filter the rows

Choose **Filter the rows** to keep only the rows that match. Each condition has a field, a comparison and a value: `=`, `begins`, `contains`, `>`, `<` or `is unknown`. Choose **Add a condition** for more, up to eight; a row must match every one. **Apply** runs the filter and **Clear** removes it. When no row matches, the grid says "No row matches the filter."

`Ctrl+Shift+F` adds a condition from the cell under the cursor: the field equals its value.

Type values as the grid shows them, such as `2024-03-01`, `1.50` or `yes`. When an index leads with the field of a condition, it answers that condition. The app reads the rows one by one for every condition that no index answers, and says so at the bottom of the grid. It stops after 100,000 rows or 10 seconds, and the page says **Partial**; **Next** goes on.

### Save a filter

Next to **Apply** you find the saved filters of the table.

- **Save…** names the conditions that you see and keeps them for this table. A name can have 64 characters. A name that you used before is replaced.
- **Saved filters** lists them. Pick one to fill in its conditions and apply it.
- **Rename…** and **Remove** work on the filter that you picked.

A project keeps up to 32 saved filters, and the dialog says so when there are too many. The app keeps them in its settings, for the project, and not in the project file. See [Settings](settings.md#where-things-are-kept).

## How values look

- An unknown value shows as `?` in italics. An empty text is empty.
- Dates show as `2024-12-31`, and numbers use a point for decimals, whatever the language of your computer.
- An array field shows as `name[1]`, `name[2]` and so on.
- A large object shows its size.
- A `RAW` field shows as hex, cut short.
- A text of more than 1,000 characters is cut.

## Search the data

1. Type your words in **Search the data**.
2. Choose **This table** or **All tables**.
3. Choose **Search**, or press `Enter`.

The hits are grouped by table. Each hit shows the key of its row, the field and the text, with the words marked. Pick a hit and press `Enter`, or click it, to open the table at that row with the cursor on the field.

- A table with a word index on a field is searched through that index, which is quick.
- Any other table has its text fields read up to a limit of rows and of time.

The summary says how many hits there are, how long it took and how many tables had no word index. If a limit ended the search, it says **Partial**: narrow the tables or the words and search again. **Stop** ends a search that runs.

Your words are searched as text. They are never run as part of a query.
