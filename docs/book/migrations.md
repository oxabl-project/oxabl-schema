---
title: Migrations
summary: Plan the change from one schema to another, read its risks, add data scripts, test it on a scratch database and apply it.
order: 9
---

Here you plan the change of a database from one schema to another, read what could go wrong, check the scripts that move data, test the change on a scratch database and apply it. Open **Migration** in the rail, or press `Ctrl+8`.

You need no connection to plan or export a migration. You need one to simulate or apply it. See [Database connection](database.md). For the reasoning behind each step, see [Safe migrations](safe-migrations.md).

![The Migration screen](images/migration-light.png)

## Plan a migration

The screen opens with the newest version as **From** and the working copy as **To**. Pick other sides at the top, or:

- On **Changes**, choose **Plan migration** for the two sides you compare, with your renames.
- On **Versions**, pick a version and choose **Migration** for the migration that leads to it.

The plan shows the blockers first, then the risks, then the steps.

### Blockers

Some changes cannot be written as a `.df` file. The plan lists each one under **A .df file cannot make these changes**, in plain words, with what to do instead. A name that OpenEdge does not allow is a blocker too: a table, field, index or sequence name starts with a letter and holds only letters, digits and `# $ % & - _`, at most 32 characters. The app checks the names on both sides of a rename. A table with tenants is a blocker when a script would have to read or write it: a script sees the rows of one tenant only. Plan another way before you go on: a migration with a blocker cannot run.

### Risks

The risks are listed worst first. Each one has a level, a short title and a [code](codes.md):

- **Safe**: no data is at risk.
- **Caution**: check it before you go on.
- **Data loss**: data can be lost unless you handle it.

**Online** or **Offline** says whether the change can run while users are connected. **Recompile** says that programs must be compiled again. Where the app is not sure, it says caution and does not state a fact.

### Steps

A migration is a list of steps in one order. Simulate, Apply, the exported files and the assistants all use the same list.

1. The scripts on the old schema: exports and checks.
2. The pre-deploy section: new tables, sequences and fields, and new indexes, inactive.
3. The scripts that need the new fields: copies and fills.
4. The trigger section.
5. The post-deploy section: changes that wait for the new programs, such as drops and fields that become mandatory. The export of a table that it drops runs again just before, with the clients still running.
6. The index builds, with `proutil idxactivate`.
7. The copies and the exports again, after the clients stop, for the rows that changed since the first run. An export runs again when the offline section drops the data that it writes, and for a table that the post-deploy section drops. The new file takes the place of the first one only when it ends.
8. The offline section: changes that need the database alone.
9. The area moves, with `proutil tablemove` or `proutil idxmove`.
10. The scripts on the new schema.

Loaded in this order, the steps give exactly the schema you chose. The app checks that when it plans. If it cannot split the change safely, it puts the whole change in the offline section. That section drops and adds a field whose data type or extent changes, and a field that goes from integer to int64. The data of these fields is lost, so the app writes an export of each one instead of a copy. It also writes no script that fills a new mandatory field.

Each step in the list has a box to tick as you go through it, and a word that says what it is: **Online** or **Offline** for a section, **Generated** or **Edited** for a script, **Index build**, **Area move**, or **For you** for a step that the app cannot do. Pick a step to read it: a section as `.df` text, a script in an editor, a step for you with the text to copy. Move in the list with the arrow keys, tick a step with `Space`, and open it with `Enter`.

Some facts about the order:

