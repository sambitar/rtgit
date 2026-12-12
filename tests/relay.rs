use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::Duration;
use tempfile::TempDir;
use tokio_tungstenite::tungstenite::Message;

fn rtgit() -> Command {
    Command::new(env!("CARGO_BIN_EXE_rtgit"))
}

fn git(dir: &Path, args: &[&str]) -> Output {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("running git");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).expect("reading json")).expect("parsing json")
}

struct Repo {
    dir: TempDir,
    repository_id: String,
    participant_id: String,
    private_key: PathBuf,
}

impl Repo {
    fn new() -> Repo {
        let dir = TempDir::new().expect("temp dir");
        git(dir.path(), &["init", "-q", "-b", "main"]);
        git(dir.path(), &["config", "user.name", "Relay Tester"]);
        git(dir.path(), &["config", "user.email", "relay@example.com"]);
        let private_key = dir.path().join("relay_key");
        let output = Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-f"])
            .arg(&private_key)
            .output()
            .expect("running ssh-keygen");
        assert!(output.status.success());
        let public_key = private_key.with_extension("pub");
        git(dir.path(), &["config", "gpg.format", "ssh"]);
        git(
            dir.path(),
            &["config", "user.signingkey", public_key.to_str().unwrap()],
        );
        let output = rtgit()
            .current_dir(dir.path())
            .args(["init", "--no-relay", "--name", "Relay Tester", "--key"])
            .arg(&public_key)
            .output()
            .expect("running rtgit init");
        assert!(
            output.status.success(),
            "init failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let config = read_json(&dir.path().join(".rtgit/config.json"));
        let registry = read_json(&dir.path().join(".rtgit/registry.json"));
        Repo {
            repository_id: config["repository_id"].as_str().unwrap().to_string(),
            participant_id: registry["participants"][0]["participant_id"]
                .as_str()
                .unwrap()
                .to_string(),
            private_key,
            dir,
        }
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    fn set_relay(&self, url: &str) {
        let path = self.root().join(".rtgit/config.json");
        let mut config = read_json(&path);
        config["relays"] = json!([{ "url": url, "mode": "local", "priority": 10 }]);
        config["relay_policy"] = json!({ "mode": "auto", "require_tls_for_cloud": true });
        fs::write(&path, serde_json::to_string_pretty(&config).unwrap()).unwrap();
    }
}

struct RelayServer {
    child: Child,
}

impl Drop for RelayServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

fn start_relay(repo: &Repo, extra: &[&str], envs: &[(&str, &str)]) -> (RelayServer, String) {
    let port = free_port();
    let mut command = rtgit();
    command
        .args([
            "relay",
            "--bind",
            &format!("127.0.0.1:{port}"),
            "--repo-root",
        ])
        .arg(repo.root())
        .envs(envs.iter().copied())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .args(extra);
    let mut child = command.spawn().expect("starting relay");
    let url = format!("ws://127.0.0.1:{port}");
    for _ in 0..100 {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return (RelayServer { child }, url);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
    panic!("relay did not start on {url}");
}

fn sign(private_key: &Path, message: &[u8]) -> String {
    let dir = TempDir::new().unwrap();
    let message_path = dir.path().join("message");
    fs::write(&message_path, message).unwrap();
    let output = Command::new("ssh-keygen")
        .args(["-Y", "sign", "-n", "rtgit", "-f"])
        .arg(private_key)
        .arg(&message_path)
        .output()
        .expect("running ssh-keygen sign");
    assert!(
        output.status.success(),
        "signing failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    fs::read_to_string(message_path.with_extension("sig")).unwrap()
}

async fn send_frame<S>(socket: &mut S, value: Value)
where
    S: futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    socket
        .send(Message::Text(value.to_string().into()))
        .await
        .unwrap();
}

async fn recv_json<S>(socket: &mut S) -> Value
where
    S: futures_util::Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    loop {
        let message = tokio::time::timeout(Duration::from_secs(5), socket.next())
            .await
            .expect("relay response timed out")
            .expect("relay closed")
            .expect("relay read error");
        if let Message::Text(text) = message {
            let value: Value = serde_json::from_str(&text).unwrap();
            if value["type"] == "ping" {
                continue;
            }
            return value;
        }
    }
}

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn recv_type(socket: &mut Socket, kind: &str) -> Value {
    loop {
        let value = recv_json(socket).await;
        if value["type"] == kind {
            return value;
        }
    }
}

async fn connect(url: &str) -> Socket {
    let (socket, _) = tokio_tungstenite::connect_async(url)
        .await
        .expect("connecting to relay");
    socket
}

async fn handshake(socket: &mut Socket, repo: &Repo, participant_id: &str, private_key: &Path) {
    let client_nonce = "client-nonce-test";
    send_frame(
        socket,
        json!({
            "type": "hello",
            "protocol": "rtgit-relay/1",
            "repository_id": repo.repository_id,
            "participant_id": participant_id,
            "client_nonce": client_nonce,
        }),
    )
    .await;
    let challenge = recv_json(socket).await;
    assert_eq!(challenge["type"], "challenge");
    let message = format!(
        "rtgit-relay/1\n{}\n{}\n{}\n{}",
        repo.repository_id,
        challenge["relay_nonce"].as_str().unwrap(),
        client_nonce,
        challenge["issued_at"].as_str().unwrap()
    );
    let signature = sign(private_key, message.as_bytes());
    send_frame(socket, json!({ "type": "auth", "signature": signature })).await;
}

fn announcement(repo: &Repo) -> Value {
    json!({
        "protocol": "rtgit/1",
        "kind": "worker.unavailable",
        "repository_id": repo.repository_id,
        "participant_id": repo.participant_id,
        "session_id": "",
        "sent_at": time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap(),
        "message": "relay test",
        "signature": "",
    })
}

fn signed_announcement(repo: &Repo) -> Value {
    let state = rtgit::validate::State::load(repo.root()).unwrap();
    let participant = state
        .registry
        .participants
        .iter()
        .find(|participant| participant.participant_id == repo.participant_id)
        .unwrap()
        .clone();
    let value = announcement(repo);
    let mut parsed: rtgit::announce::Announcement = serde_json::from_value(value).unwrap();
    parsed.signature = String::new();
    let signed = rtgit::announce::sign_envelope(repo.root(), &participant, parsed).unwrap();
    serde_json::to_value(signed).unwrap()
}

#[test]
fn handshake_replay_and_duplicate_rejection() {
    let repo = Repo::new();
    let (_server, url) = start_relay(&repo, &[], &[]);
    repo.set_relay(&url);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let mut socket = connect(&url).await;
        handshake(&mut socket, &repo, &repo.participant_id, &repo.private_key).await;
        let welcome = recv_json(&mut socket).await;
        assert_eq!(welcome["type"], "welcome");
        assert!(!welcome["capabilities"].as_array().unwrap().is_empty());

        let payload = signed_announcement(&repo);
        let event = json!({
            "type": "event",
            "repository_id": repo.repository_id,
            "participant_id": repo.participant_id,
            "seq": 0,
            "event_id": "evt_replay_1",
            "received_at": time::OffsetDateTime::now_utc()
                .format(&time::format_description::well_known::Rfc3339)
                .unwrap(),
            "payload": payload,
        });
        send_frame(&mut socket, event.clone()).await;
        let ack = recv_type(&mut socket, "ack").await;
        assert_eq!(ack["seq"], 1);

        // Duplicate event_id is rejected even with valid signatures.
        send_frame(&mut socket, event).await;
        let duplicate = recv_type(&mut socket, "error").await;
        assert_eq!(duplicate["type"], "error");
        assert_eq!(duplicate["code"], "duplicate_event");

        // A fresh subscriber resuming after seq 0 replays the accepted event.
        let mut watcher = connect(&url).await;
        send_frame(
            &mut watcher,
            json!({
                "type": "hello",
                "protocol": "rtgit-relay/1",
                "repository_id": repo.repository_id,
                "participant_id": repo.participant_id,
                "client_nonce": "watcher",
                "after_seq": 0,
            }),
        )
        .await;
        let challenge = recv_json(&mut watcher).await;
        let message = format!(
            "rtgit-relay/1\n{}\n{}\n{}\n{}",
            repo.repository_id,
            challenge["relay_nonce"].as_str().unwrap(),
            "watcher",
            challenge["issued_at"].as_str().unwrap()
        );
        send_frame(
            &mut watcher,
            json!({ "type": "auth", "signature": sign(&repo.private_key, message.as_bytes()) }),
        )
        .await;
        assert_eq!(recv_json(&mut watcher).await["type"], "welcome");
        let replay = recv_json(&mut watcher).await;
        assert_eq!(replay["type"], "event");
        assert_eq!(replay["seq"], 1);
        assert_eq!(replay["event_id"], "evt_replay_1");
    });
}

