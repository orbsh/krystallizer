//! Phase 2.5's view layer: the projection as an ORDERED structure.
//!
//! ADR-0008 §2 declares the order, ADR-0006 §2 owns its placement (view
//! side, never write side). Head first:
//!
//!   1. the head — initialization memory (ADR-0001): the facts incident
//!      to the user node, weight-descending, injected at the head of the
//!      context;
//!   2. the compression point — the checkpoint's `coverage_ts` and the
//!      summary that covers everything at or before it;
//!   3. the increment — every log row strictly after `coverage_ts`, in key
//!      order (BE bytes == time order, no sort).
//!
//! Storage stays full; the view only orders and names (the role code
//! becomes the LLM role name here — ADR-0008 §2 puts that mapping on this
//! side of the wire). One representation: the caller receives structure
//! and renders it, and every message entry keeps its key so a delta
//! record can be written from it.
//!
//! The view runs NO graph algorithm: the head is one node's incident
//! edges in both directions, deduplicated by edge id — not a traversal
//! with a visited policy. Deeper walks are the caller's composition over
//! the graph's own reads (ADR-0003).

use crate::channel::{member_role, role, ChannelStore, SessionView};
use crate::graph::Viewer;
use crate::graph::{FactView, GraphStore, IngestError, Recall};
use crate::render::RenderFormat;
use okm_core::Uuid7;
use std::collections::BTreeSet;

/// The recall defaults the recall door and the session read's
/// utterance-keyed background share: ten landing seeds and twenty shown
/// facts — ADR-0010 §5's few-hundred-token answer, one representation.
pub const RECALL_SEEDS: usize = 10;
pub const RECALL_BUDGET: usize = 20;

/// The corpus the head reads.
///
/// Defaults to 1 because a fresh scope starts at one and the door rarely knows
/// better; the NODE inside it is no longer a default — it is resolved from the
/// channel's members (ADR-0009 §1).
pub const DEFAULT_SCOPE: u64 = 1;

/// The assembled projection. The order is the field order: head, then the
/// checkpoint (coverage point + summary), then the increment.
#[derive(Clone, Debug, PartialEq)]
pub struct Projection {
    /// Initialization memory: the facts touching the user node, both
    /// directions, deduplicated by edge id, weight-descending (ties by
    /// edge id, so repeated reads of one corpus answer identically).
    pub head: Vec<FactView>,
    /// The per-member projection the checkpoint + increment come from.
    pub view: SessionView,
}

/// The LLM role name for a stored role code (ADR-0008 §2's mapping), or
/// `None` for a code the store never polices — the caller's bug, surfaced
/// rather than guessed at.
pub fn role_name(code: u8) -> Option<&'static str> {
    match code {
        role::USER => Some("user"),
        role::ASSISTANT => Some("assistant"),
        role::TOOL => Some("tool"),
        role::SYSTEM => Some("system"),
        _ => None,
    }
}

/// What a transcript calls a speaker. A name is something somebody SETS: a member row may exist
/// with nothing in that column (a booth joins a person with `display_name: ""` because the login
/// name lives in the venue's auth store and is not its to copy), and an empty name is absence, not
/// a name — a blank speaker reads as a broken log. So the id is the fallback in both cases: a row
/// nobody named, and a row nobody registered. What somebody set wins, including a rename.
pub fn member_label(display_name: &str, member: okm_core::Uuid7) -> String {
    if display_name.is_empty() {
        format!("member-{member}")
    } else {
        display_name.to_string()
    }
}

