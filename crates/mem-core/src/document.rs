//! One point read of the merged document: okm's `Collection::fetch` returns
//! declared and dynamic names together, so the crate adapts that one dictionary
//! into its canonical sorted props bag.
//!
//! The answer is a [`BTreeMap`], not okm's [`Dict`]: the props bag is a map of
//! NAMES, and the crate's places that walk it — the embedding text, the renders
//! — want one canonical order rather than the order a document happened to be
//! assembled in. `Dict` is insertion-ordered by design (okm's own contract), so
//! the sorted type is the honest one here and the conversion happens at the okm
//! door, where the map type is not a choice.

use std::collections::BTreeMap;

use okm_core::engine::storage::VirtualStorage;
use okm_core::model::index::Document;
use okm_core::model::key::KeyEncode;
use okm_core::okm_value::{Dict, Variant};
use okm_core::Collection;

/// The props bag as okm's document map: what a `put` of open names takes.
pub(crate) fn dict(props: &BTreeMap<String, Variant>) -> Dict {
    props
        .iter()
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

/// The document at `key`, declared and dynamic halves already merged.
/// `None` is a key that holds no entry.
pub(crate) fn at<S, K, R>(
    col: &Collection<S, K, R>,
    key: &K,
) -> okm_core::error::Result<Option<BTreeMap<String, Variant>>>
where
    S: VirtualStorage,
    K: KeyEncode,
    R: Document<Key = K>,
{
    Ok(col
        .fetch(key)?
        .map(|document| document.into_iter().collect::<BTreeMap<String, Variant>>()))
}
