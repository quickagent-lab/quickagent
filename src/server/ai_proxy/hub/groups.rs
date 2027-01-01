//! Group chat management: creation, roles (owner/admin/member), invite code refresh,
//! renaming, member management (invite/kick/leave), ownership transfer, and group dissolution.
use super::{security::HubSecurity, *};
use axum::{Extension, extract::Path};

const GROUP_CODE_TTL_MS: i64 = 7 * 24 * 60 * 60 * 1000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Change {
    room_id: String,
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CreateGroupReq {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    member_ids: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RoomOnlyReq {
    room_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TargetIdReq {
    room_id: String,
    target_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SetAdminReq {
    room_id: String,
    target_id: String,
    is_admin: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct InviteMemberReq {
    room_id: String,
    #[serde(default)]
    account_id: Option<String>,
    #[serde(default)]
    name: Option<String>,
}

fn validate_group_name(name: &str) -> Result<()> {
    if !(1..=60).contains(&name.chars().count())
        || name.contains(['/', '\\', ':'])
        || name.chars().any(char::is_control)
    {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "请输入 1–60 字的群聊名称，不要填写路径",
        ));
    }
    Ok(())
}

fn is_private_drive_room(room_id: &str, code: Option<&str>) -> bool {
    room_id.starts_with("drv_") || code.map(|c| c.starts_with("priv_")).unwrap_or(false)
}

fn generate_code() -> Result<String> {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).map_err(internal)?;
    Ok(format!(
        "{:012}",
        u64::from_le_bytes(bytes) % 1_000_000_000_000
    ))
}

/// Returns `(owner_id, my_role)` if `me` is a member of an existing non-private group chat.
fn load_group_role(db: &Connection, room_id: &str, me: &str) -> Result<(String, String)> {
    let row: Option<(String, String, Option<String>, String)> = db
        .query_row(
            "SELECT r.kind, r.owner, r.code, m.role
             FROM rooms r
             JOIN members m ON m.room=r.id AND m.account=?2
             WHERE r.id=?1",
            params![room_id, me],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
        .map_err(internal)?;
    let Some((kind, owner, code, raw_role)) = row else {
        return Err(error(StatusCode::FORBIDDEN, "你不是本群成员或群聊不存在"));
    };
    if kind != "meeting" || is_private_drive_room(room_id, code.as_deref()) {
        return Err(error(StatusCode::BAD_REQUEST, "仅群聊支持此操作"));
    }
    let role = if owner == me {
        "owner".to_owned()
    } else if raw_role == "admin" {
        "admin".to_owned()
    } else {
        "member".to_owned()
    };
    Ok((owner, role))
}

fn remove_member_records(db: &Connection, room_id: &str, account_id: &str) -> Result<()> {
    db.execute(
        "UPDATE posts SET agent=NULL WHERE room=?1 AND agent IN (SELECT id FROM agents WHERE room=?1 AND owner=?2)",
        params![room_id, account_id],
    )
    .map_err(internal)?;
    db.execute(
        "DELETE FROM agents WHERE room=?1 AND owner=?2",
        params![room_id, account_id],
    )
    .map_err(internal)?;
    db.execute(
        "DELETE FROM user_room_prefs WHERE room=?1 AND account=?2",
        params![room_id, account_id],
    )
    .map_err(internal)?;
    db.execute(
        "DELETE FROM invites WHERE room=?1 AND account=?2",
        params![room_id, account_id],
    )
    .map_err(internal)?;
    db.execute(
        "DELETE FROM members WHERE room=?1 AND account=?2",
        params![room_id, account_id],
    )
    .map_err(internal)?;
    Ok(())
}

/// POST /groups/create — Create a new group chat with optional name & initial members.
pub(super) async fn create(
    State(db): State<Store>,
    Extension(security): Extension<HubSecurity>,
    headers: HeaderMap,
    Json(input): Json<CreateGroupReq>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, now| {
        security.check_rate("groups_create", me, 10, 60)?;
        let project = match input.name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(n) => {
                validate_group_name(n)?;
                Some(n.to_owned())
            }
            None => None,
        };
        let room_id = random::<16>()?;
        let until = now + GROUP_CODE_TTL_MS;
        let mut created_code = None;
        for _ in 0..8 {
            let code = generate_code()?;
            if db
                .execute(
                    "INSERT INTO rooms(id,kind,owner,code,expires,project)
                     VALUES(?1,'meeting',?2,?3,?4,?5) ON CONFLICT(code) DO NOTHING",
                    params![room_id, me, code, until, project],
                )
                .map_err(internal)?
                == 1
            {
                created_code = Some(code);
                break;
            }
        }
        let code = created_code
            .ok_or_else(|| error(StatusCode::SERVICE_UNAVAILABLE, "请重试生成群号"))?;
        db.execute(
            "INSERT INTO members(room,account,role) VALUES(?1,?2,'owner')",
            params![room_id, me],
        )
        .map_err(internal)?;

        let mut added_count = 1usize;
        let mut seen = std::collections::HashSet::new();
        seen.insert(me.to_owned());
        for raw_uid in input.member_ids {
            let uid = raw_uid.trim().to_owned();
            if uid.is_empty() || !seen.insert(uid.clone()) {
                continue;
            }
            let exists: bool = db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM accounts WHERE id=?1)",
                    [&uid],
                    |r| r.get(0),
                )
                .map_err(internal)?;
            if !exists || contacts::is_blocked_between(db, me, &uid)? {
                continue;
            }
            db.execute(
                "INSERT OR IGNORE INTO members(room,account,after_seq,role) VALUES(?1,?2,0,'member')",
                params![room_id, uid],
            )
            .map_err(internal)?;
            added_count += 1;
        }

        let host_name: String = db
            .query_row(
                "SELECT COALESCE(name, legacy_label, '群主') FROM accounts WHERE id=?1",
                [me],
                |r| r.get(0),
            )
            .unwrap_or_else(|_| "群主".to_owned());
        let display_name = project
            .clone()
            .unwrap_or_else(|| format!("{host_name} 的群聊 · {}", &code[code.len().saturating_sub(4)..]));

        Ok(json!({
            "room_id": room_id,
            "code": code,
            "host": host_name,
            "expires_at": until,
            "project": project,
            "name": display_name,
            "members": added_count,
        }))
    })
    .await
}

