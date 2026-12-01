//! Channel-log tests (ADR-0008 minimal slice + ADR-0024's turn axis): key
//! layout hex locks, the append/fetch round trip in KEY order, checkpoint
//! coverage semantics (increment starts strictly after the coverage POINTER),
//! the turn's open/close life, and projection independence. The query
//! round-trip is locked, not just the bytes (okm junction lesson: byte-pass +
//! query-empty is the classic silent corruption shape).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unwrap_in_result,
    clippy::panic_in_result_fn
)]

use mem_core::channel::{kind, role, ChannelStore, Pointer};
use okm_core::KeyEncode;
use tempfile::tempdir;

/// A member id in these tests: the identity IS a uuid (ADR-0025 §4), so a small ordinal is spelled
/// as one — the same value the production path carries, not a test-only number.
fn m(n: u8) -> mem_core::Uuid7 {
    let mut bytes = [0u8; 16];
    bytes[15] = n;
    mem_core::Uuid7::from_bytes(bytes)
}

fn open() -> (tempfile::TempDir, ChannelStore) {
    let dir = tempdir().unwrap();
    let store = ChannelStore::open(dir.path()).unwrap();
    (dir, store)
}

/// One FINISHED exchange: a turn of its own, one record, closed with that
/// record kept. What a completed round leaves in the log.
fn say(
    store: &mut ChannelStore,
    channel: u64,
    ts_ms: u64,
    sub: u16,
    role: u8,
    kind: u8,
    text: &str,
) -> mem_core::MessageKey {
    let key = store
        .append_opening(channel, ts_ms, sub, role, kind, text)
        .unwrap();
    let turn = key.turn_id;
    store
        .close_turn(
            channel,
            turn,
            ts_ms,
            sub + 1,
            role::ASSISTANT,
            "",
            &[(ts_ms, sub)],
        )
        .unwrap();
    key
}

/// The same, attributed to a chosen member (ADR-0009 §1).
fn say_from(
    store: &mut ChannelStore,
    channel: u64,
    ts_ms: u64,
    sub: u16,
    sender: mem_core::Uuid7,
    role: u8,
    text: &str,
) -> mem_core::MessageKey {
    let key = store
        .append_opening_from(channel, ts_ms, sub, sender, 0, role, kind::TEXT, text)
        .unwrap();
    let turn = key.turn_id;
    store
        .close_turn(
            channel,
            turn,
            ts_ms,
            sub + 1,
            role::ASSISTANT,
            "",
            &[(ts_ms, sub)],
        )
        .unwrap();
    key
}

fn at(turn_id: u64, ts_ms: u64, sub: u16) -> Pointer {
    Pointer {
        turn_id,
        ts_ms,
        sub,
    }
}

/// Layout lock: the BARE key payload encodes as
/// `[channel_id 8B][turn_id 8B][ts_ms 8B][sub 2B]` — BE fixed-width, byte order
/// == key order == (turn creation, then the record's own time) order. The ns
/// (33) + primary slot live in the ADDRESS header the Collection joins at entry
/// time (ADR-0011: full keys in storage, ns declared on the ROW), not in the key
/// struct. Changing the layout breaks this test first, NOT stored data.
#[test]
fn key_layout_is_hex_locked() {
    let key = mem_core::MessageKey {
        channel_id: 7,
        turn_id: 3,
        ts_ms: 1_700_000_000_123,
        sub: 5,
    };
    let buf = key.encode();
    assert_eq!(
        buf.len(),
        8 + 8 + 8 + 2,
        "channel 8 + turn 8 + ts 8 + sub 2"
    );
    assert_eq!(&buf[0..8], &7u64.to_be_bytes(), "channel_id");
    assert_eq!(&buf[8..16], &3u64.to_be_bytes(), "turn_id");
    assert_eq!(&buf[16..24], &1_700_000_000_123u64.to_be_bytes(), "ts_ms");
    assert_eq!(&buf[24..26], &5u16.to_be_bytes(), "sub");
}

