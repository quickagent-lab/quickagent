use super::{security::HubSecurity, *};
use axum::Extension;

/// Active session presence window for automatic user discovery (ms).
/// Covers both active-tab (2s) and background (8s) Hub sync intervals with generous slack.
pub(super) const ONLINE_WINDOW_MS: i64 = 45_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DirectoryQuery {
    #[serde(default)]
    query: String,
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FriendRequestInput {
    #[serde(default)]
    target_id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    note: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RequestIdInput {
    request_id: String,
}

fn direct_room_pair<'a>(a: &'a str, b: &'a str) -> (&'a str, &'a str, String) {
    let (lo, hi) = if a < b { (a, b) } else { (b, a) };
    (lo, hi, format!("dm:{lo}:{hi}"))
}

fn ensure_direct_room(db: &Connection, a_id: &str, b_id: &str) -> Result<String> {
    let (lo, hi, direct) = direct_room_pair(a_id, b_id);
    db.execute(
        "INSERT OR IGNORE INTO rooms(id,kind,owner,other) VALUES(?1,'direct',?2,?3)",
        params![direct, lo, hi],
    )
    .map_err(internal)?;
    db.execute(
        "INSERT OR IGNORE INTO members(room,account) VALUES(?1,?2),(?1,?3)",
        params![direct, lo, hi],
    )
    .map_err(internal)?;
    Ok(direct)
}

fn relation_for(
    db: &Connection,
    me: &str,
    peer: &str,
) -> Result<(&'static str, Option<String>, Option<String>)> {
    let (_, _, direct) = direct_room_pair(me, peer);
    let is_friend: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM rooms WHERE id=?1 AND kind='direct')",
            params![direct],
            |r| r.get(0),
        )
        .map_err(internal)?;
    if is_friend {
        return Ok(("friend", Some(direct), None));
    }
    if let Some(req_id) = db
        .query_row(
            "SELECT id FROM friend_requests WHERE requester=?1 AND recipient=?2",
            params![peer, me],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .map_err(internal)?
    {
        return Ok(("incoming", None, Some(req_id)));
    }
    if let Some(req_id) = db
        .query_row(
            "SELECT id FROM friend_requests WHERE requester=?1 AND recipient=?2",
            params![me, peer],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .map_err(internal)?
    {
        return Ok(("outgoing", None, Some(req_id)));
    }
    Ok(("none", None, None))
}

fn build_user_entries(
    db: &Connection,
    me: &str,
    now: i64,
    query: &str,
    online_only: bool,
    limit: usize,
) -> Result<Vec<Value>> {
    let threshold = now - ONLINE_WINDOW_MS;
    let trimmed = query.trim();
    let limit = limit.clamp(1, 80) as i64;

    let rows: Vec<(String, String, bool, i64)> = if online_only {
        let mut stmt = db
            .prepare(
                "SELECT a.id, a.name, 1 AS is_online, MAX(s.seen) AS last_seen
                 FROM accounts a
                 JOIN sessions s ON s.account = a.id
                 WHERE a.id <> ?1 AND a.name IS NOT NULL
                   AND s.seen > ?2 AND s.expires > ?3
                 GROUP BY a.id, a.name
                 ORDER BY last_seen DESC, a.name ASC
                 LIMIT ?4",
            )
            .map_err(internal)?;
        stmt.query_map(params![me, threshold, now, limit], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)? != 0,
                r.get::<_, i64>(3)?,
            ))
        })
        .map_err(internal)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(internal)?
    } else if trimmed.is_empty() {
        let mut stmt = db
            .prepare(
                "SELECT a.id, a.name,
                        EXISTS(SELECT 1 FROM sessions s WHERE s.account=a.id AND s.seen>?2 AND s.expires>?3) AS is_online,
                        COALESCE((SELECT MAX(s.seen) FROM sessions s WHERE s.account=a.id), 0) AS last_seen
                 FROM accounts a
                 WHERE a.id <> ?1 AND a.name IS NOT NULL
                 ORDER BY is_online DESC, last_seen DESC, a.name ASC
                 LIMIT ?4",
            )
            .map_err(internal)?;
        stmt.query_map(params![me, threshold, now, limit], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, bool>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })
        .map_err(internal)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(internal)?
    } else {
        let escaped = trimmed
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        let pattern = format!("%{}%", escaped.to_lowercase());
        let mut stmt = db
            .prepare(
                "SELECT a.id, a.name,
                        EXISTS(SELECT 1 FROM sessions s WHERE s.account=a.id AND s.seen>?2 AND s.expires>?3) AS is_online,
                        COALESCE((SELECT MAX(s.seen) FROM sessions s WHERE s.account=a.id), 0) AS last_seen
                 FROM accounts a
                 WHERE a.id <> ?1 AND a.name IS NOT NULL
                   AND LOWER(a.name) LIKE ?4 ESCAPE '\\'
                 ORDER BY is_online DESC, last_seen DESC, a.name ASC
                 LIMIT ?5",
            )
            .map_err(internal)?;
        stmt.query_map(params![me, threshold, now, pattern, limit], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, bool>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })
        .map_err(internal)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(internal)?
    };

    let mut out = Vec::with_capacity(rows.len());
    for (id, name, online, last_seen) in rows {
        let (relation, room_id, request_id) = relation_for(db, me, &id)?;
        out.push(json!({
            "id": id,
            "name": name,
            "online": online,
            "last_seen": last_seen,
            "relation": relation,
            "room_id": room_id,
            "request_id": request_id,
        }));
    }
    Ok(out)
}