#[test]
fn handshake_rejects_unknown_participant_and_bad_signature() {
    let repo = Repo::new();
    let (_server, url) = start_relay(&repo, &[], &[]);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let mut unknown = connect(&url).await;
        send_frame(
            &mut unknown,
            json!({
                "type": "hello",
                "protocol": "rtgit-relay/1",
                "repository_id": repo.repository_id,
                "participant_id": "prt_01JBX9A2Q4W6E8R0T2Y4V6J8P0",
                "client_nonce": "unknown",
            }),
        )
        .await;
        let error = recv_json(&mut unknown).await;
        assert_eq!(error["type"], "error");
        assert_eq!(error["code"], "unauthorized");

        let mut invalid = connect(&url).await;
        send_frame(
            &mut invalid,
            json!({
                "type": "hello",
                "protocol": "rtgit-relay/1",
                "repository_id": repo.repository_id,
                "participant_id": repo.participant_id,
                "client_nonce": "invalid",
            }),
        )
        .await;
        assert_eq!(recv_json(&mut invalid).await["type"], "challenge");
        send_frame(
            &mut invalid,
            json!({ "type": "auth", "signature": "not a signature" }),
        )
        .await;
        let error = recv_json(&mut invalid).await;
        assert_eq!(error["type"], "error");
        assert_eq!(error["code"], "unauthorized");
    });
}

