# Memories

The Memories page (`#/memories`) shows what an agent has stored, searches it and tells you whether the memory is healthy. The same page also has the tabs Dreams ([dreams.md](dreams.md)) and Media ([media-search.md](media-search.md)). The German version of this page is [../de/erinnerungen.md](../de/erinnerungen.md).

The page shows the memory of one agent at a time. With more than one agent, an **Agent** select at the top chooses whose memory you see; your choice is kept while you stay on the page. Without an agent there is no memory to show, see [agents.md](agents.md). A small line under the title says whether live updates are on. If the live channel is not available, use **Refresh**.

## Scopes

Every memory card belongs to one of three scopes, shown as a badge:

- **Agent-private** cards belong to this agent.
- **Workspace** and **User** cards live in shared pools. Sharing a card with `memory share` (see below) makes a shared card in one of them.

A shared card shows who shared it and from which source card.

## Health

The **Health** panel shows how ready the memory engine is: **Ready**, **Not ready** or **Degraded** with the reason, the process and its uptime, the state of the embedder and the reranker (ready, loading, warming up, failed, disabled), the schema of the store and whether a migration is needed, whether shared memory is supported, and the card counts per scope. **Archived (forgotten)** counts the cards that were forgotten. If your role may not read some part, the panel says so and shows the rest.

## Search

**Search memories** asks the memory the way an agent does. The search is semantic, so a short phrase often works better than a long one. Under the results, **Why these results** shows how the answer was built: the total time, the phases, the size cap, blocks that were clipped or dropped and the engine trace. It does not say which card produced which line.

## Cards

The list shows the cards of the chosen agent with a summary, the scope badge and the date. **Filter by topic** narrows it. The list loads 20 cards at a time and stops at 100; use the topic filter to reach older ones. A card opens in a detail view with the full text, **Id**, **Created**, **Origin**, **Epistemic status** and, for shared cards, **Shared by** and **Source card**. A card that was forgotten or never existed shows **Memory not found**.

The page only reads. To change memory you use the command line, see below.

## Reviews

When someone proposes a correction to a shared memory, it waits under **Reviews** as **Pending**, with the text before and after and who proposed it. The page lists proposals but cannot accept or reject them; that is done on the command line.

## Media

The tab **Media** shows the index for images, videos and audio next to the text index: on or off, provider, model, the counts of indexed, pending, failed and unsupported items and the progress of the backfill. Owner and Admin can pause and resume it and start a re-index, which asks you to type a confirmation word first. Everyone else sees the state only. The settings are in [media-search.md](media-search.md).

## Embedding model and reranker

The memory engine turns every memory into a vector with an **embedding model** and orders what a search finds with a **reranker**. Which ones run is set in `engine.embedding` and `engine.reranker`; without a setting it is multilingual-e5-small (MIT, 384 dimensions) with BGE-reranker-v2-m3.

The first-run wizard (`#/setup`) asks for both in its **Memory** step, right after you sign in and before the first agent is created. It offers the local models the memory engine can load:

- Embedding: EmbeddingGemma 2 (Apache-2.0, 768 dimensions, preselected), multilingual-e5-small (MIT, 384), Jina v5 Text Nano (768) and Jina embeddings v3 (1024). Both Jina models are CC BY-NC-4.0.
- Reranker: BGE-reranker-v2-m3 (Apache-2.0) and Jina reranker v2 base multilingual (CC BY-NC-4.0).

A non-commercial model needs the owner's confirmation in a dialog and is not offered for commercial use. When you continue, the wizard writes your choice into `engine.embedding` and `engine.reranker` (only what differs from what runs); the memory engine restarts and uses it from then on. A model that runs but is not in the list, a cloud embedding for example, is shown as **In use** and kept unless you pick another one. `plur1bus 1staid check` reports in `models.cache` whether the chosen local models are downloaded yet; they download at the first start that needs them.

