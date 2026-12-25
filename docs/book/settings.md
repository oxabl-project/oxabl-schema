---
title: Settings
summary: Choose the theme and text size, manage connections, run the server for AI assistants and allow folders for it, and find where the app keeps its files.
order: 15
---

Here you set how the app looks, manage your connections and turn on the server for AI assistants. Open **Settings** in the rail, or press `Ctrl+,`.

![The Settings screen](images/settings-light.png)

## Appearance

- **High contrast**: **System**, **High** or **Normal**. **System** follows the high contrast setting of your computer.
- **Theme**: **System**, **Light** or **Dark**. **System** follows your computer. The command palette has an entry for each.
- **Text size**: **Smaller**, **Larger** and **Default**, from 70 to 200 percent. `Ctrl++` and `Ctrl+-` do the same anywhere, and `Ctrl+0` returns to 100.

## AI assistants

- **Run the MCP server** turns the server on or off. The status bar says `MCP on` or `MCP off`; click it to come here. While an assistant applies a migration or runs ABL, Settings says so and offers **Stop**, and turning the server off asks first.
- **Address** is where the server listens, with **Copy**.
- **Claude Code** is the command that adds the server to Claude Code. The token shows as dots; the eye shows it, and **Copy** copies the whole command with the token.
- **Other clients** is the command of the bridge for clients that start a program: `oxabl-schema mcp-stdio`, or `oxabl-schema-cli mcp-stdio` on Windows.
- **Edit**, **Database**, **Rows** and **Programs** decide what an assistant may do besides reading. **Programs** lets it run ABL, which can do all that you can do.
- **Add folder…** allows a folder for an assistant besides the folder of the open project. You can also type the whole path of a folder in the box and press `Enter` or choose **Add**. **Remove** takes a folder out of the list. A change works at once.
- **New token** makes a new token. Clients with the old one stop working.

![The folders that an assistant may use](images/settings-folders-light.png)

See [AI assistants](assistants.md).

## Connections

Each saved connection, with its access and whether it is connected. **Connect** or **Disconnect**, **Change** and **Remove** act on one connection; **Remove** is off while it is connected. **Add connection** opens the dialog. See [Database connection](database.md).

## Where things are kept

The files are in the `oxabl-schema` folder of your user configuration folder: `~/.config` on Linux and `%APPDATA%` on Windows.

- `settings.json` holds the look, the recent projects, the switches and the allowed folders of the server, and for each project the tables that you pinned and the filters that you saved on Data. It keeps these for the last 16 projects.
  Two runs of the app keep each other's pins, filters and allowed folders. A `settings.json` that the app cannot read is kept as `settings.json.bad`, and the app says so when it starts with the defaults.
- `connections.json` holds the connections. It holds no passwords.
- `mcp-token` holds the token of the server. Only you can read it.
- `mcp-address` holds the address of the server while it runs, for the bridge. Only you can read it.

A project is the `.oxs` file where you saved it. See [Project files](files.md).