#[test]
fn bearer_gate_rejects_missing_token() {
    let repo = Repo::new();
    let (_server, url) = start_relay(
        &repo,
        &["--auth-token-env", "RTGIT_RELAY_TEST_TOKEN"],
        &[("RTGIT_RELAY_TEST_TOKEN", "secret")],
    );
    // The env var is read by the child at startup.
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let result = tokio_tungstenite::connect_async(&url).await;
        assert!(result.is_err(), "unauthenticated upgrade should fail");

        use tokio_tungstenite::tungstenite::client::IntoClientRequest;
        let mut request = url.as_str().into_client_request().unwrap();
        request.headers_mut().insert(
            tokio_tungstenite::tungstenite::http::header::AUTHORIZATION,
            "Bearer secret".parse().unwrap(),
        );
        let (mut socket, _) = tokio_tungstenite::connect_async(request)
            .await
            .expect("authorized upgrade should succeed");
        send_frame(
            &mut socket,
            json!({
                "type": "hello",
                "protocol": "rtgit-relay/1",
                "repository_id": repo.repository_id,
                "participant_id": repo.participant_id,
                "client_nonce": "bearer",
            }),
        )
        .await;
        assert_eq!(recv_json(&mut socket).await["type"], "challenge");
    });
}

#[test]
fn resync_required_when_cursor_leaves_buffer() {
    let repo = Repo::new();
    let (_server, url) = start_relay(&repo, &["--buffer-size", "1"], &[]);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let mut publisher = connect(&url).await;
        handshake(
            &mut publisher,
            &repo,
            &repo.participant_id,
            &repo.private_key,
        )
        .await;
        assert_eq!(recv_json(&mut publisher).await["type"], "welcome");
        let payload = signed_announcement(&repo);
        for index in 0..3 {
            send_frame(
                &mut publisher,
                json!({
                    "type": "event",
                    "repository_id": repo.repository_id,
                    "participant_id": repo.participant_id,
                    "seq": 0,
                    "event_id": format!("evt_resync_{index}"),
                    "received_at": time::OffsetDateTime::now_utc()
                        .format(&time::format_description::well_known::Rfc3339)
                        .unwrap(),
                    "payload": payload,
                }),
            )
            .await;
            recv_type(&mut publisher, "ack").await;
        }

        let mut stale = connect(&url).await;
        send_frame(
            &mut stale,
            json!({
                "type": "hello",
                "protocol": "rtgit-relay/1",
                "repository_id": repo.repository_id,
                "participant_id": repo.participant_id,
                "client_nonce": "stale",
                "after_seq": 0,
            }),
        )
        .await;
        let challenge = recv_json(&mut stale).await;
        let message = format!(
            "rtgit-relay/1\n{}\n{}\n{}\n{}",
            repo.repository_id,
            challenge["relay_nonce"].as_str().unwrap(),
            "stale",
            challenge["issued_at"].as_str().unwrap()
        );
        send_frame(
            &mut stale,
            json!({ "type": "auth", "signature": sign(&repo.private_key, message.as_bytes()) }),
        )
        .await;
        assert_eq!(recv_json(&mut stale).await["type"], "welcome");
        let error = recv_type(&mut stale, "error").await;
        assert_eq!(error["type"], "error");
        assert_eq!(error["code"], "resync_required");
    });
}

