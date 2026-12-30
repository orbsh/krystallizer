# ADR-0031: The force-feedback graph — session history is a rendering of the graph

**Status**: Accepted (design; 2026-12-30). The graph read (`GET /graph/{scope}`), the graph page (`/viz`) and the touch door exist; the page's feedback path and the time replay are declared, not built.
**Date**: 2026-12-30
**Chinese**: [0031-the-force-feedback-graph.zh-CN.md](0031-the-force-feedback-graph.zh-CN.md)

## Context

Two earlier rulings already took the session apart from opposite ends. ADR-0008 made the container an append-first channel log and made a session a read-time projection over it — a checkpoint record plus the post-coverage increment — with no table of its own; ADR-0006 made the loop stateless, holding nothing between calls and owning a single write, the append. The conclusion was stated plainly and is the premise here: there is no logical session to store.

The system's knowledge lives in the fact graph (ADR-0010): entities and facts, weight on the edge row (ADR-0005, ADR-0028), retrieval that lands in the graph. So two carriers stand side by side — the log holds records, the graph holds what is known — with an extraction pass reading one and writing the other. The interface has kept treating them as two things for two audiences: the chat transcript is rendered from the log and is what a person reads, while the graph is a separate inspection surface (`/viz`), analysis class, read-only (ADR-0007).

Read together, the two halves yield a sharper statement than either alone: if a session is only an append on the channel log, and what the log is really about — its truth — lives in the graph, then the history a user reads is a rendering product, not a stored entity. The architecture already half-admits it: context is derived at read time, the people's view of a channel is assembled at read time, and the projection is computed rather than stored. What remains is to say it and stop half-measuring.

The second datum is a door already built for another purpose. `POST /memories/{scope}/edges/{id}/touch` reports one consult of a fact — k10r cannot see a tool call from inside, so the consumer that used the fact says so; the counter and ring move and the weight folds (ADR-0005). A person looking at the graph is the same act with a different hand: stopping on an edge, citing it, correcting it is a touch.

## Decision

**1. History is a time projection of the graph, not a stored entity.** Records are an append (the channel log, keyed by turn — ADR-0024); knowledge is the graph. "Session history" names the rendering of the graph's operation trail along time, produced at read time: no session object, no transcript table beside the records, no second copy of the trajectory to keep in sync. The chat transcript is one rendering of that projection, the graph view is another; neither is the truth.

**2. One component carries three roles, and none of them gets a second component.** The name is the mechanism: a force-feedback control returns the load to the hand that moves it — the same graph that carries the model's operations carries the person's reactions back as weight.

- **The LLM's operation panel.** The graph is what the model reads and writes: recall lands on nodes and returns the landed community, the exact entrance resolves a name, `ingest` asserts a fact, `merge` / `split` re-cut the structure. An operation is an act on the graph.
- **The user's feedback panel.** The person sees the same graph and reacts to it. Staying on, citing or correcting an edge is a touch, and `POST /memories/{scope}/edges/{id}/touch` is the hook: the edge row's counters and rings move and the weight folds, so the read/write quadrants of the weight system consume the signal directly. The page's feedback is therefore a core door's call, not a second store.
- **The debugger.** The same graph over time is the replay of the operation trail — the turns, the reads, the writes, the touches. Debugging is the visual replay of the graph, not a log viewer standing beside it: what the user watches is not a chat record but the LLM's trajectory of operations on the world.

**3. One signal, one carrier — there is no feedback table.** Feedback is a touch on the edge row the graph already carries; a ratings or annotation table beside it would duplicate the weight state and drift from it — the criterion the design note gives for why a cluster carries no access statistics, a degraded copy of its members' edge counts. A correction is an ordinary write to the graph (an assertion, a merge, a split); a reaction is a touch. There is no third act for either.

**4. The view draws through the analysis door and writes through the core door.** Drawing a scope's graph stays the read-only analysis read (`GET /graph/{scope}`); the human's reaction is the core touch door. The feedback path does not make the analysis API write-capable, and the model's tool list is still the core API — the visualization is not a dependency of any turn loop (ADR-0007).

**5. Time is the projection's parameter, and ADR-0028's boundary stands.** Replaying the trajectory uses the records the store keeps: the channel log with its turn axis, each fact's `since`, the counters and the last eight accesses on the edge row. It does not reconstruct the state of belief at an arbitrary past moment — a knowledge base reads in the present, and the past is carried as evidence attached to the live facts (ADR-0028 §4). Rendering the trail over time is not reopening an as-of query.

## Consequences

- The user-facing artifact is the operation trajectory on the graph; a chat transcript is one rendering of it. A consumer that presents "history" renders the projection and never keeps its own transcript.
- A person's attention on the graph enters the same weight machinery as the model's tool consult: no new table, no new index, no new namespace — the signal is the counter and the ring the edge row already carries.
- The graph view keeps an analysis-class read for drawing and gains a write path through a core door (touch); a change to the analysis surface cannot break a turn loop because the turn loop never touches it.
- The touch door today reports one kind (`Touch::Tool`, a caller-reported consult). Which kind a human gesture counts as — staying a read, citing a consult, correcting a write — or whether human feedback earns a counter of its own is owed when the page's feedback path lands; the mechanism it rides is already there.
- The replay is over the stored records and the graph's own timestamps; touch counts are aggregated and the rings keep the last eight accesses, so an exact per-touch history is not recoverable and is not promised.
- This ADR adds no table, no namespace and no door: it settles what the existing graph read, touch door and projection are for.

## Rejected

- **A stored transcript as the primary entity, the graph as its derived index.** Two truths about one history, with no arbiter when they disagree. The log already is the append and the graph already is the knowledge; reading the two is the projection.
- **A separate feedback store (ratings, likes, annotations, a model-supplied confidence).** It duplicates the weight state on the edge row and drifts from it, and it invites a score that measures nothing calibrated (ADR-0028 rejected a model-supplied confidence on the same ground). Feedback is the touch signal the weight system already consumes.
- **A separate debug log or replay store beside the graph.** A second copy of what the records and the graph already carry, plus a maintenance pass that will not exist; debugging is a rendering over the same graph.
- **A second write surface for the visualization (annotation doors, correction tables).** A correction is an ordinary graph write (`ingest` / `merge` / `split`) and a reaction is a touch; there is no other human act worth a door.
- **The graph page as a read-only analysis view only.** It would leave the human's signal outside the weight system — the read/write quadrants need the signal a person's attention is — and the touch door is already the class of door that carries it.
