# oxabl-schema

A desktop app for OpenEdge database schemas, for Linux and Windows.

Open a `.df` file or read the schema of a database. Browse it, edit it, keep versions, compare them, plan a migration and test it, check the health of the schema and the database, and let an AI assistant help. A project is one file.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/book/images/schema-dark.png">
  <img alt="The Schema screen with the Customer table open" src="docs/book/images/schema-light.png">
</picture>

This is an unofficial project. It has no affiliation with Progress Software.

## Install

Download the file for your system from the [releases page](https://github.com/oxabl-project/oxabl-schema/releases): a `.deb` or a `.tar.gz` for Linux, a `.zip` for Windows. Check it against its `.sha256` file. See [Install](docs/book/install.md).

To build it yourself you need a recent stable Rust toolchain:

```sh
cargo build --profile dist -p oxabl-schema
```

The program is `target/dist/oxabl-schema`.

## Quick start

1. Start `oxabl-schema`.
2. Choose **New from .df**, or drop a `.df` file on the window. The project is saved next to the file, as a `.oxs` file.
3. Press `Ctrl+K` to find a table, change a field, then choose **Commit** to keep a version.

A connection to a database is optional. It lets the app read the schema, show data, measure the database and test a migration.

## Guide

The guide is in the app: press `F1` on any screen, or open **Guide**. It is also at [docs.oxabl.org/schema](https://docs.oxabl.org/schema/). Its pages are the files in [`docs/book`](docs/book).

## Contribute

[`AGENTS.md`](AGENTS.md) holds the rules of the code, and `cargo xtask ci --changed` runs the checks of what you changed.

The docs site takes the guide from this repository. With this repository at a release tag, such as `v0.1.0`, and a clone of [oxabl-docs](https://github.com/oxabl-project/oxabl-docs) beside it on a branch, replace the pages of the site with the guide:

```sh
rm -r ../oxabl-docs/src/content/schema
cargo xtask docs-export ../oxabl-docs/src/content/schema
```

The pictures come from [`docs/shots.rs`](docs/shots.rs) and [`docs/shrink.sh`](docs/shrink.sh).

## Licence

MIT. See [LICENSE](LICENSE).