/// A turn EXISTS when its first row lands. The id is read off the log inside the same
/// call that writes that row (ADR-0024 §2), so two turns starting in one channel are
/// two turns with distinct ids — a user interjecting gets the next number, not the
/// number the turn still in flight is using — while a turn abandoned before writing
/// consumes nothing: the log grows gaps, never repeats.
#[test]
fn turn_ids_are_minted_at_the_first_write() {
    let (_d, mut store) = open();
    const CH: u64 = 1;
    let first = store
        .append_opening(CH, 100, 0, role::USER, kind::TEXT, "one")
        .unwrap();
    assert_eq!(first.turn_id, 1, "a fresh channel opens at 1");
    let second = store
        .append_opening(CH, 200, 0, role::USER, kind::TEXT, "two")
        .unwrap();
    assert_eq!(second.turn_id, 2, "the turn in flight is not reused");
    // A turn that RESUMES writes under the id it already has — no mint.
    let resumed = store
        .append(CH, 1, 300, 1, role::ASSISTANT, kind::TEXT, "reply")
        .unwrap();
    assert_eq!(resumed.turn_id, 1);
    let third = store
        .append_opening(CH, 400, 0, role::USER, kind::TEXT, "three")
        .unwrap();
    assert_eq!(
        third.turn_id, 3,
        "and the log is the only input the mint reads"
    );
    // Another channel counts on its own.
    let other = store
        .append_opening(2, 500, 0, role::USER, kind::TEXT, "hi")
        .unwrap();
    assert_eq!(other.turn_id, 1);
}

/// The core contract: a channel's records come back in key order from a plain
/// prefix scan — no sort step, the log IS the index. Turns come first, and
/// inside a turn `sub` breaks same-millisecond ties in write order.
#[test]
fn fetch_returns_entries_in_key_order() {
    let (_d, mut store) = open();
    const CH: u64 = 1;

    say(&mut store, CH, 999, 0, role::USER, kind::TEXT, "earlier ms");
    say(&mut store, CH, 1000, 0, role::USER, kind::TEXT, "first");
    say(
        &mut store,
        CH,
        1000,
        1,
        role::ASSISTANT,
        kind::TEXT,
        "same-ms tiebreak",
    );
    say(&mut store, CH, 2000, 0, role::ASSISTANT, kind::TEXT, "last");
    // A second channel's row: must NOT leak into CH's projection.
    say(
        &mut store,
        2,
        1500,
        0,
        role::USER,
        kind::TEXT,
        "other channel",
    );

    let view = store.fetch_full(CH, m(1)).unwrap();
    assert_eq!(view.coverage, Pointer::NONE, "no checkpoint yet");
    assert!(view.summary.is_none());
    let texts: Vec<&str> = view
        .increment
        .iter()
        .map(|(_, r)| r.content.as_str())
        .collect();
    assert_eq!(
        texts,
        vec!["earlier ms", "first", "same-ms tiebreak", "last"],
        "engine order == key order; other channels excluded"
    );
    assert_eq!(view.increment[1].0.ts_ms, 1000);
    assert_eq!(view.increment[1].0.sub, 0);
    assert_eq!(view.increment[2].0.sub, 1);
    assert_eq!(
        view.increment
            .iter()
            .map(|(k, _)| k.turn_id)
            .collect::<Vec<_>>(),
        vec![1, 2, 3, 4],
        "each finished exchange is its own turn"
    );
}

/// Appends happen, reads assemble. The returned keys round-trip (fetch → re-get
/// the row by its key → identical).
#[test]
fn returned_keys_round_trip_to_rows() {
    let (_d, mut store) = open();
    const CH: u64 = 1;
    say(&mut store, CH, 10, 0, role::USER, kind::TEXT, "hello");
    let view = store.fetch_full(CH, m(1)).unwrap();
    assert_eq!(view.increment.len(), 1);
    let (key, row) = &view.increment[0];
    let got = store.fetch_full(CH, m(1)).unwrap(); // read path stable
    assert_eq!(got.increment[0].1, *row);
    assert_eq!(key.channel_id, CH);
    assert_eq!(row.role, role::USER);
    assert_eq!(row.content, "hello");
}

/// A turn that is still running is WORKING STATE (ADR-0024 §6): its rows are in
/// the log — that is what makes a suspended turn resumable — and the projection
/// leaves every one of them out. Closing it is what makes them readable.
#[test]
fn an_open_turn_is_invisible_to_the_projection() {
    let (_d, mut store) = open();
    const CH: u64 = 1;
    say(&mut store, CH, 100, 0, role::USER, kind::TEXT, "finished");

    let turn = store
        .append_opening(CH, 200, 0, role::USER, kind::TEXT, "the question")
        .unwrap()
        .turn_id;
    store
        .append(CH, turn, 201, 0, role::ASSISTANT, kind::TEXT, "working")
        .unwrap();
    store
        .append(CH, turn, 250, 0, role::ASSISTANT, kind::TOOL_CALL, "…")
        .unwrap();

    let view = store.fetch_full(CH, m(1)).unwrap();
    let texts: Vec<&str> = view
        .increment
        .iter()
        .map(|(_, r)| r.content.as_str())
        .collect();
    assert_eq!(texts, vec!["finished"], "the running turn is not read");

    store
        .close_turn(CH, turn, 300, 0, role::ASSISTANT, "", &[(200, 0)])
        .unwrap();
    let view = store.fetch_full(CH, m(1)).unwrap();
    let texts: Vec<&str> = view
        .increment
        .iter()
        .map(|(_, r)| r.content.as_str())
        .collect();
    assert_eq!(
        texts,
        vec!["finished", "the question"],
        "closing keeps what it names and purges the rest"
    );
}