/// Assemble one member's projection for one channel: the head from the
/// fact graph, the checkpoint + increment from the log.
///
/// `scope` / `user_node` are stated rather than inferred — the mapping
/// from a member to a graph node is Phase 2.7's, and inventing one here
/// would put a policy in the storage layer.
pub fn assemble(
    channels: &mut ChannelStore,
    graph: &mut GraphStore,
    channel_id: u64,
    member_id: Uuid7,
    scope: u64,
) -> Result<Projection, IngestError> {
    let mut view = channels
        .fetch_full(channel_id, member_id)
        .map_err(IngestError::Storage)?;
    // WHAT A READER IS GIVEN IS THE STORE'S DECISION, and it stays here on purpose: a caller that
    // assembled its own prompt would put the knowledge policy in every call site, which is the
    // thing this side exists to prevent.
    //
    // A PERSON's turns are a conversation: they issue instructions that change the context in ways
    // nobody can predict, so the model needs part of the record to follow them. An AGENT is a
    // program running a known shape — it acts from the current message, its skills and what it
    // committed to memory — and handing it the transcript would be budget spent on noise. Its rows
    // are not lost: they are the supervision record a person opens.
    if channels
        .member(member_id)
        .map_err(IngestError::Storage)?
        .is_some_and(|row| row.role == member_role::AGENT)
    {
        view.increment.clear();
        view.summary = None;
    }
    // The head is the FROZEN set the checkpoint recorded (ADR-0008 §2): the
    // initialization memory is snapshotted as a set of edge ids at compression
    // time and re-rendered per request, so `?format=` still picks the
    // representation while the head's bytes stay stable between compressions.
    // Before the first compression there is no snapshot, so the live traversal
    // answers — over EVERY member of the channel (ADR-0009 §1).
    let head = match &view.head {
        Some(ids) => {
            let mut head = Vec::with_capacity(ids.len());
            for wire in ids {
                // A stored head that no longer parses, or whose edge is gone,
                // is absence (the frozen set outlived its row); a store that
                // cannot answer is not, and it propagates.
                let Some(key) = graph.key_of_wire(wire) else {
                    continue;
                };
                if let Some(fact) = graph.fact_view_as(&key, Viewer::member(member_id))? {
                    head.push(fact);
                }
            }
            head
        }
        None => member_memory(
            channels,
            graph,
            scope,
            channel_id,
            Viewer::member(member_id),
        )?,
    };
    Ok(Projection { head, view })
}

/// The utterance-keyed background (ADR-0031 §6): the user's own words are the
/// query, and ONE recall is the answer — landing, the landed community,
/// rendered in the requested format, budget-capped, possibly empty (ADR-0003's
/// legal "nothing landed"). No LLM decides it and none is called.
///
/// `ts_ms` is the read's caller clock: when it rides the read the shown facts
/// count as reads and re-fold their weight, as in any stamped recall
/// (ADR-0005); absent, the answer is served and nothing is counted. This is
/// the in-process seam's entry point: the HTTP session read and gravity's
/// in-process surface both call it, so the two answer the same block from the
/// same query.
pub fn background(
    graph: &mut GraphStore,
    scope: u64,
    utterance: &str,
    ts_ms: Option<u64>,
    format: RenderFormat,
    viewer: Viewer,
) -> Result<Recall, IngestError> {
    graph.recall(
        scope,
        utterance,
        RECALL_SEEDS,
        ts_ms,
        RECALL_BUDGET,
        format,
        viewer,
    )
}

/// One MESSAGE as the LLM reads it (ADR-0009 §2): consecutive records from the
/// same side collapse into ONE, and every line carries `[name(id=N)]` so the
/// model can name a speaker and look the member up. Tool rows are skipped for
/// now.
///
/// Not a "turn": a turn is the store's key axis (ADR-0024), which is a
/// different unit — one request and everything it did. This is the rendering,
/// and merging can span turns (a user typing twice before the answer).
#[derive(Clone, Debug, PartialEq)]
pub struct ModelMessage {
    pub role: &'static str,
    /// Merged text, one `[name(id=N)] …` line per underlying record.
    pub text: String,
    pub start_ts: u64,
    /// When the turn ENDED. A reply keeps the clock it finished on, so a line a
    /// user typed mid-generation is visible as having arrived inside the span.
    pub end_ts: u64,
    /// The member ids this turn speaks for, in line order.
    pub senders: Vec<Uuid7>,
}

