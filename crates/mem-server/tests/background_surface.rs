//! ADR-0031 §6 / PLAN 6a: the utterance-keyed background on the session read.
//!
//! The session read takes the user's utterance (`?q=`) and k10r asks the graph
//! once with those words — one recall (landing → the landed community →
//! rendered text, budget-capped, possibly empty) rides back as the
//! `background` answer, in the same representation the recall door answers.
//! Without an utterance there is no block; an answer that shows nothing is no
//! block either (an empty heading teaches a model nothing).
//!
//! A deterministic stand-in for the embedding model makes the landing runnable
//! without the model artifact: the query lands on the node whose word it names,
//! and on nothing for anything else.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unwrap_in_result,
    clippy::panic_in_result_fn
)]

use serde_json::json;
use std::net::SocketAddr;
use std::sync::Arc;
use tempfile::TempDir;

struct KeywordEmbedder;

impl mem_core::Embedder for KeywordEmbedder {
    fn dims(&self) -> usize {
        3
    }

    fn embed(&self, text: &str) -> Result<Vec<f32>, mem_core::EmbedError> {
        let lowered = text.to_ascii_lowercase();
        Ok(if lowered.contains("alpha") {
            vec![1.0, 0.0, 0.0]
        } else if lowered.contains("beta") {
            vec![0.0, 1.0, 0.0]
        } else {
            vec![0.0, 0.0, 1.0]
        })
    }
}

async fn spawn_server() -> (String, TempDir) {
    let dir = TempDir::new().unwrap();
    let engine: Option<Arc<dyn mem_core::Embedder>> = Some(Arc::new(KeywordEmbedder));
    let app = mem_server::open_with(dir.path().to_path_buf(), engine).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr: SocketAddr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{addr}"), dir)
}

const MEMBER: &str = "00000000-0000-0000-0000-000000000001";

/// One fact in scope 1, answered by its head hex so the clock test can read it
/// back.
async fn ingest_alpha(client: &reqwest::Client, base: &str) -> String {
    let answers: Vec<serde_json::Value> = client
        .post(format!("{base}/memories/1"))
        .json(&json!([[
            "alpha",
            "thing",
            {},
            "IS",
            {},
            "beta",
            "thing",
            {}
        ]]))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    answers[0]["key"].as_str().unwrap().to_string()
}

async fn session(
    client: &reqwest::Client,
    base: &str,
    query: &[(&str, &str)],
) -> serde_json::Value {
    let mut url =
        reqwest::Url::parse(&format!("{base}/channels/7/members/{MEMBER}/session")).unwrap();
    {
        let mut pairs = url.query_pairs_mut();
        for (key, value) in query {
            pairs.append_pair(key, value);
        }
    }
    client.get(url).send().await.unwrap().json().await.unwrap()
}

/// Without an utterance the read is the projection alone: no background block.
#[tokio::test]
async fn the_read_without_an_utterance_carries_no_background() {
    let (base, _dir) = spawn_server().await;
    let client = reqwest::Client::new();
    ingest_alpha(&client, &base).await;

    let body = session(&client, &base, &[]).await;
    assert_eq!(
        body["background"],
        serde_json::Value::Null,
        "no utterance, no block: {body}"
    );
}

/// The utterance is the query: one recall answer rides back as the background,
/// rendered text under a text format (the same representation the recall door
/// answers), and the head is untouched by the query.
#[tokio::test]
async fn the_utterance_asks_the_graph_and_the_answer_rides_as_background() {
    let (base, _dir) = spawn_server().await;
    let client = reqwest::Client::new();
    ingest_alpha(&client, &base).await;

    let body = session(&client, &base, &[("q", "tell me about alpha")]).await;
    let background = &body["background"];
    assert_eq!(background["format"], "plaintext");
    assert!(
        background["shown"].as_u64().unwrap() >= 1,
        "the query landed and showed its fact: {background}"
    );
    let text = background["text"]
        .as_str()
        .expect("a text format rides the rendered answer");
    assert!(
        text.contains("alpha") && text.contains("-[IS]->"),
        "the background is the rendered landed community: {text}"
    );
    assert!(
        background.get("facts").is_none() && background.get("seeds").is_none(),
        "a text answer carries the text, not the data: {background}"
    );
    assert_eq!(body["head"], "", "the query did not touch the head");
}

/// Nothing lands: the legal empty answer (ADR-0003) is no block — an empty
/// heading teaches a model nothing.
#[tokio::test]
async fn an_utterance_that_lands_nothing_is_no_block() {
    let (base, _dir) = spawn_server().await;
    let client = reqwest::Client::new();
    ingest_alpha(&client, &base).await;

    let body = session(&client, &base, &[("q", "unrelated weather")]).await;
    assert_eq!(
        body["background"],
        serde_json::Value::Null,
        "nothing landed, so nothing is injected: {body}"
    );
}

