# oxabl-schema

A desktop app for OpenEdge database schemas, on GPUI (`gpui-kit`) and the `oxabl_schema` crate.

## Rules

- The code follows [TigerStyle in oxabl](https://github.com/oxabl-project/oxabl/blob/master/docs/TIGER_STYLE.md). The lints of the root `Cargo.toml` hold it. Do not add an `#[allow]`.
- Every loop, queue, input and cache has a stated limit. No `unsafe`.
- Comments: a short doc comment for a crate and for a public item whose name does not say enough. No comment on how or why the code works.
- Tests drive a whole crate or the whole app: end to end, integration, simulation, fuzz and mutation. A test of one private function needs a strong reason.
- The guide in `docs/book` says how to use the app. It does not explain the code. A change of what the app does changes the guide in the same commit.
- Text in the window is as short as it can be. Every control has an accessible name, works from the keyboard and looks right in both themes.
- An operation is a `Command` of `oxabl_schema_api`. The window, the MCP server and the command line all send it. No client has logic of its own.
- The window never waits on its own thread.
- The project is public. Use no names, paths or data from a private codebase. Fixtures are synthetic.
- Commits are conventional: `type(scope): message`, with a body that says why.

## Crates

| Crate | Holds |
| --- | --- |
| `api` | Commands, replies and data |
| `image` | A schema as content-addressed objects |
| `store` | The project file, with versions as layers |
| `migrate` | Changes, migrations, risks and scripts |
| `advise` | Findings, forecasts and relations |
| `link` | The database connection and its ABL program |
| `engine` | Runs commands |
| `mcp` | The MCP server |
| `docs` | The guide |
| `app` | The window and the command line |

## Checks

```sh
cargo xtask ci --changed   # the checks of what you changed
cargo xtask ci --list
```

`RUSTC_WRAPPER=kache` makes builds of several worktrees share their output.
