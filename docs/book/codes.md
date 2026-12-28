---
title: Finding and risk codes
summary: Every finding code of Health and every risk code of a migration, with its level and what to do.
order: 23
---

Here you look up a code that Health or a migration shows. Codes never change. A code that is gone from the app is not reused.

## Finding codes

A finding has a level. **Hint** is worth a look. **Warning** is likely to matter. **Problem** breaks something or is about to. See [Health](health.md).

### From the schema

These need no connection.

| Code | Level | What it says | What to do |
| --- | --- | --- | --- |
| `AR001` | Warning | Object is in the Schema Area | Move it to an area of its own. |
| `AR002` | Hint | Table and indexes share an area | Keep the indexes in an area of their own. |
| `AR003` | Hint | Large object shares the table area | Give large objects an area of their own. |
| `FD001` | Problem | Table has too many fields | Split it, as a table holds at most 1,000 fields. |
| `FD002` | Hint | Table has too many fields for SQL | SQL reads at most 500 fields of a table. |
| `FD003` | Problem | Mandatory field starts unknown | New records fail until a value is set. Give the field an initial value. |
| `FD004` | Hint | Trigger has no checksum | Compile the trigger program again. |
| `FD005` | Hint | Text field has no useful width | Set a format that fits the data. |
| `FD006` | Warning | Maximum width is below the format | Raise the maximum width to fit the format. |
| `FD007` | Hint | Fields have no label | Labels name fields in screens and reports. |
| `FD008` | Hint | Fields have no description | Descriptions help the next person who reads the schema. |
| `FD009` | Hint | Tables have no description | Descriptions help the next person who reads the schema. |
| `FD010` | Hint | Tables have no dump name | Dump names keep data files predictable. |
| `FD011` | Problem | Dump name is used twice | Give each table its own. |
| `FD012` | Hint | Dates or numbers may be kept as text | Check the types, as typed fields sort and compare correctly. |
| `FD013` | Hint | Text may need a word index | Word searches on these fields read every record. |
| `FD014` | Warning | Field has the settings of a large object | Remove them: LOB-BYTES sets the width of the field, and a database drops the others. |
| `IX001` | Warning | Index repeats another index | Drop it to save space and speed up writes. |
| `IX002` | Warning | Table has many indexes | Drop the indexes that no query needs. |
| `IX003` | Hint | Index starts with a yes/no field | Two values split the rows poorly. Start with a more selective field. |
| `IX004` | Warning | Table has no unique index | Add a unique key so each record can be found. |
| `IX005` | Hint | Primary index is not unique | A unique primary index makes lookups exact. |
| `IX006` | Warning | Table has no index of its own | Reads scan the whole table. Add an index on the key fields. |
| `IX007` | Hint | Index is inactive | It is not kept up to date. Rebuild it or drop it. |
| `IX008` | Problem | Primary index is inactive | Queries lose their default path. Activate it or pick another primary index. |
| `IX009` | Problem | Index has too many fields | Split it, as an index holds at most 16 fields. |
| `IX010` | Warning | Index entry may be too long | Shorten the fields or their widths, as entries near 2,000 bytes fail. |
| `NM001` | Problem | OpenEdge refuses this name | Rename it, as the Data Dictionary does not load an ABL reserved word as a name. |
| `NM002` | Hint | Names have hyphens | SQL reads hyphens as underscores, so two names can collide. |
| `NM003` | Warning | Name is longer than 32 characters | Shorten it, as the dictionary and SQL refuse it. |
| `NM004` | Hint | Field name starts another field name | Abbreviated names in code may pick the wrong field. |
| `SC001` | Hint | Field may hold a secret | Check that it is hashed or encrypted. |
| `SC002` | Hint | Table is frozen | The dictionary blocks changes to it. Unfreeze it before a migration. |
| `SQ001` | Warning | Integer key may run out | Make the field INT64, as its sequence has no 32-bit limit. |

### From measurements

These need measurements of a live database. See [Read the measurements](measurements.md).

