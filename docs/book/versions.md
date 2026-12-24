---
title: Versions and tags
summary: Commit the working copy as a version, tag the ones that matter, and go back to an earlier one.
order: 6
---

A version is the whole schema at one moment. Each one has a message, an author and a time. Versions are kept in the project file and are never changed.

## Commit

1. Choose **Commit** in the title bar.
2. Write a message that says what changed and why.
3. Add a tag if you want one.
4. Confirm.

The working copy becomes the newest version.

## Look at the history

Open **Versions**. Each row shows the message, the tags, how many objects were added, changed and removed, and how much space the version takes in the file. A row marked with a migration has [a migration](migrations.md) saved with it.

Click a row to see its tables.

## Tag a version

Use a tag for a name that you will want again, such as `release-12` or `before-audit`. Choose **Tag** on a row and type the name. A tag names one version. Tags can be used wherever a version is asked for, for example in [Compare](compare.md).

## Go back

Choose **Restore** on a row. The working copy becomes equal to that version. Your edits that were not committed are replaced. `Ctrl+Z` brings them back, as long as you do not close the project first.

Restoring does not remove later versions. Commit to make the restored state a new version.

## Export a version

Choose **Export .df file** on a row to write that version as a `.df` file. See [Open a schema](open-a-schema.md).
