---
title: Read the measurements
summary: What the Health charts, bars and counters of a live database mean, when to trust them, and what to change when one looks wrong.
order: 19
---

Here you learn to read what the Health screen measures in a live database, and what to do about it. This page goes deeper than the rest of the guide. You need a [connection](database.md).

## Where the numbers come from

The app reads the statistics that the OpenEdge server keeps, the same ones that the virtual system tables hold. They are counters that grow from the moment the server started. So the app measures twice and divides the growth by the time between: that gives a rate, such as reads per second.

Three things follow from that:

- **One measurement says little.** Rates need two, and findings about rates need measurements over at least an hour.
- **A restart resets the counters.** The app sees a restart and starts again from the first measurement after it. A time over a restart is "not measured", never 0.
- **Statistics of some objects are not counted.** The server counts reads only for the tables and indexes in its statistics range. See [Not measured](measurements.md#not-measured).

## The charts

- **Record reads per second.** How hard the database works. Compare a quiet hour with a busy one before you judge it.
- **Record writes per second.** Creates, updates and deletes of the measured tables.
- **Buffer hit ratio.** Of every block read, the share that was in memory. Below 95%, the app reports `US006`. A low ratio means the buffer pool (`-B`) is too small for what the programs read, or a query reads a whole table that it should not.
- **Record locks per second.** How many records the programs lock. A high number with few writes points at programs that lock what they only read.

Point at a chart, or press `Left` and `Right`, to read one point. **Table** shows the values as a table.

## The bars

- **Busiest tables** and **Busiest indexes** rank the objects by their reads. A table that takes over 60% of all reads is reported with `US002`. A table read 10,000 times for each new record is reported with `US003`: its rows may be worth keeping in memory in your programs.
- **Reads by table** draws one mark per table, darker when busier. It shows at a glance whether the work spreads out or sits on a few tables.
- **Area fill** shows how full each storage area is. See [Storage areas](storage-areas.md).

## Locks and transactions

- **Waiting for a lock now** counts the sessions that wait for a record that another session holds. `US014` names the table.
- When more than 1% of record locks had to wait, the app reports `US013`. Shorten the transactions, or lock fewer records.
- A transaction that runs over 5 minutes is reported with `US012`. It holds its locks and grows the before-image file the whole time.

## Not measured

The server counts the statistics of a range of tables and indexes, set when it starts with `-tablerangesize` and `-indexrangesize`, starting at `-basetable` and `-baseindex`. Tables and indexes outside the range show as not measured, with an outline in **Reads by table**. The app reports them with `US015` and `US016`, and the line at the top of Health gives a size to set, such as `-tablerangesize 50`.

The size counts tables by their number in the database, so a database where tables were dropped may need more than the count of tables. Restart the server with the new size to measure them.

## How long to measure

| Finding | Needs |
| --- | --- |
| Rates, hit ratio, splits, lock waits, busy tables | An hour of measurements. |
| An index that nothing reads (`US001`) | Seven days. |
| A forecast of an area or a sequence | Five measurements over three days. |
| A full area, a sequence near its limit, a long transaction | One measurement. |

The app measures only while Health is open. Leave it open through a normal day, and through a month end before you drop an index that nothing seemed to read.