/// `format=struct` is the SAME answer as data: the background carries the
/// facts and no text, exactly as the recall door answers its structured form.
#[tokio::test]
async fn the_structured_background_carries_facts_not_text() {
    let (base, _dir) = spawn_server().await;
    let client = reqwest::Client::new();
    ingest_alpha(&client, &base).await;

    let body = session(
        &client,
        &base,
        &[("q", "tell me about alpha"), ("format", "struct")],
    )
    .await;
    let background = &body["background"];
    assert_eq!(background["format"], "struct");
    assert!(
        background.get("text").is_none(),
        "a data answer carries no text: {background}"
    );
    let facts = background["facts"].as_array().unwrap();
    assert!(
        !facts.is_empty(),
        "the landed community's facts: {background}"
    );
    assert!(
        facts.iter().any(|fact| fact["kind"] == "IS"),
        "the fact rides the structured answer: {facts:?}"
    );
}

/// The read's caller clock counts the background recall's shown facts as
/// reads — the same discipline as the recall door (ADR-0005): a read nobody
/// stamped is not a read.
#[tokio::test]
async fn the_reads_clock_counts_the_background_recall() {
    let (base, _dir) = spawn_server().await;
    let client = reqwest::Client::new();
    let key = ingest_alpha(&client, &base).await;

    let body = session(
        &client,
        &base,
        &[("q", "tell me about alpha"), ("ts_ms", "5000")],
    )
    .await;
    assert!(
        body["background"]["shown"].as_u64().unwrap() >= 1,
        "the stamped read served the fact: {body}"
    );

    let fact: serde_json::Value = client
        .get(format!("{base}/graph/1/facts/{key}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(fact["read_count"], 1, "one served read: {fact}");
    assert_eq!(fact["last_read"], 5000, "the caller's clock: {fact}");
}

/// PLAN 6b: the block's carrier is a log row — role `SYSTEM`, kind
/// `BACKGROUND`, written by the turn's opener as the turn's first row, ahead of
/// the utterance. The next read's increment reproduces it in key order,
/// byte-for-byte, so the rebuilt prompt shares the prefix the first one had;
/// the merged conversation rendering (`messages`) leaves the system block out.
#[tokio::test]
async fn the_next_read_reproduces_the_background_byte_for_byte() {
    let (base, _dir) = spawn_server().await;
    let client = reqwest::Client::new();
    ingest_alpha(&client, &base).await;

    let first = session(&client, &base, &[("q", "tell me about alpha")]).await;
    let block = first["background"]["text"]
        .as_str()
        .expect("the utterance landed a background")
        .to_string();

    // The turn opens WITH its background prelude (the store mints the turn);
    // the utterance follows under the same turn id.
    let opened: serde_json::Value = client
        .post(format!("{base}/channels/7/messages"))
        .json(&json!({
            "ts_ms": 1000u64,
            "sub": 0u16,
            "role": mem_core::channel::role::SYSTEM,
            "kind": mem_core::channel::kind::BACKGROUND,
            "content": block.clone(),
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let turn = opened["turn_id"].as_u64().unwrap();
    for (ts, sub, role, content) in [
        (
            1000u64,
            1u16,
            mem_core::channel::role::USER,
            "tell me about alpha",
        ),
        (
            1001u64,
            0u16,
            mem_core::channel::role::ASSISTANT,
            "alpha is IS beta",
        ),
    ] {
        client
            .post(format!("{base}/channels/7/messages"))
            .json(&json!({
                "turn_id": turn,
                "ts_ms": ts,
                "sub": sub,
                "role": role,
                "kind": mem_core::channel::kind::TEXT,
                "content": content,
            }))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
    }
    let closed = client
        .post(format!("{base}/channels/7/turns/{turn}/close"))
        .json(&json!({
            "ts_ms": 1002u64,
            "sub": 0u16,
            "role": mem_core::channel::role::ASSISTANT,
            "content": "",
            "keep": [
                { "ts_ms": 1000, "sub": 0 },
                { "ts_ms": 1000, "sub": 1 },
                { "ts_ms": 1001, "sub": 0 }
            ],
        }))
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(closed, reqwest::StatusCode::NO_CONTENT);

    // The next read (no utterance) rebuilds the conversation from the log: the
    // block is there first, with the same bytes.
    let second = session(&client, &base, &[]).await;
    let increment = second["increment"].as_array().unwrap();
    assert_eq!(increment.len(), 3, "{second}");
    assert_eq!(increment[0]["role"], "system");
    assert_eq!(
        increment[0]["kind"],
        mem_core::channel::kind::BACKGROUND,
        "the prelude keeps its kind: {second}"
    );
    assert_eq!(
        increment[0]["content"].as_str().unwrap(),
        block,
        "byte-for-byte on the next read"
    );
    assert_eq!(increment[1]["role"], "user");
    assert_eq!(increment[1]["content"], "tell me about alpha");

    // The merged conversation rendering is the spoken rows only.
    let messages = second["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2, "{second}");
    assert_eq!(messages[0]["role"], "user");
}
