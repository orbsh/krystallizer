//! The operation trail (ADR-0031 §5, PLAN 6e): one scope's operations along
//! time, as far as the store actually keeps them.
//!
//! The material is exactly what the ADR names and nothing more: the channel-log
//! RECORDS of the channels whose row names this scope (with their turn axis),
//! each fact's ASSERTION (`since`), and the ACCESSES an edge row's ring
//! remembers — the last [`crate::graph::RECENT_SLOTS`] accesses, at SECOND
//! precision, kind not kept (counters are totals, so they ride the fact on its
//! assertion row, not as events of their own).
//!
//! It does not reconstruct the state of belief at a past moment (ADR-0028 §4):
//! an event says what happened when; the fact it names is served as it stands.
//!
//! An assertion is itself a write, and a write pushes its time into the ring —
//! so one millisecond may hold an `Assert` AND an `Access`: the ring does not
//! record which counter a slot moved, and the trail does not pretend it does.

use crate::channel::{ChannelStore, MessageKey, MessageRow};
use crate::graph::{key_hex, FactView, GraphStore, IngestError, Viewer, RECENT_BASE};
use crate::view::member_label;

/// What a trail read keeps when the caller names no limit: enough of a session
/// to read at a glance, small enough for an analysis answer.
pub const TRAIL_LIMIT: usize = 200;

/// The window a trail read selects: `since_ms` inclusive, `until_ms` exclusive
/// (milliseconds, on the same clock the records, `since`s and rings record),
/// and how many of the window's NEWEST events the answer keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    pub since_ms: Option<u64>,
    pub until_ms: Option<u64>,
    pub limit: usize,
}

impl Default for Window {
    fn default() -> Self {
        Self {
            since_ms: None,
            until_ms: None,
            limit: TRAIL_LIMIT,
        }
    }
}

impl Window {
    fn holds(&self, at: u64) -> bool {
        self.since_ms.is_none_or(|since| at >= since)
            && self.until_ms.is_none_or(|until| at < until)
    }
}

/// One operation the store knows happened at `at`.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    /// When the store knows it happened, in milliseconds: a record's key time,
    /// a fact's `since`, a ring slot's second turned into milliseconds.
    pub at: u64,
    pub op: Operation,
}

/// The three shapes of a trail entry.
#[derive(Clone, Debug, PartialEq)]
pub enum Operation {
    /// One channel-log record of a channel whose row names this scope.
    Record {
        channel: u64,
        key: MessageKey,
        row: MessageRow,
        /// The speaker as the store resolves a name TODAY — a rename re-labels
        /// the trail, the same rule the people's view follows.
        sender_name: String,
    },
    /// A fact asserted at `since` (the assertion is the write). Boxed: the
    /// fact view is the wide payload of the enum, and the other two shapes are
    /// a handful of fields.
    Assert { fact: Box<FactView> },
    /// One access a fact's ring remembers: `edge` is the fact's tuple hex,
    /// `kind` its predicate. The ring keeps times only — which counter the
    /// access moved is not recoverable, and not promised.
    Access { edge: String, kind: String },
}

/// Read one scope's operation trail from the two stores it lives in.
///
/// Order is time ascending; events at the same millisecond go records, then
/// assertions, then accesses — the cause before its effect — and within a
/// shape in the order the store enumerated it (channel id, key order). A
/// window holding more than `limit` events answers its NEWEST `limit` (the
/// same end `timeline` keeps); a caller pages further back with `until_ms`.
///
/// Channel rows written before `scope` existed name no corpus (`0`) and belong
/// to no scope's trail until `backfill_channel_scopes` stamps them.
pub fn trail(
    channels: &mut ChannelStore,
    graph: &mut GraphStore,
    scope: u64,
    window: &Window,
    viewer: Viewer,
) -> Result<Vec<Event>, IngestError> {
    let mut events: Vec<Event> = Vec::new();

    // 1. THE LOG RECORDS of the channels this scope owns.
    let channels_of_scope: Vec<u64> = channels
        .channels()
        .map_err(IngestError::Storage)?
        .into_iter()
        .filter(|(_, row)| row.scope == scope)
        .map(|(key, _)| key.channel_id)
        .collect();
    for channel in channels_of_scope {
        let rows = channels.history(channel).map_err(IngestError::Storage)?;
        for (key, row) in rows {
            let at = key.ts_ms;
            if !window.holds(at) {
                continue;
            }
            // An unregistered sender is absence, not a failure: the label falls
            // back to the id-derived name (view::member_label).
            let sender_name = match channels.member(row.sender).map_err(IngestError::Storage)? {
                Some(member) => member_label(&member.display_name, row.sender),
                None => member_label("", row.sender),
            };
            events.push(Event {
                at,
                op: Operation::Record {
                    channel,
                    key,
                    row,
                    sender_name,
                },
            });
        }
    }

    // 2. Each fact's assertion at `since`, and the accesses its ring remembers.
    for fact in graph.scope_facts(scope, viewer)? {
        let since = fact.edge.since;
        let edge = key_hex(&fact.key);
        let kind = fact.kind.clone();
        // The ring stores SECONDS since RECENT_BASE; 0 is an unused slot.
        for slot in fact
            .edge
            .recent
            .elems
            .iter()
            .copied()
            .filter(|&slot| slot != 0)
        {
            let at = (RECENT_BASE + u64::from(slot)) * 1000;
            if window.holds(at) {
                events.push(Event {
                    at,
                    op: Operation::Access {
                        edge: edge.clone(),
                        kind: kind.clone(),
                    },
                });
            }
        }
        if window.holds(since) {
            events.push(Event {
                at: since,
                op: Operation::Assert {
                    fact: Box::new(fact),
                },
            });
        }
    }

    // Time order; ties keep the shape order (stable sort over the rank).
    events.sort_by_key(|event| (event.at, shape_rank(&event.op)));
    if events.len() > window.limit {
        events.drain(..events.len() - window.limit);
    }
    Ok(events)
}

/// The tie order at one millisecond: a record (what was said or done) before
/// the assertion it led to, before the accesses the fact then took.
fn shape_rank(op: &Operation) -> u8 {
    match op {
        Operation::Record { .. } => 0,
        Operation::Assert { .. } => 1,
        Operation::Access { .. } => 2,
    }
}
