---
title: Health
summary: Read the findings about a schema, fix the safe ones, watch a live database, and see when an area or a sequence runs out.
order: 13
---

Here you read what the app thinks you should look at in the schema, watch the activity of a connected database, and see when a limit will be reached. Open **Health** in the rail, or press `Ctrl+6`.

![The Health screen](images/health-light.png)

## Findings

A finding is a thing worth a look. Each one has:

- A level: **Hint**, **Warning** or **Problem**, as a letter in a box.
- A short title and its [code](codes.md), such as `IX001`. A code never changes.
- One or two short sentences of advice.
- The name of its object, which opens the object on the Schema screen.

Choose **All**, **Problems**, **Warnings** or **Hints** to filter the list. Each choice shows its count.

Findings come from two places:

- The schema alone, such as an index that repeats another, a table with no unique index, or a name that OpenEdge refuses. They need no connection.
- Measurements of a live database, such as an index that nothing reads or an area that is nearly full.

When many objects have the same fault, such as a missing description, you get one finding with a count.

A finding is advice, not a verdict. An index that nothing read while the app measured may still serve a month-end job. Measure across a full business cycle before you trust a finding about use.

Right after an edit, the dots in the table list can lag one edit behind for a moment, while the app reads the new schema.

### Fix

Some findings have a **Fix**, only where it is safe, such as removing an index that repeats another. Choose **Fix** to change the working copy in one step. A note says what changed, with **Undo the fix**. `Ctrl+Z` works too. See [Edit](edit.md).

## Live measurements

With a [connection](database.md), the app measures the database every 5 seconds while Health is open, and stops when you leave the screen. The charts show:

- Record reads per second.
- Record writes per second: the creates, updates and deletes of the measured tables.
- The buffer hit ratio, in percent.
- Record locks per second.

Point at a chart, or move with the `Left` and `Right` keys, to read one point. Choose **Table** to read the values as a table instead.

Below the charts:

- **Area fill**: how full each storage area is. An area whose last extent is variable shows **grows**: it takes more disk space as it fills, so it has no fixed limit. Its forecast says that the area grows, not when it fills up.
- **Busiest tables** and **Busiest indexes**, by reads.
- **Reads by table**: a strip with one mark per table. Darker is busier. An outline marks a table that the server does not measure.
- The number of sessions that wait for a record lock now.

A line at the top says what to do next. For example, when some tables are outside the range that the server measures, it gives the startup parameters to measure them, such as `-tablerangesize` and `-indexrangesize`.

Without a connection, Health shows the measurements that the project keeps. The project keeps up to 10,000. To read the numbers, see [Read the measurements](measurements.md).

## Forecasts

A forecast draws a line through the measurements of an area, a sequence or the records a table creates, and says when the line reaches the limit, such as "Area Data fills up in 41 days".

A forecast needs at least five measurements over at least three days. A line is a guess: growth is not always steady.