/// The turn's collapse (ADR-0024 §5): the closing record names the rows that
/// survive — the question, one row per successful call, the answer — and every
/// other row of that turn is gone, not hidden. The closing record itself is
/// never part of what a reader gets.
#[test]
fn closing_a_turn_keeps_what_it_names_and_purges_the_rest() {
    let (_d, mut store) = open();
    const CH: u64 = 1;

    let turn = store
        .append_opening(CH, 100, 0, role::USER, kind::TEXT, "question")
        .unwrap()
        .turn_id;
    for (ts, sub, role, kind, text) in [
        (100, 0, role::USER, kind::TEXT, "question"),
        (150, 0, role::ASSISTANT, kind::TOOL_CALL, "call 1"),
        (160, 0, role::TOOL, kind::TOOL_RESULT, "result 1"),
        (170, 0, role::ASSISTANT, kind::TOOL_CALL, "call 2"),
        (180, 0, role::TOOL, kind::TOOL_RESULT, "result 2"),
        (190, 0, role::ASSISTANT, kind::TEXT, "answer"),
    ] {
        store.append(CH, turn, ts, sub, role, kind, text).unwrap();
    }
    store
        .close_turn(
            CH,
            turn,
            200,
            0,
            role::ASSISTANT,
            "done",
            &[(100, 0), (150, 0), (170, 0), (190, 0)],
        )
        .unwrap();

    let raw = store.history(CH).unwrap();
    let texts: Vec<&str> = raw.iter().map(|(_, r)| r.content.as_str()).collect();
    assert_eq!(
        texts,
        vec!["question", "call 1", "call 2", "answer"],
        "the two tool RESULTS were purged; the closing record is not shown"
    );
    let view = store.fetch_full(CH, m(1)).unwrap();
    assert_eq!(
        view.increment.len(),
        4,
        "the projection reads the same four"
    );

    // A row appended after the turn closed would never be purged, so it is
    // refused rather than written into a collapsed turn.
    let late = store.append(CH, turn, 300, 0, role::USER, kind::TEXT, "late");
    assert!(late.is_err(), "append into a closed turn: {late:?}");
}

/// Checkpoint semantics: the increment starts STRICTLY AFTER the coverage
/// POINTER (a record AT the pointer is summarized, not re-delivered); the
/// summary rides the view; advancing coverage adds a node.
#[test]
fn checkpoint_coverage_splits_the_projection() {
    let (_d, mut store) = open();
    const CH: u64 = 1;

    say(&mut store, CH, 10, 0, role::USER, kind::TEXT, "m1");
    say(&mut store, CH, 20, 0, role::ASSISTANT, kind::TEXT, "m2");
    say(&mut store, CH, 30, 0, role::USER, kind::TEXT, "m3");

    store
        .append_checkpoint(CH, at(2, 20, 0), "m1 and m2 were about testing", &[])
        .unwrap();
    let view = store.fetch_full(CH, m(1)).unwrap();
    assert_eq!(view.coverage, at(2, 20, 0));
    assert_eq!(
        view.summary.as_deref(),
        Some("m1 and m2 were about testing")
    );
    let texts: Vec<&str> = view
        .increment
        .iter()
        .map(|(_, r)| r.content.as_str())
        .collect();
    assert_eq!(
        texts,
        vec!["m3"],
        "strictly after coverage — m2 itself is summarized"
    );

    // Advancing coverage covers m3 too, and the increment drains.
    store
        .append_checkpoint(CH, at(3, 30, 0), "everything so far", &[])
        .unwrap();
    let view = store.fetch_full(CH, m(1)).unwrap();
    assert_eq!(view.coverage, at(3, 30, 0));
    assert!(view.increment.is_empty());
}

