# Fuzz targets

`cargo xtask fuzz [TARGET] [--seconds N]` runs the targets with cargo-fuzz on nightly. `cargo xtask fuzz --list` names them. The nightly workflow runs each one.

| Target | Input |
| --- | --- |
| `df` | Text to `Image::from_df`, then a `.df` round trip |
| `edit` | Structured edits of the sample schema, then apply and compare |
| `store` | Bytes to the project file reader |

`fuzz/seeds/<target>` holds the seed inputs. The grown corpus goes to `fuzz/corpus/<target>` and findings to `fuzz/artifacts/<target>`; git ignores both. Replay a finding with `cargo +nightly fuzz run <target> <file>`.
