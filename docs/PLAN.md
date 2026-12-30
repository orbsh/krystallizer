# PLAN

Phases reference ADRs; design content lives in the ADRs, never here. This file is the index: what landed, when, and what is still owed.

## Milestones

- [x] Phase 0 — Skeleton: `mem-core` + fjall + a PyO3 binding smoke test (one store, one search) — ADR-0002
- [x] Phase 1 — Flat memory parity — SUPERSEDED 2026-10-20: every goal was re-answered on the graph by Phase 3 — ADR-0002, ADR-0003, ADR-0007
  - [x] 1a — store / search / forget / list / stats; the KDL config
  - [x] 1b — built-in embedder — CLOSED 2026-10-20, both halves landed elsewhere
  - [x] 1c — in-memory vector search, on the graph's nodes — ADR-0003, ADR-0005
  - [x] 1d — recall gate as a measured baseline: p@1 0.929, p@3 1.000
  - [x] 1e — the HTTP face for the active side — ADR-0001
- [x] Phase 2 — Channel log and the agent projection — ADR-0001, ADR-0002, ADR-0008
  - [x] the minimal slice — 2026-10-09: ns 33 messages, ns 34 checkpoints
  - [x] the HTTP surface — 2026-10-10: three channel-log endpoints, the caller owns the clock
- [x] Phase 2.5 — View-layer serialization: the projection read path, pruning at the read side only
- [x] Phase 2.6 — The compression policy engine — ADR-0008
  - [x] 2.6a — the cursor state (ns 39)
  - [x] 2.6b — the engine (`mem-core/src/compress.rs`)
  - [x] 2.6c — the checkpoint door takes the summary alone
  - [x] 2.6d — the pointer and the shape: coverage is a record, `CheckpointKey` is the pointer, the cursor is a clock — ADR-0008 §2/§4
- [x] Phase 2.7 — Multi-party participation — 2026-10-20
  - [x] 2.7a — the identity layer (ns 42)
  - [x] 2.7b — the two views (`MessageRow.end_ts_ms`)
  - [x] 2.7c — the member → node mapping
- [x] Phase 2.8 — The code store: the delivered script's home
- [x] Phase 2.9 — The structured log at ns 41 — ADR-0011
  - [x] 2.9a — the table (`mem-core/src/log.rs`)
  - [x] 2.9b — the first writer (`record_verdict`)
  - [x] 2.9c — the field shape
  - [x] 2.9d — internal counters on `ok_reduce`'s HighWater
- [x] Phase 3 — The atomic-fact graph — ADR-0001, ADR-0002, ADR-0004, ADR-0005, ADR-0007, ADR-0008, ADR-0010
  - [x] 3a — the write side, steps 1-2
  - [x] 3b — the weight system — ADR-0005
  - [x] 3c — steps 3-4, reshaped 2026-10-20 — ADR-0010
  - [x] 3d — flat memory (ns 32) and its HTTP door, withdrawn 2026-10-19
  - [x] 3e — the deterministic read and the third write verb
- [x] Phase 4 — Clustered retrieval — 2026-10-20 — ADR-0005, ADR-0010
  - [x] 4a — the weight ranking (`GraphStore::top_by_weight`)
  - [x] 4b — the three entrances
  - [x] 4c — reference links