/// The POINTER is a record, not a millisecond (ADR-0008 §2): a record that
/// shares the coverage point's millisecond but sorts after it is NOT covered. A
/// ts-only compare would silently drop it from both the increment and the
/// summarized span — the failure that has no error anywhere.
#[test]
fn a_same_millisecond_record_after_the_pointer_stays_in_the_increment() {
    let (_d, mut store) = open();
    const CH: u64 = 1;

    let turn = store
        .append_opening(CH, 1000, 0, role::USER, kind::TEXT, "the split record")
        .unwrap()
        .turn_id;
    store
        .append(CH, turn, 1001, 0, role::ASSISTANT, kind::TEXT, "reply")
        .unwrap();
    store
        .append(
            CH,
            turn,
            1000,
            1,
            role::TOOL,
            kind::TOOL_RESULT,
            "tool_result, same ms",
        )
        .unwrap();
    store
        .append(CH, turn, 1500, 0, role::ASSISTANT, kind::TEXT, "later")
        .unwrap();
    store
        .close_turn(
            CH,
            turn,
            1600,
            0,
            role::ASSISTANT,
            "",
            &[(1000, 0), (1000, 1), (1500, 0)],
        )
        .unwrap();

    // Coverage lands ON (1000, 0) — the split record itself.
    store
        .append_checkpoint(CH, at(1, 1000, 0), "up to the split", &[])
        .unwrap();
    let view = store.fetch_full(CH, m(1)).unwrap();
    let texts: Vec<&str> = view
        .increment
        .iter()
        .map(|(_, r)| r.content.as_str())
        .collect();
    assert_eq!(
        texts,
        vec!["tool_result, same ms", "later"],
        "same-ms records after the pointer are still raw"
    );

    // Advancing to (1000, 1) covers that one too, and nothing else.
    store
        .append_checkpoint(CH, at(1, 1000, 1), "now the burst is in", &[])
        .unwrap();
    let view = store.fetch_full(CH, m(1)).unwrap();
    assert_eq!(view.coverage.sub, 1);
    let texts: Vec<&str> = view
        .increment
        .iter()
        .map(|(_, r)| r.content.as_str())
        .collect();
    assert_eq!(texts, vec!["later"]);
}

/// Two turns that wrote in the SAME millisecond are two different records, and
/// a coverage point names one of them: the turn is what makes the pointer
/// unique once several turns can be open at once (ADR-0024 §7).
#[test]
fn two_turns_in_the_same_millisecond_are_two_positions() {
    let (_d, mut store) = open();
    const CH: u64 = 1;

    say(&mut store, CH, 1000, 0, role::USER, kind::TEXT, "turn 1");
    say(&mut store, CH, 1000, 0, role::USER, kind::TEXT, "turn 2");

    store
        .append_checkpoint(CH, at(1, 1000, 0), "turn 1 only", &[])
        .unwrap();
    let view = store.fetch_full(CH, m(1)).unwrap();
    assert_eq!(view.coverage, at(1, 1000, 0));
    let texts: Vec<&str> = view
        .increment
        .iter()
        .map(|(_, r)| r.content.as_str())
        .collect();
    assert_eq!(
        texts,
        vec!["turn 2"],
        "the same millisecond in another turn is NOT covered"
    );
}

/// Independent channels never see each other's rows (the channel prefix on the
/// scan is the isolation; one forgotten prefix = cross-channel bleed, the
/// query-round-trip lesson).
#[test]
fn channels_are_isolated() {
    let (_d, mut store) = open();
    say(&mut store, 1, 100, 0, role::USER, kind::TEXT, "ch1");
    say(&mut store, 2, 100, 0, role::USER, kind::TEXT, "ch2");
    store
        .append_checkpoint(1, at(1, 100, 0), "ch1 summary", &[])
        .unwrap();

    let v2 = store.fetch_full(2, m(1)).unwrap();
    assert_eq!(v2.coverage, Pointer::NONE, "ch2 has no checkpoint");
    assert!(v2.summary.is_none());
    assert_eq!(v2.increment.len(), 1);
    assert_eq!(v2.increment[0].1.content, "ch2");
}

/// The read cursor (ADR-0008 §2) is the cache clock's only observable: it
/// stamps the caller's clock at a read, never rewinds, and is per member. No
/// stamp = no cursor, which is what keeps an unknown idle time from reading as
/// an idle of zero.
#[test]
fn the_read_at_stamps_advances_and_never_rewinds() {
    let (_d, mut store) = open();
    const CH: u64 = 1;
    say(&mut store, CH, 100, 0, role::USER, kind::TEXT, "m1");

    assert_eq!(store.read_at(CH, m(1)).unwrap(), None, "never read");
    assert_eq!(store.fetch_full(CH, m(1)).unwrap().read_at, None);

    store.note_read(CH, m(1), 1_000).unwrap();
    assert_eq!(store.read_at(CH, m(1)).unwrap(), Some(1_000));
    assert_eq!(
        store.fetch_full(CH, m(1)).unwrap().read_at,
        Some(1_000),
        "the projection carries it, so the engine needs no second read"
    );

    store.note_read(CH, m(1), 900).unwrap();
    assert_eq!(
        store.read_at(CH, m(1)).unwrap(),
        Some(1_000),
        "an older read must not move the clock backwards"
    );
    store.note_read(CH, m(1), 2_000).unwrap();
    assert_eq!(store.read_at(CH, m(1)).unwrap(), Some(2_000));

    assert_eq!(
        store.read_at(CH, m(2)).unwrap(),
        None,
        "another member's cursor is its own"
    );
    assert_eq!(store.read_at(2, m(1)).unwrap(), None, "another channel's");
}

