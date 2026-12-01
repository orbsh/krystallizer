# The liquid team and the gaseous runtime

> **Languages:** English (primary) · [中文](team-shaped-memory.zh-CN.md)

*Two directions, not two versions of one thing. This is a positioning note: it argues about what each shape is for and records what the memory core already carries. The mechanisms it names are ADRs; it decides nothing itself.*

## 1. Two directions

A coding harness optimizes one person at one machine: fewer keystrokes, better diffs, longer unattended runs. A memory substrate optimizes a group of people around one problem: who said what, what is known, what each participant needs to see next. Both are agent software, and they are not competitors.

DSH belongs to the first family and extends it with a plugin kernel. gravity and k10r start from the second premise: the organization, not the workstation, is the unit. Every shape in this repo follows from that premise — the channel log, the membership model, the per-person read clock, the verdict that rides the projection.

## 2. The gaseous shape

Mechanically, DSH is a service container (Cordis) plus typed events, composed by layers: profiles stack bundles, bundles stack patches, patches stack overlays. The agent loop, the tool registry, the session log and the model adapter are all plugins, and a scope gives each live agent its own visible registrations. The bones are not wrong in every respect — the session is an append-only log, replay is a first-class capability, and registrations are reversible effects. That is the right instinct about state.

What it does not answer is the part that matters afterwards: where the session outlives the process, who owns the compression verdict, how two people and one agent share one log, and what a team is. Those are not plugin problems, and no amount of mounting replies to them.

As a harness it is probably behind Claude Code or Codex, and that is the comparison that matters for it: those are single-operator tools sharpened on real work, and their value is measured in turns completed. DSH's axis is composability, which is measured in configuration. Both are products; only one is a runtime.

Why "gaseous": every boundary — the prompt prefix, the tool array, the injection points, the set of loaded services — is a function of the current configuration. A shape that can be anything at any moment gives nothing to build on. The state has no home, the prefix has no guarantee, the composition has no owner. Gas fills whatever container it is in, and disperses the moment the container opens.

## 3. Why the plugin tradition ends here

Plugin systems in editors and games earned their difficulty: an extension host isolates a crashing extension, an API survives across versions, activation is a lifecycle, and the plugin/engine boundary is a data contract. An agent's "everything is a plugin" solves none of those — plugins and core run in one process under one privilege. What remains is a service container, an event bus, and a configuration layering scheme: distribution engineering, not runtime engineering.

The loop itself does not move either. Function calling, skill, harness: the same loop, improved at year scale — slower than model releases. Extension has always lived on the function side. Skills accumulate, and once they liquefy their boundaries move too. Control flow, in any language, has not gained a primitive in a decade. A runtime that makes its control flow pluggable is not innovating on the loop; it is refusing to decide where the loop lives.

## 4. What a team is, and what "team editions" sell

A team edition today is a shared knowledge base, a permission tree, and a bot in a group chat. None of them has a multi-party channel model. The agent is not a member of the log, messages are not attributed to a sender the model can name, the agent cannot tell what happened while it was silent, and memory has no per-person anchor. The "team" is an RBAC scope wrapped around a personal assistant, and the coordination still flows through people talking to each other.

An AI-native team has a different shape: people do not talk to each other. Each talks to their own agent, and alignment happens in the memory layer — decisions land as facts, the next person's read pulls them, a disagreement shows up as contradicting facts instead of as a meeting. A group chat with an @mention is the old shape wearing a new name: it still assumes that human-to-human traffic is where coordination lives.

This is also why k10r is shaped the way it is. The design was not "an assistant with memory"; it was a shared memory that several participants read through their own projections.

### Organisations nest; isolation is strong between them, weak inside

An organisation is a graph node (`team-{uuid}`) exactly as a person is, and its row (ns 48) carries only metadata — the identity and the name. Nesting is an ordinary fact: `team-{child} --PART_OF--> team-{parent}`, written and read like any other relation, so the org chart needs no vocabulary of its own. Two organisations with no such path between them are unrelated, which is what "a different organisation is a different entity" means once it is said in a graph. A person may belong to several — one employer is today's common case, not the shape the model fixes on: task-shaped work already forms standing partnerships, and a partnership is an organisation too. Membership is therefore per (person, organisation), never an attribute of the person.

The visibility rule follows from what these groups are:

