---
title: Command line
summary: Start the app from a terminal, run the MCP server with no window, and check, compare or migrate schemas in a script.
order: 21
---

Here you run the app and its operations from a terminal or a build: open the window, run the MCP server alone, and check, compare or migrate schemas in a script.

## Open the window

```sh
oxabl-schema
oxabl-schema project.oxs
oxabl-schema schema.df
```

- With no file, the app shows the start screen.
- With a `.oxs` file, the app opens that project.
- With a `.df` file, the app makes a project next to the file, with the same name and the ending `.oxs`, and opens it.

`oxabl-schema --help` prints every command, and `oxabl-schema --version` the version.

On Windows, `oxabl-schema` opens the window, and `oxabl-schema-cli` runs every command on this page: type `oxabl-schema-cli serve project.oxs`, for example. See [Install](install.md).

## Run the MCP server with no window

```sh
oxabl-schema serve project.oxs
oxabl-schema serve schema.df --port 7500 --allow edit,database,rows --connection dev
oxabl-schema serve project.oxs --allow edit --allow-folder ~/exports
```

The server works on the project as the window does, and prints its address. With a `.df` file, it makes or opens the project next to the file, as the window does. If that project has changes that no version holds, the server stops and says so: keep the changes with `commit`, or add `--force` to replace them with the file. A file that would remove tables, sequences, fields or indexes stops the server too: add `--add` or `--replace`, as for `import`. `--port` picks the port; the default is 7431, and `0` picks a free one. `--allow` turns on switches; see [AI assistants](assistants.md). `--allow-folder DIR` lets an assistant read and write files in `DIR` as well as in the folder of the project; give it as often as you need. `--connection NAME` lets an assistant connect to the Develop connection `NAME`; it can always connect to a read-only one. Stop the server with Ctrl+C. When an assistant is applying a migration, ending an apply or running ABL, the server says so and waits for it to end; press Ctrl+C again to stop it at once.

`oxabl-schema mcp-stdio` connects an MCP client that speaks over standard input and output to a server that runs. It finds the address in the file `mcp-address` that the server writes beside its token, so it follows the server to another port. When two servers run, it uses the one that started first until that one stops. Before it sends the token, it checks that the server holds the same token, so another program on that port never gets it. `--url` gives the address yourself.

## Commands for scripts

Each command does one thing and prints the answer. Add `--json` to print JSON instead of text. A command refuses an option that it does not take.

| Command | What it does |
| --- | --- |
| `oxabl-schema summary FILE` | Counts the tables, fields, indexes and sequences, and lists the tables. |
| `oxabl-schema check FILE` | Lists the findings. See [Health](health.md). |
| `oxabl-schema diff A B` | Shows what changed from `A` to `B`. |
| `oxabl-schema migrate A B --out DIR` | Writes the migration from `A` to `B` into the folder `DIR`. With `--json`, prints the files, the risks and the changes that it cannot make (`blockers`). |
| `oxabl-schema import PROJECT DF` | Puts a `.df` file in the working copy of a project, or makes the project. A working copy with changes is kept unless you add `--force`. A file that would remove tables, sequences, fields or indexes is refused and names them: add `--add` to remove nothing, or `--replace` to make the working copy equal to the file. |
| `oxabl-schema export PROJECT OUT.df` | Writes the working copy as a `.df` file. `--version V` writes another version. |
| `oxabl-schema report FILE OUT.html` | Writes the schema as one web page with the tables, fields, indexes and joins. `--version V` writes another version and `--findings` adds the findings. It never replaces a project. |
| `oxabl-schema log PROJECT` | Lists the versions, newest first. |
| `oxabl-schema commit PROJECT -m MESSAGE` | Keeps the working copy as a version. `--tag TAG` names it. |
| `oxabl-schema rows CONNECTION TABLE` | Reads rows of a saved database connection. See below. |

`FILE` is a project or a `.df` file. A command on a `.df` file changes nothing on disk.

`A` and `B` are `.df` files. With `--project P`, they can also be versions of that project: `draft`, `head`, `empty`, a version number or a tag. For example, `oxabl-schema diff release-11 draft --project shop.oxs`.

A command cannot open a project that the window has open. Close it in the window first.

## A damaged project

`summary`, `check`, `diff`, `migrate`, `export`, `report` and `log` never change a project file. When the file is damaged, they stop with exit code 2. The message says how many versions are whole, and that opening the project in the app, or running `import`, `commit` or `serve` on it, repairs it and keeps a copy of the damaged file. `import`, `commit` and `serve` repair the file, and say so on standard error: how many versions are whole, and the name of the copy. See [Project files](files.md#keep-it-safe).

## Read rows

```sh
oxabl-schema rows shop Item --limit 20
oxabl-schema rows shop Item --where "Price > 5" --where "Name begins H"
oxabl-schema rows shop Item --fields Name,Price --index Name --json
```

`CONNECTION` is the name of a connection that you saved in the app. The command connects, prints one page of rows and disconnects. `--limit N` sets the size of the page; the default is 50. `--fields A,B` picks the fields and `--index I` the order.

`--where "FIELD OP VALUE"` keeps the rows that match. `OP` is `=`, `begins`, `contains`, `>` or `<`. For the unknown value, write `--where "FIELD unknown"` with no value. Give `--where` up to 8 times: a row must match every condition. Type the value as the data grid shows it, such as `2024-03-01`, `1.50` or `yes`. When no index answers the conditions, the command reads the rows one by one and says so.

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | The command worked. |
| 1 | `check` found a problem; hints and warnings do not count. Or `migrate` met a change that it cannot make, and names it on standard error. |
| 2 | The command could not run. The reason is on standard error. |

A `.df` file with [attributes the app does not keep](open-a-schema.md#what-the-app-does-not-keep) makes the command say so on standard error. It changes no code and no output.

Use `check` in a build to stop a schema with a problem:

```sh
oxabl-schema check schema.df || exit 1
```