/// A compression OPENS a node at the pointer k10r served and COMPLETES it with
/// the summary (ADR-0008 §2/§4). The key is the pointer, so nothing is
/// overwritten: the previous node stays readable while this one is in flight.
///
/// The frozen head is a set of HEADS — each fact's tuple bytes (okm ADR-0067) —
/// so these tests hand in two distinct byte strings and only prove the round
/// trip through the node's dynamic segment.
#[test]
fn a_compression_opens_a_node_and_completes_it() {
    let (_d, mut store) = open();
    const CH: u64 = 1;
    for text in ["m1", "m2", "m3"] {
        let ts = match text {
            "m1" => 100,
            "m2" => 200,
            _ => 900,
        };
        say(&mut store, CH, ts, 0, role::USER, kind::TEXT, text);
    }

    store
        .open_checkpoint(CH, at(2, 200, 0), &[vec![7, 8], vec![9]], 0)
        .unwrap();
    let open_view = store.fetch_full(CH, m(1)).unwrap();
    assert_eq!(
        open_view.coverage,
        Pointer::NONE,
        "an open node is not a coverage point yet"
    );
    assert_eq!(open_view.summary, None);
    assert!(
        open_view.compressing,
        "the read reports the compression in flight"
    );
    assert_eq!(open_view.increment.len(), 3, "the whole log is still raw");

    assert_eq!(
        store.complete_checkpoint(CH, "m1 and m2", None).unwrap(),
        Some(at(2, 200, 0))
    );
    let view = store.fetch_full(CH, m(1)).unwrap();
    assert_eq!(view.coverage, at(2, 200, 0));
    assert_eq!(view.summary.as_deref(), Some("m1 and m2"));
    assert!(!view.compressing);
    assert_eq!(
        view.head,
        Some(vec![vec![7, 8], vec![9]]),
        "the frozen head rode the node"
    );
    assert_eq!(view.increment.len(), 1, "m3 alone is after the pointer");
}

/// Nodes accumulate and the read takes the NEWEST COMPLETE one: opening above
/// it never disturbs the summary the caller is still reading, and completing
/// moves the read up one node.
#[test]
fn nodes_accumulate_and_the_read_follows_the_newest_complete_one() {
    let (_d, mut store) = open();
    const CH: u64 = 1;
    say(&mut store, CH, 100, 0, role::USER, kind::TEXT, "m1");
    say(&mut store, CH, 200, 0, role::USER, kind::TEXT, "m2");
    say(&mut store, CH, 900, 0, role::USER, kind::TEXT, "m3");

    store
        .append_checkpoint(CH, at(2, 200, 0), "first summary", &[vec![1]])
        .unwrap();
    store
        .open_checkpoint(CH, at(3, 900, 0), &[vec![2]], 0)
        .unwrap();

    let v = store.fetch_full(CH, m(1)).unwrap();
    assert_eq!(
        v.coverage,
        at(2, 200, 0),
        "the open node does not move the read"
    );
    assert_eq!(v.summary.as_deref(), Some("first summary"));
    assert!(v.compressing);
    assert_eq!(v.increment.len(), 1, "m3 is still raw");

    assert_eq!(
        store
            .complete_checkpoint(CH, "second summary", None)
            .unwrap(),
        Some(at(3, 900, 0))
    );
    let v = store.fetch_full(CH, m(1)).unwrap();
    assert_eq!(v.coverage, at(3, 900, 0));
    assert_eq!(v.summary.as_deref(), Some("second summary"));
    assert_eq!(
        v.head,
        Some(vec![vec![2]]),
        "the new node carries its own head"
    );
    assert!(v.increment.is_empty());
    assert!(!v.compressing);
}

/// Re-opening the same pointer is the same node (idempotent by key), so a
/// repeated read at an unchanged split does not grow the layer.
#[test]
fn re_opening_the_same_pointer_is_the_same_node() {
    let (_d, mut store) = open();
    const CH: u64 = 1;
    say(&mut store, CH, 100, 0, role::USER, kind::TEXT, "m1");
    store
        .open_checkpoint(CH, at(1, 100, 0), &[vec![5]], 1_000)
        .unwrap();
    store
        .open_checkpoint(CH, at(1, 100, 0), &[vec![5]], 2_000)
        .unwrap();
    // The second open is the same NODE, and it renews the lease: the store's
    // clock on the marker is rewritten, or an expired marker could never be
    // re-proposed.
    let open = store.fetch_full(CH, m(1)).unwrap();
    assert_eq!(
        open.compressing_since,
        Some(2_000),
        "re-opening renews the lease"
    );
    assert_eq!(open.coverage, Pointer::NONE, "still one open node");
    assert_eq!(
        store.complete_checkpoint(CH, "once", None).unwrap(),
        Some(at(1, 100, 0))
    );
    let v = store.fetch_full(CH, m(1)).unwrap();
    assert_eq!(
        v.compressing_since, None,
        "a landed marker carries no lease"
    );
    assert_eq!(v.summary.as_deref(), Some("once"));
    assert!(!v.compressing, "one node, completed once");
}

