# ADR-0008: Unified Channel Log — Agent Context as a Projection, Heuristic Compression

**Status**: Partially landed (2026-10-09: the minimal slice — channel messages ns 33 + checkpoint ns 34, `ChannelStore::append`/`fetch_full`/`append_checkpoint`, serving gravity Phase 0; 2026-10-20: the compression policy engine (§4); the same day, two rulings: the checkpoint is the CHANNEL's POINTER (no member segment in its key), and the compression state lives in the CHECKPOINT TABLE ALONE — the initial prompt's snapshot rides the row, and no decision log exists; pending: threads, topic tags, members, and the code's constant member segment + folding the decision log into the checkpoint)
**Date**: 2026-09-22
**Chinese**: [0008-unified-channel-log.zh-CN.md](0008-unified-channel-log.zh-CN.md)
**Amends**: ADR-0001 (summarize's truncation step), ADR-0002 (session message key), ADR-0006 (session read/write shape)

## Context

ADR-0001 defined session control (branch/tail/summarize) over an
agent-owned session document, and ADR-0002 keyed session messages as
`(ns, user_id, session_id, seq)`. Two consumer shapes were left as
separate containers:

1. **Human chat** — multi-party channels, private chats (a two-member
   channel), read cursors, threads anchored on messages, topic tags.
2. **LLM conversation** — an agent's context window, its length control
   (compression), and cooperation with active memory extraction.

Both shapes consume the same underlying object — an ordered message
log — but the draft carried them as two containers. That meant
implementing "pull increments", "compression", and "read tracking"
twice, and the differences between the two implementations (coverage
vs unread cursor, checkpoint vs history) are exactly the differences a
projection layer absorbs.

A second defect surfaced in the same area: ADR-0002 rejected wall-clock
timestamps for message ordering ("two messages in the same millisecond
must not reorder") in favor of a per-session monotonic seq. The
rejection considered only cross-sender disorder; it missed the reverse
risk — a seq assigned by a shared counter has no relationship to
causality, while a reply's timestamp provably postdates the message it
replies to (the replier must have seen it).

## Decision

### 1. One container: the channel log

The human chat and the LLM conversation share ONE storage primitive: a
**channel log**, keyed `(ns, channel_id, turn, timestamp)`, append-only outside a
turn that has already closed (ADR-0024: a turn's rows are written as it runs and
the store collapses the redundant ones when the turn closes). Nothing else is a
container.

- Private chat = a channel with two members. A group chat = N members
  (members are SENDERS — §5 and ADR-0009).
- An agent's "session" is NOT a container. It is the **channel's own
  projection**: the channel's checkpoint (pointer + summary) + the
  increment after that pointer.
- Threads are sub-channels anchored at `(channel_id, timestamp)` — the
  same messages table with a parent pointer, a public second dimension.
  They are NOT agent branches.
- Topic tags are a SECONDARY INDEX over message rows (OKM index
  entries; tag trees per the existing tag-tree design), never a third
  container. Forum-style consumption (pull by topic) and IM-style
  consumption (follow by time) are two read paths over one log.

### 2. The agent's context is a projection

The agent never owns, truncates, or rewrites the log. Its context is
assembled at read time, for one purpose only: letting the conversation
continue without managing context length. What must be remembered across
sessions goes to the long-term side (the graph, the active surface); the
context side keeps just "one summary + the initial prompt + the most recent
raw messages". The checkpoint is the carrier of that seam: it records up to
WHICH record of the log the span has already been turned into a paragraph.

```text
channel:  [m1][m2][m3][m4][m5][m6][m7]...
                        ^
checkpoint: pointer → m4; content = summary(m1..m4) + the persona snapshot of that moment
projection: [persona snapshot][summary] + [m5][m6][m7]
```

- **Compression is append, never truncate.** summarize = run the
  summary through a tail (ADR-0001's single-turn branch) → land a
  checkpoint (pointer + summary text) → the projection now reads the
  newest checkpoint + the increment after its pointer. The log itself never
  shrinks; a bad summary can be re-run, and history can be re-segmented and
  re-compressed at any time. This breaks the "compression must swallow all
  history" convention: each compression covers a bounded span, so summary
  quality stays bounded.
- **The seam is SOFT, not a hard cut.** The tail prompt (§4) makes the
  summary read as a continuation — the span's own account, not an outline —
  so the two sides of the point read continuously. That is why the
  experience is better than a hard split: what the seam gives up is
  phrasing and repetition, never facts, decisions or open questions. And
  because the seam is soft, small errors at the boundary are not fatal (a
  span compressed twice, or one round late, costs one model call — not a
  broken context).
- **The compression point stands BESIDE the log, not inside it.** The
  checkpoint lives in its OWN table (ns 34), pointing into the log — its
  mutability never touches a log row. Append-first (ADR-0002) covers the
  graph and the data side; it does not apply to the log, whose records are never
  rewritten — the one deletion it has is a closed turn's own redundant rows
  (ADR-0024), and a record outside that window is permanent.
- **The checkpoint is the CHANNEL's pointer.** The ROW names the record its
  summary ends at — `(turn_id, ts_ms, sub)`, an address in the log's own key space
  — while the table's KEY stays `[channel][ts_ms][sub]` so checkpoints order by
  when the compression happened, not by which turn it covered (ADR-0024 §7: a turn
  suspended for an hour compresses long after a newer one). A row holds three things: the summary
  of the span that pointer ends, the SNAPSHOT of the initial prompt taken at
  that compression, and the state "no summary yet" (a compression in flight).
  Reading the projection = take the highest-keyed row that HAS a summary, then
  cut the increment from the record it points at. The pointer must name a
  RECORD, not a millisecond: one millisecond can hold several records (§3's
  `sub` exists for that), and a ts-only pointer silently drops the
  same-millisecond records that sort after the cut — out of the increment and
  out of the summary at once.
- **The initial prompt rides the checkpoint as a snapshot, never recomputed
  per read.** The persona/style is assembled from the graph, and this round's
  memory add may change it — recomputing per read means it can change per
  read, while the prompt cache's premise is a BYTE-STABLE prefix: one wobble
  in the head re-prices the whole context and gives back what compression
  saved. So the snapshot is produced at the compression and stored with the
  checkpoint; every read until the next compression uses it. What it holds is the
  FACT SET (those edges' ids), not rendered text: each read still renders it per
  `?format=`, and because the inputs are frozen the bytes stay stable — so
  `struct` and the text formats each keep their own meaning. The cost is that
  persona updates lag to the next compression — freshness traded for cache
  stability, deliberately.
- **The checkpoint is itself a log layer, isomorphic to the channel — two layers,
  and that is the ceiling.** Channel records are layer 0; a checkpoint row is a
  node in layer 1 whose key `[channel][ts_ms][sub]` IS a pointer into layer 0.
  **Above it is not a summary of summaries — it is the fact graph**: what should
  survive repeated compression becomes triples in the graph, which is a different
  structure, not a third layer of this stack. So a checkpoint row holds both ends
  at once — the pointer down into the log, the frozen fact ids (`head`) up into
  the graph — it is the seam between the two pipes. Hence there is no "current
  row" state cell: the state is always "the newest node", exactly as the channel's
  state is its last record. Append-only here is not a concession to concurrency —
  it is what the layering requires: a new node opens ON the pointer, the old one
  stays put, and no summary is ever destroyed by the next compression.
- **Rows accumulate; reads take the newest.** A duplicate compression (the
  same span compressed twice) writes its own row pointing at the same node —
  idempotent by construction, the price being one wasted model call, which is
  acceptable. A summary that comes back for an EARLIER pointer lands below the
  newest row, invisible to reads — and is NOT deleted: it is free history
  (which span was compressed when), and deleting it would cost a write. No
  arbitration of arrival order, no lock.
- **The "compression in flight" marker is simply a row without a summary.**
  Seeing a row newer than the current coverage that carries no summary, the
  engine proposes nothing on that read. The system runs without the marker
  too — compression is usually faster than the conversation — it only saves
  one wasted request. It is therefore a LEASE, not a latch: the node stores
  the store's clock when it was opened, and a marker older than the prompt-cache
  lifetime is treated as dead, so the span is proposed again — at the same
  pointer, never at a fresh split, so a late summary from the attempt that
  looked lost still lands on a row that covers exactly what it summarizes.
  Without that, one summary that never lands (the turn died) would silence the
  engine for good: the engine is the only proposer, and a landed summary is the
  only thing that clears the marker. A marker written before the lease existed
  carries no clock and is dead by the same rule.
- **No member segment in the key.** A channel has ONE voice (§3's "one writer
  at a time" is the same fact stated differently), so a single log has no
  second compression subject; and an agent is not the holder of a fixed
  identity — its boundary moves with its long-term memory, and the head is
  replaced after the next compression (serving liquid organisations is one of
  k10r's founding goals). The extra key segment could only be a constant, and
  a constant is not a dimension.
- **Assembly is ordered, head first**: the initial prompt's snapshot
  (persona / style — the initialization memory, ADR-0001) → the compression
  point → the messages after it. The snapshot takes the head position the
  summary used to occupy alone, because it is long-horizon content riding the
  passive channel; the increment follows in key order. Assembly stays a
  k10r-internal detail — the caller receives the projection and never composes
  it, and the head arrives RENDERED (ADR-0010 §5's `format` knob): the caller
  injects that text as-is, it never assembles a head fact list of its own.
- **The read cursor is the CHANNEL's pointer too** (`ts_ms + sub`, again naming
  a record). It is needed only for multi-party channels (two included): there
  "how far I have read" differs per participant and is each participant's own
  fact, so the cursor gains a person dimension only with the members table
  (ADR-0009 / Phase 2.7). In the single-user + agent shape the cursor can safely
  be assumed to be the newest record — the agent reads every turn, so the log's
  last record IS where it read — so nothing needs storing at all: no position and
  no clock, the idle time being "now − the log's last record ts" outright. Even in
  the multi-party shape the model's read needs NO stored position: every read
  answers up to the newest record, so "how far I read" is the log's own end and
  the CHECKPOINT (not a cursor) is what cuts the increment. What a cursor row
  keeps is the clock alone — `read_at`, the caller's clock at that read — because
  the cache clock asks "when did this member last touch the model", and a re-read
  of the same records must refresh it even though nothing moved.
- **The read door is therefore `GET /channels/{c}/members/{m}/session`.** The
  checkpoint belongs to the channel, but the READ that answers with it is an act
  by someone: whose cursor is stamped, whose projection is the answer. No member
  segment in the table does not mean none on the door — a door names who reads,
  not whom the summary belongs to.

This amends ADR-0006: "fetch full session, write back session"
becomes "append own messages, read own projection". The stateless-loop
property is unchanged — persistence and assembly still sink into the
storage layer; only the read/write shape changes. The loop still never
mutates history; now the storage layer structurally forbids it too.

### 3. Order by timestamp (amends ADR-0002's seq)

Message ordering uses **timestamps assigned by gravity at write time**,
not a monotonic counter.

- **Causal consistency for free**: a reply must postdate the message it
  answers (the replier has seen it), so a physical clock gives a total
  order consistent with the causal partial order — a Lamport-clock
  argument with real clocks. A shared seq counter has no such
  property: a reply could land between concurrent messages it
  logically follows.
- **Cross-sender disorder is harmless**: two messages with no causal
  link are concurrent; their relative order changes no semantics.
- **Single clock authority**: gravity's clock IS the channel's time.
  The conversation flow runs on internal time; user client clocks
  never assign order (client timestamps are display metadata at most).
  This removes multi-party clock-skew concerns: only gravity's clock
  needs to be sane, and skew cannot break causality (a reply is always
  written after what it answers was written).
- **Same-millisecond bursts** (gravity serving many users/channels):
  the key appends a tiebreaker — `sub` (`u16`, the writer's sequential
  counter within one millisecond). The writer's own counter is the
  tiebreaker because the channel has ONE writer at a time: a channel's
  gravity instance owns its clock (below), so two appends into one channel
  are sequential, and `u16` overflow at 65 536 messages in one
  millisecond is a pathological signal, not a re-keying need. The landed
  key is `[channel_id 8B][ts_ms 8B][sub 2B]` (MODELING, locked by the hex
  test); a sender segment was considered for the many-writers-per-channel
  case and is not in the key, because no such case exists in the shape
  this ADR defines.
- **max-gap becomes a time difference**: with time as order, the
  largest gap is the max delta between adjacent entries in one range
  scan — no second index, no seq→time lookup.
- Storage cost is a net save: events must carry timestamps anyway; the
  separate seq column disappears.

### 4. Compression is a parameterized policy engine

Compression triggering is heuristic, never an LLM judgment: deciding
"did the topic change" via LLM costs one inference and still needs the
summary inference — two model calls for one opportunity. The split
point must be free. The heuristics:

- **Cache-clock trigger**: when the prompt-cache TTL approaches expiry
  (e.g. 50 idle minutes of a 1-hour cache) AND the context carries
  weight (above a minimum percentage), compress — the cache is about
  to invalidate anyway, so compression costs nothing. If the context
  is trivial (a few messages, under the floor), skip; the clock is a
  free signal, not an obligation.
- **Budget trigger**: at a mid-band threshold (e.g. 50% of context,
  NOT 90% — tiered pricing makes the low band much cheaper, and
  compression quality degrades as spans grow; compressing early keeps
  each summary small and good).
- **Max-gap split point**: within a bounded window before the
  coverage head, split at the largest inter-message time gap —
  conversation pauses are the observable trace of topic changes, at
  zero model cost. Trigger and split must corroborate: if the max gap
  IS the current silence (the idleness that fired the trigger), do not
  compress.

**All thresholds are parameters, not constants.** A policy configuration
(global defaults in `krystallizer.kdl`) holds every number: cache
fractions, budget percentage, window bounds, minimum context floor.
Per-user overrides are a reserved second layer (a lookup before the
global default) — reserved structurally now, populated manually or by
future tuning.

**No pre-paid training set.** A regression fit needs labels ("was this compression
good?"), and there are none; fitting without them fits noise. The one question
that MUST be answered — which span was compressed — is answered by the
checkpoint's own row (its pointer, plus whether a summary is there). So there
is NO decision-log table: parameter snapshots, trigger values and split
positions are recorded when tuning actually exists and labels actually exist —
as a new table at that point, not as storage and writes paid for today. The
verdict rides the projection and serves only the current opportunity; the
verdict AND the three signals' measured values also land one structured-log row
(ADR-0011 — that table already has a debugging reader).

**The engine's inputs are k10r's own, and the verdict rides the
projection.** There is no compression interface on the agent's side —
the caller has no door that requests compression, and the judgment is
not the caller's. The signals are the ones k10r holds: the increment's
timestamps (max-gap), the assembled context's size (the budget
percentage and the floor), and the channel's read position (the cache
clock — the prompt cache sits idle exactly while this projection has not
been read). In the single-user + agent shape the read position IS the log's
last record (§2); multi-party channels are where a cursor row exists. The
evaluation point is therefore the projection READ: the engine runs
while the assembly is produced and returns its verdict WITH the
assembly, never through a second call.

**The compression point may sit mid-log, and the decision is a control
field, never a marked record.** The point is the split the heuristics
chose, not the tail; everything before it is what gets compressed. It
travels beside the records the caller receives — a control field on the
projection, shaped once as an object that holds the conversation and
the control side by side (`{ records: [...], compress: { checkpoint:
30, prompt: "…" } }`): an annotation smeared over the log rows is messy
and leaves no room for the other tail-prompt and control purposes the
same field is for, whereas one structured field absorbs them all
without re-spelling the record shape. The tail prompt's TEXT rides that
field, which makes it a k10r-declared artifact (PROMPTS) rather than
something the caller invents.

**The turn that compresses is a second branch, and coverage stays
k10r's arithmetic.** On the directive the caller runs an extra turn —
the records before the point plus the tail prompt — out of band, as a
branch beside the user's turn: the user's interaction neither waits for
it nor sees it. That turn's answer IS the summary and comes back
through the ordinary append path; k10r takes the compressed span's own
last record as the compression point, so the caller never states a
coverage point. This is §2's "tail (single-turn branch)" written
concretely, not a second mechanism.

**Landed 2026-10-20.** The engine is `mem-core/src/compress.rs`: pure
functions, no LLM, no timer, and the verdict shape the paragraph above declares.
The numbers are `compression { context-bytes budget-percent cache-ttl-ms
floor-bytes }` in `krystallizer.kdl`; `cache-ttl-ms` is the FIRE point, set below
the provider's real TTL (that is exactly what the "50 idle minutes of a 1-hour
cache" example above means), and a test asserts the file's numbers equal
`Params::default()`. The door is `GET …/session?ts_ms=`: the idle time is
measured against the read position of §2 (the log's last record in the
single-user shape), and only then is the new read position stamped — reading is
the cache clock's only observable, so the order is the signal — while no clock
means the read is served with nothing stamped (the same rule as recall's "no
clock, no count"). The engine's state rides the checkpoint table itself (§2's
pointer rows); no extra log exists.

The code differs from this section in two places, and removing that gap is this
ruling's landing work: the three tables (checkpoint / cursor / the decision log)
still carry a constant `member` segment (`DEFAULT_MEMBER`), the checkpoint's
coverage point is a bare `coverage_ts` with no `sub`, and the decision log
(ns 40) still stands on its own. Target: the checkpoint keyed
`[channel][ts][sub]` with summary + persona snapshot on the row, a cursor row
only in the multi-party shape, and ns 40 withdrawn.

**The checkpoint door takes the summary ALONE (2026-10-20).** No caller states
a coverage point: `POST …/checkpoint` carries `{ summary }`, k10r fills it into
the row it opened (that pointer is the split it served; a summary with no open
row is a 400) — there is nothing to derive a coverage point from, and inventing
one would make this side guess what it is supposed to own. The consumer's half
moved in the same pass: gravity's `SessionProjection.compress` carries the
directive through both surfaces, so the seam is closed at both ends; running the
branch turn is gravity's Phase 3.

### 5. Division of labor with the memory add

Both consume the same log; they serve different layers and do not
merge:

- **summarize** serves the CONTEXT: lossy, for the model's working set,
  within the turn's latency budget.
- **The memory add** serves CROSS-SESSION MEMORY: atomic facts into the
  graph — produced by the model's OWN active memory add (the tool call the
  caller routes to `ingest(fact)`), never by a compression pass. No trailing
  extraction worker exists or is scheduled. The log keeping a closed turn's bytes
  stable means a caller MAY lag, batch or re-run over them; it is an available
  property, not a mechanism. So summarize does not gate the add: the summary
  serves the context, the active add serves cross-session memory, and nothing
  obliges them to be one pass.

The root cause of keeping them separate: different quality/latency
budgets (summary in-turn, the fact's producer is whoever is reasoning) — and
different acts: compression turns a span into a paragraph (continuity), the
memory add turns what was just said into retrievable facts (recall).

**Multi-party participation** — member identity (display name / role
in the members table, attribution applied at serialization), profile
knowledge (graph facts about a member — a member node plus its type label
and edges; there is no `kind=profile` flat category, ADR-0009), and the
interrupt policy (seconds-scale passive trigger through the same policy
engine) — is specified in ADR-0009. Members are the SENDERS' dimension: they
ride a message row's fields and the serialization's attribution, never the
checkpoint's key. The single-user shape needs nothing extra: one channel, one
voice, every trigger on the turn boundary. A SILENT decision is not recorded —
there is no decision-log table; what to record is a question for the day tuning
becomes real.

## Why Not

- **Session as a second container (kept for LLM chats)**: implements
  pull-increments, compression, and read tracking twice; the differences
  (coverage vs cursor, checkpoint vs history) are all absorbable by the
  projection layer. Rejected.
- **LLM-judged topic boundaries**: one inference to judge + one to
  summarize = two calls per compression; the heuristic (max time gap)
  is free and corroborates the trigger. LLM judgment only pays off when
  it replaces the summary call too — which is "compress on the spot",
  the thing the trigger avoids. Rejected as the split-point mechanism.
- **Truncating compression (mainstream shape)**: destroys re-run
  ability. A bad summary over a log whose records were rewritten is permanent;
  over a log that keeps them it is a retry. Rejected.
- **Keying the CHECKPOINT by member (the earlier draft)**: its
  argument was "two agents on one channel each compress their own copy". That
  scenario does not exist — an agent's boundary moves with its long-term memory,
  so there is no fixed identity to key by, and one channel has one voice. An
  extra constant segment would only add a field no one can explain to every
  table. Rejected. The CURSOR is the other case: it records "how far has this
  person read", which matters only with several participants, so it keeps its
  member segment (§2).
- **A separate decision-log table (parameter snapshots + signal values)**: it
  serves "tune the policy later", and no labels exist, so today it has no
  reader — while the real question ("up to which record is this compressed")
  is answered by the checkpoint's own pointer row. The table is withdrawn; add
  it when tuning needs it.
- **Recomputing the initial prompt on every read**: byte-unstable → the prompt
  cache misses every time and gives back what compression saved. The snapshot
  rides the checkpoint.
- **Fit the policy parameters now**: no labels yet; the fit would track noise.
  What to record, and where, is settled when labels actually appear — as a new
  table at that point, not storage paid for today.

## Consequences

- ADR-0002's `(ns, user_id, session_id, seq)` message key is superseded
  by `(ns, channel_id, timestamp+tiebreaker)`; session_id disappears
  from the key space — the unification lands here.
- ADR-0001's summarize loses its truncation step (replaced by coverage
  advance + checkpoint append); branch/tail are unchanged, and "branch"
  (agent-private, checkpoint-prefix tree) stays distinct from "thread"
  (public sub-channel) — both are parented logs differing in visibility.
- The agent loop's contract (ADR-0006) restates as: append own records,
  read own projection; scale-to-zero and statelessness carry over.
- New tables: messages, checkpoints (keyed by the channel's pointer),
  cursors (multi-party only), members (sender identity), message tag index. All
  OKM declares; hex stability tests lock layouts. ns 40 is free again (36/37/38
  are the graph's, 39 is the cursor).
- The policy engine is pure functions in k10r (threshold evaluation,
  max-gap split); LLM calls (summary) stay on gravity's side per ADR-0007.
- With `sub` in the pointer, WHICH record the cut lands on is determinate: the
  increment reads the rows strictly after the coverage pointer in `(ts, sub)`
  order, so same-millisecond messages are never silently swallowed.
- The persona snapshot parks updates at "the next compression" granularity; what
  it buys is a byte-identical prefix between two compressions, so the cache
  holds.
