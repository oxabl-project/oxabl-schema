# Fuzz targets

`cargo xtask fuzz [TARGET] [--seconds N]` runs the targets with cargo-fuzz on nightly. `cargo xtask fuzz --list` names them. The nightly workflow runs each one.

| Target | Input |
| --- | --- |
| `agent` | Bytes from the runtime to the reader and parser of the link, and a protocol line round trip |
| `df` | Text to `Image::from_df`, then a `.df` round trip |
| `edit` | Structured edits of the sample schema, then apply and compare |
| `mcp` | Bytes to the MCP server as an HTTP request, a JSON-RPC message, or the arguments of a tool over the sample schema |
| `store` | Bytes to the project file reader |

`fuzz/seeds/<target>` holds the seed inputs. The grown corpus goes to `fuzz/corpus/<target>` and findings to `fuzz/artifacts/<target>`; git ignores both. Replay a finding with `cargo +nightly fuzz run <target> <file>`.