/// GET /groups/{room_id}/members — List group details and all members with roles & online status.
pub(super) async fn members(
    State(db): State<Store>,
    headers: HeaderMap,
    Path(room_id): Path<String>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, now| {
        let (owner_id, my_role) = load_group_role(db, &room_id, me)?;
        let (code, expires, project, owner_name): (String, i64, Option<String>, String) = db
            .query_row(
                "SELECT r.code, COALESCE(r.expires, 0), r.project, COALESCE(a.name, a.legacy_label, '群主')
                 FROM rooms r JOIN accounts a ON a.id=r.owner WHERE r.id=?1",
                [&room_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .map_err(internal)?;
        let display_name = project.clone().unwrap_or_else(|| {
            format!(
                "{owner_name} 的群聊 · {}",
                &code[code.len().saturating_sub(4)..]
            )
        });
        let active_code = if expires > now {
            Some(code)
        } else {
            None
        };

        let mut stmt = db
            .prepare(
                "SELECT m.account,
                        COALESCE(a.name, a.legacy_label, m.account),
                        COALESCE(a.avatar, ''),
                        CASE WHEN r.owner=m.account THEN 'owner'
                             WHEN m.role='admin' THEN 'admin'
                             ELSE 'member' END AS eff_role,
                        EXISTS(SELECT 1 FROM sessions s WHERE s.account=m.account AND s.seen>?2-30000 AND s.expires>?2)
                 FROM members m
                 JOIN rooms r ON r.id=m.room
                 JOIN accounts a ON a.id=m.account
                 WHERE m.room=?1
                 ORDER BY CASE WHEN r.owner=m.account THEN 0 WHEN m.role='admin' THEN 1 ELSE 2 END,
                          COALESCE(a.name, a.legacy_label) COLLATE NOCASE",
            )
            .map_err(internal)?;
        let list = stmt
            .query_map(params![room_id, now], |r| {
                Ok(json!({
                    "id": r.get::<_, String>(0)?,
                    "name": r.get::<_, String>(1)?,
                    "avatar": r.get::<_, String>(2)?,
                    "role": r.get::<_, String>(3)?,
                    "online": r.get::<_, bool>(4)?,
                }))
            })
            .map_err(internal)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(internal)?;

        Ok(json!({
            "room_id": room_id,
            "name": display_name,
            "project": project,
            "owner_id": owner_id,
            "my_role": my_role,
            "code": active_code,
            "expires_at": expires,
            "members": list,
        }))
    })
    .await
}

/// POST /groups/refresh-code — Generate/refresh a 7-day 12-digit invite code (owner or admin).
pub(super) async fn refresh_code(
    State(db): State<Store>,
    headers: HeaderMap,
    Json(input): Json<RoomOnlyReq>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, now| {
        let (_, my_role) = load_group_role(db, &input.room_id, me)?;
        if my_role != "owner" && my_role != "admin" {
            return Err(error(StatusCode::FORBIDDEN, "只有群主或管理员可以刷新群号"));
        }
        let until = now + GROUP_CODE_TTL_MS;
        for _ in 0..8 {
            let code = generate_code()?;
            match db.execute(
                "UPDATE rooms SET code=?1, expires=?2 WHERE id=?3 AND kind='meeting'",
                params![code, until, input.room_id],
            ) {
                Ok(1) => {
                    return Ok(json!({
                        "room_id": input.room_id,
                        "code": code,
                        "expires_at": until,
                    }));
                }
                Ok(_) => return Err(error(StatusCode::NOT_FOUND, "群聊不存在")),
                Err(rusqlite::Error::SqliteFailure(e, _))
                    if e.code == rusqlite::ErrorCode::ConstraintViolation =>
                {
                    continue;
                }
                Err(e) => return Err(internal(e)),
            }
        }
        Err(error(StatusCode::SERVICE_UNAVAILABLE, "请重试刷新群号"))
    })
    .await
}

