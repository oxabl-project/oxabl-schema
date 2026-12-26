# Changelog

## Unreleased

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
