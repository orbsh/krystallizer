//! Phase 2.6's compression policy: the three signals as PURE functions
//! (ADR-0008 §4). No store, no clock of its own — the caller states the
//! assembled size and the idle time, so every case below is a table
//! entry rather than a fixture.
//!
//! The cases lock the decisions the design made, not just "it fires":
//! the budget is a mid band (not 90%), the ceiling is the floor, the
//! silence that fired the cache clock can never be its own split, ties
//! resolve to the earlier gap so one corpus always answers identically,
//! a span with no TURN BOUNDARY splits at its end (ADR-0024 §7: a
//! compression covers whole turns, never half of one), and a record is
//! addressed by `(turn, ts, sub)` rather than by a millisecond.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unwrap_in_result,
    clippy::panic_in_result_fn
)]

use mem_core::channel::{MessageKey, MessageRow, Pointer, SessionView};
use mem_core::compress::{evaluate, tail_span, Params, Stage, TailOp, Trigger, Verdict};

/// A member id in these tests: the identity IS a uuid (ADR-0025 §4), so a small ordinal is spelled
/// as one — the same value the production path carries, not a test-only number.
fn m(n: u8) -> mem_core::Uuid7 {
    let mut bytes = [0u8; 16];
    bytes[15] = n;
    mem_core::Uuid7::from_bytes(bytes)
}

/// The store's clock in these cases. The policy reads it only to age an
/// in-flight marker; every other case is clock-free by construction.
const NOW: u64 = 1_000_000;

const PARAMS: Params = Params {
    context_bytes: 1000,
    budget_percent: 50,
    cache_ttl_ms: 60_000,
    floor_bytes: 100,
};

fn entry(turn_id: u64, ts_ms: u64) -> (MessageKey, MessageRow) {
    (
        MessageKey {
            channel_id: 1,
            turn_id,
            ts_ms,
            sub: 0,
        },
        MessageRow {
            sender: m(0),
            end_ts_ms: 0,
            role: 0,
            kind: 0,
            content: "x".to_string(),
        },
    )
}

/// One record per turn — the shape a finished exchange leaves behind.
fn view(turns: &[(u64, u64)]) -> SessionView {
    SessionView {
        coverage: Pointer::NONE,
        summary: None,
        suggested: Pointer::NONE,
        head: None,
        compressing: false,
        compressing_since: None,
        compressing_at: None,
        increment: turns.iter().map(|(turn, ts)| entry(*turn, *ts)).collect(),
        read_at: None,
    }
}

fn at(turn_id: u64, ts_ms: u64, sub: u16) -> Pointer {
    Pointer {
        turn_id,
        ts_ms,
        sub,
    }
}

/// Budget fires at the mid band and the split is the LARGEST gap between two
/// turns — the span ends at the last record before it.
#[test]
fn budget_fires_and_splits_at_the_largest_gap() {
    let v = view(&[(1, 100), (2, 200), (3, 900)]);
    let verdict = evaluate(&v, 600, None, NOW, &PARAMS).expect("budget fired");
    assert_eq!(verdict.trigger, Trigger::Budget);
    assert_eq!(
        verdict.checkpoint,
        at(2, 200, 0),
        "ends before the 700ms gap"
    );
    assert_eq!(verdict.max_gap_ms, Some(700));
    assert_eq!(verdict.assembled_bytes, 600);
}

/// Below the mid band nothing fires — 40% of the window is still room.
#[test]
fn budget_stays_silent_below_the_mid_band() {
    let v = view(&[(1, 100), (2, 200), (3, 900)]);
    assert!(evaluate(&v, 400, None, NOW, &PARAMS).is_none());
}

/// The floor outranks every trigger: a short view is all signal, and a
/// summary of it costs more than it saves.
#[test]
fn the_floor_silences_every_trigger() {
    let v = view(&[(1, 100), (2, 200), (3, 900)]);
    assert!(evaluate(&v, 50, Some(10 * PARAMS.cache_ttl_ms), NOW, &PARAMS).is_none());
}

/// A compression already in flight silences the engine: the marker row is above
/// the coverage point, and proposing the same span again would buy a second
/// model call for an answer that is already on its way (ADR-0008 §4).
#[test]
fn an_in_flight_marker_silences_the_engine() {
    let mut v = view(&[(1, 100), (2, 200), (3, 900)]);
    v.compressing = true;
    v.compressing_since = Some(NOW - 1);
    assert!(
        evaluate(&v, 900, Some(10 * PARAMS.cache_ttl_ms), NOW, &PARAMS).is_none(),
        "both triggers fire and the marker still wins"
    );
}