/// Auto-discovered online users currently connected to this Hub server (pushed via `/sync`).
pub(super) fn online_users(db: &Connection, me: &str, now: i64) -> Result<Vec<Value>> {
    build_user_entries(db, me, now, "", true, 40)
}

/// Incoming pending friend requests targeting `me` (pushed via `/sync`).
pub(super) fn incoming_requests(db: &Connection, me: &str, now: i64) -> Result<Vec<Value>> {
    let threshold = now - ONLINE_WINDOW_MS;
    let mut stmt = db
        .prepare(
            "SELECT fr.id, fr.requester, a.name, fr.note, fr.created,
                    EXISTS(SELECT 1 FROM sessions s WHERE s.account=a.id AND s.seen>?2 AND s.expires>?3) AS is_online
             FROM friend_requests fr
             JOIN accounts a ON a.id = fr.requester
             WHERE fr.recipient = ?1 AND a.name IS NOT NULL
             ORDER BY fr.created DESC
             LIMIT 50",
        )
        .map_err(internal)?;
    stmt.query_map(params![me, threshold, now], |r| {
        Ok(json!({
            "id": r.get::<_, String>(0)?,
            "peer_id": r.get::<_, String>(1)?,
            "peer_name": r.get::<_, String>(2)?,
            "note": r.get::<_, String>(3)?,
            "created_at": r.get::<_, i64>(4)?,
            "online": r.get::<_, bool>(5)?,
        }))
    })
    .map_err(internal)?
    .collect::<rusqlite::Result<Vec<_>>>()
    .map_err(internal)
}

/// Outgoing pending friend requests sent by `me` (pushed via `/sync`).
pub(super) fn outgoing_requests(db: &Connection, me: &str, now: i64) -> Result<Vec<Value>> {
    let threshold = now - ONLINE_WINDOW_MS;
    let mut stmt = db
        .prepare(
            "SELECT fr.id, fr.recipient, a.name, fr.note, fr.created,
                    EXISTS(SELECT 1 FROM sessions s WHERE s.account=a.id AND s.seen>?2 AND s.expires>?3) AS is_online
             FROM friend_requests fr
             JOIN accounts a ON a.id = fr.recipient
             WHERE fr.requester = ?1 AND a.name IS NOT NULL
             ORDER BY fr.created DESC
             LIMIT 50",
        )
        .map_err(internal)?;
    stmt.query_map(params![me, threshold, now], |r| {
        Ok(json!({
            "id": r.get::<_, String>(0)?,
            "peer_id": r.get::<_, String>(1)?,
            "peer_name": r.get::<_, String>(2)?,
            "note": r.get::<_, String>(3)?,
            "created_at": r.get::<_, i64>(4)?,
            "online": r.get::<_, bool>(5)?,
        }))
    })
    .map_err(internal)?
    .collect::<rusqlite::Result<Vec<_>>>()
    .map_err(internal)
}

/// Search registered users or browse the full server directory (online users sorted first).
pub(super) async fn directory(
    State(db): State<Store>,
    Extension(security): Extension<HubSecurity>,
    headers: HeaderMap,
    Json(input): Json<DirectoryQuery>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, now| {
        security.check_rate("contacts_directory", me, 40, 60)?;
        if input.query.chars().count() > 64 {
            return Err(error(StatusCode::BAD_REQUEST, "搜索关键词过长"));
        }
        let users = build_user_entries(
            db,
            me,
            now,
            &input.query,
            false,
            input.limit.unwrap_or(50),
        )?;
        let threshold = now - ONLINE_WINDOW_MS;
        let online_count: i64 = db
            .query_row(
                "SELECT COUNT(DISTINCT a.id)
                 FROM accounts a
                 JOIN sessions s ON s.account = a.id
                 WHERE a.id <> ?1 AND a.name IS NOT NULL AND s.seen > ?2 AND s.expires > ?3",
                params![me, threshold, now],
                |r| r.get(0),
            )
            .map_err(internal)?;
        Ok(json!({
            "users": users,
            "online_count": online_count,
            "query": input.query.trim(),
        }))
    })
    .await
}

