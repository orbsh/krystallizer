# SEAM — a Consumer's Operations Against k10r's Interfaces

> **Languages:** [English](SEAM.md) (primary) · [中文](SEAM.zh-CN.md)

What this page is: the **inventory**. Which door a consumer knocks on, what
that door maps to inside k10r, and whether the door exists yet. The design
behind each door lives in the ADRs (`docs/adr/`); the schemas live in
`docs/MODELING.md`; this page only states the correspondence, so that a
change on either side has one place to look.

Today there is exactly one consumer: **gravity** (the turn executor). Its
operations are listed below; a second consumer (a memory-primary program, an
agent with no turn loop) joins by adding a section, not a new mechanism.

## 1. k10r's doors, as implemented

Routes are declared in `crates/mem-server/src/lib.rs` (the router block);
primitives in `crates/mem-core/src/`.

**How the doors are opened.** `crates/mem-server` is a library, so the doors exist
as soon as somebody hosts the router; the hosted form is the binary **`krystallizer`**
(`crates/mem-server/src/main.rs`, `[[bin]]` in that crate's manifest, named after the
project so a process manager shows the project rather than the crate):

```
krystallizer [--config <path>] [--addr <ip:port>]     # default 127.0.0.1:7760
```

The service's parameters are ONE file, `krystallizer.kdl`, and it is read from the
directory the BINARY lives in unless `--config` names another — a deployment ships
the two together, so a supervisor's command line states no policy. What the file
carries: `storage.data-dir` (the database's directory, `$HOME` allowed), the
`embedding` engine — the built-in model in-process (`mode "local"`) or an OpenAI-shaped
embeddings service (`mode "remote"`), both attached and PROVEN at boot, so a missing
artifact or an unreachable service is a boot failure rather than rows landing with
empty vectors — the `compression` numbers, and the `logs` ceiling. Two flags remain
because neither is a policy: which config, and where the door listens. A missing
config is a boot failure that names the file —
never a fallback, because a service that creates a database in whatever directory it
was started from loses data the next time it starts somewhere else. The address
printed is the BOUND one, so `--addr 127.0.0.1:0` (OS-picked port) still tells a
supervisor where to look.

**Two classes of door, and they are not interchangeable.**

- **The CORE API** — what a consumer's operation actually runs on: the loop's
  context read and appends, the memory answer, the exact identity entrance, the
  counter a caller reports, the code store. These doors' SHAPES are contract:
  a change is an ADR-level decision, and a consumer's turn path may only use
  these.
- **The ANALYSIS API** — read-only inspection for audit, visualization and
  debugging: the raw graph, the landing in isolation, one hop, the unrouted
  core reads. It is a SECOND-CLASS surface: its shape may change as the
  analysis needs it, it is never on the model's tool list, and nothing in a
  consumer's turn loop may depend on it.

The line exists because internal structure may appear INSIDE a core result
(node ids, edge ids, the community id) as handles, while MAINTAINING that
structure is never a consumer's chore. A door that asks the consumer to list,
pull, fix up or write back k10r's own indexing is therefore not a door of
either class — it is a design error, and the consolidation doors that used to
sit here were exactly that (retired 2026-10-20).

### 1a. Core API — `/channels`, `/members`, `/memories`, `/tasks`, `/code`, `/runs`

| Door (HTTP) | mem-core primitive | Table (ns) | Status |
|---|---|---|---|
| `POST /channels/{c}/messages` | `ChannelStore::append` | messages (33) | landed |
| `GET /channels/{c}/messages` | `ChannelStore::history` — the PEOPLE's view (ADR-0009 §4): every record in log order, attributed by name, no checkpoint, no summary, no merging | messages (33) + members (42) | landed (2026-10-20) |
| `GET /channels/{c}/members/{m}/session?format=&ts_ms=&scope=&q=` | `channel::fetch_full` + `view::assemble` (head → checkpoint → increment) + `render::render_head`; `compress::evaluate` runs at the read and its verdict rides `tails: [{name, prompt, from_*, to_*}]` (ADR-0017: the operation table) — the engine first opens the in-flight node at that split (empty summary = the marker, surfaced as the DTO's `compressing`; the marker carries the store's clock, so past one prompt-cache lifetime it stops holding the span and the DTO reports it false); the node's `suggested_*` (the cut that pass would have chosen) rides the same DTO; `note_read` stamps THAT member's cursor (the cache clock measures against it; single-user + agent: the log's last record when no row exists); `scope` names the memory the HEAD and `owed` are read from — and it is the ROW's (`ChannelRow::scope`), not the caller's: a query that names a different corpus is refused (400) rather than served, because one channel answering from two corpora is the bug that column removes. A row written before the column existed (scope 0) still follows the query, and `POST /channels/backfill?scope=` stamps it. `q` is the user's UTTERANCE (ADR-0031 §6): when present, one `view::background` recall with those words is the DTO's `background` block — landing → the landed community, the recall door's shape (`text` under a text format, `facts` under `struct`; `null` when the read names no utterance or nothing landed), budget-capped by `RECALL_BUDGET`; the read's `ts_ms`, when given, counts the shown facts as reads | messages (33) + checkpoints (34) + cursors (39, multi-party) + the head's facts (36/37) | landed (view shape 2026-10-20; compression verdict 2026-10-20; utterance-keyed background 2026-12-30) |
| `POST /channels/{c}/members/{m}/checkpoint` | `ChannelStore::complete_checkpoint` — the body is the SUMMARY plus, optionally, the cut the pass would have chosen (`suggested_ts` + `suggested_sub`); it fills the open row at the split k10r served, and the suggestion is validated against that span (400 when no row is open, 400 when the cut lies outside it) | checkpoints (34) | landed (2026-10-20; two products 2026-10-26) |
| `POST /channels/{c}` / `GET /channels/{c}` | `ChannelStore::put_channel` (body `{app_id, scene, created_ms, solo?, scope?, subject_kind?, subject_id?, closed_ms?}`; idempotent on the id, and a field the caller does not state keeps what the row says — except `created_ms`, which never moves) / `ChannelStore::channel` (the row, 404 when absent) | channels (45) | landed (2026-11-04; corpus + subject 2026-12-01) |
| `POST /channels/{c}/close` | `ChannelStore::close_channel` (body `{ts_ms?}`; writes the moment once — a second close returns the stored one; 404 for a channel nobody opened) | channels (45) | landed (2026-12-01) |
| `POST /channels/backfill?scope=` | `ChannelStore::backfill_channel_scopes` (stamps the corpus onto rows written before the column existed; answers `{stamped}`) | channels (45) | landed (2026-12-01) |
| `GET /channels?app=&solo=&subject=` | `ChannelStore::channels_of_app` (equality on the row's `app_id`), `channels()` (the scan), or `channels_of_subject` (the `by_subject` face: "which channel is about this task/person/team") — one listing shape, with `solo` applied on top | channels (45) | landed (2026-11-04; the subject probe 2026-12-01) |
| `POST /channels/{c}/members` / `GET /channels/{c}/members` | `ChannelStore::join` (identity row + membership, one batch) / `ChannelStore::members` (prefix over `memberships`) | members (42) + memberships (46) | landed (2026-11-04) |
| `GET /members/{m}/channels?app=&solo=` | `ChannelStore::channels_of(member)` — the `by_member` lead face, then the channel row's own filter | memberships (46) + channels (45) | landed (2026-11-04) |
| `GET /members?name=` / `GET /members/{m}` | `ChannelStore::members_named` (exact match; no name = `all_members`) / `ChannelStore::member` (404 on an unknown id) | members (42) | landed (2026-11-04) |
| `POST /teams` / `GET /teams` / `GET /teams/{id}` | `ChannelStore::put_team` (body `{display_name?, team_id?, created_ms?}`; a second registration renames and keeps the first clock) / `teams` (the directory) / `team` (404 when absent) | teams (48) | landed (2026-12-01) — identity only: who is IN a team is an ordinary fact, not a door |
| `GET /runs/{scope}` / `GET /runs/{scope}/{id}` / `PUT /runs/{scope}/{id}` | `GraphStore::runs_of` (the scope's run summaries) / `run` (a snapshot + its revision) / `put_run_if` (opaque bytes, conditional on the revision the caller last read) | runs (47) | landed (2026-11) |
| `POST /memories/{scope}?by=&vis=` | `GraphStore::ingest_as` per ELEMENT of the array (each element IS the 8-slot tuple; `scope` is the path). `by` is the member speaking (nil = the deployment) and `vis` is `open` (default) or `private`, both stated ONCE for the batch — the speaker is the REQUEST's, like `ts_ms` on a checkpoint, so the tuple keeps its 8 slots. A value that is not a uuid, or a visibility that is not one of the two words, is a 400 naming the value. Plural 2026-10-22: a malformed element answers `refused` with the core's own reason and the rest still land; only a body that is not an array is a 400. 2026-12-01: the door runs THREE phases — `missing_embeddings` (locked), the model with no lock held, `ingest_prepared_as` (locked) — so a batch of new names does not hold the store across its forward passes | entities (36) + facts (37) | landed (2026-10-17), plural (2026-10-22), split (2026-12-01), speaker (2026-12-01) |
| `POST /memories/{scope}/merge` (body: `{loser, survivor}`) | `GraphStore::merge` — ONE batch for the whole fold: okm's `replace_fragment_into` encodes the edges (repointed WITH their payloads; an edge between the pair becomes a self-loop and dies; two edges landing on one head collapse to the incumbent's payload), then the loser's entity row and its vector go into the same batch, and one `commit_batch` lands it (2026-12-01 — two commits left a window where the row outlived the edges). The answer reports `repointed` / `collapsed` / `absorbed`, because a merge that absorbed four duplicate assertions is not the merge the caller asked for | entities (36) + facts (37) + node vectors (43) | landed 2026-11-18; one batch 2026-12-01 |
| `POST /memories/{scope}/split` (body: `{node, name, kind, moving: [key_hex]}`) | `GraphStore::split` — okm's `repoint`: the caller NAMES which edges change hands (that is judgement), and the new entity's row (with its sheet and vector) plus the graph change land in ONE batch, so a refusal mid-loop leaves nothing behind. A hex that names no fact is a 400 and nothing is written; an edge that does not touch the node, or one that would duplicate an existing head, is refused by the core | entities (36) + facts (37) | landed 2026-11-18; one batch 2026-12-01 |
| `POST /memories/{scope}/recall` (body: an array of `{q, k, ts_ms, format}`) | `GraphStore::recall` per query, answered as an array in the same order"
 (landing → the landed COMMUNITY's bucket → one representation: the rendered, id-bearing text or, under `format=struct`, the data alone; ranked by weight, capped by `budget`; no engine = an empty answer) | entities (36) + facts (37) | landed (2026-10-20) |
| `GET /memories/{scope}/entities/{name}` | `GraphStore::entity_by_name` (the exact name/alias entrance; 404 on an unknown name) | entities (36) | landed (2026-10-17) |
| `POST /memories/{scope}/edges/{id}/touch` (body `{ts_ms, gesture?}`) | `GraphStore::touch` — the gesture word maps beside `Touch` (`mem_core::Gesture`): `stay` = a READ, `cite` = a CONSULT (the counter a caller-reported tool consult moves; an absent gesture keeps that consulting form); counters bump, weight folds; an unknown word is 400 (a correction is a graph write, not a gesture); 404 for an unknown edge or another scope's | facts (37) | landed (2026-10-19); gestures 2026-12-30 |
| `POST /code/{scope}` | `GraphStore::put_code` (vertex + sheet) — with `code_id`: `put_code_revision` | code (35) + entity (36) | landed (ADR-0023; revisions 2026-10-31) |
| `GET /code` | — WITHDRAWN 2026-10-20 (no client ever read it; `GET /code/{id}` is the read gravity makes) | code (35) | gone |
| `GET /code/{scope}/{id}` | `GraphStore::code` — the CURRENT version, `(rev, row)`, source included | code (35) | landed |
| `GET /code/{scope}/{id}/{rev}` | `GraphStore::code_at` — one exact version (the audit read) | code (35) | landed |
| `POST /code/{scope}/{id}/touch` | `GraphStore::touch_code` — one invocation record (`attempt` / `success`) on the vertex's counters | entity (36) | landed 2026-10-31 |
| `GET /export` | ONE `tar.zst` (ADR-0013 §2): `<table>/data/<table>.parquet` beside each table's Delta log, `catalog.parquet` at the root. Built under one lock pass in a temp directory, served only when COMPLETE; `Content-Disposition: krystallizer-backup-<ts>.tar.zst`. Paths inside the metadata are table-relative, so the file reads after being moved | all tables | landed 2026-10-22 |
| `POST /import` | the same bundle back, restored in catalog order through the live write contracts (merge by key, no delete), then every issuer reseeded from the store; answers per-table row counts | all tables | landed 2026-10-22 |
| `GET /export/{table}` | one table by NAME as Parquet (okm's bridge reading the row declaration; declared fields + a `variant` column for the dynamic segment; `Content-Disposition: <table>.parquet`). Edges export as the edge table okm's `Graph` builds: `(src_table, src_pkey, dst_table, dst_pkey, predicate)` + declared fields + props variant. `log__reduces` / `code__reduces` are the derived reduce tables. 404 = no such name (points at the catalog), 200 + empty file for an empty table | every table | landed 2026-10-21 |

Withdrawn from this class (2026-10-19, with flat memory): `POST /memory`,
`GET /memory/{user_id}/search?q=`, and `MemoryStore::forget` / `list` /
`stats` — the graph is the carrier (ADR-0001).

Declared, not yet a door (core side, later phases): initialization-memory
assembly (rides the session projection's head, ADR-0001/0008), task vertices +
`task_links` edges and task instance state (the third interface surface,
ADR-0001; gravity ADR-0003 §3/§4).

**Internal diagnostics have NO door.** The structured log (ns 41, ADR-0011) is
written by k10r itself and read only through a future analysis-class door; it is
never on a consumer's turn path and never a tool.

### 1b. Analysis API — `/graph`

**Every door below that answers with FACTS takes `?viewer=<member uuid>`** (2026-12-01). Absent is the DEPLOYMENT — the operator of the scope, which sees everything it holds, so every existing caller behaves exactly as before. Present is one member, and the one rule applies: an OPEN fact is for the scope, a PRIVATE one (`vis = 0`) is visible to its author and to the deployment only. An invisible fact answers ABSENCE (404 on a named fact, an empty row in a listing) — never a refusal, because "there is something here you may not read" is itself a disclosure. `?viewer=` on the landing also decides what may LAND: a node whose facts the reader cannot see is not a landing at all. There is no organisation or hierarchy in this filter: a scope IS the organisation, so an outside party is isolated by not having the scope.

| Door (HTTP) | mem-core primitive | Table (ns) | Status |
|---|---|---|---|
| `GET /graph/{scope}?viewer=` | `GraphStore::scope_entities` + `scope_facts` (one scope as nodes + links — the renderer's bulk read; nodes carry `community_id`) | entities (36) + facts (37) | landed (2026-10-17); viewer (2026-12-01) |
| `POST /graph/{scope}/search?viewer=` (body: an array of `{q, k}`) | `GraphStore::retrieve` (the landing ALONE: node vectors, inner product, the 0.35 floor; no engine = 200 + `[]`) — what `recall` does before it answers; a node with no visible fact for the viewer does not land | entities (36) | landed (2026-10-19); viewer (2026-12-01) |
| `GET /graph/{scope}/entities/{node_id}/edges?viewer=` | `GraphStore::out_facts` (one hop, both endpoints resolved) — inspection, and a caller's own composition starts here | facts (37) + entities (36) | landed (2026-10-17); viewer (2026-12-01) |
| `GET /graph/{scope}/entities/{node_id}/anchored?viewer=` | `GraphStore::anchored` — the entity-anchored entrance (PLAN 4b): the facts touching the node, then its `community_id` slice, heaviest first; 404 for an unknown node | entities (36) + facts (37) | landed (2026-10-20); viewer (2026-12-01) |
| `GET /graph/{scope}/timeline?k=&viewer=` | `GraphStore::timeline` — the temporal entrance: the scope's facts by `since`, newest first, walked over the `by_since` face (scope-blind: other scopes' keys are skipped) | facts (37) | landed (2026-10-20); viewer (2026-12-01) |
| `GET /graph/{scope}/trail?since=&until=&k=&viewer=` | `mem_core::trail::trail` — one scope's operations along time (ADR-0031 §5): the channel-log `record`s of the channels whose row names the scope, the `assert`s (each fact at its `since`, counters as they stand) and the `access`es (ring slots, second precision, kind not kept); time ascending, ties records → asserts → accesses; `since` inclusive / `until` exclusive; `k` keeps the window's newest N (default 200); viewer filters the facts | messages (33) + channels (45) + facts (37) | landed 2026-12-30 |
| `GET /graph/{scope}/chain?from=&kind=&hops=` | `GraphStore::chain` — the causal entrance: one named predicate followed hop by hop, cycle-safe and bounded; the `depth` in each row is the walk's order | facts (37) + entities (36) | landed (2026-10-20) |
| `GET /graph/{scope}/facts/{edge_id}` | `GraphStore::fact_in_scope` — the DETERMINISTIC read: the same `edge_id` the write answered with, no query and no embedding; the scope is checked against the edge's own endpoint, so another scope's id is a 404 (the address of a reference link). The answer carries the assertion's `by` (`null` = the deployment) and its `vis` (`1` open / `0` private), because a rule whose input cannot be read is not a rule yet | facts (37) | landed (2026-10-20); speaker (2026-12-01) |
| `DELETE /graph/{scope}/facts/{edge_id}` | `GraphStore::withdraw` (okm's `retract`: row + every derived face entry in ONE batch; 204, or 404 when the id names nothing here) | facts (37) | landed (2026-10-20) |
| — no route | `entity` / `entity_props` / `fact` / `fact_props` / `typed_out` (the rest of the core's READ primitives) | fact graph (36/37) | core landed, no route — audit reads |
| `GET /graph/{scope}/top?k=` | `GraphStore::top_by_weight` (the scope's heaviest facts, weight-descending, ties by edge id; the ordering is the declared `by_weight` face — ADR-0005's `W:{weight}:{edge_id}`, maintained on every write — and the RESULT is bounded by `k`) | facts (37) | landed (2026-10-20; O(k rows) + O(scope keys) via the `by_scope_weight` face — the lazy key walk is still owed in okm-core) |

`in-process` is not a second door: `InProcessSurface` links the same
primitives in the caller's process (a same-machine deployment detail); HTTP is
the single cross-process form (ADR-0007 as revised).

**Fact-shaped payloads carry the endpoint as a pair, not one id (ADR-0014).**
`node_id` is the entity's id and is `null` when that end is a USER node; there
`user: [channel, member]` names the person and `name` is its display name from
the identity row. A consumer that keyed on `node_id` (the visualization door's
`links[].source` / `target`) must accept the null: identity is not scoped to the
corpus, so it has no entity id to report.

## 2. gravity's operations → the door each one uses

Every operation in this table rides a CORE door (§1a); the analysis class
(§1b) appears nowhere in a consumer's turn loop.

| gravity operation | gravity-side name | Door | mem-core primitive | Status |
|---|---|---|---|---|
| Turn-start projection read (the head is TEXT k10r rendered, in the format gravity's config names; `struct` is refused there), plus the utterance-keyed background (ADR-0031 §6) | `MemorySurface::fetch_session` | `GET /channels/{c}/members/{m}/session?format=&q=` | `ChannelStore::fetch_full` + `render::render_head` + `view::background` (when `q` names the user's utterance) | landed; the signature does NOT move with the pointer ruling — the read is an act BY that member (its cursor is stamped, its projection is the answer). gravity passes the utterance as `q`, places the `background` block before the user's message, writes it as the turn's first row (role system, kind BACKGROUND) and keeps it in the close's keep list; `recall_memory` stays for mid-turn follow-ups (2026-12-30) |
| Turn open / append / close — the store mints the turn id AT THE FIRST WRITE (the row that opens the turn, i.e. the user's message), every later row of the turn writes under it, and the turn closes with ONE `kind = FINAL` record naming the RECORDS to keep; the store collapses the rest (ADR-0024) | `ChannelStore::append_opening` / `append` / `close_turn` | `POST /channels/{c}/messages` (no `turn_id` = open, with it = append), `POST /channels/{c}/turns/{t}/close` | `MessageKey`, `kind::FINAL`, `Collection::purge` | landed |
| Compression landing (summarize + the cut it would have chosen) | gravity's tail branch (`compress`) | `POST /channels/{c}/members/{m}/checkpoint` | `ChannelStore::complete_checkpoint` | landed both sides 2026-10-26 (ADR-0017) |
| Task progress (one task row per step; read with the turn-start projection, completion written at the call site) | ADR-0003 §3/§4 | read side rides `GET /channels/{c}/members/{m}/session`; the task doors are `POST /tasks/{scope}` (body may name `task_id`, a uuid7; the answer carries it), `POST /tasks/{scope}/{id}/move`, `GET /tasks/{scope}?state=` — every task row carries its `task_id`, its identity outside the node-id space | task vertices + `task_links` edges in the same graph as the facts; the state sheet in ns 44 | landed 2026-10-27 (ADR-0021); the identity 2026-12-01 |
| `recall_memory` — long-term facts | tool face (landed 2026-10-26, gravity ADR-0004) | `POST /memories/{scope}/recall` (landing + the landed community, rendered)"
 beside `GET /memories/{scope}/entities/{name}` (the exact entrance) | `GraphStore::recall` / `entity_by_name` | graph doors landed (2026-10-20); the tool face landed 2026-10-26 (gravity ADR-0004) |
| `commit_memory` — write facts | tool face | `POST /memories/{scope}` | `GraphStore::ingest(fact)` | door landed (2026-10-17); the tool landed 2026-10-26 (gravity ADR-0004) |
| `resolve_skills` — the selectable skill list | tool face (landed 2026-10-26, gravity ADR-0004) | `POST /skills/{scope}/resolve` (ADR-0015) | `GraphStore::resolve_skills` — retrieval filtered to the `skill` kind, the `by_kind` scan as the fallback | landed 2026-10-26; the node it lists is ADR-0015's, the walk over it is gravity's |
| `invoke_skill` — the skill row it walks | tool face | `GET /skills/{scope}/{node_id}` | `GraphStore::skill` | landed 2026-10-26 |
| `write_code` — deliver a script, or revise one | tool face | `POST /code/{scope}` (`{language, source, description?, parameters?, code_id?}`) | `GraphStore::put_code` / `put_code_revision` | landed 2026-10-31 |
| `invoke_skill` — the step's code row | tool face | `GET /code/{scope}/{id}` (current version) | `GraphStore::code` | landed |
| `invoke_skill` — the call itself | the step's script on a mount | **not k10r** (see §3) | — | landed 2026-10-26 (gravity `invoke_skill`: one step per call, `ctx.invoke` on the language's mount) |
| Skill proposal — count a composition a walk reached | gravity, the moment the walk reaches it (ADR-0016, amended the same day) | `POST /skills/{scope}/propose` | `GraphStore::propose` (kind `skill_proposal`, count as a prop) | landed 2026-10-26; the resolver never sees it — a draft is not a candidate; a walk that did not GROW files nothing, so a retry is not counted twice |
| Skill proposal — the review queue | not gravity's: a HUMAN's door (curl today) | `GET /skills/{scope}/proposals?min_count=N` | `GraphStore::proposals` | landed 2026-10-26; the human-facing verb is still owed (ADR-0016 §Consequences) |
| Skill declaration — the model writes down a procedure | gravity `create_skill` (ADR-0004's fifth tool) | `POST /skills/{scope}` | `GraphStore::put_skill` (kind `skill`, idempotent on `name`; the step-shaped parts arrive as JSON TEXT) | landed 2026-10-26 (k10r ADR-0018) |
| Skill invocation — count the call | gravity `invoke_skill` (attempt before the call, success after) | `POST /skills/{scope}/{node_id}/touch` | `GraphStore::touch_skill` (declared fields on the node row since the 2026-10-27 amendment — `invoke_calls` / `invoke_ok` / `last_invoked`, no segment merge) | landed 2026-10-26 (ADR-0018); best effort — a receipt, never a precondition |
| Task — open | gravity `open_task` | `POST /tasks/{scope}` (`{name, next?, state?, ts_ms?}`) | `GraphStore::open_task` (kind `task` vertex + its ns 44 sheet, one write) | landed 2026-10-27 (ADR-0021) |
| Task — move (state / next action) | gravity `move_task` | `POST /tasks/{scope}/{id}/move` (`{id}` = the task's uuid; a pre-identity row answers by its node id) (`{state?, next?, ts_ms?}`; absent = untouched) | `GraphStore::set_task_state` (sheet row only; the vertex is untouched) | landed 2026-10-27 (ADR-0021); uuid door 2026-12-01 |
| Task — what is open | gravity `list_tasks`, and the turn's opening prompt | `GET /tasks/{scope}?state=open` | `GraphStore::list_tasks` (the sheet's `by_state` face; no state = the kind scan) | landed 2026-10-27 (ADR-0021) |
| Task — dependency / parent / tag / reference | gravity `commit_memory` (no task-specific tool) | `POST /memories/{scope}` with type `task` | `GraphStore::ingest` — the ordinary link path | landed 2026-10-27 (ADR-0021: one graph, one edge vocabulary) |
| Skill promotion — a human declares the skill a proposal suggested | nobody's but a human's | `POST /skills/{scope}/{node_id}/promote` | `GraphStore::promote` (copies `steps` into a real skill, records `promoted_to`) | landed 2026-10-26 |
| Initialization memory (persona / style) | — the caller performs no operation: it arrives inside the projection | — | assembly is k10r-internal (a traversal from the user node, injected at the head of the context) | Declared (ADR-0001 |

## 3. What is not a k10r door

Execution never reaches k10r. `invoke_skill` dispatches through the
framework's governed call — `invoke(mount_type, session_key, "execute",
{"code": <source>, "args": <model args>})` — to an **effector node mount**;
the script was fetched from k10r one step earlier (`GET /code/{scope}/{id}`) and
travels as a call argument. The mount registration face is prism's
(`crates/prism/src/mounts.rs`). So the two families part company at the edge:
the memory family (and the skill family's *resolution*) are calls to k10r,
the skill family's *execution* is a call to a node. No k10r route ever becomes
an LLM tool target, and k10r never calls back — it owns no policy and is not
an actor (ADR-0007).

## 4. Invariants that make this table readable

- **Append-first is the GRAPH's rule; the session log is append-only OUTSIDE a
  closed turn** (ADR-0002: appending is the default wherever a table holds
  knowledge or data (node/edge rows, weights, derived entries, code rows) — no
  read-modify-write race, replayable, a bad derivation is a retry — and a
  modification is allowed where the ban would cost more than the update itself.
  The log is not a blanket exception: ADR-0024 writes a turn's rows per round and
  purges the redundant ones when the turn closes, so the deletion set is bounded
  by a turn that already ended, and an unfinished turn is OPEN — skipped by the
  projection until its closing record names what to keep. The compression point
  lives in its own table: a `(turn_id, ts_ms, sub)` pointer at one record.

- **The caller owns the clock.** `ts_ms` / `sub` ride the request; the server
  never assigns (ADR-0008 §3). Any new door carries the same rule.
- **One database, two keyspaces, split by write shape** (one per process, one
  lock): `channel` (ns 33/34/39/41/42/45/46 — the log and the identity/relation
  tables beside it, its own LSM tree) and `memory` (ns 35/36/37/43/44/47 — code,
  the graph and its side tables; 32 was flat memory, withdrawn; 38 is withdrawn).
  A new table joins the keyspace its write shape belongs to; a batch never
  spans keyspaces.
- **gravity speaks mem-server's wire itself, in two places**: `HttpSurface`
  (`crates/core/src/surface.rs`) and the booth's turn guest
  (`crates/booth/src/bin/turn.rs`, which builds the same URLs) — one
  contract, two call sites, kept in step by hand.
- **Counters are k10r's, the act is gravity's**: `tool_invoke_count` rides the
  weight system (ADR-0005, Phase 5), and each tool's fast/idempotent vs
  human-touch/external nature is declared at registration on gravity's side
  (gravity Phase 2.5).
- **A turn is one unit of work** (ADR-0030). A read is a snapshot and nothing is
  pushed into a running turn — freshness has the granularity of the read, a step
  that acts on a premise re-checks it at the action boundary, and a long turn may
  declare the keys it depends on. An append to a session with a turn in flight
  queues (an interrupt is explicit); writes serialize per turn while reads may run
  in parallel. This is an interface statement, not a mechanism: no door changes.

- **A failure is a value**, not a torn write: a failed turn appends no FINAL
  record, so the rows it did write stay OPEN and the projection skips them
  (ADR-0024); every door is either called with a complete exchange or not at all.

## 5. Keeping this page true

- A new door is registered here **in the same pass** that lands it (route +
  primitive + ns + status **and its class** — core §1a or analysis §1b),
  normally alongside its PLAN phase sub-step and its ADR. A door whose class is
  unclear is not ready to land.
- A door's status moves only with evidence: the integration test that
  exercises it through a real server, or the core test that locks the
  primitive.
- Design questions do not live here. If a sentence would need justification,
  it belongs in the ADR, and this page points at it.