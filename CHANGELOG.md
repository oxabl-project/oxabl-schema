# Changelog

## Unreleased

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
