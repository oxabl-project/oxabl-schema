---
title: Versions and tags
summary: Commit the working copy as a version, tag the ones that matter, look back through the history, and restore an earlier one.
order: 7
---

Here you keep the states of a schema and go back to them. A version is the whole schema at one moment, with a message, an author and a time. Versions are kept in the project file and never change.

![The Versions screen](images/versions-light.png)

## Commit

1. Choose **Commit** in the title bar, or press `Ctrl+S`. It is off until you have changed something.
2. Write a message that says what changed and why.
3. Add a tag if you want one.
4. Choose **Commit**.

The working copy becomes the newest version, and a note names it.

## Look at the history

Open **Versions** (`Ctrl+3`). The list shows the newest version first. Each row has the message, the author, the time, where the schema came from, the tags, how many objects were added, changed and removed, and the space the version takes in the file. A row with a migration mark has [a migration](migrations.md) saved with it.

Above the list, two bars compare the size of the project file with the size of every version as a whole `.df` file. A version stores only what changed, so the first bar is much shorter.

Pick a row, then use the buttons above the list:

- **Open** shows the whole version, as changes from an empty database.
- **Compare with the one before** shows what this version changed. `Enter` or a double-click does the same.
- **Migration** opens the [migration](migrations.md) that leads to this version.
- **Tag** names the version.
- **Export .df** writes the version as a `.df` file.
- **Restore** makes the working copy equal to the version.

## Tag a version

Use a tag for a name that you will want again, such as `release-12` or `before-audit`. Pick the row, choose **Tag** and type the name. A tag names one version. You can use a tag wherever the app asks for a version, for example in [Compare](compare.md) or on the [command line](command-line.md).

## Go back

Pick the row and choose **Restore**, then confirm. The working copy becomes equal to that version. Edits that you did not commit are replaced; `Ctrl+Z` brings them back while the project is open.

Restoring removes no version. Commit to make the restored state the newest version.

## Follow one object

To see every version that changed one table or field, open it in **Changes** and choose the **History** tab. See [Compare](compare.md#history-of-one-object).
