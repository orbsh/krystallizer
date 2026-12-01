//! Integration tests for the HTTP surface: a real axum server on an
//! OS-picked port against a real Fjall keyspace, driven by reqwest.
//! Covers the three endpoints' round trips and the projection's
//! checkpoint/increment semantics over the wire (not just at the
//! store level — mem-core's own tests cover that).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unwrap_in_result,
    clippy::panic_in_result_fn
)]

use mem_core::channel::role;
use mem_server::{AppendCheckpoint, AppendMessage, MessageKeyDto};
use serde_json::json;
use std::net::SocketAddr;
use tempfile::TempDir;

/// Boot the router on 127.0.0.1:0, return its base URL; the keyspace
/// lives in a temp dir dropped at test end. The compression numbers are
/// k10r's defaults, which are far above these fixtures — a case that needs
/// a verdict boots through `spawn_server_with` instead.
async fn spawn_server() -> (String, TempDir) {
    spawn_server_with(mem_core::CompressionParams::default()).await
}

/// `spawn_server` with the compression policy stated.
async fn spawn_server_with(params: mem_core::CompressionParams) -> (String, TempDir) {
    let dir = TempDir::new().unwrap();
    let app = mem_server::open_with_compression(dir.path().to_path_buf(), None, params).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr: SocketAddr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{addr}"), dir)
}

/// One append round trip: the returned key echoes the request's clock
/// fields plus the path's channel id — the caller's delta record is
/// the key, so it must be reconstructible exactly.
#[tokio::test]
async fn append_returns_full_key() {
    let (base, _dir) = spawn_server().await;
    let client = reqwest::Client::new();

    let key = post_finished(&client, &base, 7, 1000, 1, role::USER, 0, "hello").await;
    assert_eq!(
        key,
        MessageKeyDto {
            channel_id: 7,
            turn_id: 1,
            ts_ms: 1000,
            sub: 1
        },
        "the key must echo channel/turn/ts/sub verbatim"
    );
}

