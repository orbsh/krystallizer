//! The table registry: one declaration per table, one identity ns per table, and
//! every catalogued table reachable through the store that owns it.
//!
//! The catalog used to be a hand-written list beside the tables, and the two
//! drifted twice: `channels`/`memberships` were missing from the lake, and later
//! the graph's side tables (`node_vectors`, `task_sheets`, `runs`) were missing
//! from both the lake and the restore. A missing table is silent by nature, so
//! the rule is asserted here rather than trusted.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unwrap_in_result,
    clippy::panic_in_result_fn
)]

use std::collections::HashMap;

use okm_core::Document;

#[test]
fn the_catalog_lists_every_table_once_with_one_identity_per_ns() {
    let mut by_ns: HashMap<u16, &str> = HashMap::new();
    let mut by_name: HashMap<&str, u16> = HashMap::new();
    for (name, ns) in mem_core::export::catalog() {
        // One ns, one row (okm's rule): two tables at one identity would be
        // refused by the store at attach, and the second one's rows would be
        // unaddressable in between.
        if let Some(other) = by_ns.insert(ns, name) {
            panic!("ns {ns} is declared by both `{other}` and `{name}`");
        }
        if let Some(other) = by_name.insert(name, ns) {
            panic!("`{name}` is declared twice (ns {other} and {ns})");
        }
    }
}

#[test]
fn a_declared_ns_is_an_identity_not_a_layout_address() {
    // The address carries the layout generation in its high bit (okm ADR-0075);
    // the catalog speaks identities. `MemberRow` is the case that exposed it: its
    // layout version is odd, so its prefix is stamped while `EntityRow`'s is not.
    assert_eq!(
        mem_core::export::ns(mem_core::MemberRow::NS_PREFIX),
        mem_core::MEMBER_NS
    );
    assert_eq!(
        mem_core::export::ns(mem_core::EntityRow::NS_PREFIX),
        mem_core::ENTITY_NS
    );
}

#[test]
fn every_catalogued_table_is_exported_checked_and_published() {
    let dir = tempfile::tempdir().unwrap();
    let mut stores = mem_core::open_service(dir.path()).unwrap();
    let published = mem_core::export::lake_table_names();
    for (name, ns) in mem_core::export::catalog() {
        let exported = stores.channels.export(name).is_some()
            || stores.log.export(name).is_some()
            || stores.graph.export(name).is_some();
        assert!(exported, "no store renders the catalogued table `{name}`");

        let checked = stores.channels.ns_is_empty(name, ns).is_some()
            || stores.log.ns_is_empty(name, ns).is_some()
            || stores.graph.ns_is_empty(name, ns).is_some();
        assert!(
            checked,
            "no store can check the namespace of `{name}` before a restore"
        );

        let published_here = if name == <mem_core::Facts as okm_core::Document>::TABLE_NAME {
            // The edge set is published as one table per endpoint pair.
            mem_core::export::EDGE_PAIRS
                .iter()
                .all(|(src, dst)| published.contains(&mem_core::export::edge_table_name(src, dst)))
        } else {
            published.iter().any(|table| table == name)
        };
        assert!(
            published_here,
            "`{name}` is in the catalog and the lake does not publish it; published: {published:?}"
        );
    }
}
