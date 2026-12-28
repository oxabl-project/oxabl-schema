# Changelog

## Unreleased

- **A database that was made from a `.df` file has no difference from it.** OpenEdge fills in what a file leaves out and drops what an object cannot have, such as `LOB-SIZE` on a text field. Compare, Simulate and Apply now use what a database stores. Before, Simulate failed and Apply stopped at a table that the migration did not touch.
- **Simulate and Apply say what differs**, with the value in the database and in the version. Before, they named the table only.
- Simulate compares the old schema with the test database before the migration. A value that OpenEdge stores in another way, and that the migration does not change, is a note and not a failure.
- The new finding `FD014` names fields that are no `BLOB` or `CLOB` and have `LOB-BYTES`, `LOB-SIZE` or `LOB-AREA`. `LOB-BYTES` can give a text field a width of 100 MB. The fix removes them.
- `LABEL ?` in a `.df` file is no label, as in OpenEdge, and so for the other texts. Before, an export wrote the label `"?"`.
- The width that OpenEdge gives an array with no `MAX-WIDTH` is right for every format and type.
- A plan that you ask for with new renames keeps the renames that its version holds, and **Save** keeps both. Before, the new answers replaced the held ones, and a rename that the version held could turn into a drop and an add.
- **A table or a sequence that takes the name of an equal one is renamed**, as when `Archive` becomes `Attic` and `Active` becomes `Archive`. Before, the plan did not see the rename when both had the same definition, dropped one of them, and left its rows out. A plan stops when two tables or two sequences trade names, which no `.df` file can do. Before, it could leave them as they were with no word.
- **A dump name can pass from one table to another**, as when a new table takes the dump name of a dropped one, or two tables trade theirs. The plan frees the name first. Before, OpenEdge gave the new table another dump name with no word, or refused the whole section. A plan stops when two tables of the target have the dump name that one of them takes.
- **The export of data that a section drops runs again before that load**, as the copies do: after the clients stop for the offline section, and just before the post-deploy section for a dropped table. It is in the steps, the README, Simulate and Apply. A value written between the first run and the offline load is in the file. A run that stops leaves the file of the run before. Before, the file held the data as of the first run.
- An export into the folder of an earlier export also stops at a script that you changed when the new export would write a file of the same name. Before, it replaced the file with no word.
- An import that brings a character that the code page of the project lacks says so in the notes of the import: the first such character, where it is and the code page. Before, the first word was an error at the export.
- **A copy of text to a date, a datetime or a datetime-tz stops at a year of fewer than four digits**, where the date order of the script puts the year, a time in a text for a date, a time zone in a text for a datetime, and every text that OpenEdge reads as another day. Before, `01/01/30` became 2030 with no word. The risk says so.
- **Add removes no field, index or trigger that the file does not name.** What the file names wins. A table that the file and the working copy both have keeps the fields, indexes and triggers that the file does not name. Before, the file's table replaced it, and its other fields went with no word. A question about a whole file (**Ask**) also counts the fields and indexes that it would remove, and names them, as `Alpha.Keep`. No two fields of such a table get one position or one order: a new field takes the next free number.
- An assistant that saves a migration keeps the saved scripts and renames that it does not name. An empty list removes them. Before, a save of the renames alone removed the scripts.
- A text that **Apply** on the Text tab could not use still counts as typed, so **Close project** asks before it drops it. When more than 256 tables have such text, the app says whose text it let go.
- **Apply on the Text tab asks before it undoes a change that was made after you typed**, by an assistant, an import, an undo or your own edit on another tab. The tab shows a mark, and **Cancel** keeps your text. Text for a table that was removed or renamed is let go with a word, so Apply cannot make that table again. Before, Apply replaced the table with the old text with no question.
- **A command that only reads never changes a damaged project file.** `log`, `summary`, `check`, `diff`, `migrate`, `export` and `report` stop with exit code 2, say how many versions are whole, and name `import`, `commit` and `serve`, which repair the file and keep a copy. Those three, and an assistant that opens a project, say what they repaired, and the window shows it whoever opened the project. Before, every command cut the file and said nothing.
- An assistant without the **Programs** switch cannot apply a migration that adds or changes a trigger program. Before, it could make the database run a file that it had written.
- An export into the folder of an earlier export removes the scripts that are no longer part of the migration. It stops at one that you changed, and at a link that leads out of the folder. Before, old scripts stayed beside the new ones.
- An assistant reads a schema with many sequences and a table with many fields in pages. An answer that is still too large is an error, not a result.
- `find` gives an assistant the number of all matches, up to 1,000, and pages through them. The codes of `findings` match letters of any case.
- A tool of the MCP server refuses an argument that it does not have, and names those that it has. Before, a misspelled one was ignored.
- The MCP server no longer offers the protocol version 2025-03-26, because it does not take the batches of that version. A client that asks for it gets 2025-11-25.
- When two servers run, `mcp-stdio` keeps using the first one until it stops, then the other. Before, a second server hid the first one, and left no address when it ended.
- Programs that connect to the MCP server without the token no longer keep an assistant out: the oldest such connection closes when all places are taken.
- The MCP server ends each connection in an orderly way. Before, on Windows, a client could get a connection reset in place of the end of an answer.
- The MCP server answers "503 Service Unavailable" when many programs connect at the same moment. Before, it could close a connection with no answer.
- `mcp-stdio` checks that the server is yours on the same connection as each request, not once at the start. Before, a program that took the port after the app had closed could get the token.
- `migrate` ends with exit code 1 when it cannot make a change, and names the change on standard error. **`migrate --json` now prints an object** with `files`, `blockers` and `risks`, not a list of files.
- A command refuses an option that it does not take, with exit code 2. Before, it ignored the option.
- The commands print control characters in names and messages as spaces, and stop quietly when the reader of their output goes away.
- The advice from measurements starts again after a restart of the server that happened between two measurements. Before, an index could be called unused in days that the app did not see.
- A `.df` file keeps the code page that it was read in, also when its last lines are changed or missing, so accents come back as the same bytes in an export. Before, such a file was exported as UTF-8 with no code page name.
- The app says when a `.df` file has no trailer, because a part of it can be missing, and refuses an empty file. Before, a dump that was cut short replaced the working copy with no word.
- A delta never changes the code page of a project, and the import of a whole schema says so when it does.
- A project stays open, with its undo steps, when another one cannot be opened or made. Before, the window showed a project that was closed already.
- A version names the file or the database of an import only when that import is still in the working copy. Before, an import that was undone gave its name to the next version.
- A `.df` file with Windows line ends gives the same schema as one without. Before, texts of several lines counted as changed.
- The note about what a file holds and the app does not keep also names attributes that the app does not know, constraints and the settings of the database.
- **A damaged project file opens** with every whole version before the damage. The app says how many there are and keeps a copy of the file as it was.
- A project that is opened through a symbolic link stays one file, and keeps its permissions.
- A table or a sequence with a name of more than 4,096 bytes is refused. Before, the project did not open again.
- **A copy to a new field stops at a value that does not convert**, and prints it. A check that finds a duplicate or a value that is too wide fails its step. Before, both let the next step drop the old field.
- **The copy runs again after the clients stop**, for the rows that changed since the first run, so that no write in between is lost. The export README has the step.
- **A copy that keeps less than the old field holds is Data loss** (MG032): a smaller extent, a decimal that becomes an integer, a date-time that becomes a date. An export of the old values runs first.
- **A script that reads text as numbers or dates names its format** in a line at its top.
- **Names are checked on both sides of a rename**, and again in every script that the app writes, so that a name from a project cannot put code in a script.
- **Multi-tenant tables block** a plan that needs a script to read or write them: a script sees one tenant only.
- **Scripts turn FIND triggers off** with `DISABLE TRIGGERS FOR DUMP`, as well as the write triggers.
- **A filter that no index answers is read under the limits of a scan** also when another condition of the same filter uses an index. Before, such a page could read a whole index range with no limit.
- **Stop, a new sort or filter, and a slow page ask the OpenEdge runtime to end** before it is killed, and a cancelled page that finishes within two seconds keeps the runtime. A client that is killed in the middle of a read can bring a served database down.
- **Every password of a local OpenEdge command stays out of the list of processes**, also with two databases and with a start script such as `mpro`. A password with a line break is refused with a reason.
- **An index build or an area move on a local database opens the database again** also when its folder has a space or a comma. A connection with a password leaves the step to you, with the `proutil` line, as a remote one does. Before, the step failed after `proutil` had worked.
- **A search in the word index of an array field** names the element and shows its text, not `?`.
- Simulate shows what each script printed, and writes test rows that suit the new type of a field.
- **Small windows and large text:** in a window of 800 by 500 at the largest text size, the screen rail scrolls, the title bar keeps Commit in view, and the Connect dialog, Data, Changes and Migration scroll, so that every control stays within reach.
- **MCP switch:** turned off while the server starts, the server does not come on.
- **Changes after another project opens:** the sides, the renames and the answers of the project before are gone.
- **Data:** a filter that matches no row says "No row matches the filter." and not that the table has no rows.
- **Health findings:** the list keeps its place when a new measurement changes nothing, and a screen reader hears the advice of each finding. The advice has a tooltip with the whole text.
- **Keys that change objects:** Delete, Ctrl+V, Ctrl+A, Alt+Up and Alt+Down no longer change the schema from the lists of Versions, Changes and Migration. Add table, Add field, Add index, Add sequence and Duplicate work on the Schema screen only, and not behind the palette.
- **Remove and Rename buttons:** they name the table or sequence they act on, and act on it whatever has the focus. Remove with a key acts on the field, index or table that has the focus.
- **Messages that say a change is done:** "N fields removed", "Moved down" and the like come after the engine took the change. Before, a refused change was announced as done.
- **A version in between that loses data:** the refusal says to apply that version by itself first.
- **Diagram:** it shows the table that you picked last on Schema, not the first one.
- **Rename a field in the grid:** the Details panel and the cursor follow the field to its new name. Before, the panel went blank.
- **Cancel on the connection dialog:** it stops the connection that the dialog started, and the answer of a connection that ends late no longer closes the next dialog.
- **Alt+Left while you edit a cell:** the cell is accepted before the app goes back, as a click elsewhere does. Before, the typed text was lost.
- **Index switches:** two quick clicks on Unique, Word or Inactive both count.
- **Undo the fix on Health:** the note and its Undo go when you edit something else, so that Undo cannot undo a later edit.
- **Change a connection:** saving a connection whose command you did not touch keeps its command and its scratch command exactly. Before, quotes inside a word of the command were lost.
- **Stop:** it also ends a comparison, a plan and an import that wait for the database.
- **Text that you typed on the Text tab:** it stays for its table when you look at other tables, and Close project, Open and Quit ask before they drop it.
- **The change in view on Changes:** it stays the same object when another change comes or goes, and Discard names it and acts on it only.
- **The cursor in the field grid:** it stays on its field when another field is added or removed. When its own field goes, no field has the cursor.
- **Data after a new connection:** the grid, the filters and the search hits go when you connect to another database or open another project. Before, they showed the rows of the earlier database.
- **Renames in Apply:** Simulate and Apply run the renames that you accepted, and keep them with the version. Before, Apply could drop the field and its data.
- **Data loss in Apply:** the question of Apply lists the data that the migration may lose. Apply and Simulate refuse a plan that is not the one you saw. This also holds for an assistant.
- Compare names a change of `CATEGORY`, `CAN-READ` or `CAN-WRITE`, which a database does not store, above the list. Before, a table changed in a commit and Compare showed nothing.
- **A `.df` file that would remove tables or sequences of the working copy asks first.** The window offers **Add** and **Replace**, `import` takes `--add` and `--replace`, and the `import_df` tool of the MCP server takes `mode`. Before, a file with only `ADD TABLE` replaced the whole working copy with no question.

