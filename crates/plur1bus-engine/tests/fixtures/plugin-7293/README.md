# Fixture: PLUR1BUS plugin 7.29.3 installation

`schema.json` describes the `memories` table of the PLUR1BUS memory plugin at tag `v7.29.3`
(commit `242261c17b886685960251de58427f4a99c2107d`): column names, types and order, the
`addColumns` list with its SQL defaults, the share and media columns, and the scalar indices.
`sources` in that file names every plugin file (with git blob id and lines) the format was read
from. No plugin code is part of this repository, and the plugin was not run.

`tests/support/plugin_7293.rs` builds an installation from it at test time. Nothing binary is
checked in; every value is invented.

## Two layout forms

| Form | How it arises | Columns | Nullability | Numbers in the plugin columns |
| --- | --- | --- | --- | --- |
| fresh | 7.29.3 creates the table from its seed row | 85 in seed order, the 16 newer ones in between | all nullable | `Float64` |
| migrated | a table with the 69 baseline columns, then opened by 7.29.3 | 69, then the 16 appended in `addColumns` order | appended ones not nullable | `Int64` (SQL literal `0`) |

## Grown forms

A table older than a baseline column gets it from `addColumns`: required, at the end, typed by
the SQL literal (`''` text, `0` `Int64`, `0.0` decimal, `false` boolean). `grownForms` in the
schema file holds the 79 columns 7.29.3 appends, the seed rows of four earlier versions (6, 11,
68 and 70 columns) and the two columns `lib/db-adapter.js` adds its own way (`confirmed` as
`Int64`). `build_grown` creates one table per seed; `tests/store_grown_columns.rs` reads them.

## Content

| Store | Form | Rows (physical / active / archived / superseded / deleted) |
| --- | --- | --- |
| `agent-alpha` (reminder, chunk group with `sourceMessageId`) | fresh | 13 / 10 / 1 / 1 / 1 |
| `agent-beta` | migrated | 5 / 2 / 1 / 1 / 1 |
| shared workspace pool | fresh | 2 / 1 / 0 / 0 / 1 |
| shared user pool | migrated | 3 / 3 / 0 / 0 / 0 |

## Who a row names

One card per way the plugin writes a row (the constants in the builder):

| Row | `agentId` | `workspaceId` / `workspaceKey` | `ownerUserId` | Written by |
| --- | --- | --- | --- | --- |
| captured automatically | empty, `storedBy` only | empty / empty | empty | `engine/capture/capture-turn.js` |
| saved with the tool | set | empty / empty | empty | `engine/create-engine.js` `resolveStoreScopeAccess` |
| shared in the workspace | set | the same full identity in both | empty | `lib/shared-memory.js` |
| shared with the person | set | empty / empty | `user:v1:` | `lib/shared-memory.js` |
| reminder | empty, `storedBy` only | empty / the bare directory | `user:v1:` or empty | `lib/reminder-store.js` |
| dream, one per partition | set | by partition | by partition | `lib/dreaming/dream-narrative.js`, `rem-dream.js` |

Beside the stores: `_schema.json`, `_tombstones/` and `_proposals/` (siblings of the base path),
`_neo/`, `_media/agent-alpha/`, `_semantic-lens/`, and one workspace with `memory/episodes/` and
`.adaptive-learning/merge-proposals.jsonl`.

## When the plugin moves on

What 7.29.5 to 7.29.7 change is in `../plugin-7297`.

`schema.json` is a transcription, so a new plugin column goes unnoticed until someone compares.
For a new plugin version, compare the seed row and the `addColumns` list of
`engine/store/memory-db.js` with `columns` and `migrationAppend`, and update the pinned blob ids.