/// The compression's SECOND product: the cut it would have chosen. It is
/// stored beside the summary and changes nothing about the coverage point — the
/// increment is still cut where the mechanical verdict put it.
#[test]
fn a_compression_records_the_cut_it_would_have_chosen() {
    let (_d, mut store) = open();
    const CH: u64 = 1;
    for (ts, text) in [(100, "m1"), (200, "m2"), (300, "m3"), (900, "m4")] {
        say(&mut store, CH, ts, 0, role::USER, kind::TEXT, text);
    }

    // The verdict split at 900 but the conversation really breaks after m2.
    store.open_checkpoint(CH, at(4, 900, 0), &[], 0).unwrap();
    assert_eq!(
        store
            .complete_checkpoint(CH, "m1..m3", Some(at(2, 200, 0)))
            .unwrap(),
        Some(at(4, 900, 0)),
        "the node still closes where the verdict said"
    );

    let view = store.fetch_full(CH, m(1)).unwrap();
    assert_eq!(view.coverage, at(4, 900, 0), "coverage unchanged");
    assert_eq!(
        view.suggested,
        at(2, 200, 0),
        "the opinion is recorded as a label, not a position"
    );
    assert!(
        view.increment.is_empty(),
        "the range is NOT re-opened for reading"
    );

    // A suggestion outside the span it was made over is a caller's mistake:
    // every later pass reads it as the start of a range, so it cannot be stored.
    let (_d, mut store) = open();
    for ts in [100, 200, 900] {
        say(&mut store, CH, ts, 0, role::USER, kind::TEXT, "x");
    }
    store.open_checkpoint(CH, at(2, 200, 0), &[], 0).unwrap();
    let past_end = store.complete_checkpoint(CH, "s", Some(at(3, 900, 0)));
    assert!(past_end.is_err(), "beyond the node: {past_end:?}");
    assert_eq!(
        store.open_span(CH).unwrap(),
        Some(mem_core::Span {
            start: Pointer::NONE,
            end: at(2, 200, 0)
        })
    );
    store.complete_checkpoint(CH, "s", None).unwrap();

    // The NEXT node's span starts where the previous one closed, so a
    // suggestion reaching back into text the summary already covers is refused
    // just as one reaching past the node is.
    store.open_checkpoint(CH, at(3, 900, 0), &[], 0).unwrap();
    assert_eq!(
        store.open_span(CH).unwrap(),
        Some(mem_core::Span {
            start: at(2, 200, 0),
            end: at(3, 900, 0)
        })
    );
    let before_start = store.complete_checkpoint(CH, "t", Some(at(2, 200, 0)));
    assert!(
        before_start.is_err(),
        "at the span's own start: {before_start:?}"
    );
    let rewind = store.complete_checkpoint(CH, "t", Some(at(1, 100, 0)));
    assert!(rewind.is_err(), "into the previous summary: {rewind:?}");

    // A suggestion equal to the node's own pointer is the mechanical cut
    // restated — stored as none, so nothing downstream reads a range of zero.
    store
        .complete_checkpoint(CH, "t", Some(at(3, 900, 0)))
        .unwrap();
    let view = store.fetch_full(CH, m(1)).unwrap();
    assert_eq!(view.suggested, Pointer::NONE);
}

/// A summary with nothing open has no position to land on: the store refuses
/// rather than inventing a pointer (the door turns this into a 400).
#[test]
fn a_summary_without_an_open_node_is_refused() {
    let (_d, mut store) = open();
    const CH: u64 = 1;
    say(&mut store, CH, 100, 0, role::USER, kind::TEXT, "m1");
    assert_eq!(store.complete_checkpoint(CH, "orphan", None).unwrap(), None);
    let view = store.fetch_full(CH, m(1)).unwrap();
    assert_eq!(view.coverage, Pointer::NONE);
    assert!(view.summary.is_none());
}