/// The marker is a LEASE: one that outlived the prompt-cache lifetime means the
/// summary is never coming (the turn died), so the span is proposed again —
/// otherwise a single lost summary would silence compression forever. The
/// re-proposal names the MARKER's own pointer, not a fresh split: a late summary
/// must land on a row that covers exactly what it summarizes.
#[test]
fn a_marker_past_its_lease_is_proposed_again_at_its_own_pointer() {
    let mut v = view(&[(1, 100), (2, 200), (3, 900)]);
    v.compressing = true;
    v.compressing_since = Some(NOW - PARAMS.cache_ttl_ms - 1);
    v.compressing_at = Some(at(1, 100, 0));
    let verdict = evaluate(&v, 900, None, NOW, &PARAMS).expect("the lease expired");
    assert_eq!(verdict.trigger, Trigger::Budget);
    assert_eq!(
        verdict.checkpoint,
        at(1, 100, 0),
        "the node's own pointer, not the mechanical split at 2"
    );
}

/// The boundary is the lease's own: still live AT the lifetime, dead one
/// millisecond past it — an off-by-one here is either a wedge or a wasted call.
#[test]
fn the_lease_is_live_until_it_is_exceeded() {
    let mut v = view(&[(1, 100), (2, 200), (3, 900)]);
    v.compressing = true;
    v.compressing_since = Some(NOW - PARAMS.cache_ttl_ms);
    v.compressing_at = Some(at(1, 100, 0));
    assert!(
        evaluate(&v, 900, None, NOW, &PARAMS).is_none(),
        "exactly at the lifetime the compression may still be in flight"
    );
}

/// A marker with no clock predates the lease (an older build wrote it): the
/// process that opened it did not survive, so it holds nothing.
#[test]
fn a_marker_with_no_clock_is_dead() {
    let mut v = view(&[(1, 100), (2, 200), (3, 900)]);
    v.compressing = true;
    v.compressing_at = Some(at(1, 100, 0));
    assert!(evaluate(&v, 900, None, NOW, &PARAMS).is_some());
}

/// The cache clock speaks only when a clock rode the read: no cursor (or
/// no ts on this read) means idle is unknown, and an unknown idle is not
/// an idle of zero.
#[test]
fn the_cache_clock_needs_a_clock() {
    let v = view(&[(1, 100), (2, 200), (3, 900)]);
    assert!(evaluate(&v, 200, None, NOW, &PARAMS).is_none());
    let idle = evaluate(&v, 200, Some(59_999), NOW, &PARAMS);
    assert!(idle.is_none(), "just under the TTL");
    let fired = evaluate(&v, 200, Some(60_000), NOW, &PARAMS).expect("TTL reached");
    assert_eq!(fired.trigger, Trigger::CacheClock);
    assert_eq!(fired.idle_ms, Some(60_000));
}

/// Both signals reaching their mark is its own record — the tuning pass
/// needs to tell the two apart from the corroborated case.
#[test]
fn both_signals_are_recorded_as_both() {
    let v = view(&[(1, 100), (2, 200), (3, 900)]);
    let verdict = evaluate(&v, 600, Some(90_000), NOW, &PARAMS).unwrap();
    assert_eq!(verdict.trigger, Trigger::Both);
}

/// A span with no turn boundary (one turn, however many rounds) has no topic
/// change to split on, so its END is the split — not "no verdict".
#[test]
fn a_span_with_no_turn_boundary_splits_at_its_end() {
    let single = view(&[(1, 900)]);
    let verdict = evaluate(&single, 600, None, NOW, &PARAMS).expect("budget fired");
    assert_eq!(verdict.checkpoint, at(1, 900, 0));
    assert_eq!(verdict.max_gap_ms, None);

    // Many rounds of ONE turn: nothing inside a turn is a boundary.
    let one_turn = view(&[(1, 900), (1, 900), (1, 900)]);
    let verdict = evaluate(&one_turn, 600, None, NOW, &PARAMS).unwrap();
    assert_eq!(
        verdict.checkpoint,
        at(1, 900, 0),
        "the last record of the span"
    );
    assert_eq!(verdict.max_gap_ms, None);
}

/// Turns written in the same millisecond still bound the split: the boundary is
/// the TURN, not the clock, so a zero gap is still measured.
#[test]
fn same_millisecond_turns_still_bound_the_split() {
    let v = view(&[(1, 900), (2, 900), (3, 900)]);
    let verdict = evaluate(&v, 600, None, NOW, &PARAMS).unwrap();
    assert_eq!(
        verdict.checkpoint,
        at(1, 900, 0),
        "ties go to the earlier turn"
    );
    assert_eq!(verdict.max_gap_ms, Some(0));
}

