---
title: Diagram
summary: See the tables of a schema and the joins between them.
order: 11
---

Open **Diagram** in the rail.

The diagram shows tables and the joins that the app guesses between them. The schema itself holds no relations, so each join is a guess from the field names: a field with the name of the unique index of another table is a likely join, as the `OF` phrase of ABL assumes.

Each join has a confidence between 0 and 1000. A higher number means that more of the fields match. Treat it as a hint and check it against your code.

## Use it

1. Pick a table to start from.
2. Follow a join to its other table.
3. Click a table to open it on the **Schema** screen.

For a schema with thousands of tables, start from one table. The diagram does not draw every table at once.

## Limits

- The app finds at most 10,000 likely joins.
- It finds joins from names only. It does not read your code or your data.
