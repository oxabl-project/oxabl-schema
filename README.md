# oxabl-schema

A desktop app for OpenEdge database schemas, for Linux and Windows.

Open a `.df` file or read the schema from a database. Browse it, edit it, keep versions, compare them, plan a migration, check its health, and let an AI assistant help. A project is one file.

<!-- Screenshot: the schema screen, with a table open. Save it as docs/screenshot.png and show it here. -->

This is an unofficial project. It has no affiliation with Progress Software.

## Install

Download the archive for your system from the [releases page](https://github.com/oxabl-project/oxabl-schema/releases). Check it against its `.sha256` file, unpack it and run `oxabl-schema`.

To build it yourself you need a recent stable Rust toolchain:

```sh
cargo build --profile dist -p oxabl-schema
```

The program is `target/dist/oxabl-schema`.

## Quick start

1. Start `oxabl-schema`.
2. Choose **New from .df file**, or drop a `.df` file on the window.
3. Pick where to save the project. It is a `.oxs` file.
4. Press `Ctrl+K` to find a table, change a field, then choose **Commit** to keep a version.

A connection to a database is optional. It lets the app read the schema, show data, measure the database and test a migration.

## Guide

The guide is in the app, behind the `?` button and in **Guide**. It is also at [docs.oxabl.org/schema](https://docs.oxabl.org/schema/). Its pages are the files in [`docs/book`](docs/book).

## Contribute

[`AGENTS.md`](AGENTS.md) holds the rules of the code, and `cargo xtask ci --changed` runs the checks of what you changed.

## Licence

MIT. See [LICENSE](LICENSE).
