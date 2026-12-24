---
title: Migrations
summary: Plan the change from one schema to another, read its risks, add data scripts, test it on a scratch database and apply it.
order: 8
---

A migration takes a database from one schema to another. oxabl schema plans it from two versions, tells you what could go wrong, and writes the scripts that move data.

You need no connection to plan or export a migration. You need one to simulate or apply it. See [Database connection](database.md).

## Plan a migration

1. Open **Changes** or **Versions**.
2. Pick the schema to start from and the schema to reach. For example, the version that is in production and the newest version.
3. Choose **Plan migration**.

The plan has these parts.

### Risks

Each risk has a [code](codes.md), a level and a short title:

- **Safe**: no data is at risk.
- **Caution**: check it before you go on.
- **Data loss**: data can be lost unless you handle it.

Each risk also says whether the change can run while users are connected, and whether programs must be compiled again.

Where the app is not sure, it says caution and does not state a fact.

### Sections

The change is split so that you can load it in steps:

1. **Before deploy**: safe changes that can run online, such as new tables, sequences and fields, and new indexes that are inactive.
2. **Triggers**: changes to triggers.
3. **After deploy**: changes that wait until the new code runs, such as drops, activating an index and tightening a field.
4. **Offline**: changes that need the database alone.

Loaded in this order, the sections give exactly the schema you chose. The app checks that for you when it plans. If it cannot split the change safely, it puts everything in one offline section.

### Changes that a `.df` file cannot make

Some changes cannot be written as a `.df` file. The plan lists each one as a blocker, in plain words, with what to do instead. Plan another way before you go on.

### Scripts

The app writes an ABL program for data work that goes with a change. For example:

- A new field that must have a value on existing rows.
- A field that becomes mandatory.
- A new unique index: a read-only check that lists duplicates first.
- A field or table that is dropped: an optional export of its data.
- A changed data type: copy to a new field, then drop the old one and rename.
- A narrower format or width: a check.

A script runs before or after the schema sections. It reads without locks, then changes rows in small transactions, prints its progress and can be run again after a stop.

You can edit any script. The app marks the ones that you changed and does not write them again.

A type change needs several steps, because a plain `.df` change drops the field and loses its data. When the plan sees one, the sections hold the steps that keep the data, with the copy script in between.

## Rename or drop?

If an object was renamed, tell the app. See [Compare](compare.md). Without that, the plan drops the old object and adds a new one.

## Save it with the version

Choose **Save migration** to keep the plan, your renames and your scripts with the version that it leads to. The row in **Versions** shows that it has one.

## Export it

Choose **Export migration** and pick an empty folder. The app writes:

- `README.md`, with the steps to run it.
- `migration.json`, with the plan.
- `up.df` and `down.df`, the whole change and its reverse. The reverse does not bring data back.
- `1-pre-deploy.df`, and one file for each other section.
- `before/` and `after/`, with the scripts in order.

## Simulate

Choose **Simulate**. The app makes a scratch database, loads the old schema, adds some made-up rows, runs the scripts and the sections, reads the schema back and compares it with the schema you wanted. Each step shows if it passed, how long it took and what it said. The scratch database is removed when it ends.

A simulation shows that the steps work. It does not use your data. A script can still be slow, or fail, on real rows.

## Apply

You can apply a migration to a connection that is set to **Develop**. A read-only connection refuses.

1. Connect.
2. Choose **Apply**.
3. Type the name that the app asks for, to confirm.

Before it loads anything, the app compares the schema of the database with the schema you start from. If they differ, it stops and tells you where. Fix the difference or plan from the database as it is.

Apply is for development and test databases. For production, export the migration and run it with your own process.