/// Send a friend request (or auto-accept if the other user already requested us).
pub(super) async fn send_request(
    State(db): State<Store>,
    Extension(security): Extension<HubSecurity>,
    headers: HeaderMap,
    Json(input): Json<FriendRequestInput>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, now| {
        security.check_rate("friends_request", me, 20, 60)?;
        let peer_id: String = if let Some(tid) = input
            .target_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            db.query_row(
                "SELECT id FROM accounts WHERE id=?1 AND name IS NOT NULL",
                params![tid],
                |r| r.get(0),
            )
            .optional()
            .map_err(internal)?
            .ok_or_else(|| error(StatusCode::NOT_FOUND, "找不到该用户"))?
        } else if let Some(name) = input
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            db.query_row(
                "SELECT id FROM accounts WHERE name=?1",
                params![name],
                |r| r.get(0),
            )
            .optional()
            .map_err(internal)?
            .ok_or_else(|| error(StatusCode::NOT_FOUND, "找不到该账号"))?
        } else {
            return Err(error(StatusCode::BAD_REQUEST, "请指定要添加的好友"));
        };

        if peer_id == me {
            return Err(error(StatusCode::BAD_REQUEST, "不能添加自己为好友"));
        }

        let (_, _, direct) = direct_room_pair(me, &peer_id);
        let already: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM rooms WHERE id=?1 AND kind='direct')",
                params![direct],
                |r| r.get(0),
            )
            .map_err(internal)?;
        if already {
            return Ok(json!({
                "status": "already_friend",
                "room_id": direct,
            }));
        }

        // If the peer already sent a friend request to us, auto-accept and open the DM room!
        let reverse_exists: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM friend_requests WHERE requester=?1 AND recipient=?2)",
                params![peer_id, me],
                |r| r.get(0),
            )
            .map_err(internal)?;
        if reverse_exists {
            db.execute(
                "DELETE FROM friend_requests WHERE (requester=?1 AND recipient=?2) OR (requester=?2 AND recipient=?1)",
                params![me, peer_id],
            )
            .map_err(internal)?;
            let room_id = ensure_direct_room(db, me, &peer_id)?;
            return Ok(json!({
                "status": "accepted",
                "room_id": room_id,
            }));
        }

        let note: String = input
            .note
            .unwrap_or_default()
            .trim()
            .chars()
            .take(120)
            .collect();

        if let Some(existing_id) = db
            .query_row(
                "SELECT id FROM friend_requests WHERE requester=?1 AND recipient=?2",
                params![me, peer_id],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(internal)?
        {
            db.execute(
                "UPDATE friend_requests SET note=?1, created=?2 WHERE id=?3",
                params![note, now, existing_id],
            )
            .map_err(internal)?;
            return Ok(json!({
                "status": "pending",
                "request_id": existing_id,
            }));
        }

        let req_id = random::<12>()?;
        db.execute(
            "INSERT INTO friend_requests(id,requester,recipient,note,created) VALUES(?1,?2,?3,?4,?5)",
            params![req_id, me, peer_id, note, now],
        )
        .map_err(internal)?;
        Ok(json!({
            "status": "pending",
            "request_id": req_id,
        }))
    })
    .await
}

/// Accept an incoming friend request and atomically create the direct message room.
pub(super) async fn accept_request(
    State(db): State<Store>,
    headers: HeaderMap,
    Json(input): Json<RequestIdInput>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, _| {
        let requester: String = db
            .query_row(
                "SELECT requester FROM friend_requests WHERE id=?1 AND recipient=?2",
                params![input.request_id.trim(), me],
                |r| r.get(0),
            )
            .optional()
            .map_err(internal)?
            .ok_or_else(|| error(StatusCode::NOT_FOUND, "好友申请不存在或已处理"))?;
        db.execute(
            "DELETE FROM friend_requests WHERE (requester=?1 AND recipient=?2) OR (requester=?2 AND recipient=?1)",
            params![me, requester],
        )
        .map_err(internal)?;
        let room_id = ensure_direct_room(db, me, &requester)?;
        Ok(json!({
            "ok": true,
            "room_id": room_id,
        }))
    })
    .await
}

/// Decline an incoming friend request or cancel an outgoing request sent by self.
pub(super) async fn decline_request(
    State(db): State<Store>,
    headers: HeaderMap,
    Json(input): Json<RequestIdInput>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, _| {
        let affected = db
            .execute(
                "DELETE FROM friend_requests WHERE id=?1 AND (recipient=?2 OR requester=?2)",
                params![input.request_id.trim(), me],
            )
            .map_err(internal)?;
        if affected == 0 {
            return Err(error(StatusCode::NOT_FOUND, "好友申请不存在或已撤回"));
        }
        Ok(json!({ "ok": true }))
    })
    .await
}
