# Krystallizer Data Modeling

The memory core's schemas in one place: what tables exist today, the key
and row shapes, and which access methods are declared. Generic OKM
modeling rules (four layers, access-method discipline, key-tail rules)
are NOT repeated here — they live in okm's
[MODELING.md](https://github.com/orbsh/okm/blob/main/docs/MODELING.md) and are normative for this
repo too. Design decisions behind each table live in the ADRs.

> **Languages:** [English](MODELING.md) (primary) · [中文](MODELING.zh-CN.md)

## Tables

One entity class = one ns (OKM rule). Current state:

| ns  | Entity        | Status                  | ADR      |
|-----|---------------|-------------------------|----------|
| 33  | Channel messages | Implemented (minimal slice, 2026-10-09; turn axis landed) | ADR-0008, ADR-0024 |
| 34  | Checkpoint (channel pointer → summary + the frozen head edge ids; the pointer names a turn, ADR-0024) | Implemented (minimal slice, 2026-10-09; turn axis landed) | ADR-0008, ADR-0024 |
| 35  | Code (delivered scripts; sheet keyed `[scope][code_id][rev]`) | Implemented (bring-up slice, 2026-10-15; revisions 2026-10-31) | gravity ADR-0001/0003, ADR-0023 |
| 36  | Entities (fact graph), including skills (`kind = skill`), tasks (`kind = task`) and code vertices (`kind = code`) | Implemented (2026-10-17; skills 2026-10-26; tasks 2026-10-27; code vertices 2026-10-31) | ADR-0010, ADR-0015, ADR-0021, ADR-0023 |
| 37  | Facts (fact graph edges) | Implemented (2026-10-17) | ADR-0010 |
| —   | Community sequence (ns 38) | Withdrawn (2026-11): a community is an okm cluster of vertices, whose id the store allocates — k10r keeps no issuer | ADR-0010, okm ADR-0066/0068 |
| 39  | Read cursor (a channel pointer; multi-party only) | Implemented (2026-10-20) | ADR-0008 §2 |
| 41  | Structured log (diagnostics; internal, no door) | Implemented (2026-10-20) | ADR-0011 |
| 42  | Members (identity: display name + human/agent; keyed by the member id alone), and the graph's user node set | Implemented (2026-10-20; global identity 2026-11-04) | ADR-0009 §1, ADR-0014, ADR-0025 |
| 43  | Node vectors (the embedding, in its own table; same `EntityKey`) | Implemented (2026-10-26) | ADR-0019, ADR-0003 |
| 44  | Task sheets (state + next action of a `kind = task` node; same `EntityKey`) | Implemented (2026-10-27) | ADR-0021 |
| 45  | Channels (the channel as a row: `app_id`, `scene`, `solo`, `created_ms`, `scope`, `subject_kind`/`subject_id`, `closed_ms`; `by_app`/`by_solo`/`by_subject` faces) | Implemented (2026-11-04; corpus + subject + close 2026-12-01) | ADR-0025 |
| 46  | Memberships (`member → channel`, with `nickname` and `by_member`) | Implemented (2026-11-04) | ADR-0025 |
| 47  | Run snapshots (an engine's serialised state, opaque to k10r; keyed `[scope][run_id]`) | Implemented (2026-11) | gravity ADR-0011 §7 |
| 48  | Teams (an identity beside the member's: `display_name` + `created_ms`, keyed by the team id; who is IN it is an ordinary fact) | Implemented (2026-12-01, identity only) | ADR-0025 (the identity rule) |
| —   | Initialization memory (persona / style) | Declared (ADR-0001) | ADR-0001 |

The graph's read side (LPA, binning, the rendered community) landed with it
(2026-10-19/20); the scope-wide Top-K's `[scope][weight][edge_id]` projection
table lands with the read that needs it. A row marked `Withdrawn` is a former
table whose number is not spent again; a row marked `Declared` is an ADR
commitment rather than working code. The `apps` table once planned at ns 43 is
withdrawn: `app_id` is a filter value on `channels`, and ns 43 is
`node_vectors`' address (ADR-0025).

## Memory kinds (who initiates)

Three kinds, split by who drives them (ADR-0001; the
naming is 被动 / 主动, with 短期 / 长期 as the content horizon:

- **被动 (short-term)** — the current context: the channel log (ns 33) plus
  its checkpoint (ns 34: a pointer into the log + that span's summary). The loop
  fetches and appends; never a tool.
- **主动 (long-term)** — facts outside the context, reached as a TOOL by
  any agent. The carrier is the fact graph (ns 36/37). Raw conversation is not
  this kind's business: the channel log (ns 33) already holds every message.
- **初始化 (persona / style)** — graph-derived: a traversal from the user
  node (the member's node, ns 42), delivered at the head of the projection. No
  ns assigned yet.

## Access-method inventory

okm's discipline: queries go through declared paths only — there is no general
full-table scan query face. This inventory states which KIND each path is:

- **Point read**: `get` (primary key).
- **Named face**: a declared access method (prefix / range / covered scan;
  equality matching is `scan_exact`).
- **Declared degenerate path**: a full scan or an in-table filter. Legal, but it
  must be registered here with its shape, its precondition and its ceiling; when
  the precondition breaks (size or heat) it is promoted to a named face —
  declaring registers itself, so the fix is one index, not the call site.

Current standing:

- Channel messages (ns 33): a **named face** — prefix scan by
  `[channel_id][ts_ms][sub]`: replay, increment and max-gap reads are one prefix
  scan, and the interval rides the main table's own sort segment (sequential, no
  fetch-back), per ADR-0008 §3. ADR-0024 puts a TURN between channel and time:
  the face stays one prefix scan per turn, but "the whole
  channel in time order" becomes a merge of turn segments. The checkpoint (ns 34)
  is read in KEY ORDER —
  `[channel_id][ts_ms][sub]`, newest = the last key of one prefix range — so
  "the latest compression" costs no sort; ns 40 (the withdrawn decision log) is
  free.
- Code (ns 35): `get(code_id)` is a **point read**; `list()` is a **declared
  degenerate path** (the whole table in id order, for resolving or linking,
  replaced by graph retrieval — ADR-0003/0018).
- Fact graph: an OKM node collection (entities) plus an edge collection
  (facts) with declared faces, per ADR-0010 §1 — NOT an
  `edge:{src}:{label}:{dst}` key layout (`EdgeTable` is a former name; the
  layer above is `Graph<S, E: GraphEncode>` + `NodeRef` + the predicate vocabulary,
  okm ADR-0017). The weight secondary index is the edge collection's
  `weight` declared field's face (ADR-0005, ADR-0010 §1).

## Reading a container: typed prefixes

A container read — this channel's messages, this scope's nodes, this member's channels — is a **primary-key prefix scan**, and it has one spelling: build the probe with the key's own builder and hand it to `Collection::scan_keys`.

```rust
let probe = MembershipKey::prefix().channel_id(channel_id).finish();
for key in memberships.scan_keys(&probe) { … }      // key: MembershipKey, already decoded
```

- The builder is emitted by the `KeyEncode` derive **in the consumer's crate** (okm ADR-0049): its field methods exist only in declaration order, so inserting a field into the key breaks the old call instead of silently changing what it constrains; `finish()` is available at every depth and stopping early IS the probe (`PrefixProbe::empty()` is the whole table).
- What comes back is the **decoded key**, not bytes: okm hands the key segment to `K::decode`. An entry whose length disagrees with the declaration is reported as `Corrupt` rather than skipped — stricter than the hand-rolled read it replaces.
- For the row call `get(&key)`; for key and row together call `scan(&probe)`, which returns `PrefixKey<K>` (`decoded` is the whole key) plus `Option<R>` — okm has already fetched back, and `None` means the row went away between the scan and the read.
- Do **not** write `store().scan_suffix(prefix)` with `Key::decode(&full[3..])`: header width, a one-byte primary slot against a two-byte index slot, and where the suffix starts are all internals of the key layout; writing them at the call site copies the layout, and the copy drifts when the layout changes. Sentinels that filled the probe's empty fields (`nil_member()`) go away with it.
- The GRAPH's edge-id recovery does not slice bytes at the call site either: `Graph::max_edge_id()` is one reverse step into the primary slot (`None` = no edges), and `next_edge` is that plus one. No exception is left in the container read.

An **entry's bytes** are `[ns 2B][slot 2B][segment…][key tail]`. `by_member` therefore:

    [ns][0x5001][member_id 16B][channel_id 8B][member_id 16B]
                 ↑ sliced out of the key      ↑ the whole primary key

The two `member_id`s are the same bytes of the same key: a lead face (okm ADR-0054) cuts its segment out of the key's own encoding instead of copying identity into a column, so there is ONE storage location and nothing for a writer to disagree with. `scan` decodes the tail (the entry's last 24 bytes = the whole primary key), which is why `PrefixKey<MembershipKey>.decoded` gives both `channel_id` and `member_id` with no manual slicing.

**An identity-based reverse read does not cost a column.** It used to: an `#[ok_index]` sources its fields from the payload, so the member id had to be copied onto the row, and a `merge` could set the copy to a value the key disagreed with. `#[ok_lead(by_member { fields(member_id) })]` drops the copy — the row is `{ nickname, since_ms }` — and buys nothing else: same entry shape, same typed probe (`.prefix().member_id(id).finish()`), and `rebuild_faces` repairs the face without decoding a row, because the segment is in the key. What it costs is a second declaration kind, not a second copy. Truncating the tail with `key(channel_id)` remains a separate decision: 28 bytes, keys only, continue with a primary prefix read.

## Hex stability

Key layouts are locked by each suite's own hex test — `key_layout_is_hex_locked`
in `tests/channel.rs` and `tests/code.rs`, `entity_key_layout_is_hex_locked` and
`edge_payload_layout_is_locked` in `tests/graph.rs`. ns header excluded (`KeyEncode::encode()` returns
payload without the ns; the Table prepends `[ns 2B][slot 1B]`).

## Channel log (ns 33)

The message table plus the three tables the projection and the compression
engine read (ADR-0008). Append-only outside a closed turn: a turn's rows are
written as it runs, and when it closes the store keeps the ones its closing record
names and purges the rest — the log is mutable inside a turn that already ended,
and nowhere else. Declared in
`crates/mem-core/src/channel.rs`.

**No member dimension, and no third table.** The two tables here belong to the
CHANNEL, not to a reader: the checkpoint (the channel's pointer + that span's
summary + the frozen head edge ids) and — only in the MULTI-PARTY shape — the read
cursor. One log has no second compression subject: an agent's boundary moves with
its long-term memory, and one channel has one voice, so a member segment could
only be a constant, and a constant is not a dimension (ADR-0008 §2 and its Why
Not). A MESSAGE has no member either: a message belongs to the log. A member is a
SENDER (display name / role, Phase 2.7) — a ROW FIELD plus serialization
attribution, never a key here. The decision log that used to sit beside these was
WITHDRAWN (2026-10-20): the checkpoint row already answers "which span was
compressed", and the parameter snapshots it kept had no reader (no labels → no
fitting). `DEFAULT_MEMBER = 1` is the placeholder the code still carries and is
on its way out.

### `MessageKey` / `MessageRow` (ns 33)

```rust
#[derive(KeyEncode, ...)]
#[ok_ns(33)]
pub struct MessageKey {
    pub channel_id: u64,
    pub turn_id: u64,
    pub ts_ms: u64,
    pub sub: u16,
}
```

- Key `[channel_id 8B][turn_id 8B][ts_ms 8B][sub 2B]`, all BE fixed width: a turn
  is one contiguous prefix range, and INSIDE it `(ts, sub)` order is byte order.
  Reading a turn, collapsing a turn and the increment within a turn are each one
  prefix scan in the log's own sort order — no secondary index.
- **Key order is TURN CREATION order, then in-turn time order — not global time
  order.** A turn suspended for an hour resumes under its original id with fresh
  `ts_ms`, so its segment sits before turns created while it slept while its rows
  are newer. A view that wants strict chronology merges the segments by row
  `ts_ms`; for a conversation with suspensions and interjections that merge IS the
  honest reconstruction.
- `turn_id` is minted HERE, per channel, when the turn opens (ADR-0024): a
  caller-side counter collides across devices, across a retry, and across two
  turns one client opened. The open record is also what makes "this turn is still
  running" a fact the store knows without asking anyone.
- `ts_ms` is the CALLER's clock (ADR-0008 §3); `sub` breaks ties within one
  millisecond inside a turn (one writer, sequential appends).
- Row: `role u8` (user/assistant/tool/system), `kind u8` (text / tool_call /
  tool_result / final / background — ADR-0031 §6: the utterance's recall block,
  written as the turn's first row), `content String`. Storage holds the full row — pruning is
  the view's job (ADR-0006).
- **The turn's lifecycle is in these rows.** Every round is written as it runs; a
  turn with an open record and no `FINAL` is OPEN, and the projection marks it and
  leaves it out of the model's view — which is how several turns can be open at
  once (an interjection, a turn suspended on a cold call) without any special
  case, and why "not finished" never means "written wrong". The turn closes with
  ONE `kind = FINAL` record naming the RECORDS to keep (the question, one
  `TOOL_CALL` row per successful call, the answer); the store collapses the rest
  itself. The keep list is an argument, not stored data: the rows that survive
  are their own answer, and nothing reads the list afterwards.
  Compression spans CLOSED turns only, so no checkpoint pointer can ever name a
  row that is about to be purged.

### `CheckpointKey` / `CheckpointRow` (ns 34) — the channel's pointer

- Key `[channel_id 8B][turn_id 8B][ts_ms 8B][sub 2B]` — the KEY IS THE POINTER: one
  row per compression, naming the log record its summary ends at. The turn is in the
  key because `(ts, sub)` stops being an address once two turns can be open
  (ADR-0024 §7). Reads take the HIGHEST-keyed row that carries a summary — the key
  order is the COVERAGE order, so "the latest compression" is a key comparison,
  never a sort.
- Row: `summary String` (EMPTY = a compression in flight; that row is what tells
  the engine to propose nothing on the next read — `SessionView::compressing`),
  and the cut a pass WOULD have chosen as a label: `suggested_turn_id` /
  `suggested_ts` / `suggested_sub` (all zero = none reported). The label changes
  no coverage; it is training data and the range a `review` tail operation reads.
- The frozen head — the edge ids the initial prompt / persona was assembled from
  at that compression — rides the row's DYNAMIC segment under `head`, as an array
  of wire keys. It is stored, not recomputed, so the context prefix stays
  byte-stable and the prompt cache holds. The same segment carries `opened_ms`,
  the store's clock that turns an empty summary into a LEASE: past one prompt-
  cache lifetime an unlanded marker is dead and the span is proposed again, at
  that same pointer — a late summary still lands on a row that covers exactly
  what it summarizes.
- Rows accumulate instead of overwriting: a span compressed twice writes its own
  rows at the same pointer (same read result, one wasted model call), and a
  summary returning for an EARLIER pointer lands below the newest row —
  invisible to reads, kept as free history, never deleted.

### `CursorKey` / `CursorRow` (ns 39)

- Key `[channel_id 8B][member_id 8B]` — a participant's READ CLOCK, stamped at a
  projection read: the cache clock's only observable. A row exists only in the
  MULTI-PARTY shape; with a single user + agent nothing is stored and the idle
  time is "now − the last record's ts" outright. Latest-wins, and an earlier read
  leaves it alone — the clock never rewinds. No POSITION is kept: every read
  answers up to the newest record, and the checkpoint is what cuts the increment.
- Row: `read_at u64` — the caller's clock at that read, and nothing else. The
  model's read answers up to the newest record, so a stored position would be a
  constant; what the cache clock needs is when this member last touched the model.

### Access (`ChannelStore`)

| Call | What it does |
|---|---|
| `append(channel, turn, ts_ms, sub, role, kind, content)` | one log entry in a turn; returns its key |
| `fetch_full(channel, member)` | `SessionView { coverage, summary, head, compressing, increment, last_read }` — summary/head/cut point from the newest node that HAS a summary; an empty-summary node above it only sets `compressing` |
| `open_checkpoint(channel, pointer, head)` | put the EMPTY-summary node at the split (the "compressing" marker) carrying the frozen head edge ids; the read keeps answering from the node below |
| `complete_checkpoint(channel, summary)` | fill the newest open node — the only checkpoint write a door makes |
| `append_checkpoint(channel, pointer, summary, head)` | raw single-shot write (tests, backfill) — the door does NOT call it |
| `channel::member_node(member)` | the graph node name a member's facts hang on — `member-{uuid}`, a rule not a table (a rename moves no fact) |
| `note_read(channel, member, read_at)` / `read_at` | stamp / read the read clock (a cursor row is the multi-party shape's; no position is stored) |

`view::assemble(channels, graph, channel, member, scope)` returns
`Projection { head, view }` — the head is the user node's incident facts
(36/37), which the door renders per `?format=` before it goes on the wire.

Threads and topic tags are still unbuilt (ADR-0008: a thread is a parented
sub-channel; a topic tag is an index entry over messages, never a container).
The members table (ns 42) landed with ADR-0025, so the cursor's people exist.

The CODE follows the model (2.6d-i/ii landed 2026-10-20): the key IS the pointer,
nodes accumulate, `open_checkpoint` / `complete_checkpoint` are the two writes, ns 40
is gone, and the head is the frozen edge-id set. The cursor is a CLOCK, not a
position: `[channel][member] → read_at`, and the multi-party shape is the only one
that stores a row.

## Structured log (ns 41) — diagnostics, no door

ADR-0011. `crates/mem-core/src/log.rs` holds the table and the store. The first
writer is the compression verdict — `record_verdict(now_ms, channel, &verdict)`
writes `channel` / `split_ts` / `split_sub` / `trigger` (a word) /
`assembled_bytes` plus whichever signals fired, keyed by K10R's own clock; a
signal that did not fire writes no field. Reads are windows (`since(ts_ms)`), not
a query language.

The field shape (ADR-0011 §8, landed 2026-10-20): `event` and `source`
become `Vocab<u16>` — a closed, small, endlessly repeated set is what a vocabulary
is for, two bytes cannot be misspelled, and the typo moves from a row nobody can
group by to a compile error — while `note Str` stays the one free-text field and
`level u8` stays a tiny ordered domain the code compares. Interning is the TYPE's
business, not the store's: okm interns on write (`Collection::put` → `__okm_intern`)
and resolves the label on read (`get` → `__okm_deref_vocab`), so `append` still
takes `&str`, builds `Vocab::of(..)` internally, and no call site changes. The cost
is one document clone per write on a table that declares a Vocab field.
`LogStore::row(key)` returns the declared fields — the map read gives the dynamic
segment — so a reader gets the level without walking names. PLAN 2.9c.

### `LogKey` / `LogRow` (ns 41)

```rust
pub struct LogKey { pub ts_ms: u64, pub seq: u64 }
pub struct LogRow { pub level: u8, pub event: Vocab<u16>,
                    pub source: Vocab<u16>, pub note: String }   // + the dynamic segment
```

- Key `[ts_ms 8B][seq 8B]` — BE fixed width, so byte order IS time order: "the
  last N rows", "the window around T" and a replay are prefix/range scans.
  `ts_ms` is k10r's OWN clock (the writer is the process; ADR-0008 §3's
  caller-clock rule governs caller data, not the process's observations). `seq`
  is a process-local monotonic counter seeded at open from its `seq` watermark — a
  declared `HighWater(seq)` reduce, fold = highest ever written, unfold a NO-OP —
  so a restart continues instead of overwriting, and a trim cannot hand a number
  out twice.
- Row: `level u8` (trace/debug/info/warn/error), `event Vocab<u16>`,
  `source Vocab<u16>` (module or access path; empty = none) and `note Str` (the one
  free-text field). The labels come from constants in `log::event` / `log::source`
  and no field carries a 0x1 face — a face is one extra index write per row for a
  query nobody issues yet; add it when a query turns hot.
- Everything variable rides slot 1's dynamic segment: the LOCATOR (`channel` /
  `scope` / `entity` / `edge` / `msg`, whichever applies) and the PAYLOAD
  (parameter snapshots, measured signals, the split point, error text). Nested
  values are written by okm's segment encoder as blocks of their own (ADR-0057),
  with their names in the same field-name dictionary.
- Bounded by `logs { max-rows }`: a write trims oldest-first in the SAME batch,
  and the trim is never logged (trimming would emit rows that trigger trimming).

## Code rows (vertex in ns 36, sheet in ns 35)

The delivered script's home — the one table an executor's call reads.
Declared in `crates/mem-core/src/code.rs`; the design is gravity's
(ADR-0001/0003: the node mount reads a script that travels as a call
argument), ADR-0012 decided the payload, and ADR-0023 decided the
ADDRESS: a code row is a vertex of the fact graph (`kind = "code"`,
named `code-{id}`) with its fields on a sheet beside it. It had to be a
node the moment `gravity` bound a task to the code that finishes it
(`task --finishes_on--> code`, gravity ADR-0003 §3) — a fact reaches
entities, and a bare table row is not one.

### The vertex

`kind = "code"`, ns 36, the same collection every other node lives in.
The name is synthetic (`code-{id}`) and carries nothing but the id: the
graph needs a name to address a node, and nothing about a piece of code
is a name (ADR-0012's refusal of a meaningful key stands — the caller
re-reads the row on every call and the source travels as a call
argument, so there is no cache to stale).

### Key: `CodeKey` (`KeyEncode`)

```rust
#[derive(KeyEncode, ...)]
#[ok_ns(35)]
pub struct CodeKey {
    pub scope: u64,
    pub code_id: u64,
    pub rev: u64,
}
```

Physical layout: `[scope 8B BE][code_id 8B BE][rev 8B BE]` — scope first
like every other table here, because the VERTEX lives in that scope's
graph and a row outside a corpus would be a node with nowhere to be.

`rev` is the version axis (ADR-0023's Update): 1-based, monotone, never
reused, and the payload of a written version is never overwritten. One
script's versions are therefore CONTIGUOUS in key order, which is what
makes the current version the LAST key of its range — ordering answers
it, so there is no head pointer that can disagree with the rows.

### Row: `CodeRow` (`DocumentEncode`)

```rust
#[derive(DocumentEncode, ...)]
#[ok_ref(CodeKey)]
#[ok_ns(35)]
pub struct CodeRow {
    pub language: String,
    pub description: String,
    pub parameters: String,
    pub source: String,
}
```

- **A row is a reusable piece of code, not a skill.** A login script is
  written once and many skills carry a step pointing at it — so the row
  carries a `description` and the parameter definition (`parameters`, a
  JSON document carried as TEXT: the store does not parse it, the caller
  that delivered the code owns its shape). Whoever links a skill to this
  code, or reads the graph afterwards, decides from the row instead of
  reading every source to find out what it takes. Neither field is an LLM
  search surface: what a skill IS lives in the graph (a structured node:
  preconditions / steps / experience / verification).
- **The language is data ON the row.** A script is data, and data has a
  language; nothing defaults it. The caller routes the call to the mount
  serving that language, and a language with no mount is the caller's
  error value — never a fallback here.
- gravity is the only client (ADR-0001: the node never talks to
  krystallizer; the byte path is gravity → control path → node).

### Access (mem-core `GraphStore`)

`put_code(scope, language, description, parameters, source)` → the
store-assigned `code_id` (a surrogate id: recovered on reopen from a
scan of the sheet's keys, so a withdrawn row never frees its id); it
writes the vertex first and the sheet second — a failure leaves an inert
node, never a sheet nobody can reach. `put_code_revision(scope,
code_id, …)` appends the next version of an existing script and answers
its number; an id nobody wrote is REFUSED by id (a revision of nothing
is a caller bug, and a phantom script would answer with a body nobody
delivered). `code(scope, code_id)` → `(rev, row)` for the CURRENT
version: ONE backward seek to the end of that script's key range plus one
point read — a typed probe (`CodeKey::prefix().scope(..).code_id(..)`, okm
ADR-0049) against a double-ended lazy scan, never a walk of the history and
never the table. `code_at(scope, code_id, rev)` → one
exact version (the audit read). `code_vertex` / `code_id_of` translate
between the number and the node, which is what a `finishes_on` edge
needs in both directions.

`touch_code(scope, code_id, phase, now)` records one invocation on the
vertex's three counters (`invoke_calls` / `invoke_ok` / `last_invoked`, the
same declared fields a skill row carries): an unknown id is absent, and a node
that is not code is refused WITH its kind — a skill may legally be named
`code-7`, and a counter must never bump a stranger's numbers.

The doors are scoped: `POST /code/{scope}` (with `code_id` = a revision,
without = a new script), `GET /code/{scope}/{code_id}` (current),
`GET /code/{scope}/{code_id}/{rev}` (exact), `POST /code/{scope}/{code_id}/touch`
(one invocation record, `attempt` or `success`). The sheet is the `code`
table of the export bundle, keys and all — a restored chain keeps its
version numbers.

## Fact graph (ns 36 entities, ns 37 facts)

**What `scope` is.** One user's memory corpus. Every graph table below puts it
in the FIRST key segment (`u64` user identity; a single-user deployment is `1`,
i.e. `view::DEFAULT_SCOPE`), and it is the boundary of retrieval and traversal:
one scope's corpus goes into one scope's index, and a bucket read stays inside
one scope. The channel side has no scope — a channel already IS one scope's
conversation.

The 主动 (long-term) side's carrier: okm node collections (entities, plus the
members table as the user node set — ADR-0014) and an okm edge collection, and the
write-time resolution that lands one fact (ADR-0010 §1; landed 2026-10-17).
Declared in `crates/mem-core/src/graph.rs`; the members table it references is
declared in `crates/mem-core/src/channel.rs`.

### Entities (ns 36) — node collection

```rust
#[derive(KeyEncode, ...)]
#[ok_ns(36)]
pub struct EntityKey {
    pub scope: u64,
    pub node_id: u64,
}

#[derive(DocumentEncode, ...)]
#[ok_ref(EntityKey)]
#[ok_ns(36)]
#[ok_index(
    by_kind { fields(kind) },        // the node-kind face
    by_name { fields(name) },
)]
pub struct EntityRow {
    pub kind: Vocab<u16>,            // a categorical field: interned on write
    pub literal_num: i64,
    pub name: String,
    // layout v4: no vector here — it is `NodeVector` at ns 43 (ADR-0019)
}

#[derive(DocumentEncode, ...)]
#[ok_ref(EntityKey)]              // the SAME key type: one batch; a delete takes both
#[ok_ns(43)]
pub struct NodeVector {
    pub embedding: Vector<f32>,   // presence IS "has a vector"
}
```

**A vector declares no face.** An `#[ok_index]` face is a derived entry for
key-ordered reads (prefix / range / covering scans); a vector has no key order,
so there is no face to declare for it. Vector search runs on `okm-vector`'s
`ExactIndex` — a DERIVED index rebuilt on first use and dropped when the vector
table is written, not a declared face.

**The vector is not in this row (ADR-0019).** It used to share the payload with the
usage counters, and a prop write is a whole-document write: counting an invocation
re-encoded a 1.5–2 KB embedding that a count cannot change. It now lives in ns 43,
keyed by the same `EntityKey` — okm's side-table pattern, not field-level extraction
inside the row codec. The row's write never touches it, and `ExactIndex` rebuilds
from that table alone, so an index update stays wholesale: a field change never has
to work out which heavyweight index it feeds. A node and its vector go into one
batch, and a delete path — when one arrives — has to take both, because nothing
cascades here; today nothing in this store deletes a node. A pre-split store
(layout v3) is rebuilt rather than read, because the frames shifted by one field.

**Three conventional props a node carries (2026-10-23).** `title`, `content`
and `source` live in the row's DYNAMIC segment, not as declared fields: props
merge into the node like every other attribute, so a node without them is still
a legal node and no value is stored twice. `title` is the short label a view
draws (about ten characters or two or three words), `content` is what the node
SAYS in two or three sentences, and `source` points back at the file and line —
or the URL — it came from. `name` stays the IDENTITY: unique, and the retrieval
anchor, with the vector computed over `name` + `title` + `content` (ADR-0003 as
amended), so a reader can find a node by what it says instead of opening the
document. `GET /graph/{scope}` carries the props on every node; the rest of the
graph is unchanged.

**A node's own bookkeeping is NOT in the segment.** A skill's `invoke_calls` /
`invoke_ok` / `last_invoked` (ADR-0018) are DECLARED FIELDS on the row — the
amendment of 2026-10-27. The three props above are content a view and the embedding
read; a counter is a number every call bumps, and reading it out of the dynamic
segment costs a map lookup on the hot path for a value the touch was already
rewriting the row for. Declaring them did not bring the vector back: the counters
are eight bytes that change on every call, an embedding is 1.5–2 KB that changes on
none — okm ADR-0042 draws the same line as ADR-0019, from the other side.

- Key `[scope 8B BE][node_id 8B BE]` — `scope` leads because the corpus is
  per-user (ADR-0003). Ids are
  store-assigned surrogates, recovered on reopen from the last key.
- **A face carries the payload field first and the primary key last**: okm
  joins the key tail itself, and the derive accepts payload fields only (a
  key field inside `fields(...)` is a compile error). The entries land as
  `[kind][scope][node_id]` and `[name][scope][node_id]`.
- **Text-first regime**: `name` is variable-width and sits last among the
  indexed fields, so a prefix scan for `alpha` also reaches `alphabet`. An
  exact lookup therefore re-verifies the row's name AND the decoded key's
  scope — the price of keeping the name out of the key.
- `name` is an ATTRIBUTE (never key material); the kind is a CATEGORICAL FIELD —
  `kind: Vocab<u16>` (okm ADR-0032): `put` interns the label on write and `get`
  resolves it back through that field's own data vocabulary, so a kind needs no
  allocation code and no reserved faces. The field is named `kind`, not
  `kind_id`: the value IS the label and the id is only its encoding. The layout
  is version 3 (the field's meaning changed, its wire width did not: two bytes).
- `literal_num` is a literal node's integer projection (0 otherwise): a
  declared, fixed-width, ordered field, so a numeric read later stays a range
  scan over a face rather than a vector-distance guess.
- **Entity props merge.** A term's props (the tuple's head/tail props) land
  on the node row's DYNAMIC segment (slot 1) — the entity's attributes,
  shared by every fact about it — and they MERGE: a same-named attribute
  takes the newer value, the rest survive.
- **The node's vector is `NodeVector.embedding` (ADR-0003, moved to ns 43 by
  ADR-0019)**: the built-in engine's output over the entity's NAME, computed
  in-process at ingest — the HTTP client never sends a vector. A cold frame of ANY
  length (its own count rides the frame, so a model swap changes the data, not the
  wire), L2-normalized at the source so `cosine` is an inner product. **No engine =
  no row**: absence is the boolean, so retrieval skips the node — never a zero
  vector.
- **Retrieval (`GraphStore::retrieve`, `GET /graph/{scope}/search?q=&k=` — the
  ANALYSIS class: the landing alone, for inspection; the core answer is
  `recall`, below)**
  is vector landing, not a query language: embed the query, ask the scope's
  DERIVED index for its nearest rows, drop everything under `LANDING_FLOOR`
  (0.35 cosine), return the top `k` seeds `{node_id, score, name, kind}`. An
  empty result is legal (nothing landed — the caller injects no memory). The
  SEARCH is `okm-vector`'s, not k10r's: the index is its `ExactIndex` (one flat
  vector block plus keys), rebuilt from the KV on first use and DROPPED when the
  vector table is written, so it can never answer from a stale corpus, and
  byte-budgeted with LRU eviction here because the budget is about k10r's memory,
  not the search. Whether that index is exact or approximate is `okm-vector`'s own
  call — the same crate
  already carries any such form — never a k10r phase, a threshold parameter, or
  a hand-rolled graph here (ADR-0003).
- **`GraphStore::recall` (`GET /memories/{scope}/recall?q=&k=&budget=&ts_ms=` — the
  CORE class: the memory answer a consumer runs on)**
  is that landing plus the landed COMMUNITY: the seeds' `community_id`s are
  read as buckets (the `by_community` face for members, the traversal faces for
  the facts whose endpoints are both members), ranked by weight (ADR-0005),
  capped at `budget` fact lines, and rendered as id-bearing text — one header,
  one line per node, one line per fact. An empty landing is an empty answer
  (no seeds, no text), never an error. Deeper walks are the caller's
  composition over `out_edges` / `in_edges`.
- **`community_id` and its `by_community` face** belong to ADR-0010's steps
  3–4 (the incremental LPA + binning) and landed with them (2026-10-19): the
  read side consumes the face as the community bucket. ADR-0010 §1 keeps the
  design.

### Tasks (ns 36 `kind = task` + ns 44 sheet) — the work, ADR-0021

A task is an ORDINARY vertex of the fact graph: `kind = task` in ns 36, the same
collection as every other node. Dependencies, parents, tags and references are
therefore ordinary edges — `["task-12","task",{},"depends_on",{},"task-9","task",{}]`
is a fact like any other, and a fact naming a task that does not exist creates it
(being named as work IS being work).

What CHANGES about a task lives beside it, in ns 44, keyed by the same `EntityKey`
(the `NodeVector` pattern):

```rust
#[ok_ns(44)]
#[ok_index(by_state { fields(state) })]     // [state][scope][node_id]
#[ok_index(by_task_id { fields(task_id) })] // [task_id][scope][node_id]
pub struct TaskSheet {
    pub state: String,        // open | doing | blocked | done — a CLOSED set
    pub next: String,         // the next action, in the producer's words
    pub created_at: u64,      // the caller's clock when it was opened
    pub updated_at: u64,      // ... at the last move
    pub task_id: Uuid7,       // the EXTERNAL identity; nil = written before it existed
}
```

`task_id` is the task's identity OUTSIDE the node-id space: a uuid7 the caller may
state at open, or one the store mints from the same clock. It is what a channel's
subject or a reference carried to another deployment holds, while `node_id` stays
the graph's internal address (`by_task_id` resolves one to the other). A uuid names
exactly one task: restating the same one is a no-op, a DIFFERENT one for a task that
already has an identity is refused, and the nil uuid answers nobody. Rows written
before the field existed decode as nil and are stamped once by
`backfill_task_ids(scope)`.

Three doors and no more: `POST /tasks/{scope}` (open, idempotent on the name),
`POST /tasks/{scope}/{id}/move` (`{id}` is the task's uuid — a row written before
the identity existed answers by its node id; state and/or next, a field that is
absent is left ALONE), `GET /tasks/{scope}?state=open` (the enumeration, off the
face). There is deliberately no dependency door: a second vocabulary for one graph
is a second thing to keep in step.

`gravity` lists the open tasks into every turn's prompt, best effort — a store that
cannot answer does not fail the turn. That is what makes a turn start from what is
owED rather than only from what was said.

### Skills (ns 36, kind `skill`) — the selectable row, ADR-0015

A skill is an entity node in the fact graph, not a table of its own: the
resolver's question ("which of these fits the task in front of me") is the
graph's retrieval question, so the vector, the landing distance, the community
bins and the weight system are borrowed instead of rebuilt.

```
kind   = "skill"                     // a vocabulary label, nothing allocated
name   = the skill's handle          // the by_name face, an attribute like any other
title  = the short label             // a conventional prop (the vector reads it)
content= what it does, when to use it // a conventional prop (the vector reads it)
preconditions = TEXT JSON array of strings
steps         = TEXT JSON array of {"code_id": n, "note": "…"}, execution order
verification  = TEXT JSON array of strings
invoke_calls  = field, u32: how many times a call was STARTED (ADR-0018)
invoke_ok     = field, u32: ... and how many returned
last_invoked  = field, u64: the caller's clock at the last count
invoke_ok     = prop, u64: how many of those came back  // calls - ok = failures
last_invoked  = prop, u64: the caller's clock at the last record
experience    = NOT a prop: the node's incident facts (weight + decay, ADR-0005)
```

- **The three step-shaped parts are TEXT JSON**, for the reason `CodeRow::parameters`
  is (ADR-0012 §2): the store carries them, the producer owns the shape. A prop
  the store parsed would be a second schema to migrate.
- **Declaring is idempotent on the name**: an existing name IS the same skill and
  the props merge, so a declaration that only says `content` leaves the steps
  alone. `POST /skills/{scope}` answers `{node_id, created}`.
- **`steps` point at ns 35 rows by id**, so a skill never duplicates a script's
  language or parameter definition — the split ADR-0012 drew, used.
- **Reading one is kind-checked** (`GET /skills/{scope}/{node_id}`): unknown id
  404, a node of another kind 400 with what it actually is.
- **Resolving is retrieval filtered to the kind** (`POST /skills/{scope}/resolve`
  `{query, limit}` → `[{node_id, name, title, content, steps, score}]`), with the
  `by_kind` scan as the fallback when nothing lands: no engine still means "here
  is what I can do", and a scan reports `score: 0.0` rather than a fake distance.
  Nothing is counted here — a candidate nobody chose is not a read (ADR-0005).
  A call that WAS made is counted, and that is a different question (ADR-0018).
- **Usage is counted at the call, on the node.** `POST /skills/{scope}/{node_id}/touch`
  takes `{event, ts_ms}`: `attempt` when a caller dispatches, `success` when the
  answer came back. Two records, because the caller does not know the outcome when
  it starts — which is exactly how "tried and it broke" stays visible (`calls - ok`).
  The three props are merged into the dynamic segment like any other — no declared
  field, no new column, no re-label (and, once ADR-0019 lands, no vector re-encoded:
  it will live in ns 43 rather than in this payload). A node counter and
  an edge counter are not the same measurement — the node's says whether a thing is
  alive (telemetry), the edge's says how strongly two things belong together
  (ranking); see §"the three counters" below.
- **No planner, no ordering, no write-back.** Those stay gravity's (Phase 4.6) and
  the consolidation layer's (Phase 5): k10r answers "here is the row".

### Users (ns 42) — the identity collection, as a node set

The one node collection k10r does NOT declare itself: `MemberRow` (ns 42,
`crates/mem-core/src/channel.rs`) is the identity layer ADR-0009 §1 put on the
channel side — one row per PERSON, keyed by the member id alone (ADR-0025 §2):
display name + human/agent. The channel belongs to the `memberships` table, not
to this key. ADR-0014 makes the collection a graph participant rather than a
proxy row:

```rust
#[derive(KeyEncode, ...)]
#[ok_ns(42)]
pub struct MemberKey { pub member_id: Uuid7 }

#[derive(DocumentEncode, ...)]
#[ok_ref(MemberKey)]
#[ok_ns(42)]
#[ok_index(by_name { fields(display_name) })]
pub struct MemberRow { pub display_name: String, pub role: u8 }
```

- **CLOSED type**: "user" is one type, declared once, so the collection is the
  type marker and the row needs no `kind_id`. Entities keep the open-kind shape
  because their kinds arrive at ingest; people are registered, not discovered.
- **The key needs no change to become a ref**: `[42][len][member_id 16B]` is a
  self-describing endpoint like any other. One type name joins the edge's
  `#[ok_nodes(EntityRow, MemberRow)]` and nothing else in the declaration moves:
  the member-set enum and its ns list are generated from those tables.
- **One useful face, no vector.** `by_name` answers "who is called this"
  (exact match: a name introduces a person, an id addresses them); a channel's
  members are a prefix scan of `memberships`, not of this table. With no vector
  at all, a user is never a landing seed: retrieval lands on knowledge, never on
  people.
- **The reference syntax is `member-{uuid}`**, parsed by `ingest` when
  the tuple's type is the reserved token `user` (ADR-0004's open vocabulary, second
  reserved token after `literal`). The string is wire, never a stored name, so a
  rename cannot move a fact. An unregistered member fails the fact — nothing is
  created. The graph node a member's facts hang on is `member-{uuid}` too
  (`channel::member_node`).
- **The row is read across keyspaces**: members live in the `channel` keyspace,
  the facts in `memory`. A point read through the channel handle is fine; a fact's
  batch never spans the two (okm's `commit_batch` writes into the handle it was
  called on).

### Facts (ns 37) — edge collection

One fact = two nodes + one edge; this is the EDGE table (ADR-0010 §1). Declared:

```rust
#[derive(GraphEncode, ...)]
#[ok_ns(37)]
#[ok_nodes(EntityRow, MemberRow)]   // the member tables: entities (36), people (42)
#[ok_index(
    by_since { fields(since) },              // two faces, each naming its reader
    by_scope_weight { fields(scope, weight) },  // the scope-prefixed ranking (PLAN 4a)
)]
pub struct Facts { /* scope / since / confidence / weight / 3 counters / 2 clocks / 8-slot recent ring / by / vis */ }
```

- **`by` and `vis` are the assertion's speaker and its audience** (layout v4,
  2026-12-01). `by` is a member id (`Uuid7`, 16 bytes) or nil, which means the
  DEPLOYMENT spoke — a restore, a migration, a scheduled pass, anything that is
  not a person. `vis` is ONE bit: `1` (open) = a peer in the organisation may see
  it, `0` (private) = the author's eyes only. Neither is in the 8-slot tuple: the
  speaker is a property of the REQUEST, like `ts_ms` on a checkpoint, so one turn
  speaks with one voice and the tuple stays the shape it is. Both are HOT fields,
  so v4 is a layout GENERATION and not a compatible addition — a hot block has no
  length of its own, so okm refuses to attach a store of another generation and
  re-encodes rows before a new one reads them (ADR-0042/0075). An existing corpus
  therefore comes back through a rebuild or export/import, never in place; when
  it does, its facts carry no speaker and are open, which is what an unattributed
  fact means.

- **The edge collection builds its own keys, so the KEY carries no scope
  segment.** The ROW does carry a `scope` — a denormalized copy of its source
  endpoint's scope, written once — because a face can only be probed by what the
  index encodes, and the weight ranking is asked per scope (PLAN 4a). The endpoints
  stay the authority for membership; the copy is what makes the face usable.
  Scope otherwise rides the ENDPOINTS: an endpoint is a reference to
  `(ns, primary key)`, and an entity's primary key carries the scope. Traversal
  starts at a scoped node, so it stays inside one scope; only a whole-table scan
  ("every edge of one predicate") crosses scopes, and filtering by endpoint is
  the caller's composition. The USER endpoint is the one unscoped endpoint: a
  member is store-global (a channel belongs to one scope), and the edge's own
  denormalized `scope` is what keeps it in the scope the fact was written to.
  Putting a per-scope prefix in the edge key would mean
  hand-writing this collection instead of using the library's edge graph — not
  worth it.
- The declared fields are PROJECTIONS of the relation's props (one datum, one
  home): `since` (the caller's clock, the adjudication input), `confidence`
  (write-side; 255 = absent, i.e. no penalty) and `weight` (the weight system's
  milli-units), plus the three counters and two access clocks the weight system
  folds in. **These count EDGES.** A node's usage counters (`invoke_calls` /
  `invoke_ok`, ADR-0018) are a separate measurement that happens to share the word
  "count": the edge's is an association strength fed to ranking and decay, the
  node's is telemetry answering "is this still alive".