/// POST /groups/project & POST /groups/rename — Rename a group chat (owner or admin).
pub(super) async fn project(
    State(db): State<Store>,
    headers: HeaderMap,
    Json(input): Json<Change>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, _| {
        let name = input.name.trim();
        validate_group_name(name)?;
        let (_, my_role) = load_group_role(db, &input.room_id, me)?;
        if my_role != "owner" && my_role != "admin" {
            return Err(error(StatusCode::FORBIDDEN, "只有群主或管理员能修改群聊名称"));
        }
        if db
            .execute(
                "UPDATE rooms SET project=?1 WHERE id=?2 AND kind='meeting'",
                params![name, input.room_id],
            )
            .map_err(internal)?
            != 1
        {
            return Err(error(StatusCode::NOT_FOUND, "群聊不存在"));
        }
        Ok(json!({"ok": true, "name": name}))
    })
    .await
}

/// POST /groups/set-admin — Owner grants or revokes admin role for a member.
pub(super) async fn set_admin(
    State(db): State<Store>,
    headers: HeaderMap,
    Json(input): Json<SetAdminReq>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, _| {
        let (_, my_role) = load_group_role(db, &input.room_id, me)?;
        if my_role != "owner" {
            return Err(error(StatusCode::FORBIDDEN, "只有群主能设置管理员"));
        }
        let target = input.target_id.trim();
        if target.is_empty() || target == me {
            return Err(error(StatusCode::BAD_REQUEST, "不能修改群主自身的角色"));
        }
        let new_role = if input.is_admin { "admin" } else { "member" };
        let changed = db
            .execute(
                "UPDATE members SET role=?1 WHERE room=?2 AND account=?3",
                params![new_role, input.room_id, target],
            )
            .map_err(internal)?;
        if changed == 0 {
            return Err(error(StatusCode::NOT_FOUND, "该成员不在群聊中"));
        }
        Ok(json!({
            "ok": true,
            "room_id": input.room_id,
            "target_id": target,
            "role": new_role,
        }))
    })
    .await
}

/// POST /groups/transfer-owner — Owner transfers ownership to another member (former owner becomes admin).
pub(super) async fn transfer_owner(
    State(db): State<Store>,
    headers: HeaderMap,
    Json(input): Json<TargetIdReq>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, _| {
        let (_, my_role) = load_group_role(db, &input.room_id, me)?;
        if my_role != "owner" {
            return Err(error(StatusCode::FORBIDDEN, "只有群主能转让群主"));
        }
        let target = input.target_id.trim();
        if target.is_empty() || target == me {
            return Err(error(StatusCode::BAD_REQUEST, "请选择其他群成员作为新群主"));
        }
        if !member(db, &input.room_id, target)? {
            return Err(error(StatusCode::NOT_FOUND, "该成员不在群聊中"));
        }
        db.execute(
            "UPDATE rooms SET owner=?1 WHERE id=?2 AND kind='meeting'",
            params![target, input.room_id],
        )
        .map_err(internal)?;
        db.execute(
            "UPDATE members SET role='owner' WHERE room=?1 AND account=?2",
            params![input.room_id, target],
        )
        .map_err(internal)?;
        db.execute(
            "UPDATE members SET role='admin' WHERE room=?1 AND account=?2",
            params![input.room_id, me],
        )
        .map_err(internal)?;
        Ok(json!({
            "ok": true,
            "room_id": input.room_id,
            "owner_id": target,
        }))
    })
    .await
}

