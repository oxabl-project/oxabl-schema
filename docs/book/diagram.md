---
title: Diagram
summary: See the tables of a schema and the joins between them, move around a large schema, and save the diagram as SVG or DBML.
order: 12
---

Here you see how the tables join. Open **Diagram** in the rail, or press `Ctrl+4`.

![The Diagram screen](images/diagram-light.png)

The schema stores no relations, so each line is a join that the app guesses from the field names: a field with the name of the unique index of another table is a likely join, as the `OF` phrase of ABL assumes. Treat a line as a hint, and check it against your code.

## Two views

- **Neighbours** shows the table you picked, its parents on the left and its children on the right. With no table picked, it starts with the table that has the most joins.
- **All tables** shows every table. Tables with no join sit in a block at the end.

## Move around

- Drag to move, or use the mouse wheel.
- `Ctrl` and the wheel zoom around the pointer. **Zoom in** and **Zoom out** do the same.
- **Fit to the view** shows the whole diagram.
- **Find a table** goes to a table by its name.

Point at a line to read it, such as "Customer to Order by CustNum". `Tab` moves from table to table, and the lines of the table in focus stand out. `Enter` or a click opens the table on the Schema screen.

## Save it

- **Save SVG** writes the whole diagram as a picture: the tables that the view shows, with their joins, wherever you panned or zoomed.
- **Save DBML** writes every table, its fields, its indexes and the joins as DBML, which many diagram tools read.

## Limits

- The app finds at most 10,000 likely joins.
- It finds joins from names only. It does not read your code or your data.