/// The identity layer (ADR-0009 §1): a member row maps an id to the name the
/// model sees, and messages carry the SENDER ID — so renaming a member
/// re-attributes every past message without rewriting one row of the log.
#[test]
fn members_name_their_senders_and_a_rename_rewrites_nothing() {
    let (_d, mut store) = open();
    const CH: u64 = 1;
    store
        .join(CH, m(1), Some("小王"), mem_core::member_role::HUMAN, 10)
        .unwrap();
    store
        .join(CH, m(2), Some("k10r"), mem_core::member_role::AGENT, 11)
        .unwrap();

    // One identity row per PERSON: the name and the role are global (ADR-0051).
    assert_eq!(store.member(m(1)).unwrap().unwrap().display_name, "小王");
    assert_eq!(
        store.member(m(2)).unwrap().unwrap().role,
        mem_core::member_role::AGENT
    );
    assert!(store.member(m(9)).unwrap().is_none());

    // The RELATION is per channel: this channel lists its two, and a second channel sees only
    // what joined it while the person keeps the one name.
    let members = store.members(CH).unwrap();
    assert_eq!(
        members
            .iter()
            .map(|(key, _)| key.member_id)
            .collect::<Vec<_>>(),
        vec![m(1), m(2)]
    );
    store
        .join(2, m(1), Some("小王"), mem_core::member_role::HUMAN, 12)
        .unwrap();
    assert_eq!(store.members(2).unwrap().len(), 1);
    assert_eq!(store.channels_of(m(1)).unwrap().len(), 2);

    say_from(&mut store, CH, 100, 0, m(1), role::USER, "你好");
    let view = store.fetch_full(CH, m(1)).unwrap();
    assert_eq!(view.increment[0].1.sender, m(1));
    assert_eq!(
        view.increment[0].1.content, "你好",
        "the log stores raw text"
    );

    store
        .put_member(m(1), "王先生", mem_core::member_role::HUMAN)
        .unwrap();
    let view = store.fetch_full(CH, m(1)).unwrap();
    assert_eq!(
        view.increment[0].1.sender,
        m(1),
        "the id is the stable part"
    );
    assert_eq!(store.member(m(1)).unwrap().unwrap().display_name, "王先生");
}

/// A channel is a ROW, and membership is a many-to-many with both directions readable: `members`
/// (channel → who) already existed, `memberships` (member → which channels) is its mirror. The
/// write is one commit, so a member and their membership cannot disagree (the junction lesson).
#[test]
fn a_channel_is_a_row_and_membership_reads_both_ways() {
    let (_dir, mut store) = open();

    store
        .put_channel(
            7,
            &mem_core::channel::ChannelDecl {
                app_id: m(9),
                scene: "private",
                created_ms: 1_700_000_000_000,
                solo: 1,
                scope: 37,
                subject_kind: "member",
                subject_id: m(1),
                closed_ms: 0,
            },
        )
        .unwrap();
    store
        .put_channel(
            9,
            &mem_core::channel::ChannelDecl {
                app_id: m(10),
                scene: "group:ops",
                created_ms: 1_700_000_000_100,
                solo: 0,
                scope: 37,
                subject_kind: "",
                subject_id: Default::default(),
                closed_ms: 0,
            },
        )
        .unwrap();
    // Re-opening with a new scene is a RENAME, not a second channel.
    store
        .put_channel(
            7,
            &mem_core::channel::ChannelDecl {
                app_id: m(9),
                scene: "private:master",
                created_ms: 1_700_000_000_200,
                solo: 0,
                scope: 37,
                subject_kind: "member",
                subject_id: m(1),
                closed_ms: 0,
            },
        )
        .unwrap();

    // One member in two channels: the fan-out a person with several lines has.
    store.join(7, m(1), Some("master"), 0, 111).unwrap();
    store.join(9, m(1), Some("master"), 0, 222).unwrap();
    // And a second member in one of them: the many-to-many actually fans in.
    store.join(9, m(2), Some("k10r"), 1, 333).unwrap();

    // channel -> members (the direction that always existed)
    let in_nine: Vec<mem_core::Uuid7> = store
        .members(9)
        .unwrap()
        .iter()
        .map(|(k, _)| k.member_id)
        .collect();
    assert_eq!(
        in_nine,
        vec![m(1), m(2)],
        "membership by channel, in member-id order"
    );

    // member -> channels (the mirror)
    let ones: Vec<u64> = store
        .channels_of(m(1))
        .unwrap()
        .iter()
        .map(|(c, _)| *c)
        .collect();
    assert_eq!(
        ones,
        vec![7, 9],
        "membership by member, in channel-id order"
    );
    let twos: Vec<u64> = store
        .channels_of(m(2))
        .unwrap()
        .iter()
        .map(|(c, _)| *c)
        .collect();
    assert_eq!(twos, vec![9]);

    // The channel rows carry the application's own annotation, and the rename stuck.
    let seven = store.channel(7).unwrap().expect("channel 7 was opened");
    assert_eq!(seven.scene, "private:master");
    assert_eq!(seven.created_ms, 1_700_000_000_200);
    let all: Vec<(u64, String)> = store
        .channels()
        .unwrap()
        .into_iter()
        .map(|(k, row)| (k.channel_id, row.scene))
        .collect();
    assert_eq!(
        all,
        vec![
            (7, "private:master".to_string()),
            (9, "group:ops".to_string())
        ],
        "every channel row, in id order"
    );
    assert!(
        store.channel(11).unwrap().is_none(),
        "an id nobody opened is absence"
    );

    // The filter that makes "exactly one" checkable: gravity owns one channel here, mudra the other.
    let gravities: Vec<u64> = store
        .channels_of_app(m(9))
        .unwrap()
        .iter()
        .map(|(k, _)| k.channel_id)
        .collect();
    assert_eq!(gravities, vec![7], "gravity's own channels, and only those");
}