#[test]
fn burst_traffic_is_rate_limited() {
    let repo = Repo::new();
    let (_server, url) = start_relay(&repo, &[], &[]);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let mut socket = connect(&url).await;
        handshake(&mut socket, &repo, &repo.participant_id, &repo.private_key).await;
        assert_eq!(recv_json(&mut socket).await["type"], "welcome");
        let payload = signed_announcement(&repo);
        let mut saw_limit = false;
        for index in 0..60 {
            send_frame(
                &mut socket,
                json!({
                    "type": "event",
                    "repository_id": "repo_01JBX8K3ZR5N7Q2M4T6V8W0Y1C",
                    "participant_id": repo.participant_id,
                    "seq": 0,
                    "event_id": format!("evt_burst_{index}"),
                    "received_at": time::OffsetDateTime::now_utc()
                        .format(&time::format_description::well_known::Rfc3339)
                        .unwrap(),
                    "payload": payload,
                }),
            )
            .await;
            let response = recv_json(&mut socket).await;
            if response["code"] == "rate_limited" {
                saw_limit = true;
                break;
            }
        }
        assert!(saw_limit, "burst should hit the per-connection rate limit");
    });
}

#[test]
fn relay_selection_and_tls_policy() {
    let repo = Repo::new();
    let path = repo.root().join(".rtgit/config.json");
    let mut config = read_json(&path);
    config["relays"] = json!([
        { "url": "wss://cloud.example/rtgit", "mode": "cloud", "priority": 5 },
        { "url": "ws://127.0.0.1:8787", "mode": "local", "priority": 10 }
    ]);
    config["relay_policy"] = json!({ "mode": "auto", "require_tls_for_cloud": true });
    fs::write(&path, serde_json::to_string_pretty(&config).unwrap()).unwrap();
    let state = rtgit::validate::State::load(repo.root()).unwrap();
    assert_eq!(
        rtgit::announce::configured_relay(&state, None).as_deref(),
        Some("wss://cloud.example/rtgit")
    );
    git(
        repo.root(),
        &["remote", "add", "origin", "/tmp/rtgit-local"],
    );
    assert_eq!(
        rtgit::announce::configured_relay(&state, None).as_deref(),
        Some("ws://127.0.0.1:8787")
    );
    assert!(rtgit::relay_protocol::validate_relay_url("ws://cloud.example/rtgit", true).is_err());
    assert!(rtgit::relay_protocol::validate_relay_url("ws://127.0.0.1:8787", true).is_ok());
    assert!(rtgit::relay_protocol::validate_relay_url("wss://cloud.example/rtgit", true).is_ok());
}

#[test]
fn mandatory_relay_failure_blocks_session_start() {
    let repo = Repo::new();
    repo.set_relay("ws://127.0.0.1:1");
    let output = rtgit()
        .current_dir(repo.root())
        .args(["session", "start", "--as", &repo.participant_id])
        .output()
        .unwrap();
    assert!(
        !output.status.success(),
        "session start must fail when its configured relay is unreachable"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("relay"),
        "error should mention the relay: {stderr}"
    );
}

#[test]
fn relay_and_config_schemas_accept_typed_entries() {
    let config = json!({
        "protocol": "rtgit/1",
        "repository_id": "repo_01JBX8K3ZR5N7Q2M4T6V8W0Y1C",
        "project_name": "schema-test",
        "relays": [
            "wss://relay.example/rtgit",
            { "url": "ws://127.0.0.1:8787", "mode": "local", "priority": 10 }
        ],
        "relay_policy": { "mode": "auto", "require_tls_for_cloud": true }
    });
    assert!(
        rtgit::schema::validate("config", &config)
            .unwrap()
            .is_empty()
    );

    let hello = json!({
        "type": "hello",
        "protocol": "rtgit-relay/1",
        "repository_id": "repo_01JBX8K3ZR5N7Q2M4T6V8W0Y1C",
        "participant_id": "prt_01JBX9A2Q4W6E8R0T2Y4V6J8P0",
        "client_nonce": "abc"
    });
    assert!(rtgit::schema::validate("relay", &hello).unwrap().is_empty());

    let bad = json!({ "type": "hello", "protocol": "rtgit-relay/1" });
    assert!(!rtgit::schema::validate("relay", &bad).unwrap().is_empty());

    let bad_code = json!({ "type": "error", "code": "made_up", "message": "x" });
    assert!(
        !rtgit::schema::validate("relay", &bad_code)
            .unwrap()
            .is_empty()
    );
}
