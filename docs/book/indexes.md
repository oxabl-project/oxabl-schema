---
title: Choose indexes
summary: Decide which indexes a table needs and which it does not, read the index findings, and add or drop an index safely.
order: 17
---

Here you decide which indexes a table needs, using what the schema shows and what a live database measures. This page goes deeper than the rest of the guide.

## What an index costs and gives

An index makes some reads fast: the ones that start with its fields. ABL picks indexes when it compiles a program, from the `WHERE`, `BY` and `USE-INDEX` of each query. Every index costs space, and every create, delete, or change of an indexed field writes to it. So a table needs the indexes its queries use, and no more.

## What every table needs

- **A unique index on its key.** Without one, two records can be the same, and a program cannot find one record for sure. The app reports this with `IX004`.
- **A primary index that is unique and active.** The primary index is the default order of a query that names no other. The app hints at a primary index that is not unique with `IX005`, and reports an inactive one with `IX008`.
- **An index of its own.** A table with only the default index has every read scan the table. The app reports this with `IX006`.

## What a table can do without

- **An index that repeats another.** When the fields of one index are the first fields of another, in the same order and direction, the longer index serves the same queries. The app reports the shorter one with `IX001`, and offers a **Fix** that drops it. A unique index is reported only when another unique index has the same fields, as it still keeps the values unique.
- **An index that nothing reads.** With measurements over at least seven days, the app hints at an index with no reads with `US001`. Check month-end and year-end jobs before you drop it: they may not have run while the app measured.
- **Many indexes.** A table with more than 12 indexes is slow to write. The app reports it with `IX002`.

## Shape an index well

- **Start with a selective field.** An index that starts with a yes or no field splits the rows in two, and helps few queries. The app hints at it with `IX003`.
- **Keep it short.** An index holds at most 16 fields (`IX009`), and an entry near 2,000 bytes fails to write. The app warns from 1,600 bytes with `IX010`.
- **Use a word index for words in text.** A search for words in a text field reads every record without one. The app hints at text fields that may need one with `FD013`. The Data screen also searches faster through a word index.

## Check with measurements

With a connection, the Health screen shows the busiest indexes. Two measured findings point at missing indexes:

- `US004`: a table with many reads where most reads use the primary index, although the table has others. Its queries may not match the index they need.
- `US005`: an index whose blocks split often. Rebuild it, or give it an area of its own. See [Storage areas](storage-areas.md).

To read the numbers yourself, see [Read the measurements](measurements.md).

## Add or drop an index safely

- **A new index on a table with rows** is built after the post-deploy part of a migration, with `proutil idxactivate`. It starts inactive, so programs keep working while it builds. Risk codes `MG004` and `MG005`.
- **A new unique index** needs unique values. The migration has a script that lists the duplicates first, so you can fix them before the load. Risk code `MG029`.
- **A changed index**, with other fields or another kind, is built again offline. Risk code `MG021`.
- **A dropped index** breaks the programs that name it, and programs compiled against it must be compiled again. Risk code `MG013`.

See [Migrations](migrations.md) and [Safe migrations](safe-migrations.md).
