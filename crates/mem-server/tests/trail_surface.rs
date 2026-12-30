//! `GET /graph/{scope}/trail` (ADR-0031 §5, PLAN 6e): the operation trail —
//! the scope's channel-log records, each fact's assertion, and the accesses the
//! rings remember — merged along time. Analysis class, read-only; not an as-of
//! belief read.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unwrap_in_result,
    clippy::panic_in_result_fn
)]

use serde_json::json;
use std::net::SocketAddr;
use tempfile::TempDir;

/// 2026-01-01T00:00:00Z in ms: the ring's own epoch ([`mem_core`] RECENT_BASE
/// in seconds), so a test clock above it lands in the ring like a real one.
const T0: u64 = 1_767_225_600_000;

async fn spawn_server() -> (String, TempDir) {
    let dir = TempDir::new().unwrap();
    let app = mem_server::open(dir.path().to_path_buf()).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr: SocketAddr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{addr}"), dir)
}

async fn open_channel(client: &reqwest::Client, base: &str, channel: u64, scope: Option<u64>) {
    let mut body = json!({
        "app_id": "00000000-0000-0000-0000-000000000009",
        "scene": "private",
        "created_ms": T0,
    });
    if let Some(scope) = scope {
        body["scope"] = json!(scope);
    }
    let opened = client
        .post(format!("{base}/channels/{channel}"))
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(opened.status(), reqwest::StatusCode::NO_CONTENT);
}

/// A record at `ts_ms`, opening a turn (no `turn_id`): the store mints it.
async fn say(client: &reqwest::Client, base: &str, channel: u64, ts_ms: u64, content: &str) {
    let said = client
        .post(format!("{base}/channels/{channel}/messages"))
        .json(&json!({
            "ts_ms": ts_ms,
            "sub": 0u16,
            "role": mem_core::channel::role::USER,
            "kind": 0u8,
            "content": content,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(said.status(), reqwest::StatusCode::OK);
}

#[tokio::test]
async fn the_trail_merges_records_assertions_and_accesses_along_time() {
    let (base, _dir) = spawn_server().await;
    let client = reqwest::Client::new();

    open_channel(&client, &base, 7, Some(1)).await;
    say(&client, &base, 7, T0 + 1000, "what about coffee?").await;

    // A fact asserted at T0+2000 (its `since` is the assertion's time)...
    let ingested: serde_json::Value = client
        .post(format!("{base}/memories/1"))
        .json(&json!([[
            "user",
            "person",
            {},
            "PREFERS",
            { "since": T0 + 2000 },
            "iced_americano",
            "coffee",
            {}
        ]]))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let key = ingested[0]["key"].as_str().unwrap().to_string();

    // ...then two human touches: a stay (read) at T0+3000, a cite (consult) at
    // T0+5000 — the ring remembers the seconds.
    for (ts, gesture) in [(T0 + 3000, "stay"), (T0 + 5000, "cite")] {
        let touched = client
            .post(format!("{base}/memories/1/edges/{key}/touch"))
            .json(&json!({ "ts_ms": ts, "gesture": gesture }))
            .send()
            .await
            .unwrap();
        assert_eq!(touched.status(), reqwest::StatusCode::OK);
    }

    let trail: Vec<serde_json::Value> = client
        .get(format!("{base}/graph/1/trail"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let shapes: Vec<(&str, u64)> = trail
        .iter()
        .map(|e| (e["shape"].as_str().unwrap(), e["at"].as_u64().unwrap()))
        .collect();
    assert_eq!(
        shapes,
        vec![
            ("record", T0 + 1000),
            ("assert", T0 + 2000),
            // The assertion is a write, and a write pushes its time into the
            // ring: the ring keeps every touch's time and no kind, so the
            // assertion millisecond holds an access too.
            ("access", T0 + 2000),
            ("access", T0 + 3000),
            ("access", T0 + 5000),
        ],
        "one stream, time ascending: {trail:?}"
    );
    // The record keeps its channel, its speaker and what was said.
    assert_eq!(trail[0]["channel"], 7);
    assert_eq!(trail[0]["role"], "user");
    assert_eq!(trail[0]["content"], "what about coffee?");
    assert_eq!(
        trail[0]["sender_name"], "master",
        "the seeded default member is labelled by its display name: {:?}",
        trail[0]["sender_name"]
    );
    // The assertion carries the fact as it stands — counters included (totals,
    // not a diary).
    assert_eq!(trail[1]["fact"]["key"], key.as_str());
    assert_eq!(trail[1]["fact"]["kind"], "PREFERS");
    assert_eq!(trail[1]["fact"]["since"], T0 + 2000);
    assert_eq!(trail[1]["fact"]["read_count"], 1);
    assert_eq!(trail[1]["fact"]["tool_count"], 1);
    assert_eq!(trail[1]["fact"]["write_count"], 1);
    // An access names the edge and its predicate — the ring kept no kind.
    assert_eq!(trail[2]["edge"], key.as_str());
    assert_eq!(trail[2]["kind"], "PREFERS");

    // Window: `since` inclusive, `until` exclusive.
    let window: Vec<serde_json::Value> = client
        .get(format!(
            "{base}/graph/1/trail?since={}&until={}",
            T0 + 2000,
            T0 + 5000
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let ats: Vec<u64> = window.iter().map(|e| e["at"].as_u64().unwrap()).collect();
    assert_eq!(ats, vec![T0 + 2000, T0 + 2000, T0 + 3000], "{window:?}");
    assert_eq!(
        window[0]["shape"], "assert",
        "at one millisecond the assertion sorts before the access it caused: {window:?}"
    );

    // More events than `k`: the window's NEWEST k, still in time order.
    let newest: Vec<serde_json::Value> = client
        .get(format!("{base}/graph/1/trail?k=2"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let ats: Vec<u64> = newest.iter().map(|e| e["at"].as_u64().unwrap()).collect();
    assert_eq!(ats, vec![T0 + 3000, T0 + 5000], "{newest:?}");
}

/// The channel row names the corpus: another scope's records never enter this
/// scope's trail, and a row that names no corpus (`0`) belongs to no trail.
#[tokio::test]
async fn another_scopes_records_stay_out_of_the_trail() {
    let (base, _dir) = spawn_server().await;
    let client = reqwest::Client::new();

    open_channel(&client, &base, 7, Some(1)).await;
    open_channel(&client, &base, 8, Some(2)).await;
    open_channel(&client, &base, 9, Some(0)).await;
    say(&client, &base, 7, T0 + 1000, "scope one").await;
    say(&client, &base, 8, T0 + 1000, "scope two").await;
    say(&client, &base, 9, T0 + 1000, "no corpus").await;

    let one: Vec<serde_json::Value> = client
        .get(format!("{base}/graph/1/trail"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(one.len(), 1, "{one:?}");
    assert_eq!(one[0]["channel"], 7);
    assert_eq!(one[0]["content"], "scope one");

    let two: Vec<serde_json::Value> = client
        .get(format!("{base}/graph/2/trail"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(two.len(), 1, "{two:?}");
    assert_eq!(two[0]["channel"], 8);

    let none: Vec<serde_json::Value> = client
        .get(format!("{base}/graph/3/trail"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        none.is_empty(),
        "no scope-3 channel, no scope-3 facts: {none:?}"
    );
}
