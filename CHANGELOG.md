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
