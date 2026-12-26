# Changelog

## Unreleased

- A project stays open, with its undo steps, when another one cannot be opened or made. Before, the window showed a project that was closed already.
- A version names the file or the database of an import only when that import is still in the working copy. Before, an import that was undone gave its name to the next version.
- A `.df` file with Windows line ends gives the same schema as one without. Before, texts of several lines counted as changed.
- The note about what a file holds and the app does not keep also names attributes that the app does not know, constraints and the settings of the database.
- **A damaged project file opens** with every whole version before the damage. The app says how many there are and keeps a copy of the file as it was.
- A project that is opened through a symbolic link stays one file, and keeps its permissions.
- A table or a sequence with a name of more than 4,096 bytes is refused. Before, the project did not open again.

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
