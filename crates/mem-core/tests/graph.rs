//! The fact graph's contract (ADR-0010 §1 write side): the 8-slot tuple's
//! decode, name/scope resolution, the parallel-vs-functional write path,
//! literal nodes, and the two layout locks (the entity key's bytes and the
//! fact edge's declared-attribute payload).
//!
//! The round trips are locked, not just the bytes: a byte-pass with an
//! empty query is the silent-corruption shape this file exists to catch.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unwrap_in_result,
    clippy::panic_in_result_fn
)]

use mem_core::graph::{
    Assertion, FactTuple, GraphStore, IngestError, IngestOutcome, MergeReport, SplitReport, Viewer,
    VIS_OPEN, VIS_PRIVATE,
};
use mem_core::{Embedder, EntityKey, EntityRow, Facts, RenderFormat, Uuid7, LITERAL_KIND};
use okm_core::okm_value::Variant;
use okm_core::{Document, EdgeKey, KeyEncode, Members, NodeRef, Vector};
use tempfile::tempdir;

/// A member id in these tests: the identity IS a uuid (ADR-0025 §4), so a small ordinal is spelled
/// as one — the same value the production path carries, not a test-only number.
fn m(n: u8) -> mem_core::Uuid7 {
    let mut bytes = [0u8; 16];
    bytes[15] = n;
    mem_core::Uuid7::from_bytes(bytes)
}

fn tuple(text: &str) -> FactTuple {
    FactTuple::from_json(text).expect("the tuple decodes")
}

/// Ingest one tuple into scope 1 and answer its HEAD — the tuple's own address
/// (okm ADR-0067: an edge has no number, so the write's answer IS the address).
fn link(graph: &mut GraphStore, text: &str) -> EdgeKey {
    match graph.ingest(1, &tuple(text)).expect("the write lands") {
        IngestOutcome::Linked { key } => key,
        other => panic!("expected a link, got {other:?}"),
    }
}

/// A well-formed head that names no row: a real ns and key width, an endpoint
/// that was never created — what a dangling reference looks like.
fn dangling(scope: u64, node_id: u64) -> EdgeKey {
    let entity = |node_id: u64| {
        NodeRef::new(
            <EntityRow as Document>::NS_PREFIX,
            &EntityKey { scope, node_id }.encode(),
        )
    };
    EdgeKey::new(entity(node_id), 0, entity(node_id + 1))
}

/// The canonical example from PROMPTS §1 (the paste-source of the form).
const PIVOT: &str = r#"["galaxy_repo","repository",{},"PIVOTED_TO",{"reason":"network_graph_too_heavy"},"k10r_core","system",{}]"#;

