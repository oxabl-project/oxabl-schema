---
title: Safe migrations
summary: Change a database that people use without losing data, from the first plan to the last step, and recover when a step fails.
order: 18
---

Here you learn to change a database that people use without losing data and with as little downtime as you can. This page goes deeper than the rest of the guide. It follows one migration from the plan to the last step. The buttons are on [Migrations](migrations.md).

## Before you plan

- **Know where the database is.** Pick **Database** as one side on the Changes screen and the version you think it is at as the other. No changes means you plan from the right place. See [Compare](compare.md#compare-with-the-database).
- **Commit the target.** A migration that you test, save or apply leads to a saved version.
- **Answer every rename.** A rename that the app takes for a drop and an add loses the data of the old object. See [Compare](compare.md#renames).

## Read the plan

Read the blockers first: the plan cannot run while it has one. Then read the risks, worst first.

- **Data loss** loses data unless you act: a dropped field, table or sequence, or a change that a `.df` file can make only by dropping the field. Export the data first, or plan it another way.
- **Caution** needs a check: a script, an index build, a step that must run offline, or a program that must be compiled again.
- **Safe** runs while users work.

**Online** says the step can run while users are connected. **Recompile** says the programs that use the object must be compiled again before they run against the new schema. See [Finding and risk codes](codes.md#risk-codes).

## Keep the data

The app writes an ABL script for each change that moves or checks data. Read each one, and change it where your data needs it.

- **A new mandatory field** gets its value on the rows that are there, before the field becomes mandatory.
- **A changed data type or extent** copies the data to a new field, then the old field goes and the new one takes its name. The copy runs again after the clients stop, so that no write in between is lost. A value that does not convert stops it before anything is dropped. A copy that keeps less than the old field holds is **Data loss**: run the export first.
- **A new unique index** has a script that lists the duplicates and fails when it finds one. Fix them before the index loads.
- **A narrower format or width** has a script that lists the values that do not fit and fails when it finds one.
- **A dropped field or table** has an optional script that exports its data first.

A script reads without locks, writes in small transactions, prints its progress and can run again after a stop. It uses one format for numbers and dates, whatever the formats of the session.

## Keep users working

The plan splits the change so that most of it loads while users work, and as little as it can waits for the database alone. New tables, fields and sequences go first, and new indexes start inactive. Drops and changes that break old programs wait until the new programs run. A renamed field loads online, as programs compiled with either name read it. A renamed table, index or sequence loads offline, as old programs stop working.

Two kinds of step are not `.df` files: building a new index with `proutil idxactivate`, and moving a table or an index to another area with `proutil tablemove` or `idxmove`. See [Storage areas](storage-areas.md).

## Test it

1. **Simulate** on a scratch database. It loads the old schema, makes test rows, runs every step in order and checks that the result is the version. It shows that the steps work together. Its scripts run as programs on your computer, so read a script that someone else wrote before you let it run.
2. **Apply** to a development or test copy of the real database, with real rows. A script can still be slow, or fail, on data that test rows do not have.
3. Compare the database with the version afterwards. No changes means it is there.

## Run it on production

Apply is for development and test databases. For production, choose **Export** and run the files with your own process:

1. Take a backup, and check that it restores.
2. Run the steps in the order of the `README.md` of the export.
3. Compile the programs again where a risk says **Recompile**.

## When a step fails

The app keeps a record of each run in the project file: the version, and each step that passed.

- **A script failed.** Read its message, fix the script on the Migration screen, save, and apply again. The run goes on from the step that failed. The steps that passed do not run again.
- **You stopped it.** Apply again to go on from that step.
- **The connection dropped.** Connect again and apply again.
- **A script may have run.** When the app stops during a script, it cannot tell whether the script ended. The next apply asks you. Look at the data, then answer **It ran** or **Run it again**. A script that the app wrote can run again; check your own scripts first.
- **A step is for you,** such as an index build when the app cannot run `proutil` where the database is. Run the command it shows, then apply again: the app goes on only when the schema of the database shows the step done.

A run is done only when the schema of the database is the schema of the version. To undo a version, do not apply an older one: make a new version with the schema you want, read its migration, and apply it.

A run over several versions stops in the version where it stopped. The next apply finishes that version first. See [Migrations](migrations.md#apply).