/// POST /groups/kick — Owner kicks admin/member; admin kicks regular member only.
pub(super) async fn kick(
    State(db): State<Store>,
    headers: HeaderMap,
    Json(input): Json<TargetIdReq>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, _| {
        let (owner_id, my_role) = load_group_role(db, &input.room_id, me)?;
        if my_role != "owner" && my_role != "admin" {
            return Err(error(StatusCode::FORBIDDEN, "只有群主或管理员可以移出成员"));
        }
        let target = input.target_id.trim();
        if target.is_empty() || target == me {
            return Err(error(StatusCode::BAD_REQUEST, "不能移出自己，请使用退出群聊"));
        }
        let target_raw_role: Option<String> = db
            .query_row(
                "SELECT role FROM members WHERE room=?1 AND account=?2",
                params![input.room_id, target],
                |r| r.get(0),
            )
            .optional()
            .map_err(internal)?;
        let Some(target_raw_role) = target_raw_role else {
            return Err(error(StatusCode::NOT_FOUND, "该成员不在群聊中"));
        };
        let target_role = if target == owner_id {
            "owner"
        } else if target_raw_role == "admin" {
            "admin"
        } else {
            "member"
        };
        if target_role == "owner" {
            return Err(error(StatusCode::FORBIDDEN, "不能移出群主"));
        }
        if my_role == "admin" && target_role != "member" {
            return Err(error(StatusCode::FORBIDDEN, "管理员只能移出普通成员"));
        }
        remove_member_records(db, &input.room_id, target)?;
        Ok(json!({
            "ok": true,
            "room_id": input.room_id,
            "kicked": target,
        }))
    })
    .await
}

/// POST /groups/leave — Non-owner member leaves the group cleanly.
pub(super) async fn leave(
    State(db): State<Store>,
    headers: HeaderMap,
    Json(input): Json<RoomOnlyReq>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, _| {
        let (_, my_role) = load_group_role(db, &input.room_id, me)?;
        if my_role == "owner" {
            return Err(error(
                StatusCode::BAD_REQUEST,
                "群主无法直接退群，请先转让群主或直接解散群聊",
            ));
        }
        remove_member_records(db, &input.room_id, me)?;
        Ok(json!({
            "ok": true,
            "room_id": input.room_id,
        }))
    })
    .await
}

/// POST /groups/dissolve — Owner permanently dissolves the group and deletes all room rows.
pub(super) async fn dissolve(
    State(db): State<Store>,
    headers: HeaderMap,
    Json(input): Json<RoomOnlyReq>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, _| {
        let (_, my_role) = load_group_role(db, &input.room_id, me)?;
        if my_role != "owner" {
            return Err(error(StatusCode::FORBIDDEN, "只有群主能解散群聊"));
        }
        let r = input.room_id.as_str();
        db.execute("DELETE FROM room_drive_uploads WHERE room=?1", [r])
            .map_err(internal)?;
        db.execute("DELETE FROM room_drive_nodes WHERE room=?1", [r])
            .map_err(internal)?;
        db.execute("DELETE FROM user_room_prefs WHERE room=?1", [r])
            .map_err(internal)?;
        db.execute("DELETE FROM user_favorites WHERE room=?1", [r])
            .map_err(internal)?;
        db.execute("DELETE FROM forward_bundles WHERE room=?1", [r])
            .map_err(internal)?;
        db.execute("DELETE FROM post_reactions WHERE room=?1", [r])
            .map_err(internal)?;
        db.execute("DELETE FROM room_pins WHERE room=?1", [r])
            .map_err(internal)?;
        db.execute("DELETE FROM room_events WHERE room=?1", [r])
            .map_err(internal)?;
        db.execute("DELETE FROM attachments WHERE room=?1", [r])
            .map_err(internal)?;
        db.execute("DELETE FROM posts WHERE room=?1", [r])
            .map_err(internal)?;
        db.execute("DELETE FROM agents WHERE room=?1", [r])
            .map_err(internal)?;
        db.execute("DELETE FROM invites WHERE room=?1", [r])
            .map_err(internal)?;
        db.execute("DELETE FROM members WHERE room=?1", [r])
            .map_err(internal)?;
        db.execute("DELETE FROM rooms WHERE id=?1", [r])
            .map_err(internal)?;
        Ok(json!({
            "ok": true,
            "dissolved": input.room_id,
        }))
    })
    .await
}