/// The projection as the messages the LLM reads — its side of the channel.
///
/// Two rules, both from ADR-0009 §2: messages between two replies MERGE into one
/// user turn (a burst typed before the model answered is one thing said), and the
/// order is the log's own key order — the reply is keyed by its FIRST token's
/// clock, so a message typed during a generation sorts before that reply while
/// the reply's `end_ts` still says when it finished.
pub fn conversation(
    channels: &mut ChannelStore,
    channel_id: u64,
    member_id: Uuid7,
) -> Result<Vec<ModelMessage>, IngestError> {
    let view = channels
        .fetch_full(channel_id, member_id)
        .map_err(IngestError::Storage)?;
    messages_of(channels, channel_id, &view.increment)
}

/// The same merge over rows a caller already holds — the door has the increment
/// from its own projection and must not scan twice.
pub fn messages_of(
    channels: &ChannelStore,
    _channel_id: u64,
    rows: &[(crate::channel::MessageKey, crate::channel::MessageRow)],
) -> Result<Vec<ModelMessage>, IngestError> {
    let mut messages: Vec<ModelMessage> = Vec::new();
    for (key, row) in rows {
        if row.kind != crate::channel::kind::TEXT {
            continue; // tool calls / results are not in the conversation yet
        }
        let Some(speaker) = role_name(row.role) else {
            continue;
        };
        // An unregistered sender is absence, not a failure: the line falls
        // back to the id-derived name.
        let name = match channels.member(row.sender).map_err(IngestError::Storage)? {
            Some(member) => member_label(&member.display_name, row.sender),
            None => member_label("", row.sender),
        };
        let line = format!("[{name}(id={})] {}", row.sender, row.content);
        let ended = row.end_ts_ms.max(key.ts_ms);
        match messages.last_mut() {
            // A run of user messages between two replies is ONE thing said.
            Some(message) if message.role == "user" && speaker == "user" => {
                message.text.push('\n');
                message.text.push_str(&line);
                message.end_ts = message.end_ts.max(ended);
                message.senders.push(row.sender);
            }
            _ => messages.push(ModelMessage {
                role: speaker,
                text: line,
                start_ts: key.ts_ms,
                end_ts: ended,
                senders: vec![row.sender],
            }),
        }
    }
    Ok(messages)
}

/// The facts incident to EVERY member of the channel, both directions, each edge
/// once — the head before the first compression.
///
/// ADR-0009 §1: a member's facts live on the node `member-{channel}-{id}`, and
/// the head is what that node touches, for all of them (the agent included: its
/// facts are as much initialization memory as the user's). Member order is the
/// store's (by id); the sort is weight-descending, ties by head, so repeated
/// reads of one corpus answer identically.
pub fn member_memory(
    channels: &mut ChannelStore,
    graph: &mut GraphStore,
    scope: u64,
    channel_id: u64,
    viewer: Viewer,
) -> Result<Vec<FactView>, IngestError> {
    let members = channels.members(channel_id).map_err(IngestError::Storage)?;
    let mut seen = BTreeSet::new();
    let mut head: Vec<FactView> = Vec::new();
    for (key, _) in members {
        let name = crate::channel::member_node(key.member_id);
        let Some((node, _)) = graph.entity_by_name(scope, &name)? else {
            continue; // no facts hang on this member yet
        };
        let edges = graph.out_edges(scope, node)?;
        let incoming = graph.in_edges(scope, node)?;
        for key in edges.into_iter().chain(incoming) {
            if !seen.insert(key.clone()) {
                continue;
            }
            // A head whose edge is gone is absence, not a failure.
            if let Some(fact) = graph.fact_view_as(&key, viewer)? {
                head.push(fact);
            }
        }
    }
    head.sort_by(|a, b| {
        b.edge
            .weight
            .cmp(&a.edge.weight)
            .then_with(|| a.key.cmp(&b.key))
    });
    Ok(head)
}
