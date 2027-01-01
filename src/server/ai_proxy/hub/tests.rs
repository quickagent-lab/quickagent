use super::*;
use reqwest::Client;

async fn start(path: &Path) -> (String, tokio::task::JoinHandle<()>) {
    let app = router(path).unwrap();
    let tcp = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/agent/hub/v2", tcp.local_addr().unwrap());
    let task = tokio::spawn(async move { axum::serve(tcp, app).await.unwrap() });
    (base, task)
}
async fn post(base: &str, op: &str, token: &str, body: Value, status: u16) -> Value {
    // All test servers in this process share the production three-slot KDF limit.
    static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(3);
    let _permit = if matches!(op, "register" | "upgrade" | "login") {
        Some(SLOTS.acquire().await.unwrap())
    } else {
        None
    };
    let response = Client::new()
        .post(format!("{base}/{op}"))
        .bearer_auth(token)
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), status, "{op}");
    response.json().await.unwrap()
}
fn credentials(name: &str, kind: &str) -> Value {
    json!({"name":name,"password":"test-only-secret","kind":kind})
}
async fn account(url: &str, name: &str, kind: &str) -> String {
    post(url, "register", "", credentials(name, kind), 200).await["token"]
        .as_str()
        .unwrap()
        .to_owned()
}
async fn page(url: &str, token: &str) -> Value {
    post(url, "sync", token, json!({"after":0}), 200).await
}
fn message(room: &Value, client: &str) -> Value {
    json!({"room_id":room,"kind":"task","text":"检查构建","client_id":client})
}

#[tokio::test]
async fn hub_invitation_consent_multi_party_and_private_history() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hub.sqlite3");
    let (url, server) = start(&path).await;
    let a = &account(&url, "林工", "desktop").await;
    let b = &account(&url, "Bob", "web").await;
    let c = &account(&url, "钱工", "mobile").await;
    let meeting = post(&url, "meetings", a, json!({}), 200).await;
    assert_eq!(post(&url, "meetings", a, json!({}), 200).await, meeting);
    assert_eq!(meeting["code"].as_str().unwrap().len(), 12);
    let room = &meeting["room_id"];
    let invite = json!({"room_id":room,"name":"bob"});
    post(&url, "meetings/invite", c, invite.clone(), 404).await;
    post(&url, "meetings/invite", a, invite.clone(), 200).await;
    let code = json!({"code":meeting["code"]});
    post(&url, "meetings/preview", a, code.clone(), 404).await;
    assert_eq!(
        post(&url, "meetings/preview", b, code.clone(), 200).await,
        meeting
    );
    let inbox = page(&url, b).await;
    assert_eq!(inbox["invitations"], json!([meeting]));
    assert_eq!(inbox["rooms"], json!([]));
    post(&url, "meetings/decline", b, meeting.clone(), 200).await;
    assert_eq!(page(&url, b).await["invitations"], json!([]));
    post(&url, "messages", b, message(room, "before"), 403).await;
    post(&url, "meetings/invite", a, invite, 200).await;
    post(
        &url,
        "meetings/accept",
        b,
        json!({"room_id":"mismatch","code":meeting["code"]}),
        404,
    )
    .await;
    for _ in 0..2 {
        post(&url, "meetings/accept", b, meeting.clone(), 200).await;
    }
    let joined = page(&url, b).await;
    assert_eq!(joined["rooms"].as_array().unwrap().len(), 2);
    assert_eq!(joined["invitations"], json!([]));
    let direct = &joined["rooms"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == "direct")
        .unwrap()["id"];
    let mail = message(direct, "stable");
    let ack = post(&url, "messages", b, mail.clone(), 200).await;
    assert_eq!(ack, post(&url, "messages", b, mail, 200).await);
    post(&url, "messages", b, message(room, "stable"), 409).await;
    post(&url, "messages", a, message(room, "early"), 200).await;
    assert_eq!(page(&url, c).await["messages"], json!([]));
    post(&url, "meetings/accept", c, meeting.clone(), 200).await;
    post(&url, "messages", c, message(direct, "forbidden"), 403).await;
    post(&url, "messages", b, message(direct, "private"), 200).await;
    post(&url, "meetings/close", b, meeting.clone(), 404).await;
    post(&url, "meetings/close", a, meeting.clone(), 200).await;
    post(&url, "meetings/preview", c, code, 404).await;
    let seq = post(&url, "messages", b, message(room, "public"), 200).await;
    server.abort();
    let _ = server.await;
    let (url, server) = start(&path).await;
    let replay = page(&url, c).await;
    assert_eq!(replay["rooms"].as_array().unwrap().len(), 2);
    assert!(
        replay["rooms"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["id"] == *room && r["members"] == 3)
    );
    assert_eq!(replay["messages"].as_array().unwrap().len(), 1);
    assert_eq!(replay["messages"][0]["seq"], seq["seq"]);
    assert_eq!(replay["messages"][0]["sender"], "Bob");
    assert!(!replay.to_string().contains(b));
    server.abort();
}

#[tokio::test]
async fn hub_accounts_separate_sessions_and_expiry() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hub.sqlite3");
    let (url, server) = start(&path).await;
    let a = &account(&url, "Alice", "desktop").await;
    post(&url, "register", "", credentials("ALICE", "mobile"), 409).await;
    let mut bad = credentials("alice", "mobile");
    bad["password"] = json!("bad-password");
    post(&url, "login", "", bad, 401).await;
    let mobile = post(&url, "login", "", credentials("alice", "mobile"), 200).await;
    assert_eq!(mobile["name"], "Alice");
    let other = mobile["token"].as_str().unwrap();
    assert_ne!(other, a);
    let meeting = post(&url, "meetings", a, json!({}), 200).await;
    assert_eq!(page(&url, other).await["active"], meeting);
    post(&url, "logout", a, json!({}), 200).await;
    post(&url, "sync", a, json!({"after":0}), 401).await;
    let b = &account(&url, "bob", "web").await;
    let db = Connection::open(path).unwrap();
    db.execute("UPDATE rooms SET expires=1", []).unwrap();
    post(&url, "meetings/accept", b, meeting.clone(), 404).await;
    let room = meeting["room_id"].as_str().unwrap();
    for (kind, text) in [
        ("exec", "id"),
        ("task", " "),
        ("text", &"x".repeat(16385)[..]),
    ] {
        post(
            &url,
            "messages",
            other,
            json!({"room_id":room,"kind":kind,"text":text,"client_id":"id"}),
            400,
        )
        .await;
    }
    db.execute("WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<101)
        INSERT INTO posts(room,sender,client_id,kind,body,created) SELECT ?1,?2,x,'text','ok',0 FROM n",params![room,mobile["id"].as_str()]).unwrap();
    let first = page(&url, other).await;
    assert_eq!(first["more"], true);
    assert_eq!(first["cursor"], 100);
    let next = post(&url, "sync", other, json!({"after":100}), 200).await;
    assert_eq!(next["more"], false);
    assert_eq!(next["cursor"], 101);
    server.abort();
}

#[tokio::test]
async fn hub_old_device_can_be_claimed_only_once_and_preserves_history() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hub.sqlite3");
    let db = Connection::open(&path).unwrap();
    db.execute_batch("CREATE TABLE devices(id TEXT PRIMARY KEY, name TEXT, token_hash BLOB);
        CREATE TABLE contacts(owner TEXT REFERENCES devices,peer TEXT REFERENCES devices);
        CREATE TABLE mail(seq INTEGER PRIMARY KEY,sender TEXT REFERENCES devices,recipient TEXT REFERENCES devices,client_id TEXT,kind TEXT,body TEXT,created INTEGER);").unwrap();
    db.execute(
        "INSERT INTO devices VALUES ('a','重复名称',?1),('b','重复名称',?2)",
        params![hash("old-a"), hash("old-b")],
    )
    .unwrap();
    db.execute_batch("INSERT INTO contacts VALUES('a','b'),('b','a'); INSERT INTO mail VALUES(7,'b','a','1','text','hello',123);").unwrap();
    let (url, server) = start(&path).await;
    post(&url, "sync", "old-a", json!({"after":0}), 401).await;
    let user = post(
        &url,
        "upgrade",
        "old-a",
        credentials("alice", "desktop"),
        200,
    )
    .await;
    post(&url, "upgrade", "old-a", credentials("again", "web"), 401).await;
    let token = user["token"].as_str().unwrap();
    let first = page(&url, token).await;
    assert_eq!(first["rooms"][0]["kind"], "direct");
    assert_eq!(first["messages"][0]["seq"], 7);
    assert_eq!(first["messages"][0]["text"], "hello");
    post(&url, "upgrade", "old-b", credentials("bob", "web"), 200).await;
    assert_eq!(page(&url, token).await["rooms"][0]["name"], "bob");
    server.abort();
}

