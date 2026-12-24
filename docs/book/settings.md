---
title: Settings
summary: Choose the theme and the text size, and find where the app keeps its settings and your connections.
order: 17
---

Open **Settings** in the rail, or press `Ctrl+,`.

## Appearance

- **Theme**: light, dark, or the theme of your system. The default follows the system. The command palette has an entry for each.
- **Text size**: from 70 to 200 percent, in steps of 10. Make it larger or smaller with `Ctrl++` and `Ctrl+-`. `Ctrl+0` returns to 100.

## Connections

The saved [connections](database.md).

## MCP server

Whether the server for [AI assistants](assistants.md) is on. The status bar says `MCP on` or `MCP off`.

## Where things are kept

Both files are in the `oxabl-schema` folder of your user configuration folder. That is `~/.config` on Linux and `%APPDATA%` on Windows.

- `settings.json` holds the theme, the text size and the recent projects.
- `connections.json` holds the connections. It holds no passwords.

A project is the `.oxs` file where it was saved. See [Project files](files.md).