- A new index on a table that has rows is built after the post-deploy section, so programs keep working while it builds.
- A table or an index that moves to another area moves after the offline section, because OpenEdge keeps the area of an existing object when a `.df` file names another one. A LOB field cannot move this way: that step is for you, a dump and load. See [Storage areas](storage-areas.md).
- A renamed field changes in the post-deploy section, because programs compiled with the old name and with the new name both read it. A renamed table, index or sequence changes offline, because programs compiled with the old name stop working.
- A dump name belongs to one table at a time. When a table takes the dump name of another, the plan first gives the other one its new dump name, or a temporary one such as `oxs-dump-1` when that is not free yet or when the table goes in a later section. A target where two tables have one dump name blocks a plan that gives a table that name.
- A database does not keep every `.df` as it is written: it fills in what the file leaves out, such as the `MAX-WIDTH` of a field, and drops what an object cannot have. The app compares what a database stores, so such a difference is not a change. See [Compare](compare.md#what-a-database-stores).

## Scripts

The app writes an ABL program for the data work of a change:

- A new field that must have a value on the rows that are there.
- A field that becomes mandatory.
- A new unique index: a check that lists the duplicates first.
- A dropped field or table: an export of its data. The export runs again before the load that drops it, so that a value written in between is in the file: after the clients stop for the offline section, and just before the post-deploy section for a dropped table.
- A changed data type or extent: a copy to a new field, then the old field goes and the new one takes its name. The copy stops at the first value that does not convert and prints it. It runs again after the clients stop, and writes only the rows that changed since. A copy that keeps less than the old field holds, such as a smaller extent, a decimal that becomes an integer or a date-time that becomes a date, is a **Data loss** risk, and an export of the old values runs first.
- A narrower format or width: a check that lists the values that do not fit.

A check that finds a row, such as a duplicate or a value that is too wide, fails its step, so nothing after it runs.

A script runs at one of three points: **before**, on the old schema ahead of any load; **during**, after the pre-deploy section, with the new fields there; or **after**, at the end. It reads without locks, changes rows in small transactions, prints its progress, and can run again after a stop. It reads and writes numbers and dates in one format, whatever the formats of the session. A script that reads text as numbers or dates names the format in a line at its top: change that line when your text is in another format, such as `EUROPEAN` numbers or day-first dates. A copy of text stops at a value that the new type would change with no error: a fraction for an integer, a time for a date, and a date whose year has fewer than four digits, which OpenEdge reads in the century of the session. A date of eight digits with nothing between them, such as `01022030`, is read. A copy to a date stops at every text with a time. A copy to a datetime stops at a text with a time zone, such as `Z` or `+01:00`, because OpenEdge would move the time to the zone of the session; copy such text to a datetime-tz. A copy of text to any of the three also stops when the day that OpenEdge reads is not the day that the text says. It prints the value. The scripts that the app writes change rows with the triggers of the schema off, so a trigger does not run, and cannot fail, during a migration.

Pick a script to edit it. The app marks it **Edited** and does not write it again. Choose **Save** to keep it. Quitting, closing the window, or showing the migration of another version asks first when you edited a script and did not save it.

A script that you saved before the **during** point existed says **before**. When it has the name of a script that the app writes for **during**, it runs there.

## Rename or drop?

If an object was renamed, tell the app on the Changes screen. See [Compare](compare.md#renames). Without that, the plan drops the old object and adds a new one, and the data of the old one is lost.

## A migration belongs to a version

You can plan a migration between any two schemas. To save it, simulate it or apply it, it must lead to a saved version. It then starts at the version before that one. The first version starts at an empty database.

**Save** keeps your renames and your edited scripts with the version that the migration leads to. When the version already holds renames, yours go beside them: an answer for the same field, or the same new name, replaces the held one. **Simulate** and **Apply** save new renames first. The row on **Versions** then has a migration mark. The app plans the migration again each time, from the two versions and what you saved.

Edited scripts that are not saved are asked about before anything replaces them: another **From** or **To**, another migration, **Close project**, opening or starting another project, and quitting. Choose **Save** to keep them with the version, or leave them. When an assistant opens another project, the edited scripts are left and the screen says so: they are never saved into the other project.

## Export it

Choose **Export** and pick a folder. The app writes:

- `README.md`, with every step in order, and when to deploy the new programs and compile them again.
- `migration.json`, with the plan and its steps.
- `up.df` and `down.df`, the whole change and its reverse. The reverse does not bring data back. When no reverse can be made, there is no `down.df`.
- A file for each section that has changes: `1-pre-deploy.df`, `2-trigger.df`, `3-post-deploy.df` and `4-offline.df`.
- `before/`, `during/` and `after/`, with the scripts as ABL programs, numbered in the order to run them, such as `01-fill-status.p`.

When the folder holds an earlier export, the app removes the files that are no longer part of the migration. When you changed one of them, or one that the new export would write again, the export stops before it writes anything: choose another folder.

Each `.df` file is written in the code page that its trailer names, the code page of the project.

`oxabl-schema migrate A B --out DIR` writes the same files from a terminal. See [Command line](command-line.md).

## Ask your assistant

**Ask your assistant** copies a request for your AI assistant: it names the two sides and your renames, and asks for the risks in plain words and a check of every script. Paste it into an assistant that is connected to the app. See [Review with an assistant](review-with-an-assistant.md).

## Simulate

Choose **Simulate**. You need a [connection](database.md), and the migration must lead to a saved version. The app makes a scratch database with the same OpenEdge installation and runs:

1. Check the migration.
2. Make a test database.
3. Load the old schema, and compare it with the old version.
4. Make test rows: three rows in each table that changes, with values that suit the new type of a field, and with the triggers of those tables off.
5. Each step of the migration, in the order above.
6. Read the new schema.
7. Compare it with the new version.

A script is a program: it runs on this computer with your rights, and can do anything you can. When the migration has scripts that the app did not write, such as scripts from a project that someone sent you, Simulate names them and stops. Read them, then choose **Run the scripts**. An assistant cannot answer for you. If a script changes after Simulate named it, Simulate names it again and runs nothing.

When OpenEdge stores a value of the old version in a way that the app does not know, the step that loads it says so and the run goes on. At the end, a value that differed in the same way before the migration is a note. Every other difference is a failure, and the message names the field and both values, as `These differ: Item.Name (LABEL is "A" in the database and "B" in the version).`

The panel shows each step as it runs, with the time it takes and what its script printed. **Stop** ends the run. At the end it says **Every step passed.** or **A step failed.**, with the message of each step and what to do next. The scratch database is removed when the run ends, with the files that its exports wrote.

A simulation shows that the steps work together. It does not use your data: a script can still be slow, or fail, on real rows.

## Apply

You can apply a migration to a connection with **Develop** access. A read-only connection refuses.

1. Connect.
2. Choose **Apply**.
3. Type the name of the connection to confirm. The question lists the data that the migration may lose.

Before it loads anything, the app reads the schema of the database and compares it with the schema that the migration starts from. If they differ, it stops and lists the first differences with the value of each side. Fix the difference, or plan from the database as it is.

Apply and Simulate run only the plan on the screen. When the plan changed in the meantime, for example because an assistant saved another script, the app shows the new one and runs nothing. An assistant can apply a plan that may lose data only after it read that plan.

A database goes forward only. Apply refuses a version that does not follow the version of the database. To go back, make a new version with the schema you want, read its migration and apply it. Simulate of a version that the database is already at, or past, runs the migration of that version from the version before it.

When the app cannot read the whole schema of the database, it stops and names the objects that it cannot read. This holds for Apply, Simulate and **Import from database**.

The app runs the steps in order and keeps a record of each one in the project file as it ends. At the end it reads the schema of the database: the run is done only when it is the schema of the version. **Databases** under the run says where each database stands, such as "dev is at version 3" or "dev stopped in version 2 at Run fill-Color. Apply again to go on."

- **A step failed or you stopped it.** Fix what the message names, such as a script, save, and choose **Apply** again. The run goes on from the step that stopped. The steps that passed do not run again.
- **A script started and the app stopped before it ended**, for example because the app or the computer stopped, or **a script failed after it started**. The app cannot tell what the script changed. The next apply asks: answer **It ran** to go on after it, or **Run it again**. Check the data before you answer. The answer goes to the database whose name you typed; if you connect to another one, the question goes away. A script that the app wrote, that nobody changed, and that says "Safe to run again" runs again without a question.
- **The run cannot go on**, for example because the database changed by hand. Choose **End it as it is**. The app shows what differs from the version. Choose **End it** and type the name of the connection: the app records the database at the version as it is, and runs nothing. The next apply first checks that the database has that version. If it differs, the apply stops and lists what differs. Choose **Import from database**, commit it as a new version, and apply that version: the app records it and runs nothing.
- **A dropped table or field** has its rows exported first. The file goes to a folder of its own for each apply and each version, on the computer where the runtime runs: `oxabl-schema/exports/<connection>-<time in UTC>/v<version>` in your data folder (`~/.local/share` on Linux, `%LOCALAPPDATA%` on Windows). Only you can read it. The step says the whole path. The app never writes over a file of an earlier apply there. When a section drops the data, the export runs again before that load and replaces its own file only when it ends. Two applies in the same second get `-2`, `-3` and so on.
- **An index build or an area move** runs with `proutil` next to the database, online when the database is served. When the app cannot run `proutil` there, for example from a client on another computer or with a connection that has a password, the step is **For you**: it shows the command with **Copy**. Run it where the database is, then choose **I did it**, or **Apply** again. The app reads the database, and goes on only when the schema shows that the step is done.
- **Index builds, loads, area moves and scripts** have no time limit: they run as long as OpenEdge works on them. **Stop** asks first, and so do quitting the app and closing its window during an apply: it ends OpenEdge in the middle of the step. A load may then be in part in the database, and a database that `proutil` was working on is repaired by OpenEdge when it opens next. Apply again: the app reads the database and goes on where it can.
- **A database several versions behind** gets the migration of each version in turn. The confirmation says how many versions, and a version in between with no saved migration runs only when its plan has no blocker and loses no data. When it loses data, apply that version by itself first.

Apply is for development and test databases. For production, export the migration and run it with your own process. See [Safe migrations](safe-migrations.md#run-it-on-production).