## 0.1.1

- **Open a `.df` file again:** when its project file is already there, the app asks whether to open the project, or to open it and load the `.df` file into its working copy. Before, it showed only an error.
- The guide says what to do when the window stays black, which old software Vulkan drivers cause.

## 0.1.0

The first release: a desktop app for OpenEdge schema on Linux and Windows.

- **Open** a `.df` file, or load the schema of a database that you connect to. Every version is kept in one small `.oxs` project file.
- **Browse and edit** tables, fields, indexes, triggers and sequences, with undo, Find, an entity diagram and keyboard use of every screen.
- **Compare** any two versions, a `.df` file or a database, and export an HTML report.
- **Migrate** between versions: ordered steps, risks, generated ABL scripts, a way back where there is one, a simulation on a scratch copy, and an apply that records what ran.
- **Look at the data** of a connected database with pages, filters and search.
- **Check the health** of the schema and of a running database, with measurements over time.
- **Connect an assistant** over a local MCP server. It can only read until you turn on Edit, Database, Rows or Programs.
- **Command line** for the same work, and a guide inside the app.

Known limits:

- An export does not keep `CAN-*`, `LABEL-SA` and `VALMSG-SA` of a table or `BUFFER-POOL` of an index. The app says so when a file has them. Keep the original `.df`.
- Try a migration on a copy first. FIND triggers still fire in generated scripts.
- On Windows, a database password with a backslash is refused. The app was tested there by its automatic tests, not yet with a real OpenEdge.
