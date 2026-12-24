---
title: Data
summary: Page through the rows of a table, in the order of an index, and search the data of the connected database.
order: 10
---

Open **Data** to read the rows of the connected database. You need a [connection](database.md). Reading never locks a row.

## Page through a table

1. Pick a table.
2. Pick the fields to show. Without a pick, you see every field.
3. Pick an index to set the order. Without a pick, the primary index sets it.
4. Use **Next** and **Previous**.

A page has at most 500 rows. The pages follow the index from where you are, so a page far into a big table is as fast as the first. A table with no unique index works too.

How values look:

- An unknown value shows as `?`.
- Dates show as `2024-12-31` and numbers use a point for decimals, whatever the language of your computer.
- An array field shows as `name[1]`, `name[2]` and so on.
- A large object shows its size.
- A `RAW` field shows as hex, cut short.
- A text of more than 1,000 characters is cut.

## Search the data

Type your words in the search box and choose the tables, or leave them all.

- A table that has a word index on a field is searched with it, which is fast.
- Any other table has its text fields scanned up to a limit of records and of time.

The result lists each hit with its table, field and row. It also says which tables used a word index and which were scanned. If a limit ended the search, the result says it is partial. Narrow the tables or the words, and search again.

Your words are searched as text. They are never run as part of a query.

You can cancel a search while it runs.
