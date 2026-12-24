---
title: Command line
summary: Start the app from a terminal with a project file or a .df file, and what the options do.
order: 15
---

Start the app from a terminal:

```sh
oxabl-schema
oxabl-schema project.oxs
oxabl-schema schema.df
```

- With no file, the app shows the start screen.
- With a `.oxs` file, the app opens that project.
- With a `.df` file, the app makes a project next to the file, with the same name and the ending `.oxs`, and opens it.

`oxabl-schema --help` prints these lines.

Only the first file counts.
