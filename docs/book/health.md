---
title: Health
summary: Read the findings about a schema, measure a live database, and see when a limit will be reached.
order: 12
---

Open **Health** in the rail. It has three parts: findings, measurements and forecasts.

## Findings

A finding is a thing that the app thinks you should look at. Each one has:

- A [code](codes.md), such as `IX002`, that never changes.
- A level: **Hint**, **Warning** or **Problem**.
- The object it is about.
- A short title and at most two short sentences of advice.

The list starts with the most serious. Choose a finding to go to its object.

Findings come from two places:

- The schema alone: for example an index that repeats another, a table with no unique index, or a name that is a reserved word. They need no connection.
- Measurements of a live database: for example an index that nothing reads, or an area that is nearly full. They are marked as measured.

The app prefers few findings. When many objects have the same fault, such as a missing description, you get one finding with a count.

A finding is advice, not a verdict. For example, an index that nothing read in the measured window may still be used by a month-end job that did not run in that window. The finding names the window.

### Fix

Some findings have a **Fix**. It is a set of edits that you can read first. Choose **Fix** to apply them to the working copy as one step. You can undo it. After the fix, the finding is gone. See [Edit](edit.md).

Fixes are offered only where one is safe, such as removing an index that repeats another.

## Measurements

With a [connection](database.md), choose **Measure** to take a measurement. It reads the statistics of the database: activity, the use of tables and indexes, the size of areas, sessions, record lock waits and sequence values.

A project keeps every measurement, and the oldest are dropped when there are too many. Counters grow from the start of the server. The app sees when the server restarted, and reads only the measurements since the last restart for what depends on counters. After a restart, those findings wait for new measurements.

Statistics that the server does not measure show as unknown, not as 0.

Take a measurement now and again, or turn on automatic measuring while Health is open. A finding that depends on use needs measurements over some time. Findings about rates need at least an hour of measurements. A finding about an unused index needs at least seven days. Measure across a full business cycle before you trust it.

## Forecasts

A forecast takes a series of measurements, such as the use of an area or the value of a sequence, and draws a line through it. It says when the line meets the limit, if it does.

A forecast needs at least five measurements that span at least three days. Without them, the app shows no forecast. It forecasts the use of areas, the values of sequences and the number of records that tables create. A line is a guess: growth is not always steady.