The embedding model can only change while the memory holds no data. Every memory table is tied to the vector space it was created in, and creating an agent already creates its table. Once there is data, the wizard shows the model in use and offers only the reranker, and a web change of `engine.embedding` is refused with `E_CONFLICT`, reason `embedding-migration-required`. Moving existing memories to another embedding model is a re-embedding migration, see [reembed.md](reembed.md); `plur1bus config set engine.embedding…` runs it for you, up to the switch to the new model ([reembed.md](reembed.md#from-config-set)). The reranker holds no data and can change at any time.

A memory embedded with a non-commercial model keeps that model's licence acceptance: the engine loads the model only with it. While such a memory holds data, the wizard does not offer commercial use, and withdrawing the acceptance or choosing commercial use is refused with `embedding-migration-required`. Move the memory to a commercially usable model first, for example EmbeddingGemma 2.

## On the command line

```sh
plur1bus memory add --agent main "Staging runs on the small database"
plur1bus memory recall --agent main --joined "which database is staging"
plur1bus memory list --agent main --since 7d
plur1bus memory list --agent main --topic staging --limit 10
plur1bus memory show --agent main <id>
plur1bus memory correct --agent main <id> "Staging runs on the large database"
plur1bus memory forget --agent main <id> --yes
plur1bus memory share --agent main <id> --to workspace
plur1bus memory state --agent main
plur1bus memory propose --agent main <shared-id> "Corrected text" --note "Out of date"
plur1bus memory proposals list --agent main --status pending
plur1bus memory proposals accept --agent main <proposal-id>
plur1bus memory proposals reject --agent main <proposal-id> --note "Not correct"
```

- `memory add` stores a memory for an agent, `memory recall` returns what is relevant to a query. `--joined` prints the blocks as one text.
- `memory list` shows the cards of an agent: id, scope, who shared it and the summary. `--topic` cannot be combined with `--since` and `--until`. Both take epoch milliseconds or a relative value such as `30m`, `12h` or `7d`. Without a time flag the list covers all history.
- `memory correct` writes a corrected version of a card. `memory forget` forgets a card and prints the tombstone it wrote; in a terminal it asks first, in a script you pass `--yes`. The new engine (`engine.implementation: rust`) first shows which other cards belong to the same message, and you choose: only this card or the whole message. In a script `--whole-message` takes the whole message. Afterwards it says what is still there and which command removes it.
- `memory share --to` takes `workspace` or `user`. A card marked sensitive is not shared until a person confirms: a terminal asks, a script passes `--allow-sensitive` after the person agreed.
- `memory state` prints the card counts per scope and the tombstones.
- If memory is switched off for the workspace, these commands read and change nothing with the new engine and give the reason `workspace-policy-disabled`. Only `memory state` still prints its numbers.
- `memory propose` suggests a correction to a shared card instead of changing it. `memory proposals list` filters by `--status` (`pending`, `accepted`, `rejected` or `stale`); `accept` and `reject` settle a proposal, `reject` takes an optional `--note`.
- Switching to another embedding model has its own page, [reembed.md](reembed.md).

### When `memory add` could not store the text

Exit code 0 does not always mean the text was stored. The output says what happened:

| Answer | What `memory add` does |
|---|---|
| No core, or the core is stopping | writes the text to the journal; the core replays it at its next start |
| Nothing stored: `aborted`, `engine-closed`, `capture-incomplete`, `capture-failed`, `queue-full`, `queue-depth-evicted`, `capture-worker-unavailable`, an error or memory-pressure text, or any reason not listed here | writes the text to the journal |
| Nothing stored: `not_captured`, `workspace-policy-disabled`, `incognito`, `incognito-unclassifiable` | fails with `E_NOT_AVAILABLE` (exit code 2); no copy is kept |
| Nothing stored: `duplicate-turn`, `principal-agent-mismatch` | nothing more; sending it again would not change the answer |
| Nothing stored and no reason (already known, forgotten before, nothing worth keeping) | nothing more |
| Only part stored (for example `capture-incomplete` or `aborted`) | says so; not journaled |
| Still running after `core.capture.waitMs` (`pending`) | says it is not confirmed; not journaled |

A journaled text stays in the journal until a replay has stored it or found nothing left to store.

If capture is switched off on purpose, no copy of the text is kept and it is not stored later: add it again once capture is on. `not_captured` counts as such a case because the engine does not say whether capture was off or it gave up for another reason, for example on a time limit. One exception remains: a text journaled while no core was running, or refused for a passing reason before the engine looked at the workspace setting, stays in the journal and is stored once capture is switched on.

In the last two cases of the table check with `memory recall` or `memory list` before you add the text again. They are not journaled because a later replay could bring back something you have forgotten in the meantime.

The memory commands other than `add` and `recall` are marked experimental in the command reference. Your role and your rights on the agent decide what you may do; the server refuses the rest.

## What forgetting does

`memory forget` does not erase any text. The card is no longer used. The same wording is not stored again. Worded differently, the content can be stored again.

If you asked for a reminder of an appointment in the same message, that reminder stays and still comes up with its text. It is a card of its own, which you can forget as well.

If the card came from a message, that message stays in the log of your conversations. Whether it is still used depends on the engine:

- **Current engine (default):** dreams, episodes and background jobs can still use the message.
- **New engine (`engine.implementation: rust`):** new dreams, episodes and background jobs no longer use it, also when the card was only a piece of it. An episode is the summary of a conversation. If the message was in one, that episode stays hidden until it is built again without the message. For cards that you forgot with an older version or with the current engine, the new engine looks for the message in the background after it starts. If the card was only a piece of it, this holds from then on, and only if the message is found. If you say the same thing again after forgetting it, that is a new message: the new engine uses it again but makes no card of it. If it could not tell for certain which message the card came from, the new one stays hidden too. Earlier dreams made from the message or the card are no longer shown by the new engine, also when only a part of them came from it. The same goes for anything that was in turn made from such a dream. In the diary, “Eintrag entfernt” (entry removed) then stands in place of the dream. If you changed the entry yourself, it stays as it is.

This stays:

- the text of the card, in the database and in an archive on your computer,
- your chat history and the log that the memory keeps of your conversations,
- backups, including this text. If you restore one, what was forgotten stays forgotten, on a new computer too. If it was not forgotten yet when the backup was made, or the backup is from an older version, it comes back on a new computer,
- shared copies of the card, also of earlier versions; the new engine names those that can still be read and the command that takes them back,
- what was made from it before: dreams and the diary (the new engine no longer shows them but keeps their text), lines the agent learned about its tone, and notes on recurring topics.

So the content can show up again:

- A long message often becomes several cards: one with all of it and others with pieces. If you forget one, the others stay. The new engine names them, and with `--whole-message` it forgets them all.
- The same content can be in another message, for example in the agent's reply. That one is still used.
- Dreams can hold it in other words: all of them with the current engine, and with the new one those made from another message with the same content.
- It can be in the knowledge file of your workspace.
- It can come from the conversation you are in.

## Next

- Dreams, the background clean-up of memory: [dreams.md](dreams.md)
- Memory in images, video and audio: [media-search.md](media-search.md)
- Change the embedding model: [reembed.md](reembed.md)
- What stays on this computer: [privacy.md](privacy.md)