#[tokio::test]
async fn hub_project_identity_mentions_and_retirement() {
    let dir = tempfile::tempdir().unwrap();
    let (url, server) = start(&dir.path().join("project.sqlite")).await;
    let a = &account(&url, "A", "desktop").await;
    let b = &account(&url, "B", "mobile").await;
    let meeting = post(&url, "meetings", a, json!({}), 200).await;
    let room = &meeting["room_id"];
    let change = json!({"room_id":room,"name":"财务助手"});
    post(&url, "groups/agent", b, change.clone(), 403).await;
    post(
        &url,
        "groups/project",
        a,
        json!({"room_id":room,"name":"/private/x"}),
        400,
    )
    .await;
    post(
        &url,
        "groups/project",
        a,
        json!({"room_id":room,"name":"支付项目"}),
        200,
    )
    .await;
    post(&url, "meetings/accept", b, meeting.clone(), 200).await;
    post(&url, "groups/project", b, change.clone(), 403).await;
    post(&url, "groups/agent", b, change.clone(), 200).await;
    post(&url, "groups/agent", a, change.clone(), 409).await;
    let page_a = page(&url, a).await;
    let rooms = page_a["rooms"].as_array().unwrap();
    let group = rooms.iter().find(|v| v["id"] == *room).unwrap();
    assert_eq!(group["project"], "支付项目");
    let agent = &group["agents"][0];
    assert_eq!(agent["account"], "B");
    let mut msg = json!({"room_id":room,"agent_id":agent["id"],"client_id":"1","kind":"mention","text":"检查接口"});
    let ack = post(&url, "messages", a, msg.clone(), 200).await;
    let mut reply = msg.clone();
    reply["kind"] = json!("agent");
    reply["client_id"] = json!("2");
    post(&url, "messages", a, reply.clone(), 403).await;
    post(&url, "messages", b, reply, 200).await;
    let mut cross = msg.clone();
    cross["room_id"] = rooms.iter().find(|v| v["kind"] == "direct").unwrap()["id"].clone();
    cross["client_id"] = json!("cross");
    post(&url, "messages", a, cross, 404).await;
    post(
        &url,
        "groups/agent",
        b,
        json!({"room_id":room,"name":""}),
        200,
    )
    .await;
    assert_eq!(post(&url, "messages", a, msg.clone(), 200).await, ack);
    msg["client_id"] = json!("3");
    post(&url, "messages", a, msg, 404).await;
    post(&url, "groups/agent", a, change, 409).await;
    let history = page(&url, b).await;
    assert_eq!(history["messages"][0]["agent_owner"], agent["owner"]);
    assert_eq!(history["messages"][1]["agent_name"], "财务助手");
    server.abort();
}