/// The full Phase 0 flow over HTTP: append user + assistant, read the
/// projection back; then advance the checkpoint and confirm the
/// increment shrinks to strictly-after coverage.
#[tokio::test]
async fn append_fetch_checkpoint_flow() {
    let (base, _dir) = spawn_server().await;
    let client = reqwest::Client::new();

    // user at ts 1000, assistant reply at ts 1001 (same sub — ts is the
    // order authority; sub only breaks ties within one ms).
    for (ts, r, text) in [
        (1000u64, role::USER, "hi"),
        (1001, role::ASSISTANT, "hello"),
    ] {
        post_finished(&client, &base, 7, ts, 1, r, 0, text).await;
    }

    // Fresh channel: projection == the full log (no checkpoint yet).
    let session: serde_json::Value = client
        .get(format!(
            "{base}/channels/7/members/00000000-0000-0000-0000-000000000001/session"
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(session["coverage_ts"], 0);
    assert_eq!(session["summary"], serde_json::Value::Null);
    assert_eq!(session["increment"].as_array().unwrap().len(), 2);
    // Key order == time order (BE layout), no server-side sort.
    assert_eq!(session["increment"][0]["key"]["ts_ms"], 1000);
    assert_eq!(session["increment"][1]["key"]["ts_ms"], 1001);
    assert_eq!(session["increment"][0]["content"], "hi");
    assert_eq!(session["increment"][1]["role"], "assistant");
    assert_eq!(
        session["head"], "",
        "no facts in the scope yet: an empty head, never an error"
    );
    assert_eq!(
        session["format"], "plaintext",
        "the default representation is echoed"
    );

    // A checkpoint with nothing behind it is refused: the coverage point comes
    // from the verdict k10r served, so a bare summary is the caller's bug.
    let status = client
        .post(format!(
            "{base}/channels/7/members/00000000-0000-0000-0000-000000000001/checkpoint"
        ))
        .json(&AppendCheckpoint {
            summary: "greeting done".into(),
            suggested_turn: None,
            suggested_ts: None,
            suggested_sub: None,
        })
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(
        status,
        reqwest::StatusCode::BAD_REQUEST,
        "no verdict was served, so there is no coverage point to land on"
    );
    let unchanged: serde_json::Value = client
        .get(format!(
            "{base}/channels/7/members/00000000-0000-0000-0000-000000000001/session"
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(unchanged["coverage_ts"], 0);
    assert_eq!(unchanged["increment"].as_array().unwrap().len(), 2);
}

/// Channels are prefix-isolated: entries on one channel never appear
/// in another's projection (the scan is channel-prefixed).
#[tokio::test]
async fn channels_are_isolated() {
    let (base, _dir) = spawn_server().await;
    let client = reqwest::Client::new();

    for ch in [1u64, 2] {
        let text = format!("ch{ch}");
        post_finished(&client, &base, ch, 500, 0, role::USER, 0, &text).await;
    }
    for ch in [1u64, 2] {
        let session: serde_json::Value = client
            .get(format!(
                "{base}/channels/{ch}/members/00000000-0000-0000-0000-000000000001/session"
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let inc = session["increment"].as_array().unwrap();
        assert_eq!(inc.len(), 1, "channel {ch} sees only its own entry");
        assert_eq!(inc[0]["content"], format!("ch{ch}"));
    }
}

/// Members are key-isolated too: a verdict and the summary that lands on it
/// belong to ONE member, so member 2's projection is untouched by member 1's
/// compression (ADR-0008 §2). The policy is dialled down so the read serves
/// a verdict for member 1 alone.
#[tokio::test]
async fn member_checkpoints_are_independent() {
    let (base, _dir) = spawn_server_with(mem_core::CompressionParams {
        context_bytes: 1,
        budget_percent: 50,
        cache_ttl_ms: u64::MAX,
        floor_bytes: 1,
    })
    .await;
    let client = reqwest::Client::new();

    post_finished(&client, &base, 9, 10, 0, role::USER, 0, "m").await;

    // Member 1 reads (the verdict is theirs), then lands the summary.
    let read: serde_json::Value = client
        .get(format!(
            "{base}/channels/9/members/00000000-0000-0000-0000-000000000001/session"
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    // The verdict asks for BOTH operations (ADR-0017 §4): the compression that
    // covers the span, and the review that reads it from the cut a model saw the
    // conversation break at.
    assert_eq!(
        read["tails"].as_array().map(|tails| tails
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect::<Vec<_>>()),
        Some(vec!["compress", "review"]),
        "member 1 has a verdict"
    );
    let status = client
        .post(format!(
            "{base}/channels/9/members/00000000-0000-0000-0000-000000000001/checkpoint"
        ))
        .json(&AppendCheckpoint {
            summary: "m1".into(),
            suggested_turn: None,
            suggested_ts: None,
            suggested_sub: None,
        })
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(status, reqwest::StatusCode::NO_CONTENT);

    let s1: serde_json::Value = client
        .get(format!(
            "{base}/channels/9/members/00000000-0000-0000-0000-000000000001/session"
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(s1["coverage_ts"], 10);

    // The checkpoint is the CHANNEL's (ADR-0008 §2: one voice per channel),
    // so member 2 sees the same coverage and summary — what stays per member is
    // the read cursor, not the compression.
    let s2: serde_json::Value = client
        .get(format!(
            "{base}/channels/9/members/00000000-0000-0000-0000-000000000002/session"
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(s2["coverage_ts"], 10, "the node belongs to the channel");
    assert_eq!(s2["summary"], "m1");
    assert_eq!(s2["increment"].as_array().unwrap().len(), 0);
}

/// Phase 2.5 over the wire: the projection carries the HEAD block (the
/// user node's incident facts, weight-descending) ahead of the checkpoint
/// and the increment, and the increment's role arrives as the LLM role
/// name rather than the stored code.
///
/// The head is RENDERED by k10r in the requested format (ADR-0010 §5): the
/// default is the line form, and `format=struct` hands the same answer back
/// as data for a consumer that assembles it itself.
///
/// A member's facts hang on the node named `member-{uuid}` — one node per person, whatever
/// channel the fact was written on.
/// (ADR-0009 §1), so a fact written on channel 7's member 1 node is exactly
/// what that channel's head must show.
#[tokio::test]
async fn session_carries_the_head_block_and_named_roles() {
    let (base, _dir) = spawn_server().await;
    let client = reqwest::Client::new();

    let status = client
        .post(format!("{base}/memories/1"))
        .json(&json!([[
            "member-00000000-0000-0000-0000-000000000001",
            "person",
            {},
            "PREFERS",
            {},
            "简洁",
            "style",
            {}
        ]]))
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(status, reqwest::StatusCode::OK);

    post_finished(&client, &base, 7, 1000, 0, role::USER, 0, "hi").await;

    let session: serde_json::Value = client
        .get(format!(
            "{base}/channels/7/members/00000000-0000-0000-0000-000000000001/session"
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    let head = session["head"]
        .as_str()
        .expect("the head is rendered text, not data");
    assert!(
        head.contains("member-00000000-0000-0000-0000-000000000001 (person) -[PREFERS]-> 简洁"),
        "the head renders the member node's fact: {head}"
    );
    assert!(head.contains("w="), "the line carries its counters: {head}");

    assert_eq!(session["increment"][0]["role"], "user");
    assert_eq!(session["increment"][0]["kind"], 0);
    assert_eq!(session["increment"][0]["content"], "hi");
    assert_eq!(
        session["increment"][0]["key"]["channel_id"], 7,
        "the key still rides every entry (a delta record is written from it)"
    );

    // `struct` is the SAME answer as data: the head becomes the fact array,
    // and the increment stays structural either way.
    let structured: serde_json::Value = client
        .get(format!(
            "{base}/channels/7/members/00000000-0000-0000-0000-000000000001/session?format=struct"
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(structured["format"], "struct");
    let facts = structured["head"].as_array().unwrap();
    assert_eq!(facts.len(), 1, "the user node's one fact");
    assert_eq!(facts[0]["kind"], "PREFERS");
    assert_eq!(
        facts[0]["src"]["name"],
        "member-00000000-0000-0000-0000-000000000001"
    );
    assert_eq!(facts[0]["dst"]["name"], "简洁");
    assert_eq!(facts[0]["src"]["node_id"], 1, "the default user node");

    // An unknown representation is the caller's bug, never a silent fallback
    // to another one.
    let bad = client
        .get(format!(
            "{base}/channels/7/members/00000000-0000-0000-0000-000000000001/session?format=json"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status(), reqwest::StatusCode::BAD_REQUEST);
    let body: serde_json::Value = bad.json().await.unwrap();
    assert!(
        body["error"]
            .as_str()
            .unwrap()
            .contains("unknown format `json`"),
        "{body}"
    );
}

/// The two views over the wire (ADR-0009 §4): the session answers TURNS (a user
/// burst merged, every line attributed), while `GET /channels/{c}/messages` gives
/// people the raw log — same rows, no merging, no checkpoint.
#[tokio::test]
async fn the_session_gives_turns_and_the_channel_gives_rows() {
    let (base, _dir) = spawn_server().await;
    let client = reqwest::Client::new();
    for (ts, role_code, text) in [
        (1_000u64, role::USER, "在吗"),
        (1_050, role::USER, "问个事"),
        (1_100, role::ASSISTANT, "在，你说"),
    ] {
        post_finished(&client, &base, 7, ts, 0, role_code, 0, text).await;
    }

    let session: serde_json::Value = client
        .get(format!(
            "{base}/channels/7/members/00000000-0000-0000-0000-000000000001/session"
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let turns = session["messages"].as_array().unwrap();
    assert_eq!(turns.len(), 2, "two user lines merged into one turn");
    assert_eq!(turns[0]["role"], "user");
    // The attribution prints the member id, and the member id is the user uuid (ADR-0025 §4).
    assert_eq!(
        turns[0]["text"],
        "[master(id=00000000-0000-0000-0000-000000000001)] 在吗\n[master(id=00000000-0000-0000-0000-000000000001)] 问个事"
    );
    assert_eq!(turns[1]["role"], "assistant");
    assert_eq!(
        session["increment"].as_array().unwrap().len(),
        3,
        "raw stays raw"
    );

    let rows: Vec<serde_json::Value> = client
        .get(format!("{base}/channels/7/messages"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(rows.len(), 3, "the people's view is every record, unmerged");
    assert_eq!(rows[0]["sender_name"], "master");
    assert_eq!(rows[1]["content"], "问个事");
}

/// A ROW CAN NAME ITS SPEAKER, and the default member is only the single-party answer. A
/// channel with two people cannot be read otherwise: every line would claim to be the same
/// person, which is exactly what a mixed transcript must not do.
#[tokio::test]
async fn a_row_names_its_speaker_and_a_bad_one_is_a_bad_request() {
    let (base, _dir) = spawn_server().await;
    let client = reqwest::Client::new();
    let alice = "6f1d3d0e-0000-4000-8000-00000000000a";

    // The member exists once (ns 42) and is joined to the channel; the row then names her.
    client
        .post(format!("{base}/channels/9/members"))
        .json(&serde_json::json!({
            "member_id": alice, "display_name": "Alice", "role": 0, "since_ms": 1
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    said(&client, &base, 9, 900, Some(alice), "我说的").await;
    // A row WITHOUT a sender from the same channel: the single-party shape is untouched.
    said(&client, &base, 9, 901, None, "默认的").await;

    let rows: Vec<serde_json::Value> = client
        .get(format!("{base}/channels/9/messages"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["sender"], alice, "{}", rows[0]);
    assert_eq!(
        rows[0]["sender_name"], "Alice",
        "a rename re-labels history"
    );
    assert_eq!(
        rows[1]["sender"], "00000000-0000-0000-0000-000000000001",
        "no sender = the default member, as before: {}",
        rows[1]
    );

    // The attribution the MODEL reads carries the speaker, because that bracket is the only
    // thing telling it who is talking (ADR-0009 §2).
    let session: serde_json::Value = client
        .get(format!(
            "{base}/channels/9/members/00000000-0000-0000-0000-000000000001/session"
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let text = session["messages"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("no text in {session}"));
    assert!(text.contains(&format!("Alice(id={alice})")), "{text}");

    // A sender that is not a uuid is refused before any write: a 400, not a row nobody owns.
    let refused = client
        .post(format!("{base}/channels/9/messages"))
        .json(&serde_json::json!({
            "ts_ms": 902u64, "sub": 0u16, "role": role::USER, "kind": 0u8,
            "content": "谁说的", "sender": "not-a-uuid"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), reqwest::StatusCode::BAD_REQUEST);
    let still: Vec<serde_json::Value> = client
        .get(format!("{base}/channels/9/messages"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(still.len(), 2, "nothing was written by the refused append");
}

/// THE STORE DECIDES WHAT A READER IS GIVEN. A person's turns are a conversation — their
/// instructions change the context in ways nobody can predict, so the model needs the record to
/// follow them. An AGENT is a program: it acts from the current message, its skills and what it
/// committed to memory, and the transcript is budget spent on noise. Its rows are not lost — they
/// are the supervision record a person opens, and the person's own projection still carries them.
#[tokio::test]
async fn a_person_reads_the_conversation_and_an_agent_reads_none_of_it() {
    let (base, _dir) = spawn_server().await;
    let client = reqwest::Client::new();
    let person = "6f1d3d0e-0000-4000-8000-00000000000a";
    let agent = "01900000-0000-7000-8000-0000000000aa";
    for (id, name, role) in [(person, "Alice", 0u8), (agent, "drift check", 1u8)] {
        client
            .post(format!("{base}/channels/11/members"))
            .json(&serde_json::json!({
                "member_id": id, "display_name": name, "role": role, "since_ms": 1
            }))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
    }
    post_finished_from(&client, &base, 11, 1_000, person, "do the thing").await;
    post_finished_from(&client, &base, 11, 1_001, agent, "doing it").await;

    let as_person: serde_json::Value = client
        .get(format!(
            "{base}/channels/11/members/{person}/session?format=plaintext"
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        as_person["increment"].as_array().unwrap().len(),
        2,
        "a person's projection is the conversation: {as_person}"
    );

    let as_agent: serde_json::Value = client
        .get(format!(
            "{base}/channels/11/members/{agent}/session?format=plaintext"
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        as_agent["increment"].as_array().unwrap().is_empty(),
        "an agent is not handed the transcript: {as_agent}"
    );
    assert!(
        as_agent["messages"].as_array().unwrap().is_empty(),
        "nor the merged messages, which are the same records: {as_agent}"
    );
    // The rows themselves are untouched: the record is for the people watching.
    let rows: Vec<serde_json::Value> = client
        .get(format!("{base}/channels/11/messages"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(rows.len(), 2, "the log keeps everything: {rows:?}");
}

/// A PERSON'S OWN LINE HAS A NAME NOW. The read used to be "the first channel this member is
/// in", which was true only while a member had one: once an agent could add people to the channel
/// it works in, a supervisor's own conversation resolved to the MACHINE's line and their words
/// landed there. `solo` is the flag that says which channel is somebody's own.
#[tokio::test]
async fn a_members_own_line_is_the_solo_one_not_the_first_in_the_list() {
    let (base, _dir) = spawn_server().await;
    let client = reqwest::Client::new();
    let person = "6f1d3d0e-0000-4000-8000-00000000000b";
    let app = "4f1b6c1e-0d3a-5f2b-9c47-6a1d0e5b8c22";
    // The machine's channel FIRST (lower id), the person's own line second: the order that made
    // "first" answer with somebody else's channel.
    for (id, scene, solo) in [(3u64, "context", 0u8), (4, "conversation", 1u8)] {
        client
            .post(format!("{base}/channels/{id}"))
            .json(&serde_json::json!({
                "app_id": app, "scene": scene, "created_ms": 5u64, "solo": solo
            }))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        client
            .post(format!("{base}/channels/{id}/members"))
            .json(&serde_json::json!({
                "member_id": person, "display_name": "Alice", "role": 0u8, "since_ms": 1u64
            }))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
    }

    let all: Vec<serde_json::Value> = client
        .get(format!("{base}/members/{person}/channels"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(all.len(), 2, "both channels hold them: {all:?}");
    assert_eq!(all[0]["channel_id"], 3, "id order, the machine first");

    let mine: Vec<serde_json::Value> = client
        .get(format!("{base}/members/{person}/channels?app={app}&solo=1"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(mine.len(), 1, "one own line, asked for by name: {mine:?}");
    assert_eq!(mine[0]["channel_id"], 4, "and it is not the first row");

    // The channel read says which it is, so a caller can also check one it already has.
    let row: serde_json::Value = client
        .get(format!("{base}/channels/4"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(row["solo"], 1, "{row}");
}

/// A STRANGER HAS NO CHANNELS, and a line belongs to somebody: the two reads that decide where a
/// turn's rows go must not answer with somebody else's channel. The stranger case is the one that
/// matters — gravity resolves its channel BEFORE it registers the speaker, so the first message a
/// new context ever sends is exactly this question, and an empty answer is what makes it open a new
/// line instead of joining an existing one.
#[tokio::test]
async fn a_stranger_has_no_lines_and_only_their_own_is_solo() {
    let (base, _dir) = spawn_server().await;
    let client = reqwest::Client::new();
    let owner = "6f1d3d0e-0000-4000-8000-00000000000c";
    let stranger = "6f1d3d0e-0000-4000-8000-00000000000d";
    let app = "4f1b6c1e-0d3a-5f2b-9c47-6a1d0e5b8c22";
    client
        .post(format!("{base}/channels/21"))
        .json(&serde_json::json!({
            "app_id": app, "scene": "conversation", "created_ms": 5u64, "solo": 1u8
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    client
        .post(format!("{base}/channels/21/members"))
        .json(&serde_json::json!({
            "member_id": owner, "display_name": "Alice", "role": 0u8, "since_ms": 1u64
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    for query in ["", "?app=4f1b6c1e-0d3a-5f2b-9c47-6a1d0e5b8c22&solo=1"] {
        let mine: Vec<serde_json::Value> = client
            .get(format!("{base}/members/{stranger}/channels{query}"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(
            mine.is_empty(),
            "a member the store has never seen has no lines (`{query}`): {mine:?}"
        );
    }

    let owners: Vec<serde_json::Value> = client
        .get(format!("{base}/members/{owner}/channels?solo=1"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(owners.len(), 1, "{owners:?}");
    assert_eq!(owners[0]["channel_id"], 21);
}

/// A SPEAKER WITH NO NAME SET READS AS ITS ID, not as a blank. A booth joins a person with
/// `display_name: ""` on purpose — the login name lives in the venue's auth store and is not the
/// booth's to copy — so "the member row exists but nobody set a name" is the normal state of a
/// fresh line, not an error. Rendering it as an empty bracket made the transcript look broken; the
/// id is at least true, and it is the same fallback an unregistered sender already got.
#[tokio::test]
async fn a_speaker_nobody_named_reads_as_its_id() {
    let (base, _dir) = spawn_server().await;
    let client = reqwest::Client::new();
    let anonymous = "6f1d3d0e-0000-4000-8000-00000000000e";
    client
        .post(format!("{base}/channels/31/members"))
        .json(&serde_json::json!({
            "member_id": anonymous, "display_name": "", "role": 0u8, "since_ms": 1u64
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    post_finished_from(&client, &base, 31, 2_000, anonymous, "unattributed words").await;

    let rows: Vec<serde_json::Value> = client
        .get(format!("{base}/channels/31/messages"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        rows[0]["sender_name"],
        format!("member-{anonymous}"),
        "an empty name is absence, not a name: {rows:?}"
    );

    // The projection is what a model reads, and it must agree: one rule, two renderings.
    let session: serde_json::Value = client
        .get(format!(
            "{base}/channels/31/members/00000000-0000-0000-0000-000000000001/session?format=plaintext"
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let text = session.to_string();
    assert!(
        text.contains(&format!("member-{anonymous}")),
        "the projection names the speaker the same way: {text}"
    );

    // A rename re-labels history at read time — the rule is "what somebody set wins", so this is
    // the other half of the same decision, not a separate feature.
    client
        .post(format!("{base}/channels/31/members"))
        .json(&serde_json::json!({
            "member_id": anonymous, "display_name": "Alice", "role": 0u8, "since_ms": 1u64
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let rows: Vec<serde_json::Value> = client
        .get(format!("{base}/channels/31/messages"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(rows[0]["sender_name"], "Alice", "{rows:?}");
}

/// THE DIRECTORY: an agent has to find a person before it can add them to a channel, and the
/// only reads that existed were "this id" and "this channel's members" — neither answers "who is
/// called Alice". Names are not identities, so two hits are two rows, never a pick.
#[tokio::test]
async fn the_member_directory_answers_everyone_and_an_exact_name() {
    let (base, _dir) = spawn_server().await;
    let client = reqwest::Client::new();
    for (id, name, role) in [
        ("6f1d3d0e-0000-4000-8000-00000000000a", "Alice", 0u8),
        ("6f1d3d0e-0000-4000-8000-00000000000b", "Alice", 0u8),
        ("01900000-0000-7000-8000-000000000001", "gravity", 1u8),
    ] {
        client
            .post(format!("{base}/channels/4/members"))
            .json(&serde_json::json!({
                "member_id": id, "display_name": name, "role": role, "since_ms": 1
            }))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
    }

    let everyone: Vec<serde_json::Value> = client
        .get(format!("{base}/members"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    // The channel's own default member was seeded by the first join, so it is in the directory.
    let names: Vec<&str> = everyone
        .iter()
        .map(|row| row["display_name"].as_str().unwrap())
        .collect();
    assert!(
        names.contains(&"Alice") && names.contains(&"gravity"),
        "{names:?}"
    );
    assert!(
        names.len() >= 3,
        "the seeded member is a member too: {names:?}"
    );

    let named: Vec<serde_json::Value> = client
        .get(format!("{base}/members?name=Alice"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        named.len(),
        2,
        "two people called Alice are two rows: {named:?}"
    );
    assert!(named.iter().all(|row| row["display_name"] == "Alice"));

    let nobody: Vec<serde_json::Value> = client
        .get(format!("{base}/members?name=Nobody"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        nobody.is_empty(),
        "an unknown name is an empty answer: {nobody:?}"
    );

    // ONE identity by id, and absence answered as absence: the read a caller makes when it is
    // told who is speaking and must know whether that identity exists and which kind it is.
    let one: serde_json::Value = client
        .get(format!(
            "{base}/members/01900000-0000-7000-8000-000000000001"
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(one["display_name"], "gravity");
    assert_eq!(one["role"], 1, "the agent's one role axis: {one}");
    let missing = client
        .get(format!(
            "{base}/members/6f1d3d0e-0000-4000-8000-0000000000ff"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), reqwest::StatusCode::NOT_FOUND);

    // Partial names are NOT matches: a prefix search would answer near-misses the caller then
    // has to disambiguate, which is the guessing this door refuses to do.
    let prefix: Vec<serde_json::Value> = client
        .get(format!("{base}/members?name=Alic"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(prefix.is_empty(), "exact match only: {prefix:?}");
}

/// One finished turn in which `sender` said `text`: the row opens the turn, the close keeps it.
/// A finished turn is what the session reads — an open one is still being written.
async fn said(
    client: &reqwest::Client,
    base: &str,
    channel: u64,
    ts_ms: u64,
    sender: Option<&str>,
    text: &str,
) {
    client
        .post(format!("{base}/channels/{channel}/messages"))
        .json(&serde_json::json!({
            "ts_ms": ts_ms, "sub": 0u16, "role": role::USER, "kind": 0u8,
            "content": text, "sender": sender
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let turn: u64 = turn_of(client, base, channel, ts_ms).await;
    client
        .post(format!("{base}/channels/{channel}/turns/{turn}/close"))
        .json(&serde_json::json!({
            "ts_ms": ts_ms, "sub": 1u16, "role": role::ASSISTANT, "content": "",
            "keep": [{ "ts_ms": ts_ms, "sub": 0 }],
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
}

/// The last turn of a channel — the one the row just written opened.
async fn turn_of(client: &reqwest::Client, base: &str, channel: u64, ts_ms: u64) -> u64 {
    let rows: Vec<serde_json::Value> = client
        .get(format!("{base}/channels/{channel}/messages"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    rows.iter()
        .find(|row| row["key"]["ts_ms"] == ts_ms)
        .and_then(|row| row["key"]["turn_id"].as_u64())
        .unwrap_or_else(|| panic!("no row at ts {ts_ms} in {rows:?}"))
}

/// Phase 4's progressive read over the wire: the heaviest facts of a scope, as
/// data, with `k` bounding the result. The touched fact ranks first and the empty
/// scope answers an empty list rather than an error.
#[tokio::test]
async fn the_top_face_ranks_a_scope_by_weight() {
    let (base, _dir) = spawn_server().await;
    let client = reqwest::Client::new();
    for (head, tail) in [("alpha", "shared"), ("beta", "shared")] {
        client
            .post(format!("{base}/memories/1"))
            .json(&json!([[
                head,
                "thing",
                {},
                "POINTS_AT",
                {},
                tail,
                "thing",
                {}
            ]]))
            .send()
            .await
            .unwrap();
    }
    let all: Vec<serde_json::Value> = client
        .get(format!("{base}/graph/1/top?k=10"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(all.len(), 2, "both facts of the scope");
    let plain = all[0]["key"].as_str().unwrap().to_string();

    // Boost the OTHER one: a write touch folds new counters into its weight.
    let other = all[1]["key"].as_str().unwrap().to_string();
    client
        .post(format!("{base}/memories/1/edges/{other}/touch"))
        .json(&json!({"kind": 1, "ts_ms": 5000}))
        .send()
        .await
        .unwrap();

    let top: Vec<serde_json::Value> = client
        .get(format!("{base}/graph/1/top?k=1"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(top.len(), 1, "k bounds the result");
    assert_eq!(
        top[0]["key"].as_str().unwrap(),
        other,
        "the touched fact is now the heaviest"
    );
    assert_ne!(top[0]["key"].as_str().unwrap(), plain);

    let empty: Vec<serde_json::Value> = client
        .get(format!("{base}/graph/9/top?k=5"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        empty.is_empty(),
        "an empty scope is an empty list, not an error"
    );
}

/// The deterministic read and the third write verb: a fact fetched BY ITS
/// ADDRESS (the mirror of the `key` the write answered with), withdrawn in one
/// call, then absent — and an address from another scope is a clean 404, never a
/// leak.
#[tokio::test]
async fn a_fact_is_read_and_withdrawn_by_its_address() {
    let (base, _dir) = spawn_server().await;
    let client = reqwest::Client::new();
    let key: serde_json::Value = client
        .post(format!("{base}/memories/1"))
        .json(&json!([[
            "alpha",
            "thing",
            {},
            "POINTS_AT",
            {},
            "beta",
            "thing",
            {}
        ]]))
        .send()
        .await
        .unwrap()
        .json::<Vec<serde_json::Value>>()
        .await
        .unwrap()
        .remove(0);
    let key = key["key"].as_str().unwrap().to_string();

    let fetched: serde_json::Value = client
        .get(format!("{base}/graph/1/facts/{key}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(fetched["key"].as_str().unwrap(), key);
    assert_eq!(fetched["kind"], "POINTS_AT");
    assert_eq!(fetched["src"]["name"], "alpha");

    assert_eq!(
        client
            .get(format!("{base}/graph/2/facts/{key}"))
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::NOT_FOUND,
        "scope is part of the address"
    );

    assert_eq!(
        client
            .delete(format!("{base}/graph/1/facts/{key}"))
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::NO_CONTENT
    );
    assert_eq!(
        client
            .get(format!("{base}/graph/1/facts/{key}"))
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::NOT_FOUND,
        "withdrawn means gone, not tombstoned-and-visible"
    );
    assert_eq!(
        client
            .delete(format!("{base}/graph/1/facts/{key}"))
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::NOT_FOUND,
        "a second delete is a miss, not an error storm"
    );
    let top: Vec<serde_json::Value> = client
        .get(format!("{base}/graph/1/top?k=10"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(top.is_empty(), "the ranking no longer sees it");
}

/// PLAN 4c over the wire: a fact's reference links ride the answer as ADDRESSES
/// (each a head's tuple hex), and each one is a URL the caller can fetch on its
/// own. Nothing validates the target — following it is where the 404 lives.
#[tokio::test]
async fn a_reference_link_rides_the_answer_as_an_address() {
    let (base, _dir) = spawn_server().await;
    let client = reqwest::Client::new();
    let detail: serde_json::Value = client
        .post(format!("{base}/memories/1"))
        .json(&json!([[
            "the_detail",
            "note",
            {},
            "MENTIONS",
            {},
            "thing",
            "thing",
            {}
        ]]))
        .send()
        .await
        .unwrap()
        .json::<Vec<serde_json::Value>>()
        .await
        .unwrap()
        .remove(0);
    let detail_key = detail["key"].as_str().unwrap().to_string();

    let anchor: serde_json::Value = client
        .post(format!("{base}/memories/1"))
        .json(&json!([[
            "anchor",
            "thing",
            {},
            "PREFERS",
            {"ref": detail_key},
            "x",
            "thing",
            {}
        ]]))
        .send()
        .await
        .unwrap()
        .json::<Vec<serde_json::Value>>()
        .await
        .unwrap()
        .remove(0);
    let anchor_key = anchor["key"].as_str().unwrap().to_string();

    let fetched: serde_json::Value = client
        .get(format!("{base}/graph/1/facts/{anchor_key}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        fetched["refs"],
        json!([detail_key]),
        "the pointer travels as an address, not as an inlined fact"
    );
    assert_eq!(
        client
            .get(format!("{base}/graph/1/facts/{detail_key}"))
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::OK,
        "and the address resolves"
    );
}

/// PLAN 4b over the wire: three entrances that need no query string query — an
/// entity's anchored memory, the scope's timeline, and a causal chain over one
/// predicate. Each answers from the structure the writes already laid down.
#[tokio::test]
async fn the_three_entrances_answer_without_a_query() {
    let (base, _dir) = spawn_server().await;
    let client = reqwest::Client::new();
    for (src, since, dst) in [("a", 10, "b"), ("b", 20, "c"), ("c", 30, "a")] {
        let response = client
            .post(format!("{base}/memories/1"))
            .json(&json!([[src, "thing", {}, "LEADS_TO", {"since": since}, dst, "thing", {}]]))
            .send()
            .await
            .unwrap();
        assert!(
            response.status().is_success(),
            "ingest failed: {} {:?}",
            response.status(),
            response.text().await.unwrap()
        );
    }
    let a: serde_json::Value = client
        .get(format!("{base}/memories/1/entities/a"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let a_id = a["node_id"].as_u64().unwrap();

    let anchored: serde_json::Value = client
        .get(format!("{base}/graph/1/entities/{a_id}/anchored"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(anchored["node_id"].as_u64().unwrap(), a_id);
    assert!(
        anchored["facts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["kind"] == "LEADS_TO"),
        "the anchor's own facts are there"
    );
    assert_eq!(
        client
            .get(format!("{base}/graph/1/entities/999999/anchored"))
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::NOT_FOUND,
        "an unknown node has no anchored memory"
    );

    let timeline: Vec<serde_json::Value> = client
        .get(format!("{base}/graph/1/timeline?k=2"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(timeline.len(), 2, "k bounds it");
    assert_eq!(timeline[0]["since"].as_u64().unwrap(), 30, "newest first");
    assert_eq!(timeline[1]["since"].as_u64().unwrap(), 20);

    let chain: Vec<serde_json::Value> = client
        .get(format!(
            "{base}/graph/1/chain?from={a_id}&kind=LEADS_TO&hops=5"
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let depths: Vec<u64> = chain
        .iter()
        .map(|hop| hop["depth"].as_u64().unwrap())
        .collect();
    assert_eq!(
        depths,
        vec![0, 1, 2],
        "the walk order IS the answer's order"
    );
}

/// One finished exchange over the wire (k10r ADR-0024): append the record that
/// OPENS a turn (the store mints the id there), close the turn keeping it.
#[allow(clippy::too_many_arguments)]
async fn post_finished(
    client: &reqwest::Client,
    base: &str,
    channel: u64,
    ts_ms: u64,
    sub: u16,
    role: u8,
    kind: u8,
    content: &str,
) -> MessageKeyDto {
    post_finished_row(client, base, channel, ts_ms, sub, role, kind, content, None).await
}

#[allow(clippy::too_many_arguments)]
async fn post_finished_row(
    client: &reqwest::Client,
    base: &str,
    channel: u64,
    ts_ms: u64,
    sub: u16,
    role: u8,
    kind: u8,
    content: &str,
    sender: Option<&str>,
) -> MessageKeyDto {
    let key: MessageKeyDto = client
        .post(format!("{base}/channels/{channel}/messages"))
        .json(&AppendMessage {
            // Omitted: this row OPENS the turn (the store mints its id as part of
            // writing it) — a turn exists because this message does.
            turn_id: None,
            ts_ms,
            sub,
            role,
            kind,
            content: content.to_string(),
            // `None` keeps the single-party fixture's default member; `Some` names the speaker.
            sender: sender.map(str::to_string),
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let turn = key.turn_id;
    let closed = client
        .post(format!("{base}/channels/{channel}/turns/{turn}/close"))
        .json(&serde_json::json!({
            "ts_ms": ts_ms,
            "sub": sub + 1,
            "role": role,
            "content": "",
            "keep": [{ "ts_ms": ts_ms, "sub": sub }],
        }))
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(closed, reqwest::StatusCode::NO_CONTENT, "closing the turn");
    key
}

/// The same finished turn, with the SPEAKER named: a channel holds more than one person now, so a
/// row that does not say who said it is a lie the store should not have to guess at.
async fn post_finished_from(
    client: &reqwest::Client,
    base: &str,
    channel: u64,
    ts_ms: u64,
    sender: &str,
    content: &str,
) -> MessageKeyDto {
    post_finished_row(
        client,
        base,
        channel,
        ts_ms,
        0,
        role::USER,
        0u8,
        content,
        Some(sender),
    )
    .await
}

/// The channel doors: a channel is a row with the application's own scene, membership is
/// registered in one commit, and both directions are readable over HTTP — including the
/// mirror that says which lines a member has.
#[tokio::test]
async fn a_channel_and_its_membership_over_the_wire() {
    let (base, _dir) = spawn_server().await;
    let client = reqwest::Client::new();

    // Nobody opened it yet: absence, not an empty channel.
    let unopened = client
        .get(format!("{base}/channels/7"))
        .send()
        .await
        .unwrap();
    assert_eq!(unopened.status(), reqwest::StatusCode::NOT_FOUND);

    let opened = client
        .post(format!("{base}/channels/7"))
        .json(&json!({"app_id": "00000000-0000-0000-0000-000000000009", "scene": "private", "created_ms": 1_700_000_000_000u64}))
        .send()
        .await
        .unwrap();
    assert_eq!(opened.status(), reqwest::StatusCode::NO_CONTENT);

    client
        .post(format!("{base}/channels/9"))
        .json(&json!({"app_id": "00000000-0000-0000-0000-000000000010", "scene": "group:ops", "created_ms": 1_700_000_000_100u64}))
        .send()
        .await
        .unwrap();

    // One member in two channels, one channel with two members.
    for (channel, member, name, role) in [
        (7u64, "00000000-0000-0000-0000-000000000001", "master", 0u8),
        (9, "00000000-0000-0000-0000-000000000001", "master", 0),
        (9, "00000000-0000-0000-0000-000000000002", "k10r", 1),
    ] {
        let joined = client
            .post(format!("{base}/channels/{channel}/members"))
            .json(&json!({"member_id": member, "display_name": name, "role": role, "since_ms": 42u64}))
            .send()
            .await
            .unwrap();
        assert_eq!(joined.status(), reqwest::StatusCode::NO_CONTENT);
    }

    let row: serde_json::Value = client
        .get(format!("{base}/channels/7"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(row["app_id"], "00000000-0000-0000-0000-000000000009");
    assert_eq!(row["scene"], "private");
    assert_eq!(row["created_ms"], 1_700_000_000_000u64);

    let all: Vec<serde_json::Value> = client
        .get(format!("{base}/channels"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(all.len(), 2, "both channels, in id order: {all:?}");
    assert_eq!(all[0]["channel_id"], 7);

    let in_nine: Vec<serde_json::Value> = client
        .get(format!("{base}/channels/9/members"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(in_nine.len(), 2, "channel -> members: {in_nine:?}");
    assert_eq!(in_nine[1]["display_name"], "k10r");

    let lines: Vec<serde_json::Value> = client
        .get(format!(
            "{base}/members/00000000-0000-0000-0000-000000000001/channels"
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(lines.len(), 2, "member -> channels: {lines:?}");
    assert_eq!(lines[0]["channel_id"], 7);
    assert_eq!(lines[0]["since_ms"], 42u64);

    // The query gravity actually makes: this person's channels, the ones my app owns. After the
    // filter exactly one is left — the invariant the channel-per-user shape rests on.
    let owned: Vec<serde_json::Value> = client
        .get(format!("{base}/members/00000000-0000-0000-0000-000000000001/channels?app=00000000-0000-0000-0000-000000000009"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        owned.len(),
        1,
        "exactly one gravity channel for this member: {owned:?}"
    );
    assert_eq!(owned[0]["channel_id"], 7);

    let gravities: Vec<serde_json::Value> = client
        .get(format!(
            "{base}/channels?app=00000000-0000-0000-0000-000000000009"
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(gravities.len(), 1, "and the same by app: {gravities:?}");
    assert_eq!(gravities[0]["channel_id"], 7);
}

/// JOINING AGAIN IS THE SAME MEMBERSHIP. A booth has no memory of what it wrote last time, so it
/// re-states its speaker on every turn (the venue's name for a person, the tag for an agent). That
/// statement is about NOW and the member row takes it; `since_ms` is the only fact about the past
/// here, and re-stating must not move it — a "since" that means "the last time I spoke" answers a
/// different question than the one it is asked.
#[tokio::test]
async fn joining_again_keeps_the_first_since_and_takes_the_current_name() {
    let (base, _dir) = spawn_server().await;
    let client = reqwest::Client::new();
    let alice = "6f1d3d0e-0000-4000-8000-0000000000a1";

    for (name, since) in [("Alice", 1_000u64), ("Alicia", 5_000)] {
        client
            .post(format!("{base}/channels/11/members"))
            .json(&serde_json::json!({
                "member_id": alice, "display_name": name, "role": 0, "since_ms": since
            }))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
    }

    // ABSENT IS NOT EMPTY: a caller re-joining without saying anything about the name (a booth
    // that did not repeat the tag) must not blank it.
    client
        .post(format!("{base}/channels/11/members"))
        .json(&serde_json::json!({ "member_id": alice, "role": 0, "since_ms": 9_000 }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    let member: serde_json::Value = client
        .get(format!("{base}/members/{alice}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        member["display_name"], "Alicia",
        "the member row is about now, and the venue has since said otherwise: {member}"
    );

    let lines: Vec<serde_json::Value> = client
        .get(format!("{base}/members/{alice}/channels"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(lines.len(), 1, "one membership, not two: {lines:?}");
    assert_eq!(
        lines[0]["since_ms"], 1_000,
        "they joined once, and it was at the first statement: {lines:?}"
    );
}

/// The channel row owns the corpus its facts live in. A log has no scope segment, so before the
/// row carried one, the scope arrived with each read and the same channel could be read against
/// two corpora — two heads, two answers. Now the row decides, a read that names another corpus is
/// refused, and a re-open does not retract what the row already says.
#[tokio::test]
async fn a_channels_scope_is_the_rows_and_not_the_reads() {
    let (base, _dir) = spawn_server().await;
    let client = reqwest::Client::new();
    let app = "4f1b6c1e-0d3a-5f2b-9c47-6a1d0e5b8c22";
    let person = "6f1d3d0e-0000-4000-8000-00000000000b";
    let subject = "0190aaaa-0000-7000-8000-000000000031";

    client
        .post(format!("{base}/channels/7"))
        .json(&serde_json::json!({
            "app_id": app, "scene": "task:ship", "created_ms": 5u64, "solo": 0u8,
            "scope": 37u64, "subject_kind": "task", "subject_id": subject
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    client
        .post(format!("{base}/channels/7/members"))
        .json(&serde_json::json!({
            "member_id": person, "display_name": "Alice", "role": 0u8, "since_ms": 1u64
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    let row: serde_json::Value = client
        .get(format!("{base}/channels/7"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(row["scope"], serde_json::json!(37));
    assert_eq!(row["subject_kind"], serde_json::json!("task"));
    assert_eq!(row["subject_id"], serde_json::json!(subject));

    // The subject is a DOOR, not just a column: "which channel is about this" is one probe on the
    // face, and an unknown subject is an empty listing rather than an error.
    let about: serde_json::Value = client
        .get(format!("{base}/channels?subject={subject}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(about.as_array().map(Vec::len), Some(1), "{about}");
    assert_eq!(about[0]["channel_id"], serde_json::json!(7));
    let nobody: serde_json::Value = client
        .get(format!(
            "{base}/channels?subject=0190aaaa-0000-7000-8000-0000000000ff"
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(nobody.as_array().map(Vec::len), Some(0), "{nobody}");
    let junk = client
        .get(format!("{base}/channels?subject=not-a-uuid"))
        .send()
        .await
        .unwrap();
    assert_eq!(junk.status(), 400);

    // No `?scope=`: the row's corpus is what the read uses.
    let ok = client
        .get(format!("{base}/channels/7/members/{person}/session"))
        .send()
        .await
        .unwrap();
    assert_eq!(ok.status(), 200);
    // A caller that names a DIFFERENT corpus is a bug, not a second head nobody can tell apart.
    let other = client
        .get(format!(
            "{base}/channels/7/members/{person}/session?scope=41"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(other.status(), 400);

    // Closing keeps the first moment.
    let closed: serde_json::Value = client
        .post(format!("{base}/channels/7/close"))
        .json(&serde_json::json!({ "ts_ms": 90u64 }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(closed["closed_ms"], serde_json::json!(90));
    let again: serde_json::Value = client
        .post(format!("{base}/channels/7/close"))
        .json(&serde_json::json!({ "ts_ms": 99u64 }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(again["closed_ms"], serde_json::json!(90));

    // A re-open renames the scene and changes nothing else.
    client
        .post(format!("{base}/channels/7"))
        .json(&serde_json::json!({
            "app_id": app, "scene": "task:ship:renamed", "created_ms": 5u64
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let renamed: serde_json::Value = client
        .get(format!("{base}/channels/7"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(renamed["scene"], serde_json::json!("task:ship:renamed"));
    assert_eq!(
        renamed["subject_id"],
        serde_json::json!(subject),
        "a rename is not a retraction"
    );
    assert_eq!(renamed["scope"], serde_json::json!(37));
    assert_eq!(
        renamed["closed_ms"],
        serde_json::json!(90),
        "nor is it a reopening"
    );
}

/// A team is an identity a channel can be ABOUT (`subject_kind = "team"`): the deployment registers
/// it, names it once, and reads it back by its uuid. Who is IN it is an ordinary fact, so there is
/// no membership door — what these doors promise is the identity and the name, and that a rename
/// does not move the registration clock.
#[tokio::test]
async fn a_team_is_registered_named_and_read_back() {
    let (base, _dir) = spawn_server().await;
    let client = reqwest::Client::new();
    let team = "0190aaaa-0000-7000-8000-000000000055";

    let made: serde_json::Value = client
        .post(format!("{base}/teams"))
        .json(&serde_json::json!({
            "team_id": team, "display_name": "ops", "created_ms": 5u64
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(made["team_id"], serde_json::json!(team));
    assert_eq!(made["display_name"], serde_json::json!("ops"));

    // Registering again renames; the clock stays at the first statement.
    let renamed: serde_json::Value = client
        .post(format!("{base}/teams"))
        .json(&serde_json::json!({
            "team_id": team, "display_name": "operations", "created_ms": 99u64
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(renamed["display_name"], serde_json::json!("operations"));
    assert_eq!(renamed["created_ms"], serde_json::json!(5));

    // A caller that mints nothing gets a uuid back, and the row is in the directory.
    let minted: serde_json::Value = client
        .post(format!("{base}/teams"))
        .json(&serde_json::json!({ "display_name": "night shift" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_ne!(
        minted["team_id"],
        serde_json::json!("00000000-0000-0000-0000-000000000000")
    );
    let all: Vec<serde_json::Value> = client
        .get(format!("{base}/teams"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(all.len(), 2, "id order, both rows: {all:?}");

    let one: serde_json::Value = client
        .get(format!("{base}/teams/{team}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(one["display_name"], serde_json::json!("operations"));

    // An unknown uuid is absence; a value that is not a uuid is the caller's bug.
    let missing = client
        .get(format!("{base}/teams/0190aaaa-0000-7000-8000-0000000000ff"))
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), 404);
    let junk = client
        .get(format!("{base}/teams/not-a-uuid"))
        .send()
        .await
        .unwrap();
    assert_eq!(junk.status(), 400);
}

/// The speaker is the REQUEST's, not the tuple's: `?by=<uuid>&vis=private` states it once for
/// the whole batch, and the fact's own answer carries both back (`by` null = the deployment).
///
/// A typo in either is the CALLER's mistake — 400 naming the value — never a store failure,
/// and never an open fact written because the parameter was quietly ignored.
#[tokio::test]
async fn a_write_states_its_speaker_and_the_fact_answers_with_it() {
    let (base, _dir) = spawn_server().await;
    let client = reqwest::Client::new();
    let alice = "0190aaaa-0000-7000-8000-0000000000a1";

    let landed: Vec<serde_json::Value> = client
        .post(format!("{base}/memories/1?by={alice}&vis=private"))
        .json(&json!([[
            "quiet_fact",
            "note",
            {},
            "MENTIONS",
            {},
            "thing",
            "thing",
            {}
        ]]))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let key = landed[0]["key"].as_str().unwrap().to_string();

    let fact: serde_json::Value = client
        .get(format!("{base}/graph/1/facts/{key}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(fact["by"], json!(alice), "the member who said it");
    assert_eq!(fact["vis"], json!(0), "and the audience they gave it");

    // Nothing stated = nobody in particular, openly — null rather than a made-up id.
    let landed: Vec<serde_json::Value> = client
        .post(format!("{base}/memories/1"))
        .json(&json!([[
            "loud_fact",
            "note",
            {},
            "MENTIONS",
            {},
            "thing",
            "thing",
            {}
        ]]))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let key = landed[0]["key"].as_str().unwrap().to_string();
    let fact: serde_json::Value = client
        .get(format!("{base}/graph/1/facts/{key}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(fact["by"], serde_json::Value::Null, "the deployment");
    assert_eq!(fact["vis"], json!(1), "open");

    for bad in ["by=not-a-uuid", "vis=secret"] {
        let response = client
            .post(format!("{base}/memories/1?{bad}"))
            .json(&json!([["x", "note", {}, "MENTIONS", {}, "y", "note", {}]]))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 400, "`{bad}` is the caller's mistake");
    }
}

/// The read side has a viewer: `?viewer=<member uuid>`. A fact its author marked private
/// answers the author and the deployment, and is ABSENT for a peer — 404, not 403, because
/// a refusal would confirm that something is there.
#[tokio::test]
async fn a_private_fact_is_absent_for_a_peer_and_present_for_its_author() {
    let (base, _dir) = spawn_server().await;
    let client = reqwest::Client::new();
    let alice = "0190aaaa-0000-7000-8000-0000000000a1";
    let bob = "0190aaaa-0000-7000-8000-0000000000b2";

    let landed: Vec<serde_json::Value> = client
        .post(format!("{base}/memories/1?by={alice}&vis=private"))
        .json(&json!([[
            "private_note",
            "note",
            {},
            "MENTIONS",
            {},
            "thing",
            "thing",
            {}
        ]]))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let key = landed[0]["key"].as_str().unwrap().to_string();

    let as_alice = client
        .get(format!("{base}/graph/1/facts/{key}?viewer={alice}"))
        .send()
        .await
        .unwrap();
    assert_eq!(as_alice.status(), 200, "the author reads their own fact");

    let as_bob = client
        .get(format!("{base}/graph/1/facts/{key}?viewer={bob}"))
        .send()
        .await
        .unwrap();
    assert_eq!(as_bob.status(), 404, "a peer gets absence, not a refusal");

    let as_deployment = client
        .get(format!("{base}/graph/1/facts/{key}"))
        .send()
        .await
        .unwrap();
    assert_eq!(as_deployment.status(), 200, "no viewer = the deployment");

    // A LISTING door agrees with the doorway that names one fact.
    let timeline: Vec<serde_json::Value> = client
        .get(format!("{base}/graph/1/timeline?k=10&viewer={bob}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(timeline.is_empty(), "the timeline is not a back door");
    let timeline: Vec<serde_json::Value> = client
        .get(format!("{base}/graph/1/timeline?k=10&viewer={alice}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(timeline.len(), 1);

    let bad = client
        .get(format!("{base}/graph/1/facts/{key}?viewer=not-a-uuid"))
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status(), 400, "a typo names the value it rejected");
}
