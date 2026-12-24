---
title: Command line
summary: Run the operations of the app from a terminal, for scripts and for checks in your build.
order: 15
---

The app program, `oxabl-schema`, can also run an operation and print its answer. It is the same operation that the window runs.

```sh
oxabl-schema --help
```

shows the commands that your version has.

## Typical uses

- Read a table of a project as text or JSON.
- Compare two versions and fail when something differs.
- Plan a migration and export it to a folder.
- Print the findings of a schema, for example in a build.

The answer goes to the standard output. A failure prints a short message and ends with a non-zero code.

## Exit codes

- `0`: the operation worked.
- Not `0`: it failed. The message says why.
