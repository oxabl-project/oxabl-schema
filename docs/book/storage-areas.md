---
title: Storage areas
summary: Decide which storage area each table, index and large object lives in, read the area findings, and move an object safely.
order: 16
---

Here you decide where tables, indexes and large objects live in the database, and you read what the app says about it. This page goes deeper than the rest of the guide. You need no connection to plan areas; you need one to see how full they are.

## What an area is

An OpenEdge database keeps its data in storage areas. The structure file of the database (the `.st` file) lists them. In the schema, each table, each index and each large object field names the area it lives in, as `AREA` or `LOB-AREA` in the `.df` text. You see it under **Area** in **Details** on the Schema screen.

Three things about an area matter most:

- **Type.** A Type II area keeps the blocks of one object together in clusters. A Type I area mixes the blocks of every object in it. Use Type II for your data. The app reports a Type I area with `US010`.
- **Records per block.** How many records one block may hold. Too high, and blocks run out of room for record slots before they run out of bytes. Too low, and blocks fill with slots while bytes are left. The app reports both from measurements, with `US008` and `US009`.
- **Size.** An area grows into its extents. When the last one is fixed and nearly full, writes stop. The app reports an area that is over 90% full with `US007`, and the Health screen forecasts when it fills.

## A good layout

- **Keep nothing in the Schema Area** but the schema itself. It is a Type I area. The app reports a table, an index or a large object there with `AR001`.
- **Give the indexes their own area**, apart from the tables they index. Index blocks and data blocks then do not compete for the same clusters. The app hints at a table whose indexes all share its area with `AR002`.
- **Give large objects their own area.** A `BLOB` or `CLOB` field fills blocks quickly and pushes the rows of its table apart. The app hints at this with `AR003`.
- **Give a large or busy table an area of its own.** Small tables that change little can share one.
- **Pick the records per block from the size of a record.** Divide the block size by the mean size of a record, and round to a power of 2. A table of very small and very large records may need an area of its own.

Treat the findings as hints. A small database can live well in a few areas.

## Change the area of an object

For a **new** table, index or large object, set its area in **Details** before you commit. The migration loads it there.

For an object that is **already in the database**, a `.df` file cannot move it: OpenEdge keeps the old area and reports no error. So a migration that moves one has a step after the offline part that runs `proutil` next to the database. When the app cannot run it there, the step gives you the exact command, such as:

```sh
proutil sports -C tablemove Note Notes
proutil sports -C idxmove Order.CustOrder Index
```

`tablemove` also moves the indexes of the table when you name a second area. Both commands lock the table while they run, so plan them for a quiet time. A large object field cannot move this way: dump and load its table instead. The risk code is `MG025`. See [Migrations](migrations.md).

An area that the target schema names must already be in the database. Add it with `prostrct add` before you load the migration. A [simulation](migrations.md) adds the areas it needs to its scratch database on its own.

## Read how full the areas are

With a connection, **Area fill** on the Health screen shows how full each area is. A forecast says when an area will fill, once there are five measurements over three days. See [Read the measurements](measurements.md).
