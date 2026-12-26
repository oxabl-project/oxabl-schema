# Changelog

## Unreleased

- An assistant without the **Programs** switch cannot apply a migration that adds or changes a trigger program. Before, it could make the database run a file that it had written.
- An export into the folder of an earlier export removes the scripts that are no longer part of the migration. It stops at one that you changed, and at a link that leads out of the folder. Before, old scripts stayed beside the new ones.
- An assistant reads a schema with many sequences and a table with many fields in pages. An answer that is still too large is an error, not a result.
- `find` gives an assistant the number of all matches, up to 1,000, and pages through them. The codes of `findings` match letters of any case.
- A tool of the MCP server refuses an argument that it does not have, and names those that it has. Before, a misspelled one was ignored.
- The MCP server no longer offers the protocol version 2025-03-26, because it does not take the batches of that version. A client that asks for it gets 2025-11-25.
- When two servers run, `mcp-stdio` keeps using the first one until it stops, then the other. Before, a second server hid the first one, and left no address when it ended.
- Programs that connect to the MCP server without the token no longer keep an assistant out: the oldest such connection closes when all places are taken.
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