- **Strong between organisations.** No read crosses from one to another, at any level of the datum.
- **Weak inside one.** Once a datum entered an organisation it is visible to it. Inside, visibility is convenience (a channel's own line), not a wall — transparency is the thing being sold. A team of five that must administer a permission tree has bought bureaucracy, not memory.
- **Superiors see downwards.** A member of an ancestor organisation sees what its descendants hold. That is the only asymmetry, and it is what makes "private" mean something: *one's peers do not see it*, not *nobody does*.

So a datum's sensitivity is **one bit, not a ladder**: peer-visible or not. Both levels are visible to its author and to the ancestor chain. The default is OPEN — efficiency outranks secrecy, because this is a tool for teams and a core that silently withholds is worse than one that occasionally over-shares inside a group whose members talk to each other anyway.

The store does not carry this yet: a fact records what it says, not who said it, so there is nothing to filter on. An author (`by`) on every fact, and a viewer on the read side, are the next landing (`PLAN`, Open).

## 5. What the memory core already carries

The primitives are not the point — every competent harness has a loop, tools and a session. What differs is which of them are structural. In this store:

- **One log per channel**, append-only, with checkpoints; a channel IS one scope's conversation, so the container and the corpus coincide (`MODELING`, "What `scope` is").
- **Members are rows** at ns 42 with a display name and a human/agent kind. A person is registered, never discovered: an unregistered sender fails the fact rather than inventing a person (ADR-0014).
- **Every message carries its sender**, and attribution is applied at serialization, never written into the log, so a role correction needs no log surgery (ADR-0009 §1).
- **Two reads of one log.** People read records in log order. The model reads turns: the user messages between two replies merge into one thing said, and every line carries `[display-name(id=N)]` — the name so the model can speak about a speaker, the id so it can look the member up in the graph (ADR-0009 §4).
- **The read cursor is per (channel, member)** (ns 39, ADR-0008 §2). The prompt-cache clock is a person's clock, which is what makes "each participant's increment" a real quantity rather than a metaphor.
- **A profile is facts on the member node**, not a channel attribute: one preference is one edge, governed by the weight system per fact (ADR-0009 §1, ADR-0014). The membership row is keyed `(channel, member)`; the member id itself is store-global, and a person never arrives through extraction.
- **An agent is a member that may be silent**: before speaking it pulls everything it missed since its own last message, not just what was addressed to it (ADR-0009, Context).

## 6. Why the turn must be stateless

A team forms around a problem and dissolves when the problem moves. Its unit of work is therefore a channel that exists while the work exists — not a workstation, not a session in an app. A turn must be dispatchable: any actor, any machine, any time, with no resident process to be attached to. That is gravity's shape — one projection read, one LLM/tool-call loop, one append — and it is what lets the same turn land in a booth, on a CLI, or behind a page.

The corollary is where coordination lives. Not in a chat, not in a queue: in the projection. k10r decides what this participant needs to know at the read and hands the verdict down as data; the executor does not choose the cut and has no door to request compression.

## 7. Why a plugin runtime cannot imitate this cheaply

A plugin hung before the request receives a one-dimensional message array. Coverage, the cursor clock and the cut live in the store; to reach the same effect the plugin has to call back into a control plane, and that control plane is the memory core. The lifecycle is the second wall: a patched loop is still a resident kernel, so stateless dispatch has to be built outside it. The full argument and its costs: `projection-centric-agent-runtime` in the wiki.

## 8. What is not designed yet

- **Teams have an identity, a visibility RULE, and no enforcement.** A team is a row (ns 48) with a uuid and a name, a node in the graph, and a channel can be about one. The visibility rule is written down (§4: organisations nest by ordinary facts; strong between organisations, weak inside; superiors see downwards; one bit of sensitivity; default open) — but a fact records what it says and not who said it, so nothing filters today. `by` on every fact and a viewer on the read side are the next landing (`PLAN`).
- **No cross-member conflict resolution.** Facts are immutable and identity is a separate layer (ADR-0029, draft): a merge is an alias edge, identity resolves in three tiers, and `supersedes` exists only as a predicate in the vocabulary. "Two members believe incompatible things" is representable today; adjudicating it is not.
- **No subscription, no push.** k10r never calls an executor — its only outbound client is embeddings (ADR-0007 as revised). Every trigger is pull-side: the compression verdict at the read, ADR-0009's passive interrupt as the cheap half-step whose judgment belongs to the executor. gravity's field-clock wake (ADR-0016) is armed by the executor after a read and can outlive eviction, but the store does not wake anyone.
- **No background consolidation.** Dreaming/consolidation and document-to-graph population are explicitly deferred (`PLAN`, Open).
- **No reader filter.** A scope is one corpus and the channel side carries no scope segment; member nodes are anchors, not ACLs. Isolation today is deployment-level (one store per scope binding), not per-member visibility.

## 9. The two shapes side by side

| | Gaseous runtime | Liquid team (this shape) |
|:--|:--|:--|
| Unit of work | A session in one process | A channel around a problem |
| Session truth | An append-only log, folded in-process | An append-only log in a store service |
| Compression verdict | A hook before the request | The store's policy at the read |
| Extension | Mount a plugin; stack configuration layers | A row in a table; skills emerge from the graph |
| Team model | None | Members, senders, per-person clocks, profile facts |
| State between turns | Held by the process | None; the executor is disposable |
| What it buys | Any composition | Any placement, one shared memory |
| What it cannot do | Outlive the process as truth-holder; coordinate people | Conflict adjudication; push |

## 10. What would falsify the thesis

- If teams keep a human-to-human chat as the place where alignment happens and use memory only as a search index, the coordination claim is decorative.
- If per-member increments never differ — everyone always reads everything — the per-person projection is machinery without a use.
- If facts never contradict, the missing conflict machinery is not owed yet.

Each of these is checkable from the store's own rows, which is the reason to write them down now rather than after the first team uses it.