- **The last 8 accesses live in a fixed-size ring at the row's tail**
  (`recent: Vector<u32>`, layout v3): each slot is a SECOND offset from
  `1_767_225_600` (2026-01-01T00:00:00Z), ascending, `0` = unused, shifted right
  by one on write; the ring is always 8 slots (`#[ok_len(8)]` is a write-boundary
  contract, `Default` is hand-written to pad it), and a row written by an older
  version simply lacks the frame and decodes padded, so adding it needs no store
  rebuild. It gives decay a distribution to read instead of a single "last access"
  point; why the carrier is `Vector<u32>` rather than `Offset`, `Bytes`, a cursor
  or a wrapper is the case in okm MODELING's "Homogeneous lists".
- **A relation's open props ride the edge's dynamic segment**, committed in the
  same batch as the link (ADR-0002: one WriteBatch = one transaction). The
  per-assertion `functional` flag stays there — the assertion's own record of how
  it declared its kind's cardinality.
- Face numbers, vocabularies and the dynamic segment's frame construction are
  **okm's internals** and are not repeated here: see okm's
  [MODELING](https://github.com/orbsh/okm/blob/main/docs/MODELING.md). This page
  registers what k10r itself declares (ns, key fields, declared faces, payload
  fields) and the one conclusion it depends on.

### Access (mem-core `GraphStore`)

`ingest(scope, fact)` decodes one 8-slot tuple and runs ADR-0010 §1's steps
1–2: an endpoint resolves by its type slot — `entity_by_name` for an ordinary
type (created when absent, allocating the kind), and for the reserved token
`user` a PARSE of `member-{uuid}` into a `NodeRef` at ns 42
(ADR-0014: nothing is created, an unregistered member fails the fact). Then the
relation either links a new edge or meets an existing one. Two rules, in
this order (ADR-0020):

- **Identity**: `(head, kind, tail)` is ONE edge — the pair is in the graph
  index's key, so this is a seek, not a scan (okm ADR-0041). A re-assertion that
  states the same `since` and `confidence` is `Bumped` and writes nothing; one
  that states a strictly newer `since` or a higher `confidence` rewrites that row
  (`Rewritten`, same `edge_id`), because it is news about the same fact.
- **Functionality**: when the fact declares `functional`, the incumbent edge of
  that kind out of that source is adjudicated against it (`since >` or
  `confidence >=` wins → rewritten in place, otherwise `Dropped`).

It returns `IngestOutcome::{Linked, Rewritten, Dropped, Bumped}`.

Reads: `entity(scope, node_id)`, `entity_by_name(scope, name)` →
`(node_id, row)` (the kind's label rides the row — `row.kind.as_str()`),
`entity_props` / `fact_props` (the dynamic segments), `fact(edge_id)` → the
decoded edge,
`fact_in_scope(scope, edge_id)` → the deterministic point read (see below),
`neighbours(scope, node_id)` → both directions out of one node (degree-cost, both
sides are ref lists on the node rows), `anchored(scope, node_id)` → that
neighbourhood then the node's community slice, `timeline(scope, limit)` → facts by
`since`, newest first, walked over the `by_since` face (scope-blind, so other
scopes' keys are skipped), `chain(scope, from, kind, hops)` → one predicate followed
hop by hop,
`out_edges` and `typed_out` (the traversal currency), plus their
ref-taking forms `out_edges_of` / `in_edges_of` / `typed_out_of` and
`user_ref(channel, member)` — the entry a USER-anchored walk starts from
(ADR-0014: identity is not scoped to the corpus, so those take a `NodeRef`),
and `resolve_ref` answers a `NodeId` (`Entity { scope, node_id }` or
`User { channel, member }`), never a bare id. For a bulk consumer
(the visualization door) `scope_entities(scope)` and `scope_facts(scope)`
return one scope whole — the scan is bounded by the primary-key prefix
`[scope]`, and each edge is reached once because `ingest` puts both
endpoints in the scope it was called with. A functional rewrite keeps the
`edge_id` and never leaves it absent: a new head at a live id IS one
`incorporate` batch (okm takes the old head's rows out and puts the new ones in),
and the payload's own carriers follow in one second batch — the retirement of
the declared-face entries the old payload wrote, and k10r's dynamic segment
(ADR-0010).

Three verbs, and the doors mirror them: `ingest` LINKS (or rewrites in place
when the relation is functional), `withdraw(scope, edge_id)` removes one fact —
row and every derived face entry in one batch (okm's `retract`) — and
`fact_in_scope(scope, edge_id)` is the deterministic read that answers with the
same `edge_id` the write returned. Nothing in that loop needs a search: a
reference is an id.

**Reference links.** A fact names another fact's id in its props under `ref` —
one id or a list — when the other one is not central enough to sit in the head;
the reader then decides whether to follow it (`fact_in_scope`, one id) or not.
`FactView.refs` carries the ids, the doors carry them as `refs`, and the renderers
print them as addresses (`· refs=#41,#57`): a pointer the reader may take, never a
subtree the writer forces in — the shape skills use one level up. Nothing
validates the target: a dangling link is the reader's 404, and a `ref` that is not
an id is not a reference at all.

### Storage assembly

One Fjall **database** per process (one directory, one lock file), and
**two keyspaces**: `channel` (the log is queue-like and takes the store's
highest write rate, so it gets its own LSM tree and its compaction never
drags the other tables along) and `memory` (code + the fact
graph, and later the skills — those tables are discriminated by ns).
`crate::service::open_service` opens the database and attaches each group
with `FjallStore::from_db`. Fjall locks the directory, so a second
`FjallStore::open` on it fails — the keyspace attach is what lets the
groups share one directory and one lock. This is how a process arranges
its tables; k10r stays what ADR-0007 made it (a standalone service with
its own storage, reached only over HTTP).

One consequence worth knowing: Fjall's batch can span keyspaces
(`WriteBatch::insert(&keyspace, …)`, one commit = one WAL write), but
okm's `commit_batch` writes every op into the store handle it was called
on — i.e. into ONE keyspace. A batch that mixed channel ops with code ops
would land them in whichever keyspace received the call, so batches stay
within one keyspace (reads and writes never needed to span the two).


## Fact granularity and identity

**One edge, one assertion.** A node is a concept (a noun you would draw a box around), an edge is an assertion (a verb or preposition you would draw as an arrow), and a modifier is a field on the edge — never a node of its own. One arrow on the map is one fact in the store.

Two tests fix the size, and they are more usable than any statement of an ideal:

- **Can it be refuted alone?** If this arrow could be false while its neighbours stay true, the size is right. If it cannot be imagined false on its own, it is a paragraph — split it.
- **Would it ever be queried alone?** If no question targets it by itself, it is too fine — fold it into a larger assertion, or demote it to a payload field.

**Modifiers do not become nodes.** "In 2022 it was considered overhyped" is not a new node; it is a time and a source on an existing assertion. Minting a node per qualifier explodes the node count while the relations stay as few as before.

**The predicate vocabulary is closed.** Relations are a controlled set of tens (`is_a`, `part_of`, `causes`, `requires`, `contradicts`, `prefers`, `said_by`, `observed_at`, `supersedes`), not one invented per write. A new shade of meaning is an existing predicate plus payload; a change of surface form ("metaverse" / "元宇宙") is absorbed by an alias edge, not by a new relation.

**Identity is separate from the fact.** A fact, once written, is not edited; "these two entities are the same" is the edge `surface_form --alias_of--> canonical_id`, and getting it wrong costs only that edge. Merging therefore never rewrites a fact, and no one-off global deduplication is needed.

The decision has three tiers: an exact key collision merges silently (counters move); same subject and relation with a different object and high similarity goes to the LLM to decide synonym or distinct fact; everything else is a new fact. Most writes should land in the first tier — which requires candidates to be normalised to canonical ids first.

Three numbers show whether the granularity has drifted: facts per `(subject, relation)` bucket (huge: too fine or too generic; always one: too coarse or not normalised), the share of writes choosing an existing node over a new one, and the count and growth of alias edges.
