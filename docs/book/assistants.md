---
title: AI assistants
summary: Let an AI assistant read and change a schema through the MCP server of the app, with examples of what to ask.
order: 14
---

The app runs an MCP server. An AI assistant that speaks MCP, such as Claude Code, can then use the app: read the schema, edit it, compare versions, plan migrations and read the health findings.

The assistant works on the project that is open in the app. You see its edits in the window as they happen, and you can undo them.

## Connect an assistant

The server listens on your computer only. Other computers cannot reach it. A client must send a token. The status bar shows the address of the server. **Settings** shows the address and the token, and lets you copy them.

For Claude Code, run this in a terminal. Use the address and the token that you copied:

```sh
claude mcp add --transport http oxabl-schema http://127.0.0.1:PORT/mcp --header "Authorization: Bearer TOKEN"
```

Replace `PORT` and `TOKEN`. Start a new Claude Code session. Ask it `What can you do with oxabl-schema?` to check.

Any other client that supports MCP over HTTP with a bearer token works in the same way.

## What an assistant can do

An assistant can do what you can do in the app, except that it cannot do what a connection forbids:

- Read the schema, a table, the versions and the relations.
- Search for a name, a label or a description.
- Edit the working copy, undo and redo.
- Commit, tag and restore.
- Compare two versions, a file or the database.
- Plan, save, export and simulate a migration.
- Read findings and forecasts, and apply a fix.
- Read rows and search the data of a connected database.

On a read-only connection it cannot load a migration or run a script. On a **Develop** connection it still has to give the name of the connection to do so, as you do.

The assistant can also read this guide.

## Ask for things

- "List the tables that have no unique index."
- "Which fields in the `order` table are mandatory and have no label?"
- "Compare the version tagged `release-11` with the working copy and tell me which changes can lose data."
- "Rename the field `cust-no` to `customer-number` in `customer` and show me the change."
- "Plan a migration from `release-11` to the newest version. Show me the risks and write the scripts."
- "Find the tables that look like they join to `customer`."

Look at what it changes before you commit.

## Keep it safe

- The token is a secret. Do not share it. It does not leave your computer.
- Keep connections read-only unless you need the assistant to load changes.
- A schema can hold names and labels that you do not want to share with an assistant that runs in the cloud. Check what your assistant does with what it reads.