| Code | Level | What it says | What to do |
| --- | --- | --- | --- |
| `US001` | Hint | Index has no reads | Check for month-end jobs before you drop it. |
| `US002` | Hint | Table takes most reads | Check its queries and consider caching its rows. |
| `US003` | Hint | Table is read far more than written | Consider caching its rows. |
| `US004` | Hint | Reads may scan the table | Check the queries for a missing index. |
| `US005` | Warning | Index blocks split often | Rebuild the index or review its area. |
| `US006` | Warning | Buffer hit ratio is low | Raise the buffer pool or look for table scans. |
| `US007` | Warning | Area is nearly full | Add extents before it fills. |
| `US008` | Hint | Records per block is too high | Blocks hold far fewer records than the area allows. |
| `US009` | Hint | Records per block is too low | Blocks fill with record slots before they fill with data. |
| `US010` | Hint | Area is Type I | Type II areas keep the blocks of one table together. |
| `US011` | Warning | Sequence is near its limit | Raise the limit or make the key INT64. |
| `US012` | Warning | Transactions run long | They hold locks and the before-image file. |
| `US013` | Warning | Record lock waits are high | Shorten transactions or lock fewer records. |
| `US014` | Hint | Sessions wait on locks | Find the session that holds the record. |
| `US015` | Warning | Tables are outside the statistics range | The server counts reads of the tables it covers only. |
| `US016` | Warning | Indexes are outside the statistics range | The server counts reads of the indexes it covers only. |

## Risk codes

A risk belongs to one change in a [migration](migrations.md). **Online** says that the change can run while users are connected. **Recompile** says that programs which use the object must be compiled again. Where the app is not sure, the level is Caution.

| Code | Level | Online | Recompile | What it means |
| --- | --- | --- | --- | --- |
| `MG000` | Caution | No | No | The changes do not load as steps, so they all run offline. |
| `MG001` | Safe | Yes | No | A new table. |
| `MG002` | Safe | Yes | No | A new sequence. |
| `MG003` | Safe | Yes | No | A new field. Old programs keep working. |
| `MG004` | Safe | Yes | No | A new index that is inactive. |
| `MG005` | Caution | No | No | A new index is built after the post-deploy step. The app shows the `proutil idxactivate` line to run. It may run online on recent releases. |
| `MG006` | Safe | Yes | No | Labels, formats, help and other attributes of a field or an index change. This takes a short schema lock. |
| `MG007` | Caution | Yes | Yes | A validation expression or message changes. |
| `MG008` | Caution | Yes | No | A trigger changes. This is online only when every client runs OpenEdge 12.2 or later. |
| `MG009` | Caution | Yes | Yes | A field is renamed, or its name changes case. |
| `MG010` | Caution | No | Yes | A table, an index or a sequence is renamed, or its name changes case. |
| `MG011` | Data loss | No | Yes | A field and its data are dropped. |
| `MG012` | Data loss | No | Yes | A table and its rows are dropped. |
| `MG013` | Caution | Yes | Yes | An index is dropped. Programs that name it must be compiled again. |
| `MG014` | Data loss | Yes | Yes | A sequence and its current value are dropped. |
| `MG015` | Caution | No | Yes | A field gets another data type. The data moves through a new field with a copy script. |
| `MG016` | Data loss | No | Yes | A change that a `.df` file can make only by dropping and adding the field, so its data is lost. |
| `MG017` | Safe | Yes | No | An integer field becomes `INT64`. |
| `MG018` | Caution | No | Yes | The extent of a field changes. The data moves through a new field with a copy script. |
| `MG019` | Caution | Yes | Yes | A field is new and mandatory, or becomes mandatory. A script fills the rows that are there. |
| `MG020` | Caution | No | Yes | The case sensitivity of a field changes. Its indexes are built again offline. |
| `MG021` | Caution | No | Yes | The fields or the kind of an index change. It is built again offline. |
| `MG022` | Caution | Yes | No | A new primary index. |
| `MG023` | Caution | No | No | A new active index on a table that has rows, or an index that becomes active. It is built offline. |
| `MG024` | Caution | Yes | No | An index becomes inactive. Programs that use it fail until it is built again. |
| `MG025` | Caution | No | No | A `.df` file does not move an existing table or index to another area. The plan gives the `proutil tablemove` or `proutil idxmove` line, and a LOB field needs a dump and load. |
| `MG026` | Caution | Yes | No | The format or the width of a field gets narrower. A script lists the values that do not fit. |
| `MG027` | Safe | Yes | No | Attributes of a table change. This takes a short schema lock. |
| `MG028` | Safe | Yes | No | Attributes of a sequence change. This takes a short schema lock. |
| `MG029` | Caution | Yes | No | An index is new and unique, or becomes unique. A script lists the duplicate values first. |
| `MG030` | Caution | Yes | No | A decimal field gets fewer decimal places. Values are rounded the next time they are written. |
| `MG031` | Caution | Yes | No | The range of a sequence gets narrower, or its cycling changes. The next value can fail or repeat. |
| `MG032` | Data loss | No | Yes | A copy to the new field keeps less than the old field holds: elements, decimal places or time. A script exports the old values first. |