- [x] Phase 4.5 — The user node — ADR-0014
- [x] Phase 4.6 — The kind field's vocabulary — okm ADR-0032
- [x] Phase 4.7 — The backup boundary closes: restore — ADR-0013 §6
- [x] Phase 4.8 — The knowledge pipeline's pilot: this repo's own docs into the graph
- [x] Phase 5's SKILL slice — the skill node — 2026-10-26 — ADR-0015
- [x] Counts at the call — 2026-10-26 — ADR-0018
- [x] The vector side table — 2026-10-26 — ADR-0019
- [x] Phase 6 — The force-feedback graph — ADR-0031 (2026-12-30: 6a–6f landed)
  - [x] 6a — the utterance-keyed background: the session read takes the user's utterance as a parameter, and k10r inserts one recall answer (landing → the landed community → rendered text, budget-capped, legal empty) before the utterance as the background block — the parameter shape settled here, on the HTTP door and the in-process seam (ADR-0031 §6) — landed 2026-12-30: `?q=` on `GET /channels/{c}/members/{m}/session`, the DTO's `background` (the recall door's shape), `mem_core::view::background` for the in-process seam, and `RECALL_SEEDS` / `RECALL_BUDGET` shared with the recall door; pinned by `background_surface.rs` and the mem-core view test
  - [x] 6b — the block's carrier: the log row (ADR-0031 §6) — landed 2026-12-30: `kind::BACKGROUND = 4` (role `SYSTEM`, the turn's opener writes it as the turn's first row ahead of the utterance), the next read's increment reproduces it byte-for-byte, and `messages` (merged conversation) skips non-TEXT kinds; pinned by `the_next_read_reproduces_the_background_byte_for_byte` (HTTP) and `the_background_row_replays_byte_for_byte_ahead_of_the_utterance` (mem-core). The caller's wiring is 6c; the active-list alternative is rejected in the ADR
  - [x] 6c — gravity: passes the utterance on the session read and places the background block before the user message; `recall_memory` stays for mid-turn follow-ups — landed 2026-12-30 on gravity's side: `?q=` on both `MemorySurface` surfaces (in-process via `view::background`, HTTP via `?q=`), the `background` block as a system message before the user's message in core `turn()` and the booth turn, and the turn opening with that block as its FIRST row (role system, kind BACKGROUND) with the close's keep list naming it; `recall_memory` untouched
  - [x] 6d — the page's feedback path: a human gesture (stay / cite / correct) reaches the core touch door; settle the gesture → kind map (the door reports `Touch::Tool` only today) or a counter of its own — the write goes through the core door, never the analysis one — landed 2026-12-30: no counter of its own — `mem_core::Gesture` beside `Touch` maps `stay` → Read, `cite` → Tool (a correction is a write through the core write doors: ingest / merge / split); the touch door's body takes `gesture` (absent = the caller-reported consult it had; unknown / `correct` = 400); the page sends `stay` (a dwell of 1.2 s on a link or its detail row, once per edge per visit) and `cite` (the row's cite button) to `POST /memories/{scope}/edges/{key}/touch`, and the answer's weight replaces the edge's — the analysis door stays read-only
  - [x] 6e — the operation trail read: an analysis-class door serves a scope's operations along time (the log records, each fact's `since`, the counters and rings) for the replay; ADR-0028 §4's boundary stands (no as-of belief query) — landed 2026-12-30: `GET /graph/{scope}/trail?since=&until=&k=&viewer=` over `mem_core::trail::trail` (a new mem-core module); three shapes `record` / `assert` / `access`, ascending by time with ties records → asserts → accesses; `since` inclusive, `until` exclusive, `k` keeps the window's newest N (default 200); records come from channels whose row names the scope (scope 0 belongs to no trail), accesses from the rings (seconds, kind not kept — the assertion's own write included); pinned by `trail_surface.rs`
  - [x] 6f — the force-feedback view: the graph page renders that trail — gravity's operations on the graph (a recall landing, an ingest, a merge or split, a task move, a skill invocation, a code run) with the person's touch on the same edges — as the session's presentation rather than a session-history list — landed 2026-12-30: the `/viz` page gains the trail panel (`GET /graph/{scope}/trail?k=300`): events listed in time order as `record` / `assert` / `access` rows (tool calls are the records gravity wrote; assertions and accesses are the graph-side effects), a cursor slider + play button stepping through them, the edge the current event names lit in the scene (a rendering pointer, not an as-of read), and a touch reloading the trail so its access appears; verified headless (rows, click, play, slider, no console errors); pinned by the `viz_surface` assertions

## Repo hygiene (maintenance, not phase work)

- [x] The store's error face — 2026-10-24: every door says "the store could not answer" instead of folding that into an empty page — okm ADR-0037/0038/0039
- [x] The lint gate — 2026-10-24: the workspace denies `clippy::unwrap_used`
- [x] okm followed to `ba0fb72` and past it — `MemBatch` is `Batch`, and the write primitives are `Result`
- [x] The namespace probe follows okm's scan — 2026-11-09: `scan_range` IS the streaming shape, so emptiness is read off the first item
- [x] Restore from the lake — ADR-0026; a restore lands only into empty namespaces, and the edge set is published by endpoint pair — ADR-0027

## Landed since the SKILL slice (2026-11 → 2026-12)

- [x] **The team table** (2026-12-01) — ns 48: a team is a row (uuid + name, a second registration renames and keeps the first clock) and a node in the graph, and a channel can take one as its `subject`. Identity only: who is IN a team is an ordinary fact, not a door. It carries no visibility of its own — see the scope ruling below.
- [x] **A channel's scope belongs to its row** (2026-12-01) — `ChannelRow.scope`, written at open; the session read follows the row and REFUSES a query that names another corpus; `scope 0` (a row that predates the column) still follows the caller, and `POST /channels/backfill?scope=` stamps it. The blocking question was answered by dropping its premise: a corpus is a DEPLOYMENT's number, not an owner identity, so the row records the number and the deployment guarantees it. The same pass gave the row its subject (`subject_kind`/`subject_id`) and its close (`closed_ms`) — ADR-0025.
- [x] **The embedding ran under the lock** (2026-12-01) — `ingest` embedded a new node's name inside `GraphStore::ingest`, so the store's one lock was held across a BERT forward per new name. The door now runs three phases: `missing_embeddings` (locked, one point read per distinct name), the model with NO lock held, `ingest_prepared` (locked). A stale plan or a wrong-width vector falls back to the inline path, so the split costs latency and never correctness; the count is asserted (`the_embedding_happens_between_the_two_locked_phases`). `split` still embeds inline — one name per call.
- [x] **A merge leaves two rows behind** (2026-12-01) — the graph half and k10r's own rows were two commits, so a crash between them left a name no edge reaches that the next write of that name would adopt. okm now exposes the batch its replacement already built (`Graph::replace_fragment_into`, okm `38894a7`), so `merge` and `split` put the entity row, its vector and the graph change in ONE fjall commit. The same pass found the retrieval table was never invalidated by a merge (a folded name kept landing until the next ingest); `merge` now drops it. Pinned by `a_merge_leaves_no_landing_on_the_name_it_removed` and okm's `a_replacement_written_into_a_caller_batch_lands_only_on_commit`.
- [x] **Visibility, end to end** (ruling and landings 2026-12-01) — **a scope IS the trust boundary**: a team's corpus, or the memory between a service and one of its external parties. So there is no organisation field on a fact and no hierarchy to walk; an outside party is isolated by not having the scope at all, which makes the isolation structural rather than a comparison repeated on every read, and an answer that needs two scopes is the caller's composition. Inside a scope everything is visible except a fact its author marked private. Writing: every fact carries its speaker (`by`, nil = the deployment) and one bit of audience (`vis`, `1` open / `0` private), stated once per request (`POST /memories/{scope}?by=&vis=`) — layout **v4**, a GENERATION rather than a compatible addition, since both are hot fields; an older store does not attach and comes back by rebuild or export/import with no speaker and open. Reading: `Viewer` carries one optional member and the whole rule is one method (`sees`); every fact-returning read takes it (`fact_view`, `fact_in_scope`, `out_facts`, `neighbours`, `anchored`, `timeline`, `chain`, `scope_facts`, `top_by_weight`, `expand`, `recall`, `retrieve`, `resolve_skills`, `touch`) and the doors parse `?viewer=<member uuid>` (absent = the deployment, so every existing caller behaves as before). Invisible is ABSENCE — 404 on a named fact, no row in a listing — never a refusal, because "there is something here you may not read" is itself a disclosure. At the landing, visibility is applied BEFORE the `k` cut, so a reader's `k` is k visible landings, and a node whose facts are all invisible does not land (a node with NO facts still lands: its content is its row, which is what a skill is). The chat projection needs no parameter — `assemble` already serves one member and hands them down. Pinned by `a_private_fact_is_read_by_its_author_and_the_deployment_only`, `a_landing_needs_a_fact_the_reader_can_see`, `a_private_fact_is_absent_for_a_peer_and_present_for_its_author` and `a_private_fact_reaches_only_its_author_in_the_projection`.
- [x] **A real-bucket rehearsal of the restore** — 2026-11-21, `scripts/lake-s3-rehearsal.sh` against a rustfs bucket: two publish intervals landed 79 objects across 15 tables (delta logs at versions 0–3), the restore read them back into an empty directory, and every endpoint answered identically to the snapshot taken from the live store (8 records; channel 7's three rows and the member list included). The harness stays as the gate for this claim, with a directory target when no credential is at hand. It found three defects on the way, all fixed in the same commit: the restore panicked on a nested runtime, it opened a bucket anonymously, and `CATALOG` published neither `channels` nor `memberships` (ADR-0026).

## Open

- [ ] Phase 5+ — deferred, do not start early: dreaming consolidation (community detection plus a human-reviewed op set), the SKILL topological walk, Actor nodes, and document → graph population
- [ ] Populating relations from documents — deferred 2026-10-31 — `docs/ideas/hypergraph-population.md`
- [ ] Cross-member conflict resolution — facts are immutable and identity is its own layer (ADR-0029, draft), so "two members believe incompatible things" is representable and not adjudicated (`team-shaped-memory` §8)
- [ ] No subscription, no push — k10r never calls an executor; every trigger is pull-side (ADR-0007 as revised, ADR-0016)
