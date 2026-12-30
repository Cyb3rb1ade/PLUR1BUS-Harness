# Fixture: tables the PLUR1BUS plugin 7.29.5 to 7.29.7 has opened for writing

`schema.json` holds what these versions change of the `memories` table that `../plugin-7293/schema.json`
describes: two nullable text columns, where they stand in the seed row and in the `addColumns` list, and the
column `migrate-legacy-shared --apply` appends. It was read at tag `v7.29.7` (commit
`d3b94250389c58a744c1f7700a402b3d23f8b337`); every file it names has the same blob in 7.29.5 and 7.29.6. No
plugin code is part of this repository, and the plugin was not run.

`tests/support/plugin_7297.rs` builds one table for each way there: created by such a version, or by 7.29.3,
by one before 7.21.2 or by an even older one, then extended at once or in two steps, with the share columns
before or after, with `lib/db-adapter.js` first, cut off between the two columns, as the copy of a re-embedding
that was under way, and with the column of the share migration. Every value is invented.

| Card | Written | Holds in the new columns |
| --- | --- | --- |
| 71 | before the version with the columns came | NULL where the table is older than they are |
| 72, 73 | since | a receipt, a hash and the name of a shared copy |
| 74 | since | nothing: empty text, `{}` for the marker |

For a new plugin version compare its seed row and its `addColumns` list with both files.