/// THE LAKE PUBLISHES EVERY TABLE THE STORE RENDERS, and the catalog is the one list: the publisher
/// walks `export::lake_table_names()`, while the channel group answers `ChannelStore::tables()`. Those
/// two drifted — `channels` and `memberships` were restored as empty tables, so a bucket-backed
/// restore handed back the messages and nobody who said them (`scripts/lake-s3-rehearsal.sh` found it
/// on 2026-11-21). A missing table is silent by nature, so it is asserted here rather than trusted.
#[test]
fn the_lake_names_every_table_the_store_can_render() {
    let dir = tempdir().unwrap();
    let store = ChannelStore::open(dir.path()).unwrap();
    let published = mem_core::export::lake_table_names();
    for (name, _ns) in store.tables() {
        assert!(
            published.iter().any(|table| table == name),
            "`{name}` is a table this service renders and the lake does not publish; published: {published:?}"
        );
    }
}

/// A team is an identity, not a channel: the row makes a uuid a THING a channel can be about
/// (`subject_kind = "team"`), and who is IN it is an ordinary fact. Registered twice = renamed, and
/// the first clock stays.
#[test]
fn a_team_is_registered_and_read_back_by_its_uuid() {
    let (_dir, mut store) = open();
    let team = m(55);
    store.put_team(team, "ops", 1_000).unwrap();
    assert_eq!(store.team(team).unwrap().unwrap().display_name, "ops");
    store.put_team(team, "operations", 9_999).unwrap();
    let row = store.team(team).unwrap().unwrap();
    assert_eq!(row.display_name, "operations", "a second put renames");
    assert!(
        store.team(m(56)).unwrap().is_none(),
        "an unregistered uuid is nobody"
    );

    let all = store.teams().unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].0.team_id, team);
}

/// A channel states the corpus its facts live in and what it is about. The scope is read off the
/// ROW (a log has no scope segment, so a scope that arrived only with the read would let one
/// channel answer from two corpora), the subject has a face of its own, and the close moment is
/// written once.
#[test]
fn a_channel_states_its_corpus_and_its_subject() {
    let (_dir, store) = open();
    let task = m(77);
    let decl =
        |scope: u64, kind: &'static str, subject: mem_core::Uuid7| mem_core::channel::ChannelDecl {
            app_id: m(9),
            scene: "task:ship",
            created_ms: 10,
            solo: 0,
            scope,
            subject_kind: kind,
            subject_id: subject,
            closed_ms: 0,
        };
    store.put_channel(5, &decl(37, "task", task)).unwrap();

    let (key, row) = store
        .channels_of_subject(task)
        .unwrap()
        .pop()
        .expect("the face answers the subject");
    assert_eq!(key.channel_id, 5);
    assert_eq!(row.scope, 37);
    assert_eq!(row.subject_kind, "task");
    assert!(
        store
            .channels_of_subject(mem_core::Uuid7::default())
            .unwrap()
            .is_empty(),
        "the nil uuid is not a subject"
    );

    // Closing keeps the FIRST moment: a retried close is not a second ending.
    assert_eq!(store.close_channel(5, 50).unwrap().unwrap().closed_ms, 50);
    assert_eq!(store.close_channel(5, 99).unwrap().unwrap().closed_ms, 50);
    assert!(
        store.close_channel(6, 50).unwrap().is_none(),
        "nobody opened it"
    );

    // A row written before the column existed is stamped once, and only that row.
    store
        .put_channel(8, &decl(0, "", mem_core::Uuid7::default()))
        .unwrap();
    assert_eq!(store.backfill_channel_scopes(41).unwrap(), 1);
    assert_eq!(
        store.channel(5).unwrap().unwrap().scope,
        37,
        "already stated"
    );
    assert_eq!(store.channel(8).unwrap().unwrap().scope, 41);
    assert_eq!(store.backfill_channel_scopes(41).unwrap(), 0);
}