/// Ties go to the EARLIER gap: one corpus must answer identically, and a
/// later index would depend on iteration order for no benefit.
#[test]
fn gap_ties_resolve_to_the_earlier_split() {
    let v = view(&[(1, 100), (2, 500), (3, 900)]);
    let verdict = evaluate(&v, 600, None, NOW, &PARAMS).unwrap();
    assert_eq!(verdict.checkpoint, at(1, 100, 0));
    assert_eq!(verdict.max_gap_ms, Some(400));
}

/// An empty increment has nothing to compress, whatever the size says.
#[test]
fn an_empty_increment_never_fires() {
    let v = view(&[]);
    assert!(evaluate(&v, 10_000, Some(10 * PARAMS.cache_ttl_ms), NOW, &PARAMS).is_none());
}

/// The verdict carries the parameter snapshot, so the decision log can be
/// read later without the config that produced it.
#[test]
fn the_verdict_carries_its_parameter_snapshot() {
    let v = view(&[(1, 100), (2, 200), (3, 900)]);
    let verdict = evaluate(&v, 600, Some(70_000), NOW, &PARAMS).unwrap();
    assert_eq!(verdict.context_bytes, 1000);
    assert_eq!(verdict.budget_percent, 50);
    assert_eq!(verdict.cache_ttl_ms, 60_000);
}

/// The verdict a read would carry, for the span cases below (ADR-0020 reads the
/// span off the verdict, not off a second evaluation).
fn verdict_at(checkpoint: Pointer) -> Verdict {
    Verdict {
        checkpoint,
        trigger: Trigger::Budget,
        assembled_bytes: 600,
        context_bytes: PARAMS.context_bytes,
        budget_percent: PARAMS.budget_percent,
        cache_ttl_ms: PARAMS.cache_ttl_ms,
        idle_ms: None,
        max_gap_ms: None,
    }
}

const REVIEW_OP: TailOp = TailOp {
    name: "review",
    prompt: "review the span",
    stage: Stage::Optional,
};

/// The compression reads exactly the span the verdict asks to compress: from
/// where the caller's summary already ends to the record the policy named.
#[test]
fn the_compression_reads_the_span_the_verdict_named() {
    let mut v = view(&[(1, 100), (2, 200), (3, 300)]);
    v.coverage = at(1, 100, 0);
    let span = tail_span(&mem_core::COMPRESS_OP, &v, &verdict_at(at(3, 300, 1))).unwrap();
    assert_eq!(span.start, at(1, 100, 0));
    assert_eq!(span.end, at(3, 300, 1));
}

/// A review reads from the cut the last compression SUGGESTED — a model's
/// boundary — to the newest record, not from the coverage point: that is the
/// whole reason the suggestion is stored (ADR-0020).
#[test]
fn a_review_reads_from_the_suggested_cut_to_the_newest_record() {
    let mut v = view(&[(1, 100), (2, 200), (3, 300), (4, 400)]);
    v.coverage = at(1, 100, 0);
    v.suggested = at(2, 200, 0);
    let span = tail_span(&REVIEW_OP, &v, &verdict_at(at(3, 300, 0))).unwrap();
    assert_eq!(span.start, at(2, 200, 0));
    assert_eq!(span.end, at(4, 400, 0));
}

/// A compression that named no better cut leaves the review reading from the
/// coverage point: silence from the compressor is not a range.
#[test]
fn a_review_falls_back_to_coverage_when_no_cut_was_named() {
    let mut v = view(&[(1, 100), (2, 200), (3, 300)]);
    v.coverage = at(1, 100, 0);
    let span = tail_span(&REVIEW_OP, &v, &verdict_at(at(3, 300, 0))).unwrap();
    assert_eq!(span.start, at(1, 100, 0));
    assert_eq!(span.end, at(3, 300, 0));
}

/// Nothing to read means the caller is not asked: a span that does not advance,
/// and a review with no records to look at.
#[test]
fn an_operation_with_nothing_to_read_is_not_asked_for() {
    let mut v = view(&[(1, 100), (2, 200)]);
    v.coverage = at(2, 200, 0);
    assert!(tail_span(&mem_core::COMPRESS_OP, &v, &verdict_at(at(2, 200, 0))).is_none());
    let empty = view(&[]);
    assert!(tail_span(&REVIEW_OP, &empty, &verdict_at(at(2, 200, 0))).is_none());
}