/// Slots are positional and the arity is fixed: head value / head type /
/// head props, rel name / rel props, tail value / tail type / tail props
/// (ADR-0004). A malformed tuple is an error, never a half-stored fact.
#[test]
fn fact_tuple_decode_locks_the_slots() {
    let fact = tuple(PIVOT);
    assert_eq!(fact.head.value, "galaxy_repo");
    assert_eq!(fact.head.type_label, "repository");
    assert_eq!(fact.rel.name, "PIVOTED_TO");
    assert_eq!(
        fact.rel.props.get("reason"),
        Some(&Variant::Str("network_graph_too_heavy".into()))
    );
    assert_eq!(fact.tail.value, "k10r_core");
    assert_eq!(fact.tail.type_label, "system");
    assert!(fact.tail.props.is_empty());

    assert_eq!(FactTuple::from_json("[]"), Err(IngestError::Arity(0)));
    assert!(matches!(
        FactTuple::from_json(r#"["a","b",{},1,{},"c","d",{}]"#),
        Err(IngestError::Slot { slot: 3, .. })
    ));
    assert!(matches!(
        FactTuple::from_json(r#"["a","b","c","R",{},"d","e",{}]"#),
        Err(IngestError::Slot { slot: 2, .. })
    ));
    assert!(matches!(
        FactTuple::from_json("not json"),
        Err(IngestError::Json(_))
    ));
}

/// The entity key is `[scope][node_id]` — fixed width, BE, no name in it
/// (the name is an attribute; the exact entrance is the `by_name` face).
#[test]
fn entity_key_layout_is_hex_locked() {
    let buf = EntityKey {
        scope: 7,
        node_id: 9,
    }
    .encode();
    assert_eq!(buf.len(), 16, "scope 8 + node_id 8");
    assert_eq!(&buf[0..8], &7u64.to_be_bytes(), "scope");
    assert_eq!(&buf[8..16], &9u64.to_be_bytes(), "node_id");
}

/// The fact edge's payload is an ordinary obj payload and carries NO header: the
/// layout stamp lives on the entry head in the segment, not in the bytes of a value
/// (okm ADR-0060). The body is the derive's own field order, contiguous big-endian —
/// `[since u64][confidence u8][weight u32][read u32][write u32][tool u32]` then the
/// two clocks — and the ring is the COLD tail. The round trip is what keeps the reader
/// honest against the writer (both are the declaration's).
#[test]
fn edge_payload_layout_is_locked() {
    let speaker = "0190aaaa-0000-7000-8000-0000000000aa"
        .parse::<Uuid7>()
        .unwrap();
    let edge = Facts {
        scope: 3,
        since: 7,
        confidence: 200,
        weight: 3,
        read_count: 5,
        write_count: 2,
        tool_count: 9,
        last_read: 1_000,
        last_write: 900,
        recent: Vector::new(vec![11, 22, 33, 44, 55, 66, 77, 88]),
        by: speaker,
        vis: VIS_PRIVATE,
    };
    let payload = edge.encode_payload();
    assert_eq!(
        payload.len(),
        8 + 8 + 1 + 4 + 4 + 4 + 4 + 8 + 8   // the hot fields
            + 1 + 1 + 4 + 8 * 4 // cold frame: tag + len + count + slots
            + 16 + 1, // the speaker, then the one bit
        "the hot fields + the recency ring + the speaker and the bit"
    );
    assert_eq!(&payload[0..8], &3u64.to_be_bytes(), "scope");
    assert_eq!(&payload[8..16], &7u64.to_be_bytes(), "since");
    assert_eq!(payload[16], 200, "confidence");
    assert_eq!(&payload[17..21], &3u32.to_be_bytes(), "weight");
    assert_eq!(&payload[21..25], &5u32.to_be_bytes(), "read_count");
    assert_eq!(&payload[25..29], &2u32.to_be_bytes(), "write_count");
    assert_eq!(&payload[29..33], &9u32.to_be_bytes(), "tool_count");
    assert_eq!(&payload[33..41], &1_000u64.to_be_bytes(), "last_read");
    assert_eq!(&payload[41..49], &900u64.to_be_bytes(), "last_write");
    // The speaker and the bit are HOT, so they follow the last hot field — the hot block is
    // emitted in declaration order with the cold fields skipped, wherever they are declared.
    assert_eq!(payload[65], VIS_PRIVATE, "the bit, after the speaker");
    // The ring is the payload's COLD tail: tag = declaration index, len, count u32, then
    // bare little-endian u32 slots.
    assert_eq!(payload[66], 9, "cold tag = `recent`'s declaration index");
    assert_eq!(payload[67], 36, "frame payload = count + 8 slots");
    assert_eq!(&payload[68..72], &8u32.to_be_bytes(), "slot count");
    assert_eq!(
        &payload[72..76],
        &11u32.to_le_bytes(),
        "first (oldest) slot"
    );
    assert_eq!(
        &payload[100..104],
        &88u32.to_le_bytes(),
        "last (newest) slot"
    );
    assert_eq!(Facts::decode_payload(&payload), edge);
    // A hot field cannot be appended to a payload that already exists (the hot block has no
    // length of its own), so this is a LAYOUT GENERATION change, not a compatible addition:
    // okm refuses to attach a store of another generation and re-encodes rows before a new
    // generation reads them (ADR-0042/0075). The number is asserted so a silent edit fails
    // here instead of misreading somebody's store.
    assert_eq!(
        Facts::LAYOUT_VERSION,
        4,
        "the generation this layout belongs to"
    );
}

/// The one visibility rule: an OPEN fact is for the scope, a PRIVATE one is for its author
/// and for the deployment. Nothing else filters — not organisation, not department, not
/// hierarchy — because a scope IS the organisation and a scope is shared.
///
/// An invisible fact answers ABSENCE, never a refusal: a 403 on a fact that exists would
/// itself be a disclosure ("there is something here you may not read").
#[test]
fn a_private_fact_is_read_by_its_author_and_the_deployment_only() {
    let dir = tempdir().unwrap();
    let mut graph = GraphStore::open(dir.path()).unwrap();
    let alice = "0190aaaa-0000-7000-8000-0000000000a1"
        .parse::<Uuid7>()
        .unwrap();
    let bob = "0190aaaa-0000-7000-8000-0000000000b2"
        .parse::<Uuid7>()
        .unwrap();
    let key = match graph
        .ingest_as(1, &tuple(PIVOT), Assertion::by(alice).private())
        .unwrap()
    {
        IngestOutcome::Linked { key } => key,
        other => panic!("the first write links, got {other:?}"),
    };

    assert!(
        graph
            .fact_in_scope(1, &key, Viewer::member(alice))
            .unwrap()
            .is_some(),
        "the author reads their own fact"
    );
    assert!(
        graph
            .fact_in_scope(1, &key, Viewer::member(bob))
            .unwrap()
            .is_none(),
        "a peer does not, and cannot tell absence from refusal"
    );
    assert!(
        graph
            .fact_in_scope(1, &key, Viewer::DEPLOYMENT)
            .unwrap()
            .is_some(),
        "the deployment reads what it holds"
    );

    // The doors that LIST facts agree with the door that names one.
    assert!(
        graph
            .timeline(1, 10, Viewer::member(bob))
            .unwrap()
            .is_empty(),
        "the timeline is not a back door"
    );
    assert_eq!(
        graph.timeline(1, 10, Viewer::member(alice)).unwrap().len(),
        1
    );
}

/// A node whose facts this reader cannot SEE is not a landing: a bare name with nothing
/// behind it is an invitation for the model to invent, the same reason a fact with a dead
/// endpoint is not read at all. Visibility is applied before the cut, so `k` is k VISIBLE
/// landings rather than k candidates minus what was dropped.
#[test]
fn a_landing_needs_a_fact_the_reader_can_see() {
    let Some(engine) = local_embedder() else {
        return;
    };
    let dir = tempdir().unwrap();
    let mut graph = GraphStore::open(dir.path()).unwrap().with_embedder(engine);
    let alice = "0190aaaa-0000-7000-8000-0000000000a1"
        .parse::<Uuid7>()
        .unwrap();
    let bob = "0190aaaa-0000-7000-8000-0000000000b2"
        .parse::<Uuid7>()
        .unwrap();
    graph
        .ingest_as(1, &tuple(PIVOT), Assertion::by(alice).private())
        .unwrap();

    assert!(
        graph
            .retrieve(1, "galaxy_repo", 5, Viewer::member(bob))
            .unwrap()
            .is_empty(),
        "the name is not a landing for somebody who may not see it"
    );
    // Both endpoints of the fact are named in the query's neighbourhood, so the count is
    // not the claim — that the author still lands at all is.
    assert!(
        !graph
            .retrieve(1, "galaxy_repo", 5, Viewer::member(alice))
            .unwrap()
            .is_empty(),
        "the author still lands on it"
    );
    assert!(
        !graph
            .retrieve(1, "galaxy_repo", 5, Viewer::DEPLOYMENT)
            .unwrap()
            .is_empty(),
        "and so does the deployment"
    );
}

/// The speaker and the one bit ride the fact's OWN row: a member's private assertion is the
/// same edge as anybody's, with a smaller audience — not a separate table, not a second copy
/// to keep in step.
///
/// A re-assertion rewrites WHO said it and with what audience, because the row is the latest
/// claim and not a list of claims. The store takes the writer's word here: deciding that a
/// private fact may not be re-stated openly is a policy for the reader, not a rule the row
/// can enforce against the person who wrote it.
#[test]
fn a_fact_carries_its_speaker_and_one_bit_of_sensitivity() {
    let dir = tempdir().unwrap();
    let mut graph = GraphStore::open(dir.path()).unwrap();
    let alice = "0190aaaa-0000-7000-8000-0000000000a1"
        .parse::<Uuid7>()
        .unwrap();

    let first =
        r#"["galaxy_repo","repository",{},"PIVOTED_TO",{"since":10},"k10r_core","system",{}]"#;
    let outcome = graph
        .ingest_as(1, &tuple(first), Assertion::by(alice).private())
        .unwrap();
    let IngestOutcome::Linked { key } = outcome else {
        panic!("the first write links, got {outcome:?}")
    };
    let fact = graph.fact(&key).unwrap().unwrap();
    assert_eq!(fact.edge.by, alice, "the person who said it");
    assert_eq!(fact.edge.vis, VIS_PRIVATE, "and the audience they gave it");

    // A newer assertion of the same fact — the deployment's this time, and openly.
    let second =
        r#"["galaxy_repo","repository",{},"PIVOTED_TO",{"since":20},"k10r_core","system",{}]"#;
    graph
        .ingest_as(1, &tuple(second), Assertion::deployment())
        .unwrap();
    let fact = graph.fact(&key).unwrap().unwrap();
    assert_eq!(
        fact.edge.by,
        Uuid7::default(),
        "the deployment, which is nobody in particular"
    );
    assert_eq!(fact.edge.vis, VIS_OPEN, "stated openly this time");
    assert_eq!(fact.edge.since, 20, "and it is the newer claim");
}

/// One name = one node inside one scope; the same name in another scope is
/// a different corpus (the ownership boundary flat memory shares).
#[test]
fn entities_resolve_by_name_within_a_scope() {
    let dir = tempfile::tempdir().unwrap();
    let mut graph = GraphStore::open(dir.path()).unwrap();
    let fact = tuple(PIVOT);

    graph.ingest(1, &fact).unwrap();
    let (head_id, head) = graph.entity_by_name(1, "galaxy_repo").unwrap().unwrap();
    assert_eq!(head.name, "galaxy_repo");
    assert_eq!(head_id, 1, "the first node of a fresh table");
    let (tail_id, _) = graph.entity_by_name(1, "k10r_core").unwrap().unwrap();

    // The kind label came back through the field's own vocabulary.
    assert_eq!(head.kind.as_str(), Some("repository"));

    // Re-ingesting the same fact resolves the SAME nodes (no duplicate
    // entity for a name already in the scope).
    graph.ingest(1, &fact).unwrap();
    assert_eq!(
        graph.entity_by_name(1, "galaxy_repo").unwrap().unwrap().0,
        head_id
    );

    // Another scope: a separate node, not a shared one.
    assert!(graph.entity_by_name(2, "galaxy_repo").unwrap().is_none());
    graph.ingest(2, &fact).unwrap();
    assert_ne!(
        graph.entity_by_name(2, "galaxy_repo").unwrap().unwrap().0,
        head_id
    );
    assert_ne!(
        graph.entity_by_name(2, "k10r_core").unwrap().unwrap().0,
        tail_id
    );
}

/// Head/tail props are the ENTITY's attributes (ADR-0004's slot rule): they
/// land on the node row and MERGE across facts, because the node is shared
/// by every fact about it.
#[test]
fn entity_props_land_on_the_node_and_merge() {
    let dir = tempfile::tempdir().unwrap();
    let mut graph = GraphStore::open(dir.path()).unwrap();

    graph
        .ingest(
            1,
            &tuple(
                r#"["galaxy_repo","repository",{"vcs":"gitea"},"PIVOTED_TO",{},"k10r_core","system",{}]"#,
            ),
        )
        .unwrap();
    let (head_id, _) = graph.entity_by_name(1, "galaxy_repo").unwrap().unwrap();

    graph
        .ingest(
            1,
            &tuple(
                r#"["galaxy_repo","repository",{"stage":"prototype"},"USES",{},"fjall_engine","system",{}]"#,
            ),
        )
        .unwrap();

    let props = graph
        .entity_props(1, head_id)
        .expect("the node has props")
        .unwrap();
    assert_eq!(
        props.get("vcs"),
        Some(&Variant::Str("gitea".into())),
        "the earlier fact's attribute survives the later one"
    );
    assert_eq!(props.get("stage"), Some(&Variant::Str("prototype".into())));
}

/// A relation that does NOT declare `functional` is multi-valued: two facts
/// with the same (source, kind) are two edges (parallel edges are separate
/// facts, okm ADR-0017) — separate because their tails differ, so their heads
/// differ.
#[test]
fn multi_valued_relation_links_parallel_edges() {
    let dir = tempfile::tempdir().unwrap();
    let mut graph = GraphStore::open(dir.path()).unwrap();

    let first = link(
        &mut graph,
        r#"["user","person",{},"PREFERS",{},"iced_americano","coffee",{}]"#,
    );
    let second = link(
        &mut graph,
        r#"["user","person",{},"PREFERS",{},"cappuccino","coffee",{}]"#,
    );
    assert_ne!(first, second, "two tails, two heads, two facts");

    let (user_id, _) = graph.entity_by_name(1, "user").unwrap().unwrap();
    assert_eq!(graph.typed_out(1, user_id, "PREFERS").unwrap().len(), 2);
    assert_eq!(graph.out_edges(1, user_id).unwrap().len(), 2);
}

/// A relation declaring `functional` at one source has ONE incumbent: a newer
/// fact withdraws it and lands its own tuple (a different tail is a different
/// head — okm ADR-0067) instead of accumulating a second.
#[test]
fn functional_relation_rewrites_the_incumbent() {
    let dir = tempfile::tempdir().unwrap();
    let mut graph = GraphStore::open(dir.path()).unwrap();

    let first = tuple(
        r#"["k10r_core","system",{},"STORAGE_ENGINE",{"functional":true,"since":100,"reason":"stale"},"fjall_engine","system",{}]"#,
    );
    let second = tuple(
        r#"["k10r_core","system",{},"STORAGE_ENGINE",{"functional":true,"since":200},"slatedb_engine","system",{}]"#,
    );
    let IngestOutcome::Linked { key: first_key } = graph.ingest(1, &first).unwrap() else {
        panic!("the first fact links");
    };
    let IngestOutcome::Rewritten { key } = graph.ingest(1, &second).unwrap() else {
        panic!("a functional relation rewrites");
    };
    assert_ne!(
        key, first_key,
        "the winner's tuple is a different head: the incumbent's is gone"
    );

    let (core_id, _) = graph.entity_by_name(1, "k10r_core").unwrap().unwrap();
    assert_eq!(
        graph.typed_out(1, core_id, "STORAGE_ENGINE").unwrap().len(),
        1
    );

    let fact = graph.fact(&key).unwrap().unwrap();
    assert_eq!(fact.kind, "STORAGE_ENGINE");
    assert_eq!(fact.edge.since, 200);
    let (slatedb_id, _) = graph.entity_by_name(1, "slatedb_engine").unwrap().unwrap();
    let expected = NodeRef::new(
        <EntityRow as Document>::NS_PREFIX,
        &EntityKey {
            scope: 1,
            node_id: slatedb_id,
        }
        .encode(),
    );
    assert_eq!(fact.dst, expected, "the endpoint moved to the new object");
    assert_eq!(fact.src.ns_id(), mem_core::ENTITY_NS);

    // The old object keeps no stale in-edge: the traversal faces follow the
    // rewrite.
    let (fjall_id, _) = graph.entity_by_name(1, "fjall_engine").unwrap().unwrap();
    assert!(graph
        .typed_out(1, fjall_id, "STORAGE_ENGINE")
        .unwrap()
        .is_empty());

    // The rewrite is withdraw + write: the incumbent's rows and its own
    // attributes go before the new tuple lands, so the old assertion's props
    // must not survive into the new one.
    let props = graph
        .fact_props(&key)
        .unwrap()
        .expect("the assertion's own record");
    assert!(
        !props.contains_key("reason"),
        "the old assertion's prop does not survive the rewrite"
    );
    assert_eq!(
        props.get("functional"),
        Some(&Variant::Bool(true)),
        "the new assertion's own declaration is what the entry holds"
    );
    assert_eq!(graph.fact(&key).unwrap().unwrap().edge.since, 200);
    assert_eq!(
        graph.out_edges(1, core_id).unwrap(),
        vec![key.clone()],
        "one functional edge leaves the source, never a second"
    );
    // The declared faces follow the new payload, not both payloads: the time
    // face is keyed by `since`, which the rewrite moved, so a stale entry would
    // list this fact at the old year as well.
    let timeline = graph.timeline(1, 50, Viewer::DEPLOYMENT).unwrap();
    assert_eq!(
        timeline.iter().filter(|f| f.key == key).count(),
        1,
        "one time entry for the one edge after a rewrite that moved `since`"
    );
}

/// The loser of the adjudication is DROPPED: an older, less confident fact
/// never overwrites the incumbent (a wrong overwrite is irreversible).
#[test]
fn functional_relation_drops_an_older_weaker_fact() {
    let dir = tempfile::tempdir().unwrap();
    let mut graph = GraphStore::open(dir.path()).unwrap();

    let strong = tuple(
        r#"["k10r_core","system",{},"STORAGE_ENGINE",{"functional":true,"since":200,"confidence":255},"fjall_engine","system",{}]"#,
    );
    let weak = tuple(
        r#"["k10r_core","system",{},"STORAGE_ENGINE",{"functional":true,"since":100,"confidence":10},"slatedb_engine","system",{}]"#,
    );
    let IngestOutcome::Linked { key: strong_key } = graph.ingest(1, &strong).unwrap() else {
        panic!("the first fact links");
    };
    assert_eq!(
        graph.ingest(1, &weak).unwrap(),
        IngestOutcome::Dropped {
            key: strong_key.clone()
        },
        "the loser names the incumbent's head"
    );

    let fact = graph.fact(&strong_key).unwrap().unwrap();
    assert_eq!(fact.edge.since, 200, "the incumbent is untouched");
    let (fjall_id, _) = graph.entity_by_name(1, "fjall_engine").unwrap().unwrap();
    let expected = NodeRef::new(
        <EntityRow as Document>::NS_PREFIX,
        &EntityKey {
            scope: 1,
            node_id: fjall_id,
        }
        .encode(),
    );
    assert_eq!(fact.dst, expected);
}

/// A literal object (a date, a number, a short string) has no node identity,
/// and still becomes a node — kind `literal`, its exact text in `name` (the
/// `by_name` entrance) and its integer projection in the declared
/// `literal_num` (so numeric reads stay ordered key scans).
#[test]
fn literal_object_becomes_a_node() {
    let dir = tempfile::tempdir().unwrap();
    let mut graph = GraphStore::open(dir.path()).unwrap();

    graph
        .ingest(
            1,
            &tuple(r#"["user","person",{},"BORN_IN",{},"1990","literal",{}]"#),
        )
        .unwrap();

    let (node_id, row) = graph
        .entity_by_name(1, "1990")
        .unwrap()
        .expect("the literal is reachable by its text");
    assert_eq!(row.literal_num, 1990);
    assert_eq!(row.kind.as_str(), Some(LITERAL_KIND));

    // A non-numeric literal keeps its text and projects to 0 (a date
    // format's canonical projection is an owed ruling, not a guess).
    graph
        .ingest(
            1,
            &tuple(r#"["user","person",{},"BORN_ON",{},"1990-01-01","literal",{}]"#),
        )
        .unwrap();
    let (_, row) = graph.entity_by_name(1, "1990-01-01").unwrap().unwrap();
    assert_eq!(row.literal_num, 0);
    assert_ne!(node_id, 0);
}

/// The relation's open props ride the edge's dynamic segment — and the
/// three declared fields are PROJECTIONS of their props, not stored twice
/// (one datum, one home).
#[test]
fn fact_open_props_ride_the_edge_dynamic_segment() {
    let dir = tempfile::tempdir().unwrap();
    let mut graph = GraphStore::open(dir.path()).unwrap();

    let IngestOutcome::Linked { key } = graph
        .ingest(
            1,
            &tuple(
                r#"["galaxy_repo","repository",{},"PIVOTED_TO",{"functional":true,"since":5,"reason":"network_graph_too_heavy"},"k10r_core","system",{}]"#,
            ),
        )
        .unwrap()
    else {
        panic!("the first fact links");
    };

    let props = graph.fact_props(&key).expect("the edge has props").unwrap();
    assert_eq!(
        props.get("reason"),
        Some(&Variant::Str("network_graph_too_heavy".into()))
    );
    assert_eq!(
        props.get("functional"),
        Some(&Variant::Bool(true)),
        "the caller's own declaration is kept on the assertion"
    );
    assert!(
        !props.contains_key("since"),
        "a declared field is not also a dynamic one"
    );

    let fact = graph.fact(&key).unwrap().unwrap();
    assert_eq!(fact.edge.since, 5, "the declared field carries the value");
    assert_eq!(fact.edge.confidence, 255, "absent confidence is full");
}

/// The endpoints are refs of their own: `[ns 2B][pkey]`, the pkey being the
/// entity key's own bytes — no registry, no length prefix (okm ADR-0067: the
/// declaration's width is the whole parse).
#[test]
fn node_refs_are_self_describing() {
    let dir = tempfile::tempdir().unwrap();
    let mut graph = GraphStore::open(dir.path()).unwrap();
    let key = link(
        &mut graph,
        r#"["ADG","doc",{},"CITES",{},"RFC_2119","doc",{}]"#,
    );

    let fact = graph.fact(&key).unwrap().unwrap();
    // The width table is the graph's own declaration: entity pkeys are the
    // entity key's fixed width, so the ref parses with nothing else.
    let members = Members::new(vec![(mem_core::ENTITY_NS, EntityKey::KEY_LEN)]);
    let wire = fact.src.wire();
    let (decoded, taken) = NodeRef::parse(&wire, &members).expect("the declaration parses the ref");
    assert_eq!(taken, wire.len());
    assert_eq!(decoded, fact.src);
    assert_eq!(decoded.ns_id(), mem_core::ENTITY_NS);

    let (adg_id, _) = graph.entity_by_name(1, "ADG").unwrap().unwrap();
    assert_eq!(
        EntityKey::decode(&decoded.pkey),
        EntityKey {
            scope: 1,
            node_id: adg_id
        },
        "the ref's pkey IS the entity key"
    );
}

/// The NODE counter survives a reopen: it is recovered from the table (the last
/// key in key order), so a fresh process never hands out an id that collides
/// with a stored row. An EDGE needs no recovery — its address is the tuple
/// (okm ADR-0067), so the tuple a reopen inherited is the tuple it answers.
#[test]
fn ids_are_recovered_across_reopen() {
    let dir = tempfile::tempdir().unwrap();
    {
        let mut graph = GraphStore::open(dir.path()).unwrap();
        graph.ingest(1, &tuple(PIVOT)).unwrap();
        graph
            .ingest(
                1,
                &tuple(r#"["user","person",{},"PREFERS",{},"iced_americano","coffee",{}]"#),
            )
            .unwrap();
    }
    let mut graph = GraphStore::open(dir.path()).unwrap();
    let (existing, _) = graph.entity_by_name(1, "galaxy_repo").unwrap().unwrap();
    assert_eq!(existing, 1, "the stored node is still the first");

    // The edge the reopen inherited is addressable with no counter at all: the
    // same tuple is the same head, so re-ingesting it answers `bumped`.
    let IngestOutcome::Bumped { key: inherited } = graph.ingest(1, &tuple(PIVOT)).unwrap() else {
        panic!("the same triple is the same head across a reopen");
    };

    let key = link(
        &mut graph,
        r#"["user","person",{},"PREFERS",{},"cappuccino","coffee",{}]"#,
    );
    assert_ne!(key, inherited, "a new fact is a new head");
    let (user_id, _) = graph.entity_by_name(1, "user").unwrap().unwrap();
    assert_eq!(user_id, 3, "the node counter continues past the stored ids");
}

// ---- retrieval (ADR-0003): vector landing ------------------------------

/// The embedding artifact is ~96 MB and deliberately NOT in the repo, so these
/// tests read the repo config's own model directory and skip when the machine
/// has none — the default gate stays runnable anywhere, and a machine that HAS
/// the model exercises the real inference path (the discipline `embedding.rs`
/// uses).
fn local_embedder() -> Option<std::sync::Arc<dyn mem_core::Embedder>> {
    let cfg_path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/krystallizer.kdl");
    let cfg = mem_core::KrystallizerConfig::load(&cfg_path).ok()?;
    let dir = cfg.embedding.resolved_model_dir().ok()?;
    if !dir.join("model.safetensors").exists() {
        eprintln!("skipping: no embedding model in {}", dir.display());
        return None;
    }
    let engine: std::sync::Arc<dyn mem_core::Embedder> =
        std::sync::Arc::new(mem_core::LocalEmbedder::load(&dir).expect("model loads"));
    Some(engine)
}

/// Vector landing: an exact-name query lands on that node with score 1.0 (the
/// stored vector IS that text's embedding, and both are unit-length), ahead of
/// every other node. This is the deterministic core of ADR-0003's landing; the
/// semantic ranking quality is PLAN 1d's exit gate, not a unit test.
#[test]
fn retrieval_lands_on_the_exact_node() {
    let Some(engine) = local_embedder() else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let mut graph = GraphStore::open(dir.path()).unwrap().with_embedder(engine);

    graph
        .ingest(
            1,
            &tuple(r#"["fjall_engine","system",{},"STORAGE_ENGINE",{},"k10r_core","system",{}]"#),
        )
        .unwrap();
    graph
        .ingest(
            1,
            &tuple(r#"["slatedb_engine","system",{},"STORAGE_ENGINE",{},"k10r_core","system",{}]"#),
        )
        .unwrap();

    let seeds = graph
        .retrieve(1, "fjall_engine", 5, Viewer::DEPLOYMENT)
        .unwrap();
    assert!(!seeds.is_empty(), "an exact-name query lands");
    assert_eq!(seeds[0].name, "fjall_engine", "the exact node ranks first");
    assert!(
        (seeds[0].score - 1.0).abs() < 1e-5,
        "same text, same vector: score 1.0, got {}",
        seeds[0].score
    );
    assert_eq!(seeds[0].kind, "system", "the kind token rides the seed");
    // k bounds the answer.
    assert_eq!(
        graph
            .retrieve(1, "fjall_engine", 1, Viewer::DEPLOYMENT)
            .unwrap()
            .len(),
        1
    );
}

/// The table is DERIVED state: a write drops it, and the next retrieval sees
/// the new node. A cached table that survived a write would silently answer
/// from the old corpus.
#[test]
fn retrieval_table_follows_writes() {
    let Some(engine) = local_embedder() else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let mut graph = GraphStore::open(dir.path()).unwrap().with_embedder(engine);

    graph
        .ingest(
            1,
            &tuple(r#"["alpha","thing",{},"IS",{},"beta","thing",{}]"#),
        )
        .unwrap();
    let first = graph.retrieve(1, "alpha", 5, Viewer::DEPLOYMENT).unwrap();
    assert_eq!(first[0].name, "alpha");

    // A node created AFTER the table was built must be reachable.
    graph
        .ingest(
            1,
            &tuple(r#"["gamma","thing",{},"IS",{},"beta","thing",{}]"#),
        )
        .unwrap();
    let seeds = graph.retrieve(1, "gamma", 5, Viewer::DEPLOYMENT).unwrap();
    assert_eq!(seeds[0].name, "gamma", "the table was rebuilt, not stale");
}

/// No engine attached: nothing can be embedded, so retrieval answers the legal
/// empty list rather than an error, and the row is legal but vectorless.
#[test]
fn retrieval_without_an_engine_lands_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut graph = GraphStore::open(dir.path()).unwrap();
    graph
        .ingest(
            1,
            &tuple(r#"["alpha","thing",{},"IS",{},"beta","thing",{}]"#),
        )
        .unwrap();
    assert!(graph
        .retrieve(1, "alpha", 5, Viewer::DEPLOYMENT)
        .unwrap()
        .is_empty());
    let (node_id, _) = graph.entity_by_name(1, "alpha").unwrap().unwrap();
    // ADR-0019: vectorless is "no side row", not an empty frame in the row.
    assert!(graph.node_vector(1, node_id).unwrap().is_none());
}

/// The read shape (ADR-0010 §5): the query lands, the answer is the landed
/// COMMUNITY's facts rendered as id-bearing text. A query landing on the
/// tail reaches the same answer as one landing on a head — the community is
/// the unit, not a hop count.
#[test]
fn recall_returns_the_landed_community_as_text() {
    let Some(engine) = local_embedder() else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let mut graph = GraphStore::open(dir.path()).unwrap().with_embedder(engine);
    for fact in [
        r#"["fjall_engine","system",{},"IS_A",{},"storage_engine","system",{}]"#,
        r#"["slatedb_engine","system",{},"IS_A",{},"storage_engine","system",{}]"#,
    ] {
        graph.ingest(1, &tuple(fact)).unwrap();
    }

    for query in ["fjall_engine", "storage_engine"] {
        let recall = graph
            .recall(
                1,
                query,
                1,
                None,
                0,
                RenderFormat::Plaintext,
                Viewer::DEPLOYMENT,
            )
            .unwrap();
        assert_eq!(recall.seeds.len(), 1, "one seed for `{query}`");
        assert_eq!(
            recall.communities.len(),
            1,
            "both names share one community"
        );
        assert_eq!(recall.facts.len(), 2, "the community's two facts");
        assert_eq!((recall.shown, recall.total), (2, 2));

        // Every line that names something carries the id it points at: the
        // ids ARE the answer's handles.
        let text = recall.text.as_deref().expect("plaintext renders text");
        assert!(text.contains("community c"), "{text}");
        for fact in &recall.facts {
            assert!(
                text.contains(&format!(
                    "{} -[{}]-> {}",
                    fact.src.id.label(),
                    fact.kind,
                    fact.dst.id.label()
                )),
                "the fact line carries both endpoints and the relation: {text}"
            );
            assert!(
                text.contains(&format!("{} {}", fact.src.id.label(), fact.src.name)),
                "the node line carries its id: {text}"
            );
        }
    }

    // An empty query is the legal "nothing landed": no seeds, no facts, no
    // text — never an error.
    let nothing = graph
        .recall(
            1,
            "   ",
            5,
            None,
            0,
            RenderFormat::Plaintext,
            Viewer::DEPLOYMENT,
        )
        .unwrap();
    assert!(nothing.seeds.is_empty() && nothing.facts.is_empty());
    assert_eq!(
        nothing.text.as_deref(),
        Some(""),
        "nothing landed: empty text"
    );
    assert_eq!((nothing.shown, nothing.total), (0, 0));
}

// ---- the weight system (ADR-0005) -----------------------------------

/// One assertion is one write: the edge lands with `write_count = 1`, the
/// caller's `since` as its clock, and the formula folded to the index's
/// bucket — `ln(2) × 0.5 = 0.3466` → 347 milli-units. No clock (absent
/// `since`) invents no decay.
#[test]
fn a_landed_fact_carries_one_write_and_the_folded_weight() {
    let dir = tempfile::tempdir().unwrap();
    let mut graph = GraphStore::open(dir.path()).unwrap();

    let key = link(
        &mut graph,
        r#"["alpha","thing",{},"IS",{"since":1000000},"beta","thing",{}]"#,
    );
    let edge = graph.fact(&key).unwrap().unwrap().edge;
    assert_eq!(edge.write_count, 1);
    assert_eq!(edge.read_count, 0);
    assert_eq!(edge.last_write, 1_000_000);
    assert_eq!(edge.weight, 347, "ln(2) × 0.5 × 1000, rounded");
    // The score is the formula before decay; the bucket is it times 1000.
    assert!((edge.score() - 0.346_573_6).abs() < 1e-6);
}

/// A served recall is one read per fact, folded at the caller's clock: the
/// weight rises by `ln(2)` and the served set is ordered by it — the fact
/// a tool has consulted outranks one merely served.
#[test]
fn recall_counts_reads_and_orders_the_served_facts_by_weight() {
    let dir = tempfile::tempdir().unwrap();
    let mut graph = GraphStore::open(dir.path()).unwrap();
    graph
        .ingest(
            1,
            &tuple(r#"["alpha","thing",{},"IS",{"since":1000},"beta","thing",{}]"#),
        )
        .unwrap();
    graph
        .ingest(
            1,
            &tuple(r#"["gamma","thing",{},"IS",{"since":1000},"beta","thing",{}]"#),
        )
        .unwrap();
    // No engine attached: land explicitly on the tail by its node id.
    let (beta, beta_row) = graph.entity_by_name(1, "beta").unwrap().unwrap();
    let alpha = graph.entity_by_name(1, "alpha").unwrap().unwrap().0;
    let gamma = graph.entity_by_name(1, "gamma").unwrap().unwrap().0;
    let edge_a = graph.out_facts(1, alpha, Viewer::DEPLOYMENT).unwrap()[0]
        .key
        .clone();
    let edge_b = graph.out_facts(1, gamma, Viewer::DEPLOYMENT).unwrap()[0]
        .key
        .clone();

    // A boosted fact is reached and it is the one ranked first.
    graph
        .touch(1, &edge_b, mem_core::Touch::Tool, 2000, Viewer::DEPLOYMENT)
        .unwrap();
    let seed = mem_core::Seed {
        node_id: beta,
        score: 1.0,
        name: beta_row.name,
        kind: "thing".into(),
    };
    let facts = graph
        .expand(1, &[seed], Some(3000), Viewer::DEPLOYMENT)
        .unwrap();
    assert_eq!(facts.len(), 2);
    assert_eq!(
        facts[0].key, edge_b,
        "the tool-consulted fact outranks the merely-served one"
    );
    // Both were served, so both counted one read.
    for fact in &facts {
        assert_eq!(fact.edge.read_count, 1);
        assert_eq!(fact.edge.last_read, 3000);
    }
    // The boosted edge: tool ln(2)×1.5 + read ln(2) + write ln(2)×0.5.
    let boosted = facts[0].edge.weight;
    let read_once = facts[1].edge.weight;
    assert!(
        boosted > read_once,
        "tool weight {boosted} vs plain read {read_once}"
    );
    assert_eq!(read_once, 1040, "ln(2) + ln(2)×0.5");
    assert_eq!(boosted, 2079, "plus ln(2)×1.5 for the tool consult");
    assert_ne!(edge_a, edge_b, "the two facts are separate edges");
}

/// The deep-water quadrant (read many, write few) earns the rarity bonus:
/// past the read floor with the write count under the ceiling, the weight
/// jumps by a whole unit — expert knowledge is not punished for being
/// written once.
#[test]
fn the_deep_water_quadrant_earns_the_rarity_bonus() {
    let dir = tempfile::tempdir().unwrap();
    let mut graph = GraphStore::open(dir.path()).unwrap();

    let key = link(
        &mut graph,
        r#"["alpha","thing",{},"IS",{"since":1000},"beta","thing",{}]"#,
    );
    let mut edge = Facts::default();
    for _ in 0..4 {
        edge = graph
            .touch(1, &key, mem_core::Touch::Read, 2000, Viewer::DEPLOYMENT)
            .unwrap()
            .unwrap()
            .edge;
    }
    assert_eq!(edge.read_count, 4);
    assert_eq!(edge.write_count, 1);
    // ln(5) + ln(2)×0.5 + 1.0 (bonus) = 1.6094 + 0.3466 + 1
    assert_eq!(edge.weight, 2956);

    // A second assertion keeps the bonus (write 2 is still under the
    // ceiling); the third forfeits it. Each rewrite lands its own head, so the
    // address the later touches use is the one the last write answered with.
    let mut key = key;
    for since in [5000u64, 6000] {
        key = match graph
            .ingest(
                1,
                &tuple(&format!(
                    r#"["alpha","thing",{{}},"IS",{{"since":{since},"functional":true}},"gamma","thing",{{}}]"#
                )),
            )
            .unwrap()
        {
            IngestOutcome::Rewritten { key } | IngestOutcome::Bumped { key } => key,
            other => panic!("a newer assertion rewrites the incumbent, got {other:?}"),
        };
    }
    let rewritten = graph
        .touch(1, &key, mem_core::Touch::Read, 7000, Viewer::DEPLOYMENT)
        .unwrap()
        .unwrap()
        .edge;
    assert_eq!(rewritten.write_count, 3);
    assert!(rewritten.score() < edge.score(), "the bonus is gone");
}

/// Decay is charged AT THE FOLD, from the gap since the last recorded
/// access: two idle days cost 0.02, and the fold re-bases the clock. An
/// edge whose caller never stamped a time decays by nothing — an absent
/// timestamp is not an old one.
#[test]
fn time_decay_is_charged_at_the_fold_it_elapsed_for() {
    let dir = tempfile::tempdir().unwrap();
    let mut graph = GraphStore::open(dir.path()).unwrap();

    let two_days = 2 * mem_core::graph::DAY_MS;
    let key = link(
        &mut graph,
        r#"["alpha","thing",{},"IS",{"since":1000000},"beta","thing",{}]"#,
    );
    let edge = graph
        .touch(
            1,
            &key,
            mem_core::Touch::Read,
            1_000_000 + two_days,
            Viewer::DEPLOYMENT,
        )
        .unwrap()
        .unwrap()
        .edge;
    assert_eq!(edge.last_read, 1_000_000 + two_days);
    // ln(2) + ln(2)×0.5 − 2 × 0.01 = 1.0197 → 1020.
    assert_eq!(edge.weight, 1020);
}

/// A touch only counts for a real edge inside the named scope — edges carry
/// no scope segment, so the check decodes the source ref (the door turns a
/// `None` into 404).
#[test]
fn a_touch_answers_none_for_an_unknown_edge_or_another_scope() {
    let dir = tempfile::tempdir().unwrap();
    let mut graph = GraphStore::open(dir.path()).unwrap();
    let key = link(
        &mut graph,
        r#"["alpha","thing",{},"IS",{"since":1000},"beta","thing",{}]"#,
    );
    assert!(graph
        .touch(
            1,
            &dangling(1, 900),
            mem_core::Touch::Tool,
            2000,
            Viewer::DEPLOYMENT
        )
        .unwrap()
        .is_none());
    assert!(graph
        .touch(2, &key, mem_core::Touch::Tool, 2000, Viewer::DEPLOYMENT)
        .unwrap()
        .is_none());
    assert!(graph
        .touch(1, &key, mem_core::Touch::Tool, 2000, Viewer::DEPLOYMENT)
        .unwrap()
        .is_some());
}

// ---- ADR-0010 steps 3–4: binning, the read budget, the id issuer ----

/// A landed fact bins BOTH endpoints into one community: the node that
/// moved leaves its seed community behind, and membership is read through
/// the `by_community` face.
#[test]
fn a_landed_fact_bins_both_endpoints() {
    let dir = tempfile::tempdir().unwrap();
    let mut graph = GraphStore::open(dir.path()).unwrap();
    graph
        .ingest(
            1,
            &tuple(r#"["alpha","thing",{},"IS",{},"beta","thing",{}]"#),
        )
        .unwrap();

    let (alpha, _) = graph.entity_by_name(1, "alpha").unwrap().unwrap();
    let (beta, _) = graph.entity_by_name(1, "beta").unwrap().unwrap();
    // The community is read from the edges, not from the node row (ADR-0066).
    let community = graph.communities(1, alpha).unwrap()[0];
    assert_eq!(community, graph.communities(1, beta).unwrap()[0]);
    assert!(community != 0, "every binned node names a real community");

    let members = graph.community_members(1, community).unwrap();
    let ids: Vec<u64> = members.iter().map(|(node, _)| *node).collect();
    assert_eq!(members.len(), 2);
    assert!(ids.contains(&alpha) && ids.contains(&beta));

    // One community, one cluster: the vote moved both ends into the winner and
    // left no membership behind under the seed it absorbed.
    assert_eq!(
        graph.communities(1, alpha).unwrap().len(),
        1,
        "a node sits in one community here, not in its old one and the new one"
    );
    assert_eq!(graph.communities(1, beta).unwrap().len(), 1);
}

/// The answer's size is a BUDGET on fact lines (ADR-0010 §5: a few hundred
/// tokens), and the header states what the budget elided — never a half
/// line, never a silent truncation.
#[test]
fn the_answer_is_budgeted_and_states_the_elision() {
    let Some(engine) = local_embedder() else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let mut graph = GraphStore::open(dir.path()).unwrap().with_embedder(engine);
    // A triangle: three facts, one community.
    for fact in [
        r#"["alpha","thing",{},"IS",{},"beta","thing",{}]"#,
        r#"["beta","thing",{},"IS",{},"gamma","thing",{}]"#,
        r#"["gamma","thing",{},"IS",{},"alpha","thing",{}]"#,
    ] {
        graph.ingest(1, &tuple(fact)).unwrap();
    }

    let capped = graph
        .recall(
            1,
            "alpha",
            1,
            None,
            2,
            RenderFormat::Plaintext,
            Viewer::DEPLOYMENT,
        )
        .unwrap();
    assert_eq!(capped.shown, 2, "the budget caps the shown facts");
    assert_eq!(capped.total, 3, "the community still holds all three");
    assert_eq!(capped.facts.len(), 2);
    assert!(
        capped.text.as_deref().unwrap().contains("showing 2"),
        "the header states the elision: {:?}",
        capped.text
    );

    // The elided lines are the LOWEST-weight ones, and lifting the budget
    // shows the rest: the same corpus answers the same way.
    let full = graph
        .recall(
            1,
            "alpha",
            1,
            None,
            0,
            RenderFormat::Plaintext,
            Viewer::DEPLOYMENT,
        )
        .unwrap();
    assert_eq!(full.shown, 3);
    assert_eq!(full.total, 3);
    assert!(!full.text.as_deref().unwrap().contains("showing"));
    for fact in &capped.facts {
        assert!(
            full.facts.iter().any(|f| f.key == fact.key),
            "the capped answer is a prefix of the full one"
        );
    }

    // ONE representation per answer: `struct` carries the data and NO text —
    // the consumer that assembles the answer asks for it in this form.
    let structured = graph
        .recall(
            1,
            "alpha",
            1,
            None,
            0,
            RenderFormat::Struct,
            Viewer::DEPLOYMENT,
        )
        .unwrap();
    assert!(structured.text.is_none(), "struct renders no text at all");
    assert_eq!(
        structured.facts.len(),
        full.facts.len(),
        "the data is the same answer"
    );
}

/// Community ids come from a sequence row, so they only ever grow: a reopen
/// never hands out an id that was already issued (the previous issuer read
/// the maximum off live rows, which a departed community would lower).
#[test]
fn community_ids_are_never_reused_across_a_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let first = {
        let mut graph = GraphStore::open(dir.path()).unwrap();
        graph
            .ingest(
                1,
                &tuple(r#"["alpha","thing",{},"IS",{},"beta","thing",{}]"#),
            )
            .unwrap();
        let (alpha, _) = graph.entity_by_name(1, "alpha").unwrap().unwrap();
        graph.communities(1, alpha).unwrap()[0]
    };

    let mut graph = GraphStore::open(dir.path()).unwrap();
    graph
        .ingest(
            1,
            &tuple(r#"["gamma","thing",{},"IS",{},"delta","thing",{}]"#),
        )
        .unwrap();
    let (gamma, _) = graph.entity_by_name(1, "gamma").unwrap().unwrap();
    let later = graph.communities(1, gamma).unwrap()[0];
    assert!(
        later > first,
        "the allocator is the store's, so a reopen cannot re-issue a live id: {later} > {first}"
    );
}

/// Communities are per scope: the same names in another scope form their own
/// community, and neither scope's members leak into the other.
#[test]
fn communities_are_per_scope() {
    let dir = tempfile::tempdir().unwrap();
    let mut graph = GraphStore::open(dir.path()).unwrap();
    let fact = tuple(r#"["alpha","thing",{},"IS",{},"beta","thing",{}]"#);
    graph.ingest(1, &fact).unwrap();
    graph.ingest(2, &fact).unwrap();

    let (alpha_one, _) = graph.entity_by_name(1, "alpha").unwrap().unwrap();
    let (alpha_two, _) = graph.entity_by_name(2, "alpha").unwrap().unwrap();
    let one = graph.communities(1, alpha_one).unwrap()[0];
    let two = graph.communities(2, alpha_two).unwrap()[0];

    let members_one: Vec<u64> = graph
        .community_members(1, one)
        .unwrap()
        .into_iter()
        .map(|(node, _)| node)
        .collect();
    let members_two: Vec<u64> = graph
        .community_members(2, two)
        .unwrap()
        .into_iter()
        .map(|(node, _)| node)
        .collect();
    assert_eq!(members_one.len(), 2);
    assert_eq!(members_two.len(), 2);
    assert!(members_one.contains(&alpha_one) && !members_one.contains(&alpha_two));
    assert!(members_two.contains(&alpha_two) && !members_two.contains(&alpha_one));
}

/// Phase 4's progressive read: the heaviest facts of a scope, weight-descending,
/// ties by head — and a `k` that bounds the RESULT (the read is still O(n)
/// until okm's graph gains a lazy range walk over the face).
#[test]
fn top_by_weight_ranks_the_scope_and_stops_at_k() {
    let dir = tempfile::tempdir().unwrap();
    let mut graph = GraphStore::open(dir.path()).unwrap();
    for (head, tail) in [("a", "x"), ("b", "x"), ("c", "x")] {
        graph
            .ingest(
                1,
                &tuple(&format!(
                    r#"["{head}","thing",{{}},"POINTS_AT",{{}},"{tail}","thing",{{}}]"#
                )),
            )
            .unwrap();
    }
    // A second scope's fact must never surface in scope 1's ranking.
    graph
        .ingest(
            2,
            &tuple(r#"["other","thing",{},"POINTS_AT",{},"y","thing",{}]"#),
        )
        .unwrap();

    let base: Vec<EdgeKey> = graph
        .scope_facts(1, Viewer::DEPLOYMENT)
        .unwrap()
        .iter()
        .map(|fact| fact.key.clone())
        .collect();
    assert_eq!(base.len(), 3);
    // Boost one of them: a touch folds new counters into the weight.
    graph
        .touch(
            1,
            &base[1],
            mem_core::Touch::Write,
            5_000,
            Viewer::DEPLOYMENT,
        )
        .unwrap();
    graph
        .touch(
            1,
            &base[1],
            mem_core::Touch::Write,
            6_000,
            Viewer::DEPLOYMENT,
        )
        .unwrap();

    let top = graph.top_by_weight(1, 2, Viewer::DEPLOYMENT).unwrap();
    assert_eq!(top.len(), 2, "k bounds the result");
    assert_eq!(
        top[0].key, base[1],
        "the touched fact is heaviest and comes first"
    );
    assert!(
        top[0].edge.weight >= top[1].edge.weight,
        "weight-descending: {} then {}",
        top[0].edge.weight,
        top[1].edge.weight
    );
    assert!(
        top.iter()
            .all(|fact| fact.key != base[0] || top[1].key == base[0]),
        "the ranking is the scope's own three edges"
    );
    assert_eq!(
        graph.top_by_weight(2, 1, Viewer::DEPLOYMENT).unwrap().len(),
        1,
        "a scope only ever sees its own facts"
    );
    assert!(graph
        .top_by_weight(1, 0, Viewer::DEPLOYMENT)
        .unwrap()
        .is_empty());
}

/// PLAN 4c: a fact may name ANOTHER fact by its ADDRESS in its props — the
/// tuple's own hex, the same string the facts door takes (okm ADR-0067) — and
/// the reader decides whether to follow it. One address or an array of them;
/// nothing validates the target on write, because a dangling pointer is the
/// reader's 404, not a write error — and a value that is not an address is not a
/// reference at all.
#[test]
fn a_fact_can_point_at_another_fact_and_nothing_validates_the_pointer() {
    let dir = tempfile::tempdir().unwrap();
    let mut graph = GraphStore::open(dir.path()).unwrap();

    let detail = link(
        &mut graph,
        r#"["the_detail","note",{},"MENTIONS",{},"thing","thing",{}]"#,
    );
    let detail_hex = mem_core::graph::key_hex(&detail);
    let single = link(
        &mut graph,
        &format!(r#"["anchor","thing",{{}},"PREFERS",{{"ref":"{detail_hex}"}},"x","thing",{{}}]"#),
    );
    let single_hex = mem_core::graph::key_hex(&single);
    let many = link(
        &mut graph,
        &format!(
            r#"["anchor2","thing",{{}},"PREFERS",{{"ref":["{detail_hex}","{single_hex}",999999]}},"y","thing",{{}}]"#
        ),
    );
    let not_an_address = link(
        &mut graph,
        r#"["anchor3","thing",{},"PREFERS",{"ref":"the detail"},"z","thing",{}]"#,
    );

    assert_eq!(
        graph.fact_view(&single).unwrap().unwrap().refs,
        vec![detail.clone()],
        "one address is one reference"
    );
    assert_eq!(
        graph.fact_view(&many).unwrap().unwrap().refs,
        vec![detail.clone(), single.clone()],
        "an array is kept in order, and a value that is not an address is skipped"
    );
    assert!(
        graph.fact_view(&detail).unwrap().unwrap().refs.is_empty(),
        "a fact with no `ref` points at nothing"
    );
    assert!(
        graph
            .fact_view(&not_an_address)
            .unwrap()
            .unwrap()
            .refs
            .is_empty(),
        "a string that is not an address is not a reference — a writer's mistake          must not become a target"
    );

    // Following the pointer is the deterministic read, and a dangling one is a miss.
    assert!(graph
        .fact_in_scope(1, &detail, Viewer::DEPLOYMENT)
        .unwrap()
        .is_some());
    assert!(graph
        .fact_in_scope(1, &dangling(1, 999_999), Viewer::DEPLOYMENT)
        .unwrap()
        .is_none());
}

/// PLAN 4b: the three entrances read the write-time structure instead of asking a
/// question. Entity-anchored enters by identity, temporal by a fact's own clock,
/// causal by following ONE predicate — none of them needs an embedding, a landing,
/// or a graph algorithm on the read path.
#[test]
fn the_three_entrances_need_no_query() {
    let dir = tempfile::tempdir().unwrap();
    let mut graph = GraphStore::open(dir.path()).unwrap();
    let ingest = |graph: &mut GraphStore, json: String| -> EdgeKey {
        graph.ingest(1, &tuple(&json)).unwrap().key().clone()
    };

    let a_leads_b = ingest(
        &mut graph,
        r#"["a","thing",{},"LEADS_TO",{"since":10},"b","thing",{}]"#.into(),
    );
    let b_leads_c = ingest(
        &mut graph,
        r#"["b","thing",{},"LEADS_TO",{"since":20},"c","thing",{}]"#.into(),
    );
    let c_leads_a = ingest(
        &mut graph,
        r#"["c","thing",{},"LEADS_TO",{"since":30},"a","thing",{}]"#.into(),
    );
    ingest(
        &mut graph,
        r#"["a","thing",{},"PREFERS",{"since":5},"x","thing",{}]"#.into(),
    );

    let a = graph.entity_by_name(1, "a").expect("a exists").unwrap().0;

    // Entity-anchored: everything that touches `a` comes back, and it comes back
    // FIRST — the community's other facts, if any, follow it.
    let anchored = graph
        .anchored(1, a, Viewer::DEPLOYMENT)
        .expect("a is a node")
        .unwrap();
    assert_eq!(anchored.node_id, a);
    let touch_a: Vec<EdgeKey> = anchored
        .facts
        .iter()
        .filter(|f| f.src.id.entity_id() == Some(a) || f.dst.id.entity_id() == Some(a))
        .map(|f| f.key.clone())
        .collect();
    for key in [&a_leads_b, &c_leads_a] {
        assert!(
            touch_a.contains(key),
            "the anchor's own fact {} is shown",
            mem_core::graph::key_hex(key)
        );
    }
    assert!(
        anchored
            .facts
            .iter()
            .take(touch_a.len())
            .all(|f| f.src.id.entity_id() == Some(a) || f.dst.id.entity_id() == Some(a)),
        "the anchor's facts lead the answer"
    );
    assert!(
        graph
            .anchored(1, 999_999, Viewer::DEPLOYMENT)
            .unwrap()
            .is_none(),
        "no node, no anchored read"
    );

    // Temporal: `since` is the order — newest first, no search involved.
    let timeline = graph.timeline(1, 3, Viewer::DEPLOYMENT).unwrap();
    let sinces: Vec<u64> = timeline.iter().map(|f| f.edge.since).collect();
    assert_eq!(sinces, vec![30, 20, 10], "learned order, newest first");
    assert!(graph.timeline(1, 0, Viewer::DEPLOYMENT).unwrap().is_empty());

    // Causal: hop by hop over ONE predicate, cycle-safe and hop-bounded.
    let chain = graph
        .chain(1, a, "LEADS_TO", 5, Viewer::DEPLOYMENT)
        .unwrap();
    let depths: Vec<usize> = chain.iter().map(|hop| hop.depth).collect();
    assert_eq!(depths, vec![0, 1, 2], "a → b → c → a closes the loop");
    assert_eq!(chain[0].fact.key, a_leads_b);
    assert_eq!(chain[1].fact.key, b_leads_c);
    assert_eq!(chain[2].fact.key, c_leads_a);
    assert!(
        graph
            .chain(1, a, "LEADS_TO", 2, Viewer::DEPLOYMENT)
            .unwrap()
            .len()
            <= 2,
        "the hop bound is a bound"
    );
    assert!(
        graph
            .chain(1, a, "PREFERS", 3, Viewer::DEPLOYMENT)
            .unwrap()
            .len()
            == 1,
        "only the named predicate is followed"
    );
}

/// PLAN 4a: the scope rides the row because a face cannot be probed by something
/// the index does not carry. It is a copy — the endpoints stay the authority — so
/// the test pins both the copy and the fact that a functional rewrite (a new
/// head, withdraw plus write) carries it to the row that stands.
#[test]
fn the_scope_is_denormalized_onto_the_row_and_a_rewrite_keeps_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut graph = GraphStore::open(dir.path()).unwrap();
    let IngestOutcome::Linked { key } = graph
        .ingest(
            7,
            &tuple(
                r#"["deploy_target","thing",{},"RUNS",{"functional":true,"since":10},"box_a","thing",{}]"#,
            ),
        )
        .unwrap()
    else {
        panic!("first fact links");
    };
    assert_eq!(
        graph
            .fact_in_scope(7, &key, Viewer::DEPLOYMENT)
            .unwrap()
            .unwrap()
            .edge
            .scope,
        7
    );
    assert!(
        graph
            .fact_in_scope(8, &key, Viewer::DEPLOYMENT)
            .unwrap()
            .is_none(),
        "the copy agrees with the endpoints, which is what the face depends on"
    );

    let IngestOutcome::Rewritten { key: again } = graph
        .ingest(
            7,
            &tuple(
                r#"["deploy_target","thing",{},"RUNS",{"functional":true,"since":20},"box_b","thing",{}]"#,
            ),
        )
        .unwrap()
    else {
        panic!("a functional relation rewrites");
    };
    assert_ne!(again, key, "a different tail is a different head");
    let view = graph
        .fact_in_scope(7, &again, Viewer::DEPLOYMENT)
        .unwrap()
        .unwrap();
    assert_eq!(view.edge.scope, 7, "the copy rides the row that stands");
    assert_eq!(view.dst.name, "box_b", "the endpoints are the new ones");
    assert!(
        graph
            .fact_in_scope(7, &key, Viewer::DEPLOYMENT)
            .unwrap()
            .is_none(),
        "the incumbent's row went with its head"
    );
}

/// The time face is scope-blind, so the walk skips other scopes' keys instead of
/// trusting them — and the answer says so by never showing them.
#[test]
fn the_timeline_skips_other_scopes_on_a_scope_blind_face() {
    let dir = tempfile::tempdir().unwrap();
    let mut graph = GraphStore::open(dir.path()).unwrap();
    graph
        .ingest(
            1,
            &tuple(r#"["a","thing",{},"KNOWS",{"since":10},"b","thing",{}]"#),
        )
        .unwrap();
    graph
        .ingest(
            2,
            &tuple(r#"["x","thing",{},"KNOWS",{"since":99},"y","thing",{}]"#),
        )
        .unwrap();

    let timeline = graph.timeline(1, 10, Viewer::DEPLOYMENT).unwrap();
    assert_eq!(timeline.len(), 1, "only scope 1's fact");
    assert_eq!(timeline[0].edge.scope, 1);
}

/// A weight change rewrites the row — and the ranking face must follow it, not
/// keep the old entry beside the new one. The rewrite is okm's `incorporate`
/// naming the live head, so okm owes the retirement of the entries the old
/// payload wrote; if it kept them, this list would serve the same fact twice.
#[test]
fn a_rewrite_does_not_leave_the_fact_in_the_ranking_twice() {
    let dir = tempfile::tempdir().unwrap();
    let mut graph = GraphStore::open(dir.path()).unwrap();
    let mut key = link(
        &mut graph,
        r#"["x","thing",{},"KNOWS",{"functional":true,"since":10},"y","thing",{}]"#,
    );
    for _ in 0..3 {
        key = match graph
            .ingest(
                1,
                &tuple(r#"["x","thing",{},"KNOWS",{"functional":true,"since":20},"y","thing",{}]"#),
            )
            .unwrap()
        {
            // The first re-assertion is news (newer `since`) and rewrites; the
            // identical repeats after it are the assertion already standing.
            IngestOutcome::Rewritten { key } | IngestOutcome::Bumped { key } => key,
            other => panic!("a newer assertion adjudicates, got {other:?}"),
        };
    }

    let top = graph.top_by_weight(1, 10, Viewer::DEPLOYMENT).unwrap();
    let ids: Vec<EdgeKey> = top.iter().map(|fact| fact.key.clone()).collect();
    assert_eq!(ids, vec![key], "one fact, one entry: {ids:?}");
}

// ---- ADR-0014: the user node -------------------------------------------
//
// A person reaches the graph as a NODE of the identity collection (ns 42), not
// as an entity row: the `user` type token's value is the wire reference
// `member-{uuid}`, parsed into a ref, validated against the
// registered members, and never created on a miss.

#[test]
fn a_user_endpoint_is_a_node_of_the_identity_collection() {
    let dir = tempfile::tempdir().unwrap();
    let mut stores = mem_core::open_service(dir.path()).unwrap();
    stores
        .channels
        .put_member(m(1), "orbit", mem_core::channel::member_role::AGENT)
        .unwrap();
    let graph = &mut stores.graph;

    // The wire reference spells the member id as the uuid it is (ADR-0025 §4), so the literal is
    // built from the same helper the store formats with rather than typed by hand.
    let reference = format!("member-{}", m(1));
    let fact = tuple(&format!(
        r#"["{reference}","user",{{}},"PREFERS",{{}},"coffee","drink",{{}}]"#
    ));
    let key = match graph.ingest(1, &fact).unwrap() {
        IngestOutcome::Linked { key } => key,
        other => panic!("expected a link, got {other:?}"),
    };

    // The person is a NODE: the traversal from the member ref finds the fact,
    // and the fact resolves that endpoint through the identity row.
    let user = graph.user_ref(m(1));
    assert_eq!(graph.out_edges_of(&user).unwrap(), vec![key.clone()]);
    let view = graph.fact_view(&key).unwrap().unwrap();
    assert_eq!(
        view.src.name, "orbit",
        "the display name comes from the row"
    );
    assert_eq!(view.src.kind, "user");
    assert_eq!(view.src.id.user(), Some(m(1)));
    assert_eq!(
        view.src.id.entity_id(),
        None,
        "a person is not a corpus node"
    );

    // No entity row was created for the person: the identity layer is not
    // extracted knowledge, so the landing index never contains it.
    assert!(graph.entity_by_name(1, &reference).unwrap().is_none());
    assert!(graph
        .scope_entities(1)
        .unwrap()
        .iter()
        .all(|(_, row)| row.name != reference));

    // A rename touches the ROW and nothing else: same head, new name.
    stores
        .channels
        .put_member(m(1), "orbit2", mem_core::channel::member_role::AGENT)
        .unwrap();
    let renamed = graph.fact_view(&key).unwrap().unwrap();
    assert_eq!(renamed.src.name, "orbit2");
    assert_eq!(renamed.key, key);
}

#[test]
fn an_unregistered_user_reference_is_refused_and_creates_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut stores = mem_core::open_service(dir.path()).unwrap();
    let graph = &mut stores.graph;

    let ghost = tuple(
        r#"["member-00000000-0000-0000-0000-000000000009","user",{},"LIKES",{},"tea","drink",{}]"#,
    );
    assert!(matches!(
        graph.ingest(1, &ghost),
        Err(IngestError::Refused(_))
    ));

    // Nor is a malformed reference a name to fall back on.
    let malformed = tuple(r#"["orbit","user",{},"LIKES",{},"tea","drink",{}]"#);
    assert!(matches!(
        graph.ingest(1, &malformed),
        Err(IngestError::Refused(_))
    ));
    assert!(
        graph.scope_facts(1, Viewer::DEPLOYMENT).unwrap().is_empty(),
        "a refused fact lands nothing"
    );
}

/// The vector lives in its own table (ADR-0019): a prop merge rewrites the
/// entity row whole — the usage counters do it on every call — and the vector
/// must not be part of that payload. So the two tables stay in step, the merge
/// leaves the vector exactly as it was, and a reopened store still rebuilds
/// the retrieval table from ns 43.
#[test]
fn the_vector_lives_beside_the_row_and_outlives_a_prop_merge() {
    let Some(engine) = local_embedder() else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let mut graph = GraphStore::open(dir.path()).unwrap().with_embedder(engine);
    graph
        .ingest(
            1,
            &tuple(r#"["alpha","thing",{},"IS",{},"beta","thing",{}]"#),
        )
        .unwrap();
    let (node_id, _) = graph.entity_by_name(1, "alpha").unwrap().unwrap();
    let before = graph
        .node_vector(1, node_id)
        .unwrap()
        .expect("a node with an engine attached has a vector row");
    assert!(!before.is_empty());

    // A merge is the write a counter bump uses. It rewrites the entity row and
    // must not disturb the vector's own row.
    graph
        .ingest(
            1,
            &tuple(r#"["alpha","thing",{"note":"the first"},"IS",{},"beta","thing",{}]"#),
        )
        .unwrap();
    let after = graph
        .node_vector(1, node_id)
        .unwrap()
        .expect("the merge kept the vector");
    assert_eq!(after, before, "a prop merge does not rewrite the vector");

    // And the pair survives a reopen: the table is rebuilt from ns 43, not from
    // anything the process happened to hold.
    drop(graph);
    let mut graph = GraphStore::open(dir.path())
        .unwrap()
        .with_embedder(local_embedder().unwrap());
    assert_eq!(
        graph.node_vector(1, node_id).unwrap().as_ref(),
        Some(&before),
        "the vector was persisted in its own table"
    );
    let landed = graph.retrieve(1, "alpha", 5, Viewer::DEPLOYMENT).unwrap();
    assert_eq!(landed[0].name, "alpha", "and retrieval rebuilds from it");
}

/// Assertion identity (okm ADR-0041): the same head, kind and tail is ONE edge.
/// The second ingest answers `Bumped` with the edge that already stands, and the
/// graph holds one link — not two identical rows nothing can tell apart.
///
/// This is what makes a re-reading pass harmless: the review tail operation reads
/// overlapping spans by design, so before this every pass wrote its facts again.
#[test]
fn an_identical_assertion_lands_once() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut graph = GraphStore::open(dir.path()).unwrap();
    let fact = tuple(PIVOT);
    let key = link(&mut graph, PIVOT);
    assert_eq!(
        graph.ingest(1, &fact).unwrap(),
        IngestOutcome::Bumped { key: key.clone() },
        "the same triple is the same edge"
    );
    // One edge out of the subject: a second row would be a second head here.
    let (subject, _row) = graph.entity_by_name(1, "galaxy_repo").unwrap().unwrap();
    assert_eq!(
        graph.typed_out(1, subject, "PIVOTED_TO").unwrap(),
        vec![key],
        "one assertion, one edge"
    );
}

/// A merge removes the loser's row AND its vector, in the same batch as the edge move.
///
/// The vector is the half that used to be able to outlive: committed after the graph batch, a
/// crash between them left a name with no edges to it (invisible to the graph, still adopted by
/// the next write of that name) or a vector with no row. One commit leaves no such state to
/// observe — what this pins is that both halves are gone and the name is free again.
#[test]
fn a_merge_leaves_no_landing_on_the_name_it_removed() {
    let Some(engine) = local_embedder() else {
        return;
    };
    let dir = tempdir().unwrap();
    let mut graph = GraphStore::open(dir.path()).unwrap().with_embedder(engine);
    link(
        &mut graph,
        r#"["alice","person",{},"KNOWS",{},"bob","person",{}]"#,
    );
    link(
        &mut graph,
        r#"["carol","person",{},"KNOWS",{},"bob","person",{}]"#,
    );
    let (alice, _) = graph.entity_by_name(1, "alice").unwrap().unwrap();
    let (carol, _) = graph.entity_by_name(1, "carol").unwrap().unwrap();
    assert_eq!(
        graph.retrieve(1, "alice", 1, Viewer::DEPLOYMENT).unwrap()[0].node_id,
        alice,
        "the name lands before the merge"
    );

    graph.merge(1, alice, carol).unwrap();
    assert!(
        graph
            .retrieve(1, "alice", 5, Viewer::DEPLOYMENT)
            .unwrap()
            .iter()
            .all(|seed| seed.node_id != alice),
        "the removed name does not land any more — its vector is gone with its row"
    );

    // And the name is FREE: saying it again is a new identity, not the ghost of the folded one.
    link(
        &mut graph,
        r#"["alice","person",{},"KNOWS",{},"dave","person",{}]"#,
    );
    let (fresh, _) = graph.entity_by_name(1, "alice").unwrap().unwrap();
    assert_ne!(
        fresh, alice,
        "a merged-away name is a new identity when somebody says it again"
    );
}

/// A merge folds one entity into another: the edges move onto the survivor WITH
/// their payloads, an edge between the pair collapses, a duplicate dies, and the
/// loser's row goes — all of it in ONE batch (k10r's rows ride okm's replacement).
#[test]
fn a_merge_moves_edges_carries_payloads_and_drops_duplicates() {
    let dir = tempdir().unwrap();
    let mut graph = GraphStore::open(dir.path()).unwrap();
    // alice knows bob (payload: confidence 42) …
    link(
        &mut graph,
        r#"["alice","person",{},"KNOWS",{"confidence":42},"bob","person",{}]"#,
    );
    // … and so does carol, which makes alice's assertion a duplicate after the fold
    link(
        &mut graph,
        r#"["carol","person",{},"KNOWS",{},"bob","person",{}]"#,
    );
    // … alice knows carol, which becomes a self-loop
    link(
        &mut graph,
        r#"["alice","person",{},"KNOWS",{},"carol","person",{}]"#,
    );
    // … and alice works at acme, which is free on carol's side
    link(
        &mut graph,
        r#"["alice","person",{},"WORKS_AT",{"confidence":7},"acme","org",{}]"#,
    );
    let (alice, _) = graph.entity_by_name(1, "alice").unwrap().unwrap();
    let (carol, _) = graph.entity_by_name(1, "carol").unwrap().unwrap();

    let report = graph.merge(1, alice, carol).unwrap();
    assert_eq!(
        report,
        MergeReport {
            survivor: carol,
            repointed: 1,
            collapsed: 1,
            absorbed: 1
        },
        "one moved, one collapsed into a loop, one was already stated"
    );

    // The loser is gone: no row, no faces.
    assert!(
        graph.entity(1, alice).unwrap().is_none(),
        "the loser's entity row is deleted"
    );
    assert!(
        graph.out_edges(1, alice).unwrap().is_empty(),
        "and nothing points out of it any more"
    );

    // The survivor holds what moved, with the payload the edge carried.
    let facts = graph.out_facts(1, carol, Viewer::DEPLOYMENT).unwrap();
    let works_at = facts
        .iter()
        .find(|fact| fact.kind == "WORKS_AT")
        .expect("the moved fact is on the survivor");
    assert_eq!(
        works_at.edge.confidence, 7,
        "the payload rode along instead of landing as the type's default"
    );
    let knows = facts.iter().filter(|fact| fact.kind == "KNOWS").count();
    assert_eq!(knows, 1, "the duplicate did not become a second row");
    let incumbent = facts
        .iter()
        .find(|fact| fact.kind == "KNOWS")
        .expect("the incumbent row stands");
    assert_eq!(
        incumbent.edge.confidence, 255,
        "the incumbent's payload wins, not the moved duplicate's"
    );
    assert!(
        facts
            .iter()
            .all(|fact| fact.kind != "KNOWS" || fact.dst.id.entity_id() != Some(carol)),
        "the loop that the fold would have made is deleted, not kept"
    );
}

/// A split moves the edges the caller names onto a NEW entity: the source keeps
/// the rest, the payloads ride along, and nothing is recorded about the split.
#[test]
fn a_split_moves_the_named_edges_and_leaves_the_rest() {
    let dir = tempdir().unwrap();
    let mut graph = GraphStore::open(dir.path()).unwrap();
    // "postgres" is one node doing two jobs: a database and a company.
    let db_fact = link(
        &mut graph,
        r#"["postgres","technology",{},"IMPLEMENTS",{"confidence":9},"sql","standard",{}]"#,
    );
    link(
        &mut graph,
        r#"["postgres","technology",{},"ACQUIRED_BY",{},"microsoft","company",{}]"#,
    );
    let (source, _) = graph.entity_by_name(1, "postgres").unwrap().unwrap();

    let report = graph
        .split(
            1,
            source,
            "postgresql-company",
            "company",
            std::slice::from_ref(&db_fact),
        )
        .unwrap();
    assert_eq!(
        report,
        SplitReport {
            node: source,
            created: report.created,
            repointed: 1
        },
        "one edge changed hands"
    );

    // The new entity exists, carries the name, and owns the moved edge.
    let (created, row) = graph
        .entity_by_name(1, "postgresql-company")
        .unwrap()
        .expect("the split declared the new entity");
    assert_eq!(created, report.created, "and answers its own id");
    assert_eq!(row.kind.as_str(), Some("company"));
    let moved = graph.out_facts(1, created, Viewer::DEPLOYMENT).unwrap();
    assert_eq!(moved.len(), 1, "exactly the edge it was given");
    assert_eq!(moved[0].kind, "IMPLEMENTS");
    assert_eq!(
        moved[0].edge.confidence, 9,
        "the payload rode along (a delete-plus-declare would have reset it)"
    );

    // The source keeps what was not named — and no longer has the moved edge.
    let left = graph.out_facts(1, source, Viewer::DEPLOYMENT).unwrap();
    assert_eq!(left.len(), 1, "one edge stayed");
    assert_eq!(left[0].kind, "ACQUIRED_BY");

    // An edge that does not touch the source is a caller error, not a guess.
    let stray = graph.out_edges(1, created).unwrap();
    assert!(
        graph.split(1, source, "nope", "company", &stray).is_err(),
        "splitting an edge this entity does not touch is refused"
    );
}

/// An engine that counts its calls. The split between planning and writing exists only because the
/// forward pass is the expensive half and k10r's lock is the whole store — so the claim "the model
/// runs outside the write path" is asserted here by counting, not trusted.
struct CountingEngine {
    calls: std::sync::atomic::AtomicUsize,
}

impl mem_core::Embedder for CountingEngine {
    fn dims(&self) -> usize {
        3
    }

    fn embed(&self, text: &str) -> Result<Vec<f32>, mem_core::EmbedError> {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        // Deterministic and unit length (the index compares by cosine); these tests read the CALL
        // count, not the similarity.
        Ok(
            mem_core::l2_normalize(vec![text.len() as f32, 1.0, 0.0])
                .unwrap_or(vec![1.0, 0.0, 0.0]),
        )
    }
}

#[test]
fn the_embedding_happens_between_the_two_locked_phases() {
    use std::sync::atomic::Ordering;
    use std::sync::Arc;

    let engine = Arc::new(CountingEngine {
        calls: Default::default(),
    });
    let dir = tempdir().unwrap();
    let mut graph = GraphStore::open(dir.path())
        .unwrap()
        .with_embedder(engine.clone());
    let facts = vec![
        tuple(r#"["alpha","thing",{},"RELATES_TO",{},"beta","thing",{}]"#),
        tuple(r#"["gamma","thing",{},"RELATES_TO",{},"beta","thing",{}]"#),
    ];

    // The plan is a read: three new names, each TEXT once, and no forward pass.
    let plan = graph.missing_embeddings(1, &facts).unwrap();
    assert_eq!(plan.len(), 3, "one text per new name: {plan:?}");
    assert_eq!(
        engine.calls.load(Ordering::SeqCst),
        0,
        "the plan embedded nothing"
    );

    // The caller embeds with no lock held, then lands the batch — which embeds nothing.
    let mut prepared = std::collections::BTreeMap::new();
    for text in &plan {
        prepared.insert(text.clone(), engine.embed(text).unwrap());
    }
    for fact in &facts {
        graph.ingest_prepared(1, fact, &prepared).unwrap();
    }
    assert_eq!(
        engine.calls.load(Ordering::SeqCst),
        3,
        "the write path embedded nothing"
    );

    // A caller that planned nothing is still correct — it pays the model inline, once, for the
    // one name that is new (`beta` already exists).
    graph
        .ingest(
            1,
            &tuple(r#"["delta","thing",{},"RELATES_TO",{},"beta","thing",{}]"#),
        )
        .unwrap();
    assert_eq!(
        engine.calls.load(Ordering::SeqCst),
        4,
        "one inline fallback, for `delta` only"
    );

    // A vector of another model's width is not this store's contract: it is refused by falling
    // back to the engine, not stored as a row no query could compare against.
    let mut wrong = std::collections::BTreeMap::new();
    wrong.insert("epsilon".to_string(), vec![0.0, 1.0]);
    graph
        .ingest_prepared(
            1,
            &tuple(r#"["epsilon","thing",{},"RELATES_TO",{},"beta","thing",{}]"#),
            &wrong,
        )
        .unwrap();
    assert_eq!(
        engine.calls.load(Ordering::SeqCst),
        5,
        "a wrong-width vector is re-embedded, never taken"
    );
}