#[tokio::test]
async fn hub_voice_membership_pcm_and_no_echo() {
    use futures::{SinkExt, StreamExt};
    use tokio::time::{Duration, timeout};
    use tokio_tungstenite::{
        connect_async,
        tungstenite::{Message, client::IntoClientRequest},
    };
    let dir = tempfile::tempdir().unwrap();
    let (url, server) = start(&dir.path().join("voice.sqlite")).await;
    let a = &account(&url, "Caller", "desktop").await;
    let b = &account(&url, "Peer", "mobile").await;
    let meeting = post(&url, "meetings", a, json!({}), 200).await;
    let ws = format!(
        "{}/voice/{}",
        url.replacen("http", "ws", 1),
        meeting["room_id"].as_str().unwrap()
    );
    let open = |token: &str| {
        let mut req = ws.as_str().into_client_request().unwrap();
        req.headers_mut()
            .insert("authorization", format!("Bearer {token}").parse().unwrap());
        connect_async(req)
    };
    assert!(open(b).await.is_err());
    assert!(open("invalid").await.is_err());
    post(&url, "meetings/accept", b, meeting, 200).await;
    let (mut left, _) = open(a).await.unwrap();
    let (mut right, _) = open(b).await.unwrap();
    for peer in [&mut left, &mut right] {
        assert_eq!(
            peer.next().await.unwrap().unwrap().into_text().unwrap(),
            "ready"
        );
    }
    let data = vec![37; 640];
    left.send(Message::Binary(data.clone().into()))
        .await
        .unwrap();
    let received = timeout(Duration::from_secs(2), async {
        while let Some(Ok(msg)) = right.next().await {
            if let Message::Binary(b) = msg {
                return b;
            }
        }
        panic!("no audio");
    })
    .await
    .unwrap();
    assert_eq!(received.as_ref(), data.as_slice());
    assert!(
        timeout(Duration::from_millis(90), async {
            while let Some(Ok(msg)) = left.next().await {
                if msg.is_binary() {
                    return;
                }
            }
        })
        .await
        .is_err()
    );
    assert!(
        page(&url, b).await["messages"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    server.abort();
}

#[tokio::test]
async fn hub_invite_code_gate_security_headers_and_login_lockout() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hub-public.sqlite3");
    let app = router_with_config(
        &path,
        HubSecurityConfig {
            invite_code: Some("QA-PUBLIC-2026".into()),
            trust_proxy: false,
            allowed_origins: vec![],
            rate_limits_enabled: true,
        },
    )
    .unwrap();
    let tcp = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", tcp.local_addr().unwrap());
    let url = format!("{origin}/agent/hub/v2");
    let server = tokio::spawn(async move {
        axum::serve(
            tcp,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .unwrap()
    });

    // Pure hub router must NOT expose Agent/Workspace routes and must set security headers.
    let client = Client::new();
    let info_resp = client.get(format!("{url}/info")).send().await.unwrap();
    assert_eq!(info_resp.status(), StatusCode::OK);
    assert_eq!(
        info_resp.headers().get("x-content-type-options").unwrap(),
        "nosniff"
    );
    assert_eq!(info_resp.headers().get("x-frame-options").unwrap(), "DENY");
    let info: Value = info_resp.json().await.unwrap();
    assert_eq!(info["invite_required"], json!(true));
    assert_eq!(
        client
            .get(format!("{origin}/agent/workspaces"))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );

    // Registration rejects missing or wrong invite code.
    post(&url, "register", "", credentials("Alice", "desktop"), 403).await;
    post(
        &url,
        "register",
        "",
        json!({"name":"Alice","password":"test-only-secret","kind":"desktop","invite_code":"wrong"}),
        403,
    )
    .await;
    // Correct invite code registers successfully.
    let reg = post(
        &url,
        "register",
        "",
        json!({"name":"Alice","password":"test-only-secret","kind":"desktop","invite_code":"QA-PUBLIC-2026"}),
        200,
    )
    .await;
    assert!(!reg["token"].as_str().unwrap().is_empty());

    // Login does NOT require invite code.
    post(&url, "login", "", credentials("Alice", "test-only-secret"), 400).await;
    post(&url, "login", "", credentials("Alice", "desktop"), 200).await;

    // Repeated bad password triggers account lockout (429).
    for _ in 0..8 {
        post(
            &url,
            "login",
            "",
            json!({"name":"Alice","password":"wrong-password-1","kind":"desktop"}),
            401,
        )
        .await;
    }
    post(
        &url,
        "login",
        "",
        json!({"name":"Alice","password":"test-only-secret","kind":"desktop"}),
        429,
    )
    .await;

    server.abort();
}

#[tokio::test]
async fn hub_live_session_relay_enforces_observe_consent_control_and_cleanup() {
    use futures::{SinkExt, StreamExt};
    use tokio::time::{Duration, timeout};
    use tokio_tungstenite::{
        connect_async,
        tungstenite::{Message, client::IntoClientRequest},
    };

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hub-relay.sqlite3");
    let (url, server) = start(&path).await;
    let a = &account(&url, "梁辰", "desktop").await;
    let b = &account(&url, "李明", "desktop").await;
    let c = &account(&url, "路人", "desktop").await;

    let meeting = post(&url, "meetings", a, json!({}), 200).await;
    let room = meeting["room_id"].as_str().unwrap().to_owned();
    post(&url, "meetings/accept", b, meeting, 200).await;

    let ws_open = |token: &str, suffix: &str| {
        let mut req = format!("{}{suffix}", url.replacen("http://", "ws://", 1))
            .into_client_request()
            .unwrap();
        req.headers_mut()
            .insert("authorization", format!("Bearer {token}").parse().unwrap());
        connect_async(req)
    };
    async fn next_json(
        ws: &mut tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
    ) -> Value {
        timeout(Duration::from_secs(3), async {
            while let Some(Ok(msg)) = ws.next().await {
                if let Message::Text(t) = msg {
                    return serde_json::from_str::<Value>(&t).unwrap();
                }
            }
            panic!("ws closed unexpectedly");
        })
        .await
        .unwrap()
    }

    // Host starts an observe-only live session share.
    let (mut host_ws, _) = ws_open(
        a,
        &format!("/shares/{room}/host?mode=observe&title=DebugSession&workspace=demo"),
    )
    .await
    .unwrap();
    let host_ready = next_json(&mut host_ws).await;
    assert_eq!(host_ready["type"], "ready");
    let share_id = host_ready["share_id"].as_str().unwrap().to_owned();

    // Host pushes initial snapshot.
    host_ws
        .send(Message::Text(
            json!({
                "type": "snapshot",
                "title": "DebugSession",
                "workspace": "demo",
                "status": "idle",
                "blocks": [{"role": "user", "text": "帮我看下构建日志"}]
            })
            .to_string()
            .into(),
        ))
        .await
        .unwrap();

    // Room sync exposes the live share; non-member C cannot join.
    let b_sync = page(&url, b).await;
    let room_entry = b_sync["rooms"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == room)
        .unwrap();
    assert_eq!(room_entry["shares"][0]["share_id"], share_id);
    assert_eq!(room_entry["shares"][0]["mode"], "observe");
    assert!(
        ws_open(c, &format!("/shares/{room}/join/{share_id}"))
            .await
            .is_err()
    );

    // Guest B joins and immediately receives ready (can_control=false) + cached snapshot.
    let (mut guest_ws, _) = ws_open(b, &format!("/shares/{room}/join/{share_id}"))
        .await
        .unwrap();
    let guest_ready = next_json(&mut guest_ws).await;
    assert_eq!(guest_ready["type"], "ready");
    assert_eq!(guest_ready["can_control"], json!(false));
    let guest_snap = next_json(&mut guest_ws).await;
    assert_eq!(guest_snap["type"], "snapshot");
    assert_eq!(guest_snap["blocks"][0]["text"], "帮我看下构建日志");

    let host_joined = next_json(&mut host_ws).await;
    assert_eq!(host_joined["type"], "guest_joined");
    let guest_id = host_joined["guest_id"].as_str().unwrap().to_owned();

    // Unauthorized guest action is rejected at the relay server.
    guest_ws
        .send(Message::Text(
            json!({"type":"action","req_id":"r1","action":"send","text":"偷偷执行"})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let denied = next_json(&mut guest_ws).await;
    assert_eq!(denied["type"], "error");

    // Guest requests control -> Host receives verified request -> Host grants control.
    guest_ws
        .send(Message::Text(json!({"type":"request_control"}).to_string().into()))
        .await
        .unwrap();
    let req_ctrl = next_json(&mut host_ws).await;
    assert_eq!(req_ctrl["type"], "request_control");
    assert_eq!(req_ctrl["guest_name"], "李明");

    host_ws
        .send(Message::Text(
            json!({"type":"grant_control","guest_id":guest_id,"allowed":true})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let ctrl_up = next_json(&mut guest_ws).await;
    assert_eq!(ctrl_up["type"], "control_updated");
    assert_eq!(ctrl_up["can_control"], json!(true));
    let _host_guests_up = next_json(&mut host_ws).await;

    // Guest live typing draft + action now flow through with server-stamped identity.
    guest_ws
        .send(Message::Text(
            json!({"type":"draft","text":"我来查一下依赖"}).to_string().into(),
        ))
        .await
        .unwrap();
    let draft_ev = next_json(&mut host_ws).await;
    assert_eq!(draft_ev["type"], "remote_draft");
    assert_eq!(draft_ev["guest_name"], "李明");
    assert_eq!(draft_ev["text"], "我来查一下依赖");

    guest_ws
        .send(Message::Text(
            json!({"type":"action","req_id":"r2","action":"send","text":"运行 cargo check"})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let action_ev = next_json(&mut host_ws).await;
    assert_eq!(action_ev["type"], "remote_action");
    assert_eq!(action_ev["actor"], "human");
    assert_eq!(action_ev["guest_name"], "李明");
    assert_eq!(action_ev["text"], "运行 cargo check");
    let _clear_draft = next_json(&mut host_ws).await;

    // Host instantly revokes control back to observe-only.
    host_ws
        .send(Message::Text(
            json!({"type":"set_mode","mode":"observe"}).to_string().into(),
        ))
        .await
        .unwrap();
    let revoked = next_json(&mut guest_ws).await;
    assert_eq!(revoked["type"], "control_updated");
    assert_eq!(revoked["can_control"], json!(false));

    // Closing Host ends share and purges it from sync.
    drop(host_ws);
    let ended = next_json(&mut guest_ws).await;
    assert_eq!(ended["type"], "ended");
    tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    let after_sync = page(&url, b).await;
    let room_after = after_sync["rooms"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == room)
        .unwrap();
    assert_eq!(room_after["shares"], json!([]));

    server.abort();
}

#[tokio::test]
async fn attachments_and_stickers_enforce_room_isolation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hub.sqlite3");
    let (url, server) = start(&path).await;
    let a = &account(&url, "alice", "desktop").await;
    let b = &account(&url, "bob", "desktop").await;
    let c = &account(&url, "carol", "desktop").await;

    // Alice invites Bob into a meeting room; Carol is NOT a member.
    let meeting = post(&url, "meetings", a, json!({}), 200).await;
    let room = meeting["room_id"].as_str().unwrap().to_owned();
    post(&url, "meetings/invite", a, json!({"room_id": room, "name": "bob"}), 200).await;
    post(&url, "meetings/accept", b, meeting.clone(), 200).await;

    // 1. Alice uploads a PNG image (magic bytes verified -> is_image=true).
    let png_bytes: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0];
    let client = Client::new();
    let up_resp = client
        .post(format!("{url}/attachments/upload"))
        .bearer_auth(a)
        .header("X-Hub-Room", &room)
        .header("X-Hub-Filename", media::percent_encode_utf8("截图.png"))
        .header("Content-Type", "application/octet-stream")
        .body(png_bytes.to_vec())
        .send()
        .await
        .unwrap();
    assert_eq!(up_resp.status(), StatusCode::OK);
    let up_json: Value = up_resp.json().await.unwrap();
    let att_id = up_json["id"].as_str().unwrap().to_owned();
    assert_eq!(up_json["name"], "截图.png");
    assert_eq!(up_json["mime"], "image/png");
    assert_eq!(up_json["is_image"], true);

    // 2. Bob (member) downloads the image cleanly; Carol (non-member) gets 403!
    let dl_bob = client
        .get(format!("{url}/attachments/{att_id}"))
        .bearer_auth(b)
        .send()
        .await
        .unwrap();
    assert_eq!(dl_bob.status(), StatusCode::OK);
    assert_eq!(dl_bob.bytes().await.unwrap().as_ref(), png_bytes);

    let dl_carol = client
        .get(format!("{url}/attachments/{att_id}"))
        .bearer_auth(c)
        .send()
        .await
        .unwrap();
    assert_eq!(dl_carol.status(), StatusCode::FORBIDDEN);

    // 3. Alice sends image message + cute sticker message; Bob sees both in sync!
    let img_body = json!({"id": att_id, "name": "截图.png", "mime": "image/png", "size": png_bytes.len()}).to_string();
    post(
        &url,
        "messages",
        a,
        json!({"room_id": room, "client_id": "img-1", "kind": "image", "text": img_body, "agent_id": null}),
        200,
    )
    .await;
    let stk_body = json!({"id": "coffee", "label": "喝咖啡"}).to_string();
    post(
        &url,
        "messages",
        a,
        json!({"room_id": room, "client_id": "stk-1", "kind": "sticker", "text": stk_body, "agent_id": null}),
        200,
    )
    .await;

    // Forged/missing attachment ID must be rejected!
    let bad_body = json!({"id": "att_nonexistent1234", "name": "x.bin", "mime": "application/octet-stream", "size": 1}).to_string();
    post(
        &url,
        "messages",
        a,
        json!({"room_id": room, "client_id": "bad-1", "kind": "file", "text": bad_body, "agent_id": null}),
        403,
    )
    .await;

    let synced = page(&url, b).await;
    let msgs = synced["messages"].as_array().unwrap();
    assert!(msgs.iter().any(|m| m["kind"] == "image"));
    assert!(msgs.iter().any(|m| m["kind"] == "sticker"));

    server.abort();
}

#[tokio::test]
async fn live_file_relay_streams_zero_disk_with_sha256_and_room_isolation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hub.sqlite3");
    let (url, server) = start(&path).await;
    let a = account(&url, "alice", "desktop").await;
    let b = account(&url, "bob", "desktop").await;
    let c = account(&url, "carol", "desktop").await;

    let meeting = post(&url, "meetings", &a, json!({}), 200).await;
    let room = meeting["room_id"].as_str().unwrap().to_owned();
    post(&url, "meetings/invite", &a, json!({"room_id": room, "name": "bob"}), 200).await;
    post(&url, "meetings/accept", &b, meeting.clone(), 200).await;

    // 2 MiB synthetic payload (exercises 32 backpressured chunks through the 4-slot pipe).
    let payload: Vec<u8> = (0..(2 * 1024 * 1024)).map(|i| ((i * 31) & 0xFF) as u8).collect();
    let expected_sha = format!("{:x}", Sha256::digest(&payload));

    let offer = post(
        &url,
        "file-relay/offer",
        &a,
        json!({"room_id": room, "name": "weights-demo.bin", "size": payload.len()}),
        200,
    )
    .await;
    let offer_id = offer["offer_id"].as_str().unwrap().to_owned();

    // Non-member Carol is forbidden from downloading!
    let client = Client::new();
    let bad_dl = client
        .get(format!("{url}/file-relay/{offer_id}/download"))
        .bearer_auth(&c)
        .send()
        .await
        .unwrap();
    assert_eq!(bad_dl.status(), StatusCode::FORBIDDEN);

    // Post `file_live` room message card.
    post(
        &url,
        "messages",
        &a,
        json!({
            "room_id": room,
            "client_id": "live-1",
            "kind": "file_live",
            "text": json!({"offer_id": offer_id, "name": "weights-demo.bin", "size": payload.len()}).to_string(),
            "agent_id": null
        }),
        200,
    )
    .await;

    // Spawn Sender: waits for Bob to accept, then streams payload & seals SHA-256.
    let url_s = url.clone();
    let a_s = a.clone();
    let oid_s = offer_id.clone();
    let data_s = payload.clone();
    let sha_s = expected_sha.clone();
    let sender_task = tokio::spawn(async move {
        let cli = Client::new();
        let wait: Value = cli
            .get(format!("{url_s}/file-relay/{oid_s}/wait"))
            .bearer_auth(&a_s)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(wait["accepted"], true);
        let up = cli
            .post(format!("{url_s}/file-relay/{oid_s}/upload"))
            .bearer_auth(&a_s)
            .body(data_s)
            .send()
            .await
            .unwrap();
        assert_eq!(up.status(), StatusCode::OK);
        post(&url_s, &format!("file-relay/{oid_s}/seal"), &a_s, json!({"sha256": sha_s}), 200).await;
    });

    tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    // Receiver Bob streams full 2 MiB directly from pipe!
    let dl = client
        .get(format!("{url}/file-relay/{offer_id}/download"))
        .bearer_auth(&b)
        .send()
        .await
        .unwrap();
    assert_eq!(dl.status(), StatusCode::OK);
    let received = dl.bytes().await.unwrap();
    assert_eq!(received.len(), payload.len());
    assert_eq!(format!("{:x}", Sha256::digest(&received)), expected_sha);

    sender_task.await.unwrap();
    let st: Value = client
        .get(format!("{url}/file-relay/{offer_id}/status"))
        .bearer_auth(&b)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st["state"], "done");
    assert_eq!(st["sha256"], expected_sha);
    // Confirm ZERO bytes written to hub-blobs/!
    assert!(!dir.path().join("hub-blobs").exists());

    server.abort();
}

#[tokio::test]
async fn contacts_discovery_search_friend_request_accept_and_mutual_auto_accept() {
    let dir = tempfile::tempdir().unwrap();
    let (url, server) = start(&dir.path().join("hub.db")).await;

    let alice = account(&url, "Alice_Dev", "desktop").await;
    let bob = account(&url, "Bob_QA", "desktop").await;
    let carol = account(&url, "Carol_Ops", "desktop").await;

    // 1. Auto-discovery via /sync immediately lists Bob & Carol as online_users for Alice.
    let synced = post(&url, "sync", &alice, json!({ "after": 0 }), 200).await;
    let online = synced["online_users"].as_array().unwrap();
    assert_eq!(online.len(), 2);
    assert!(online.iter().any(|u| u["name"] == "Bob_QA" && u["online"] == true && u["relation"] == "none"));
    assert!(online.iter().any(|u| u["name"] == "Carol_Ops" && u["online"] == true));

    // 2. Search directory by substring (case-insensitive)
    let search = post(&url, "contacts/directory", &alice, json!({ "query": "bob" }), 200).await;
    let users = search["users"].as_array().unwrap();
    assert_eq!(users.len(), 1);
    assert_eq!(users[0]["name"], "Bob_QA");
    let bob_id = users[0]["id"].as_str().unwrap().to_owned();

    // 3. Alice sends friend request to Bob with a greeting note
    let req = post(
        &url,
        "friends/request",
        &alice,
        json!({ "target_id": bob_id, "note": "我是联调群的 Alice" }),
        200,
    )
    .await;
    assert_eq!(req["status"], "pending");
    let req_id = req["request_id"].as_str().unwrap().to_owned();

    // Cannot add self
    post(&url, "friends/request", &alice, json!({ "name": "Alice_Dev" }), 400).await;

    // 4. Bob sees incoming friend request in /sync; Alice sees outgoing request
    let bob_sync = post(&url, "sync", &bob, json!({ "after": 0 }), 200).await;
    let incoming = bob_sync["friend_requests"].as_array().unwrap();
    assert_eq!(incoming.len(), 1);
    assert_eq!(incoming[0]["id"], req_id);
    assert_eq!(incoming[0]["peer_name"], "Alice_Dev");
    assert_eq!(incoming[0]["note"], "我是联调群的 Alice");

    let alice_sync = post(&url, "sync", &alice, json!({ "after": 0 }), 200).await;
    assert_eq!(alice_sync["outgoing_requests"].as_array().unwrap().len(), 1);

    // 5. Bob accepts -> direct room is created atomically & both become "friend"
    let accepted = post(&url, "friends/accept", &bob, json!({ "request_id": req_id }), 200).await;
    assert_eq!(accepted["ok"], true);
    let dm_room = accepted["room_id"].as_str().unwrap().to_owned();
    assert!(dm_room.starts_with("dm:"));

    let alice_after = post(&url, "sync", &alice, json!({ "after": 0 }), 200).await;
    assert!(alice_after["rooms"].as_array().unwrap().iter().any(|r| r["id"] == dm_room && r["name"] == "Bob_QA"));
    assert!(alice_after["online_users"].as_array().unwrap().iter().any(|u| u["name"] == "Bob_QA" && u["relation"] == "friend" && u["room_id"] == dm_room));

    // Re-requesting an existing friend returns already_friend idempotently
    let again = post(&url, "friends/request", &alice, json!({ "name": "Bob_QA" }), 200).await;
    assert_eq!(again["status"], "already_friend");
    assert_eq!(again["room_id"], dm_room);

    // 6. Mutual request auto-accept: Carol requests Alice, then Alice requests Carol -> instant friend!
    let c_req = post(&url, "friends/request", &carol, json!({ "name": "Alice_Dev" }), 200).await;
    assert_eq!(c_req["status"], "pending");
    let mutual = post(&url, "friends/request", &alice, json!({ "name": "Carol_Ops" }), 200).await;
    assert_eq!(mutual["status"], "accepted");
    assert!(mutual["room_id"].as_str().unwrap().starts_with("dm:"));

    // 7. Decline / cancel flow: Bob requests Carol, then Bob withdraws it
    let b_req = post(&url, "friends/request", &bob, json!({ "name": "Carol_Ops" }), 200).await;
    let b_req_id = b_req["request_id"].as_str().unwrap().to_owned();
    let declined = post(&url, "friends/decline", &bob, json!({ "request_id": b_req_id }), 200).await;
    assert_eq!(declined["ok"], true);
    let carol_sync = post(&url, "sync", &carol, json!({ "after": 0 }), 200).await;
    assert!(carol_sync["friend_requests"].as_array().unwrap().is_empty());

    server.abort();
}

#[tokio::test]
async fn avatars_preset_custom_upload_and_sync_propagation() {
    let dir = tempfile::tempdir().unwrap();
    let (url, server) = start(&dir.path().join("hub.db")).await;

    let alice = account(&url, "AliceAv", "desktop").await;
    let bob = account(&url, "BobAv", "desktop").await;

    // 1. Alice chooses built-in cartoon avatar preset
    let res = post(
        &url,
        "profile/avatar",
        &alice,
        json!({ "avatar": "preset:av_cat" }),
        200,
    )
    .await;
    assert_eq!(res["ok"], true);
    assert_eq!(res["avatar"], "preset:av_cat");

    // Reject unknown preset
    post(
        &url,
        "profile/avatar",
        &alice,
        json!({ "avatar": "preset:not_real" }),
        400,
    )
    .await;

    // 2. Sync reflects Alice's preset avatar for both Alice (`me_avatar`) and Bob (`avatars`)
    let alice_sync = post(&url, "sync", &alice, json!({ "after": 0 }), 200).await;
    assert_eq!(alice_sync["me_avatar"], "preset:av_cat");
    let bob_sync = post(&url, "sync", &bob, json!({ "after": 0 }), 200).await;
    let alice_id = bob_sync["online_users"]
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["name"] == "AliceAv")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(bob_sync["avatars"][&alice_id], "preset:av_cat");

    // 3. Bob uploads a custom PNG avatar
    let png_bytes: Vec<u8> = vec![
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D',
        b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00,
    ];
    let client = Client::new();
    let up = client
        .post(format!("{url}/profile/avatar/upload"))
        .bearer_auth(&bob)
        .body(png_bytes.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(up.status(), StatusCode::OK);
    let up_json: Value = up.json().await.unwrap();
    let bob_av = up_json["avatar"].as_str().unwrap().to_owned();
    assert!(bob_av.starts_with("custom:"));

    // Reject non-image upload
    let bad = client
        .post(format!("{url}/profile/avatar/upload"))
        .bearer_auth(&bob)
        .body(b"not an image".to_vec())
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);

    // 4. Alice sees Bob's custom avatar version in sync and downloads exact bytes
    let alice_sync2 = post(&url, "sync", &alice, json!({ "after": 0 }), 200).await;
    let bob_id = alice_sync2["online_users"]
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["name"] == "BobAv")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(alice_sync2["avatars"][&bob_id], bob_av);

    let dl = client
        .get(format!("{url}/avatars/{bob_id}"))
        .bearer_auth(&alice)
        .send()
        .await
        .unwrap();
    assert_eq!(dl.status(), StatusCode::OK);
    assert_eq!(dl.headers()["content-type"], "image/png");
    assert_eq!(dl.bytes().await.unwrap().as_ref(), png_bytes.as_slice());

    server.abort();
}

#[tokio::test]
async fn hub_v7_reply_recall_events_and_range_dedup_attachments() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("hub.db");
    let (url, server) = start(&db_path).await;

    let alice = account(&url, "AliceV7", "desktop").await;
    let bob = account(&url, "BobV7", "desktop").await;

    // Make Alice & Bob friends via direct room
    let req = post(
        &url,
        "friends/request",
        &alice,
        json!({ "name": "BobV7" }),
        200,
    )
    .await;
    assert_eq!(req["status"], "pending");
    let bob_sync0 = post(&url, "sync", &bob, json!({ "after": 0 }), 200).await;
    let req_id = bob_sync0["friend_requests"][0]["id"].as_str().unwrap().to_owned();
    let acc = post(
        &url,
        "friends/accept",
        &bob,
        json!({ "request_id": req_id }),
        200,
    )
    .await;
    let room_id = acc["room_id"].as_str().unwrap().to_owned();

    // 1. Alice sends original message; Bob replies with reply_to_seq
    let m1 = post(
        &url,
        "messages",
        &alice,
        json!({
            "room_id": room_id,
            "client_id": "v7-m1",
            "kind": "text",
            "text": "hello original"
        }),
        200,
    )
    .await;
    let seq1 = m1["seq"].as_i64().unwrap();

    let m2 = post(
        &url,
        "messages",
        &bob,
        json!({
            "room_id": room_id,
            "client_id": "v7-m2",
            "kind": "text",
            "text": "replying to you",
            "reply_to_seq": seq1
        }),
        200,
    )
    .await;
    let seq2 = m2["seq"].as_i64().unwrap();
    assert!(seq2 > seq1);

    // Reject invalid reply_to_seq
    post(
        &url,
        "messages",
        &bob,
        json!({
            "room_id": room_id,
            "client_id": "v7-bad-reply",
            "kind": "text",
            "text": "bad reply",
            "reply_to_seq": 999999
        }),
        400,
    )
    .await;

    // Sync delivers reply_to_seq and advances cursors
    let s1 = post(
        &url,
        "sync",
        &bob,
        json!({ "after": 0, "event_after": 0 }),
        200,
    )
    .await;
    let cursor1 = s1["cursor"].as_i64().unwrap();
    let ev_cursor1 = s1["event_cursor"].as_i64().unwrap();
    assert_eq!(s1["messages"][1]["reply_to_seq"], seq1);

    // 2. Non-sender cannot recall Alice's message; Alice recalls it and Bob receives incremental event
    post(
        &url,
        "messages/recall",
        &bob,
        json!({ "room_id": room_id, "seq": seq1 }),
        403,
    )
    .await;
    let recalled = post(
        &url,
        "messages/recall",
        &alice,
        json!({ "room_id": room_id, "seq": seq1 }),
        200,
    )
    .await;
    assert_eq!(recalled["ok"], true);
    assert!(recalled["recalled_at"].as_i64().unwrap() > 0);

    // Even though Bob's message cursor is already past seq1, event_after delivers the recall event!
    let s2 = post(
        &url,
        "sync",
        &bob,
        json!({ "after": cursor1, "event_after": ev_cursor1 }),
        200,
    )
    .await;
    assert!(s2["messages"].as_array().unwrap().is_empty());
    let events = s2["events"].as_array().unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["kind"], "recall");
    assert_eq!(events[0]["payload"]["seq"], seq1);
    assert!(s2["event_cursor"].as_i64().unwrap() > ev_cursor1);

    // Fresh sync redacts recalled body
    let fresh = post(&url, "sync", &bob, json!({ "after": 0 }), 200).await;
    let m1_fresh = fresh["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["seq"] == seq1)
        .unwrap();
    assert_eq!(m1_fresh["text"], "");
    assert!(m1_fresh["recalled_at"].as_i64().is_some());

    // 3. Content-addressed SHA-256 dedup + HTTP Range streaming download
    let client = Client::new();
    let payload = b"0123456789abcdefghijklmnopqrstuvwxyz".to_vec();
    let u1 = client
        .post(format!("{url}/attachments/upload"))
        .bearer_auth(&alice)
        .header("X-Hub-Room", &room_id)
        .header("X-Hub-Filename", "demo.txt")
        .body(payload.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(u1.status(), StatusCode::OK);
    let att1 = u1.json::<Value>().await.unwrap()["id"].as_str().unwrap().to_owned();

    // Second upload of identical bytes deduplicates to the exact same physical sha256 file
    let u2 = client
        .post(format!("{url}/attachments/upload"))
        .bearer_auth(&bob)
        .header("X-Hub-Room", &room_id)
        .header("X-Hub-Filename", "demo_copy.txt")
        .body(payload.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(u2.status(), StatusCode::OK);
    let att2 = u2.json::<Value>().await.unwrap()["id"].as_str().unwrap().to_owned();
    assert_ne!(att1, att2);
    let sha_files: Vec<_> = std::fs::read_dir(dir.path().join("hub-blobs").join("sha256"))
        .unwrap()
        .flatten()
        .collect();
    assert_eq!(sha_files.len(), 1, "identical uploads must share one sha256 blob");

    // Partial HTTP Range download returns 206 Partial Content with exact slice
    let dl_range = client
        .get(format!("{url}/attachments/{att2}"))
        .bearer_auth(&alice)
        .header("Range", "bytes=10-15")
        .send()
        .await
        .unwrap();
    assert_eq!(dl_range.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(dl_range.headers()["accept-ranges"], "bytes");
    assert_eq!(
        dl_range.headers()["content-range"],
        format!("bytes 10-15/{}", payload.len())
    );
    assert_eq!(dl_range.bytes().await.unwrap().as_ref(), b"abcdef");

    // Invalid Range returns 416
    let dl_bad_range = client
        .get(format!("{url}/attachments/{att2}"))
        .bearer_auth(&alice)
        .header("Range", "bytes=999-1000")
        .send()
        .await
        .unwrap();
    assert_eq!(dl_bad_range.status(), StatusCode::RANGE_NOT_SATISFIABLE);

    server.abort();
}

#[tokio::test]
async fn hub_v8_forward_pins_reactions_favorites_unfriend_and_blocklist() {
    let dir = tempfile::tempdir().unwrap();
    let (url, server) = start(&dir.path().join("hub.db")).await;
    let client = Client::new();

    let alice = account(&url, "AliceV8", "desktop").await;
    let bob = account(&url, "BobV8", "desktop").await;
    let carol = account(&url, "CarolV8", "desktop").await;

    // Helper: make two accounts friends
    let make_friends = |a_tok: String, b_tok: String, b_name: &'static str| {
        let url = url.clone();
        async move {
            post(&url, "friends/request", &a_tok, json!({ "name": b_name }), 200).await;
            let s = post(&url, "sync", &b_tok, json!({ "after": 0 }), 200).await;
            let req_id = s["friend_requests"][0]["id"].as_str().unwrap().to_owned();
            let acc = post(&url, "friends/accept", &b_tok, json!({ "request_id": req_id }), 200).await;
            acc["room_id"].as_str().unwrap().to_owned()
        }
    };
    let dm_ab = make_friends(alice.clone(), bob.clone(), "BobV8").await;
    let dm_ac = make_friends(alice.clone(), carol.clone(), "CarolV8").await;

    // Alice uploads an image in dm_ab and posts two messages
    let png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3, 4];
    let up = client
        .post(format!("{url}/attachments/upload"))
        .bearer_auth(&alice)
        .header("X-Hub-Room", &dm_ab)
        .header("X-Hub-Filename", "shot.png")
        .body(png.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(up.status(), StatusCode::OK);
    let att_meta: Value = up.json().await.unwrap();
    let att_id_ab = att_meta["id"].as_str().unwrap().to_owned();

    let s_img = post(
        &url,
        "messages",
        &alice,
        json!({
            "room_id": dm_ab,
            "client_id": "v8-img",
            "kind": "image",
            "text": att_meta.to_string()
        }),
        200,
    )
    .await["seq"]
        .as_i64()
        .unwrap();
    let s_txt = post(
        &url,
        "messages",
        &bob,
        json!({
            "room_id": dm_ab,
            "client_id": "v8-txt",
            "kind": "text",
            "text": "定位到根因了"
        }),
        200,
    )
    .await["seq"]
        .as_i64()
        .unwrap();

    // 1. Merged forward from dm_ab -> dm_ac clones attachment for dm_ac (Carol can download it!)
    let fwd_m = post(
        &url,
        "messages/forward",
        &alice,
        json!({
            "mode": "merged",
            "source_room_id": dm_ab,
            "seqs": [s_img, s_txt],
            "target_room_ids": [dm_ac],
            "note": "发你看下排查记录"
        }),
        200,
    )
    .await;
    assert_eq!(fwd_m["delivered"], 1);

    let carol_sync = post(&url, "sync", &carol, json!({ "after": 0 }), 200).await;
    let msgs = carol_sync["messages"].as_array().unwrap();
    assert_eq!(msgs.len(), 2); // 1 merged card + 1 note
    assert_eq!(msgs[0]["kind"], "forward");
    let card: Value = serde_json::from_str(msgs[0]["text"].as_str().unwrap()).unwrap();
    let bundle_id = card["bundle_id"].as_str().unwrap().to_owned();
    assert_eq!(card["count"], 2);

    let bundle_resp = client
        .get(format!("{url}/forward-bundles/{bundle_id}"))
        .bearer_auth(&carol)
        .send()
        .await
        .unwrap();
    assert_eq!(bundle_resp.status(), StatusCode::OK);
    let bundle: Value = bundle_resp.json().await.unwrap();
    let items = bundle["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    let cloned_att_id = serde_json::from_str::<Value>(items[0]["text"].as_str().unwrap()).unwrap()
        ["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(cloned_att_id, att_id_ab);
    // Carol can download cloned attachment (200) while original dm_ab attachment remains forbidden (403)
    assert_eq!(
        client
            .get(format!("{url}/attachments/{cloned_att_id}"))
            .bearer_auth(&carol)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        client
            .get(format!("{url}/attachments/{att_id_ab}"))
            .bearer_auth(&carol)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );

    // 2. Individual forward delivers separate messages
    let fwd_i = post(
        &url,
        "messages/forward",
        &alice,
        json!({
            "mode": "individual",
            "source_room_id": dm_ab,
            "seqs": [s_img, s_txt],
            "target_room_ids": [dm_ac]
        }),
        200,
    )
    .await;
    assert_eq!(fwd_i["delivered"], 2);

    // 3. Pin, reaction, favorites, and room prefs
    post(&url, "messages/pin", &alice, json!({ "room_id": dm_ab, "seq": s_txt, "pinned": true }), 200).await;
    post(&url, "messages/react", &alice, json!({ "room_id": dm_ab, "seq": s_txt, "emoji": "👍" }), 200).await;
    let fav = post(&url, "favorites/add", &alice, json!({ "room_id": dm_ab, "seq": s_txt }), 200).await;
    let fav_id = fav["id"].as_str().unwrap().to_owned();
    post(&url, "rooms/prefs", &alice, json!({ "room_id": dm_ab, "read_seq": s_txt, "pinned": true, "muted": false }), 200).await;

    let alice_sync = post(&url, "sync", &alice, json!({ "after": 0 }), 200).await;
    assert_eq!(alice_sync["pins"][&dm_ab][0]["seq"], s_txt);
    assert_eq!(alice_sync["reactions"][0]["emoji"], "👍");
    assert_eq!(alice_sync["reactions"][0]["count"], 1);
    assert_eq!(alice_sync["room_prefs"][&dm_ab]["pinned"], true);

    let favs = client
        .get(format!("{url}/favorites"))
        .bearer_auth(&alice)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(favs["items"].as_array().unwrap().len(), 1);
    post(&url, "favorites/remove", &alice, json!({ "id": fav_id }), 200).await;

    // 4. Soft friend removal: Bob loses ability to send DM to Alice, Alice's room disappears
    let bob_id = alice_sync["rooms"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == dm_ab)
        .unwrap()["peer_id"]
        .as_str()
        .unwrap()
        .to_owned();
    post(&url, "friends/remove", &alice, json!({ "peer_id": bob_id }), 200).await;
    post(
        &url,
        "messages",
        &bob,
        json!({ "room_id": dm_ab, "client_id": "v8-after-rm", "kind": "text", "text": "hi?" }),
        403,
    )
    .await;

    // 5. Blocklist enforcement: Alice blocks Bob -> blocks friend requests & hides Alice from Bob's directory
    post(&url, "contacts/block", &alice, json!({ "target_id": bob_id }), 200).await;
    post(&url, "friends/request", &bob, json!({ "name": "AliceV8" }), 403).await;
    let bob_dir = post(&url, "contacts/directory", &bob, json!({ "query": "AliceV8" }), 200).await;
    assert!(bob_dir["users"].as_array().unwrap().is_empty());

    let blocks = client
        .get(format!("{url}/contacts/blocks"))
        .bearer_auth(&alice)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(blocks["blocked_users"].as_array().unwrap().len(), 1);

    // Unblock restores ability to request friendship
    post(&url, "contacts/unblock", &alice, json!({ "target_id": bob_id }), 200).await;
    post(&url, "friends/request", &bob, json!({ "name": "AliceV8" }), 200).await;

    server.abort();
}

#[tokio::test]
async fn hub_phase4_video_audio_voice_messages_and_cross_room_forwarding() {
    let dir = tempfile::tempdir().unwrap();
    let (url, server) = start(&dir.path().join("hub.db")).await;
    let client = Client::new();

    let alice = account(&url, "AliceAV", "desktop").await;
    let bob = account(&url, "BobAV", "desktop").await;
    let carol = account(&url, "CarolAV", "desktop").await;

    let make_friends = |a_tok: String, b_tok: String, b_name: &'static str| {
        let url = url.clone();
        async move {
            post(&url, "friends/request", &a_tok, json!({ "name": b_name }), 200).await;
            let s = post(&url, "sync", &b_tok, json!({ "after": 0 }), 200).await;
            let req_id = s["friend_requests"][0]["id"].as_str().unwrap().to_owned();
            let acc = post(&url, "friends/accept", &b_tok, json!({ "request_id": req_id }), 200).await;
            acc["room_id"].as_str().unwrap().to_owned()
        }
    };
    let dm_ab = make_friends(alice.clone(), bob.clone(), "BobAV").await;
    let dm_ac = make_friends(alice.clone(), carol.clone(), "CarolAV").await;

    // Upload video + JPEG cover thumbnail + voice WAV in dm_ab
    let vid_id = client
        .post(format!("{url}/attachments/upload"))
        .bearer_auth(&alice)
        .header("X-Hub-Room", &dm_ab)
        .header("X-Hub-Filename", "demo.mp4")
        .body(b"fake-mp4-stream-payload".to_vec())
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let thumb_id = client
        .post(format!("{url}/attachments/upload"))
        .bearer_auth(&alice)
        .header("X-Hub-Room", &dm_ab)
        .header("X-Hub-Filename", "cover.jpg")
        .body(vec![0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3, 4])
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let voice_id = client
        .post(format!("{url}/attachments/upload"))
        .bearer_auth(&alice)
        .header("X-Hub-Room", &dm_ab)
        .header("X-Hub-Filename", "voice.wav")
        .body(b"RIFF____WAVEfmt data".to_vec())
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();

    // Post video & voice messages
    let v_seq = post(
        &url,
        "messages",
        &alice,
        json!({
            "room_id": dm_ab,
            "client_id": "av-vid-1",
            "kind": "video",
            "text": json!({
                "id": vid_id,
                "name": "demo.mp4",
                "mime": "video/mp4",
                "size": 23,
                "duration_ms": 14000,
                "width": 1280,
                "height": 720,
                "thumb_id": thumb_id
            }).to_string()
        }),
        200,
    )
    .await["seq"]
        .as_i64()
        .unwrap();

    let r_seq = post(
        &url,
        "messages",
        &alice,
        json!({
            "room_id": dm_ab,
            "client_id": "av-voice-1",
            "kind": "voice",
            "text": json!({
                "id": voice_id,
                "mime": "audio/wav",
                "size": 20,
                "duration_ms": 5200,
                "peaks": [20, 40, 80, 60]
            }).to_string()
        }),
        200,
    )
    .await["seq"]
        .as_i64()
        .unwrap();

    // Forward video + voice individually to Carol (clones BOTH video id and thumb_id!)
    post(
        &url,
        "messages/forward",
        &alice,
        json!({
            "mode": "individual",
            "source_room_id": dm_ab,
            "seqs": [v_seq, r_seq],
            "target_room_ids": [dm_ac]
        }),
        200,
    )
    .await;

    let carol_sync = post(&url, "sync", &carol, json!({ "after": 0 }), 200).await;
    let c_msgs = carol_sync["messages"].as_array().unwrap();
    assert_eq!(c_msgs.len(), 2);
    assert_eq!(c_msgs[0]["kind"], "video");
    assert_eq!(c_msgs[1]["kind"], "voice");
    let fwd_vid: Value = serde_json::from_str(c_msgs[0]["text"].as_str().unwrap()).unwrap();
    let cloned_vid = fwd_vid["id"].as_str().unwrap();
    let cloned_thumb = fwd_vid["thumb_id"].as_str().unwrap();
    assert_ne!(cloned_vid, vid_id);
    assert_ne!(cloned_thumb, thumb_id);
    assert_eq!(
        client
            .get(format!("{url}/attachments/{cloned_vid}"))
            .bearer_auth(&carol)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        client
            .get(format!("{url}/attachments/{cloned_thumb}"))
            .bearer_auth(&carol)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );

    server.abort();
}

#[tokio::test]
async fn hub_phase5_room_drive_chunked_upload_instant_dedup_and_chat_bridge() {
    use sha2::{Digest, Sha256};

    let dir = tempfile::tempdir().unwrap();
    let (url, server) = start(&dir.path().join("hub.db")).await;
    let client = Client::new();

    // Verify /info advertises room-drive-v1 and drive-chunked-v1
    let info = client
        .get(format!("{url}/info"))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let feats: Vec<&str> = info["features"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(feats.contains(&"room-drive-v1"));
    assert!(feats.contains(&"drive-chunked-v1"));

    let alice = account(&url, "AliceDrive", "desktop").await;
    let bob = account(&url, "BobDrive", "desktop").await;

    // 1. Private 1-person drive room: only Alice can access; Bob gets 403
    let priv_room = post(&url, "drive/private-room", &alice, json!({ "name": "我的研发资料盘" }), 200)
        .await["room_id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        client
            .get(format!("{url}/drive/{priv_room}/nodes"))
            .bearer_auth(&bob)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );

    // 2. Folder creation, rename, move & cycle prevention
    let dir_a = post(&url, "drive/mkdir", &alice, json!({ "room_id": priv_room, "name": "项目文档" }), 200)
        .await["node"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let dir_b = post(&url, "drive/mkdir", &alice, json!({ "room_id": priv_room, "parent_id": dir_a, "name": "子目录" }), 200)
        .await["node"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    // Moving parent into child must fail with 400
    post(&url, "drive/move", &alice, json!({ "room_id": priv_room, "node_id": dir_a, "target_parent_id": dir_b }), 400).await;
    post(&url, "drive/rename", &alice, json!({ "room_id": priv_room, "node_id": dir_b, "name": "归档2026" }), 200).await;

    // 3. Multi-chunk resumable upload (2 chunks) + resume status check + Range 206 download
    let chunk1 = vec![b'A'; 4096];
    let chunk2 = vec![b'B'; 2048];
    let mut full = Vec::new();
    full.extend_from_slice(&chunk1);
    full.extend_from_slice(&chunk2);
    let mut hasher = Sha256::new();
    hasher.update(&full);
    let sha_hex: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();

    let init = post(
        &url,
        "drive/uploads/init",
        &alice,
        json!({
            "room_id": priv_room,
            "parent_id": dir_b,
            "name": "architecture.pdf",
            "mime": "application/pdf",
            "total_size": full.len(),
            "sha256": sha_hex
        }),
        200,
    )
    .await;
    assert_eq!(init["instant"], json!(false));
    let upload_id = init["upload_id"].as_str().unwrap().to_owned();

    let r1 = client
        .put(format!("{url}/drive/uploads/{upload_id}/chunk"))
        .bearer_auth(&alice)
        .header("X-Hub-Offset", "0")
        .body(chunk1)
        .send()
        .await
        .unwrap();
    assert_eq!(r1.status(), StatusCode::OK);
    let j1: Value = r1.json().await.unwrap();
    assert_eq!(j1["completed"], json!(false));
    assert_eq!(j1["uploaded_bytes"], json!(4096));

    // Resume status query returns exact 4096 offset
    let st = client
        .get(format!("{url}/drive/uploads/{upload_id}"))
        .bearer_auth(&alice)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(st["uploaded_bytes"], json!(4096));

    let r2 = client
        .put(format!("{url}/drive/uploads/{upload_id}/chunk"))
        .bearer_auth(&alice)
        .header("X-Hub-Offset", "4096")
        .body(chunk2)
        .send()
        .await
        .unwrap();
    assert_eq!(r2.status(), StatusCode::OK);
    let j2: Value = r2.json().await.unwrap();
    assert_eq!(j2["completed"], json!(true));
    let file_id = j2["node"]["id"].as_str().unwrap().to_owned();

    // Full download + Range 206 partial download
    let dl_full = client
        .get(format!("{url}/drive/files/{file_id}"))
        .bearer_auth(&alice)
        .send()
        .await
        .unwrap();
    assert_eq!(dl_full.status(), StatusCode::OK);
    assert_eq!(dl_full.bytes().await.unwrap().as_ref(), full.as_slice());

    let dl_part = client
        .get(format!("{url}/drive/files/{file_id}"))
        .bearer_auth(&alice)
        .header("Range", "bytes=4090-4105")
        .send()
        .await
        .unwrap();
    assert_eq!(dl_part.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(dl_part.bytes().await.unwrap().as_ref(), &full[4090..=4105]);

    // 4. SHA-256 instant-upload (秒传): uploading same sha256 completes in 0 bytes!
    let inst = post(
        &url,
        "drive/uploads/init",
        &alice,
        json!({
            "room_id": priv_room,
            "parent_id": "",
            "name": "copy-architecture.pdf",
            "mime": "application/pdf",
            "total_size": full.len(),
            "sha256": sha_hex
        }),
        200,
    )
    .await;
    assert_eq!(inst["instant"], json!(true));
    let inst_id = inst["node"]["id"].as_str().unwrap().to_owned();

    // 5. Soft delete -> Trash -> Restore
    post(&url, "drive/delete", &alice, json!({ "room_id": priv_room, "node_id": inst_id }), 200).await;
    let trash = client
        .get(format!("{url}/drive/{priv_room}/nodes?include_trash=true"))
        .bearer_auth(&alice)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(trash["nodes"].as_array().unwrap().len(), 1);
    post(&url, "drive/restore", &alice, json!({ "room_id": priv_room, "node_id": inst_id }), 200).await;

    // 6. Zero-copy Drive -> Chat share & Chat -> Drive save-attachment
    let shared = post(&url, "drive/share-to-chat", &alice, json!({ "room_id": priv_room, "node_id": file_id }), 200).await;
    let att_id = shared["attachment_id"].as_str().unwrap().to_owned();
    let saved = post(
        &url,
        "drive/save-attachment",
        &alice,
        json!({ "room_id": priv_room, "attachment_id": att_id, "parent_id": dir_a }),
        200,
    )
    .await;
    assert_eq!(saved["node"]["size"], json!(full.len()));

    // 7. Calling `drive/private-room` repeatedly returns the EXACT same singleton room (no duplicates!)
    let priv_room_2 = post(
        &url,
        "drive/private-room",
        &alice,
        json!({ "name": "我的私密云盘" }),
        200,
    )
    .await;
    assert_eq!(priv_room_2["room_id"], json!(priv_room));
    assert_eq!(priv_room_2["existing"], json!(true));

    // 8. `/sync` marks the private drive room with `is_private_drive: true` and only lists one.
    let synced = post(&url, "sync", &alice, json!({ "after": 0 }), 200).await;
    let priv_rooms: Vec<&Value> = synced["rooms"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["is_private_drive"] == json!(true))
        .collect();
    assert_eq!(priv_rooms.len(), 1);
    assert_eq!(priv_rooms[0]["id"], json!(priv_room));

    // 9. `file-relay/offer` refuses 1-person private drive rooms (must upload directly to drive).
    let relay_err = post(
        &url,
        "file-relay/offer",
        &alice,
        json!({ "room_id": priv_room, "name": "big.zip", "size": 500_000_000u64 }),
        400,
    )
    .await;
    assert!(
        relay_err["error"]
            .as_str()
            .unwrap_or("")
            .contains("私密云盘"),
        "expected private drive guidance, got: {relay_err}"
    );

    server.abort();
}

#[tokio::test]
async fn hub_consolidates_legacy_duplicate_private_drive_rooms_on_startup() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("hub-dup-private.db");
    {
        let mut conn = Connection::open(&db_path).unwrap();
        super::schema::init(&mut conn).unwrap();
        conn.execute(
            "INSERT INTO accounts(id, name, salt, digest) VALUES('u_zhao', 'zhaowh', 's', X'00')",
            [],
        )
        .unwrap();
        // Simulate two legacy duplicate private drive rooms created by clicking `私密盘` twice.
        conn.execute(
            "INSERT INTO rooms(id, kind, owner, code, expires, project)
             VALUES('drv_old_empty', 'meeting', 'u_zhao', 'priv_old_1', 0, '我的私密云盘')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO members(room, account) VALUES('drv_old_empty', 'u_zhao')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO rooms(id, kind, owner, code, expires, project)
             VALUES('drv_newer_active', 'meeting', 'u_zhao', 'priv_new_2', 0, '我的私密云盘')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO members(room, account) VALUES('drv_newer_active', 'u_zhao')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO posts(room, sender, client_id, kind, body, created)
             VALUES('drv_newer_active', 'u_zhao', 'c1', 'text', 'hello drive', 1000)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO room_drive_nodes(id, room, parent_id, name, is_dir, size, mime, sha256, remote_ref, uploader, created, updated)
             VALUES('fil_1', 'drv_old_empty', '', 'notes.txt', 0, 12, 'text/plain', X'01', '', 'u_zhao', 1000, 1000)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO room_drive_nodes(id, room, parent_id, name, is_dir, size, mime, sha256, remote_ref, uploader, created, updated)
             VALUES('fil_2', 'drv_newer_active', '', 'notes.txt', 0, 24, 'text/plain', X'02', '', 'u_zhao', 1001, 1001)",
            [],
        )
        .unwrap();
    }

    // Re-opening via `schema::init` consolidates duplicates without losing any files or posts.
    let mut conn = Connection::open(&db_path).unwrap();
    super::schema::init(&mut conn).unwrap();

    let room_ids: Vec<String> = {
        let mut st = conn
            .prepare("SELECT id FROM rooms WHERE owner='u_zhao' ORDER BY id")
            .unwrap();
        st.query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    };
    assert_eq!(room_ids, vec!["drv_newer_active".to_owned()]);

    let post_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM posts WHERE room='drv_newer_active'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(post_count, 1);

    let mut node_names: Vec<String> = {
        let mut st = conn
            .prepare("SELECT name FROM room_drive_nodes WHERE room='drv_newer_active' ORDER BY name")
            .unwrap();
        st.query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    };
    node_names.sort();
    assert_eq!(node_names, vec!["notes (1).txt".to_owned(), "notes.txt".to_owned()]);
}

#[tokio::test]
async fn hub_drive_resumes_interrupted_upload_across_reinit_and_rejects_corrupted_sha256() {
    let dir = tempfile::tempdir().unwrap();
    let (url, server) = start(&dir.path().join("hub.db")).await;
    let client = Client::new();
    let alice = account(&url, "AliceResume", "desktop").await;
    let priv_room = post(
        &url,
        "drive/private-room",
        &alice,
        json!({ "name": "我的私密云盘" }),
        200,
    )
    .await["room_id"]
        .as_str()
        .unwrap()
        .to_owned();

    let chunk1 = vec![0x41u8; 4096];
    let chunk2 = vec![0x42u8; 2048];
    let mut full = Vec::new();
    full.extend_from_slice(&chunk1);
    full.extend_from_slice(&chunk2);
    let mut hasher = Sha256::new();
    hasher.update(&full);
    let sha_hex: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();

    // 1. Initial upload + chunk 1
    let init1 = post(
        &url,
        "drive/uploads/init",
        &alice,
        json!({
            "room_id": priv_room,
            "parent_id": "",
            "name": "resume-demo.bin",
            "total_size": full.len(),
            "sha256": sha_hex
        }),
        200,
    )
    .await;
    assert_eq!(init1["instant"], json!(false));
    let upload_id = init1["upload_id"].as_str().unwrap().to_owned();

    let r1 = client
        .put(format!("{url}/drive/uploads/{upload_id}/chunk"))
        .bearer_auth(&alice)
        .header("X-Hub-Offset", "0")
        .body(chunk1.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(r1.status(), StatusCode::OK);

    // 2. Simulate network drop / app restart / Retry: calling `init` again resumes from 4096!
    let init2 = post(
        &url,
        "drive/uploads/init",
        &alice,
        json!({
            "room_id": priv_room,
            "parent_id": "",
            "name": "resume-demo.bin",
            "total_size": full.len(),
            "sha256": sha_hex
        }),
        200,
    )
    .await;
    assert_eq!(init2["instant"], json!(false));
    assert_eq!(init2["resumed"], json!(true));
    assert_eq!(init2["upload_id"], json!(upload_id));
    assert_eq!(init2["uploaded_bytes"], json!(4096));

    // 3. Upload remaining chunk 2 from resumed offset 4096 -> completes & downloads exact bytes!
    let r2 = client
        .put(format!("{url}/drive/uploads/{upload_id}/chunk"))
        .bearer_auth(&alice)
        .header("X-Hub-Offset", "4096")
        .body(chunk2)
        .send()
        .await
        .unwrap();
    assert_eq!(r2.status(), StatusCode::OK);
    let j2: Value = r2.json().await.unwrap();
    assert_eq!(j2["completed"], json!(true));
    let file_id = j2["node"]["id"].as_str().unwrap().to_owned();

    let downloaded = client
        .get(format!("{url}/drive/files/{file_id}"))
        .bearer_auth(&alice)
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert_eq!(downloaded.as_ref(), full.as_slice());

    // 3.5. Right-click delete on a private drive chat message removes both the post and the drive node!
    let shared = post(
        &url,
        "drive/share-to-chat",
        &alice,
        json!({ "room_id": priv_room, "node_id": file_id }),
        200,
    )
    .await;
    let shared_att_id = shared["attachment_id"].as_str().unwrap().to_owned();
    let shared_seq = shared["seq"].as_i64().unwrap();
    let del_res = post(
        &url,
        "drive/delete-by-attachment",
        &alice,
        json!({
            "room_id": priv_room,
            "attachment_id": shared_att_id,
            "seq": shared_seq
        }),
        200,
    )
    .await;
    assert_eq!(del_res["deleted_drive_nodes"], json!(1));
    assert_eq!(del_res["deleted_post"], json!(true));
    let active_nodes = client
        .get(format!("{url}/drive/{priv_room}/nodes"))
        .bearer_auth(&alice)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(active_nodes["nodes"].as_array().unwrap().len(), 0);
    let synced_after = post(&url, "sync", &alice, json!({ "after": 0 }), 200).await;
    assert!(
        synced_after["messages"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m["seq"].as_i64() != Some(shared_seq)),
        "deleted private drive post must no longer appear in /sync"
    );

    // 4. SHA-256 mismatch check: corrupted final chunk must be rejected with 409 Conflict.
    let bad_init = post(
        &url,
        "drive/uploads/init",
        &alice,
        json!({
            "room_id": priv_room,
            "parent_id": "",
            "name": "tampered.bin",
            "total_size": 1024,
            "sha256": "0000000000000000000000000000000000000000000000000000000000000000"
        }),
        200,
    )
    .await;
    let bad_uid = bad_init["upload_id"].as_str().unwrap().to_owned();
    let bad_res = client
        .put(format!("{url}/drive/uploads/{bad_uid}/chunk"))
        .bearer_auth(&alice)
        .header("X-Hub-Offset", "0")
        .body(vec![0xFFu8; 1024])
        .send()
        .await
        .unwrap();
    assert_eq!(bad_res.status(), StatusCode::CONFLICT);

    server.abort();
}

#[tokio::test]
async fn hub_group_chat_roles_transfer_leave_and_dissolve() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hub.sqlite3");
    let (url, server) = start(&path).await;
    let client = Client::new();

    let alice_reg = post(&url, "register", "", credentials("Alice", "desktop"), 200).await;
    let bob_reg = post(&url, "register", "", credentials("Bob", "mobile"), 200).await;
    let carol_reg = post(&url, "register", "", credentials("Carol", "desktop"), 200).await;
    let dave_reg = post(&url, "register", "", credentials("Dave", "mobile"), 200).await;

    let alice = alice_reg["token"].as_str().unwrap().to_owned();
    let bob = bob_reg["token"].as_str().unwrap().to_owned();
    let carol = carol_reg["token"].as_str().unwrap().to_owned();
    let dave = dave_reg["token"].as_str().unwrap().to_owned();

    let alice_id = alice_reg["id"].as_str().unwrap().to_owned();
    let bob_id = bob_reg["id"].as_str().unwrap().to_owned();
    let carol_id = carol_reg["id"].as_str().unwrap().to_owned();
    let dave_id = dave_reg["id"].as_str().unwrap().to_owned();

    // 1. Alice creates a named group with Bob and Carol directly
    let created = post(
        &url,
        "groups/create",
        &alice,
        json!({ "name": "研发群", "member_ids": [&bob_id, &carol_id] }),
        200,
    )
    .await;
    let room_id = created["room_id"].as_str().unwrap().to_owned();
    assert_eq!(created["members"], json!(3));

    // Check members list and role ordering
    let info: Value = client
        .get(format!("{url}/groups/{room_id}/members"))
        .bearer_auth(&alice)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(info["my_role"], json!("owner"));
    assert_eq!(info["owner_id"], json!(alice_id));
    assert_eq!(info["members"].as_array().unwrap().len(), 3);

    // 2. Non-owner/admin cannot rename or set admin
    post(
        &url,
        "groups/rename",
        &bob,
        json!({ "room_id": &room_id, "name": "非法改名" }),
        403,
    )
    .await;
    post(
        &url,
        "groups/set-admin",
        &bob,
        json!({ "room_id": &room_id, "target_id": &carol_id, "is_admin": true }),
        403,
    )
    .await;

    // 3. Owner promotes Bob to admin; Bob can now rename, invite Dave, and kick regular members
    post(
        &url,
        "groups/set-admin",
        &alice,
        json!({ "room_id": &room_id, "target_id": &bob_id, "is_admin": true }),
        200,
    )
    .await;
    post(
        &url,
        "groups/rename",
        &bob,
        json!({ "room_id": &room_id, "name": "核心研发群" }),
        200,
    )
    .await;
    post(
        &url,
        "groups/invite-member",
        &bob,
        json!({ "room_id": &room_id, "name": "Dave" }),
        200,
    )
    .await;

    // Admin cannot kick owner or dissolve group
    post(
        &url,
        "groups/kick",
        &bob,
        json!({ "room_id": &room_id, "target_id": &alice_id }),
        403,
    )
    .await;
    post(
        &url,
        "groups/dissolve",
        &bob,
        json!({ "room_id": &room_id }),
        403,
    )
    .await;

    // Dave registers an Agent and posts a message, then admin Bob kicks Dave cleanly (FK-safe)
    post(
        &url,
        "groups/agent",
        &dave,
        json!({ "room_id": &room_id, "name": "DaveBot" }),
        200,
    )
    .await;
    let dave_msg = post(
        &url,
        "messages",
        &dave,
        json!({ "room_id": &room_id, "kind": "text", "text": "hello", "client_id": "d1" }),
        200,
    )
    .await;
    let dave_seq = dave_msg["seq"].as_i64().unwrap();
    post(
        &url,
        "messages/pin",
        &alice,
        json!({ "room_id": &room_id, "seq": dave_seq, "pinned": true }),
        200,
    )
    .await;
    post(
        &url,
        "messages/react",
        &alice,
        json!({ "room_id": &room_id, "seq": dave_seq, "emoji": "👍" }),
        200,
    )
    .await;
    post(
        &url,
        "groups/kick",
        &bob,
        json!({ "room_id": &room_id, "target_id": &dave_id }),
        200,
    )
    .await;

    // 4. Carol leaves the group; Owner cannot leave directly
    post(
        &url,
        "groups/leave",
        &carol,
        json!({ "room_id": &room_id }),
        200,
    )
    .await;
    post(
        &url,
        "groups/leave",
        &alice,
        json!({ "room_id": &room_id }),
        400,
    )
    .await;

    // 5. Alice transfers ownership to Bob, then Alice (now admin) can leave or Bob can dissolve
    post(
        &url,
        "groups/transfer-owner",
        &alice,
        json!({ "room_id": &room_id, "target_id": &bob_id }),
        200,
    )
    .await;
    let after_xfer: Value = client
        .get(format!("{url}/groups/{room_id}/members"))
        .bearer_auth(&bob)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(after_xfer["my_role"], json!("owner"));
    assert_eq!(after_xfer["owner_id"], json!(bob_id));

    // Create a drive folder inside the group to ensure dissolve cascades across room_drive_nodes too
    post(
        &url,
        "drive/mkdir",
        &bob,
        json!({ "room_id": &room_id, "parent_id": "", "name": "设计稿" }),
        200,
    )
    .await;

    // Former owner Alice can no longer dissolve
    post(
        &url,
        "groups/dissolve",
        &alice,
        json!({ "room_id": &room_id }),
        403,
    )
    .await;

    // New owner Bob dissolves the group cleanly
    post(
        &url,
        "groups/dissolve",
        &bob,
        json!({ "room_id": &room_id }),
        200,
    )
    .await;

    // Group disappears from both Bob's and Alice's sync rooms
    let bob_sync = page(&url, &bob).await;
    let alice_sync = page(&url, &alice).await;
    assert!(
        bob_sync["rooms"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["id"] != json!(&room_id))
    );
    assert!(
        alice_sync["rooms"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["id"] != json!(&room_id))
    );

    // Private drive room cannot be dissolved
    let priv_res = post(&url, "drive/private-room", &bob, json!({}), 200).await;
    let priv_id = priv_res["room_id"].as_str().unwrap().to_owned();
    post(
        &url,
        "groups/dissolve",
        &bob,
        json!({ "room_id": &priv_id }),
        400,
    )
    .await;

    server.abort();
}