/// POST /groups/invite-member — Owner or admin adds a user into the group by account_id or username.
pub(super) async fn invite_member(
    State(db): State<Store>,
    Extension(security): Extension<HubSecurity>,
    headers: HeaderMap,
    Json(input): Json<InviteMemberReq>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, _| {
        security.check_rate("groups_invite", me, 20, 60)?;
        let (_, my_role) = load_group_role(db, &input.room_id, me)?;
        if my_role != "owner" && my_role != "admin" {
            return Err(error(StatusCode::FORBIDDEN, "只有群主或管理员可以邀请成员"));
        }
        let target: Option<(String, String)> = if let Some(aid) =
            input.account_id.as_deref().map(str::trim).filter(|s| !s.is_empty())
        {
            db.query_row(
                "SELECT id, COALESCE(name, legacy_label, id) FROM accounts WHERE id=?1",
                [aid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(internal)?
        } else if let Some(name) =
            input.name.as_deref().map(str::trim).filter(|s| !s.is_empty())
        {
            db.query_row(
                "SELECT id, COALESCE(name, legacy_label, id) FROM accounts WHERE name=?1",
                [name],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(internal)?
        } else {
            return Err(error(StatusCode::BAD_REQUEST, "请提供目标成员账号"));
        };
        let Some((peer_id, peer_name)) = target else {
            return Err(error(StatusCode::NOT_FOUND, "找不到该账号"));
        };
        if member(db, &input.room_id, &peer_id)? {
            return Err(error(StatusCode::CONFLICT, "该成员已在群聊中"));
        }
        if contacts::is_blocked_between(db, me, &peer_id)? {
            return Err(error(StatusCode::FORBIDDEN, "存在拉黑关系，无法邀请入群"));
        }
        db.execute(
            "INSERT OR IGNORE INTO members(room,account,after_seq,role)
             SELECT ?1,?2,COALESCE(MAX(seq),0),'member' FROM posts",
            params![input.room_id, peer_id],
        )
        .map_err(internal)?;
        db.execute(
            "DELETE FROM invites WHERE room=?1 AND account=?2",
            params![input.room_id, peer_id],
        )
        .map_err(internal)?;
        Ok(json!({
            "ok": true,
            "room_id": input.room_id,
            "member": {
                "id": peer_id,
                "name": peer_name,
                "role": "member",
            }
        }))
    })
    .await
}

pub(super) async fn agent(
    State(db): State<Store>,
    headers: HeaderMap,
    Json(input): Json<Change>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, _| {
        let room = &input.room_id;
        let name = input.name.trim();
        if !member(db, room, me)?
            || !db
                .query_row(
                    "SELECT kind='meeting' FROM rooms WHERE id=?1",
                    [room],
                    |r| r.get::<_, bool>(0),
                )
                .map_err(internal)?
        {
            return Err(error(StatusCode::FORBIDDEN, "仅群成员可以添加自己的 Agent"));
        }
        if name.chars().count() > 24
            || !name
                .chars()
                .all(|c| c.is_alphanumeric() || "._-".contains(c))
        {
            return Err(error(
                StatusCode::BAD_REQUEST,
                "Agent 名限 24 个字母、汉字、数字或 ._-",
            ));
        }
        db.execute(
            "UPDATE agents SET enabled=0 WHERE room=?1 AND owner=?2 AND enabled=1",
            params![room, me],
        )
        .map_err(internal)?;
        // Retain retired aliases so history and pending @mentions never change owners.
        if !name.is_empty()
            && db
                .execute(
                    "INSERT INTO agents(id,room,owner,name) VALUES(?1,?2,?3,?4)
            ON CONFLICT(room,name) DO UPDATE SET enabled=1 WHERE owner=excluded.owner",
                    params![random::<16>()?, room, me, name],
                )
                .map_err(internal)?
                == 0
        {
            return Err(error(StatusCode::CONFLICT, "此 Agent 名在本群已被使用"));
        }
        Ok(json!({"ok":true}))
    })
    .await
}
