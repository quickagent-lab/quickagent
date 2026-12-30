//! Client-side local SQLite persistence (`hub-local.db`) for QuickAgent Hub.
//! Isolated by `(server, account_id)` scope so switching servers/accounts never leaks history.
//! Stores cached messages, incremental sync cursors (`cursor` + `event_cursor`), and local deletes.

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedMail {
    pub seq: i64,
    pub from: String,
    pub room_id: String,
    pub sender: String,
    pub created_at: i64,
    pub kind: String,
    pub text: String,
    pub agent_id: Option<String>,
    pub agent_owner: Option<String>,
    pub agent_name: Option<String>,
    pub reply_to_seq: Option<i64>,
    pub recalled_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HubReminder {
    pub id: String,
    pub room_id: String,
    pub seq: i64,
    pub label: String,
    pub remind_at: i64,
    pub fired: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriveSyncRule {
    pub room_id: String,
    pub auto_images: bool,
    pub auto_videos: bool,
    pub auto_audios: bool,
    pub auto_files: bool,
    pub local_dirs: Vec<String>,
    pub include_exts: String,
    pub exclude_patterns: String,
    pub last_sync_at: i64,
}

impl Default for DriveSyncRule {
    fn default() -> Self {
        Self {
            room_id: String::new(),
            auto_images: false,
            auto_videos: false,
            auto_audios: false,
            auto_files: false,
            local_dirs: Vec::new(),
            include_exts: String::new(),
            exclude_patterns: ".git,target,node_modules,.codex-workspace-mcp,dist".into(),
            last_sync_at: 0,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct HubLocalSnapshot {
    pub cursor: i64,
    pub event_cursor: i64,
    pub mails: Vec<CachedMail>,
    pub deleted_seqs: Vec<i64>,
    pub reminders: Vec<HubReminder>,
    pub translations: std::collections::HashMap<i64, String>,
    pub voice_played: Vec<i64>,
}

fn scope_key(server: &str, account_id: &str) -> String {
    format!("{}|{}", server.trim().trim_end_matches('/'), account_id.trim())
}

fn open_db(path: &Path) -> rusqlite::Result<Connection> {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let conn = Connection::open(path)?;
    conn.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA synchronous=NORMAL;
         CREATE TABLE IF NOT EXISTS hub_sync_state(
           scope TEXT PRIMARY KEY,
           cursor INTEGER NOT NULL DEFAULT 0,
           event_cursor INTEGER NOT NULL DEFAULT 0
         );
         CREATE TABLE IF NOT EXISTS hub_messages(
           scope TEXT NOT NULL,
           seq INTEGER NOT NULL,
           room_id TEXT NOT NULL,
           sender_id TEXT NOT NULL,
           sender_name TEXT NOT NULL,
           kind TEXT NOT NULL,
           body TEXT NOT NULL,
           created_at INTEGER NOT NULL,
           agent_id TEXT,
           agent_owner TEXT,
           agent_name TEXT,
           reply_to_seq INTEGER,
           recalled_at INTEGER,
           PRIMARY KEY(scope, seq)
         );
         CREATE INDEX IF NOT EXISTS hub_messages_room ON hub_messages(scope, room_id, seq);
         CREATE TABLE IF NOT EXISTS hub_deleted_seqs(
           scope TEXT NOT NULL,
           seq INTEGER NOT NULL,
           PRIMARY KEY(scope, seq)
         );
         CREATE TABLE IF NOT EXISTS hub_reminders(
           id TEXT PRIMARY KEY,
           scope TEXT NOT NULL,
           room_id TEXT NOT NULL,
           seq INTEGER NOT NULL,
           label TEXT NOT NULL,
           remind_at INTEGER NOT NULL,
           fired INTEGER NOT NULL DEFAULT 0
         );
         CREATE INDEX IF NOT EXISTS hub_reminders_scope ON hub_reminders(scope, remind_at);
         CREATE TABLE IF NOT EXISTS hub_translations(
           scope TEXT NOT NULL,
           seq INTEGER NOT NULL,
           translated TEXT NOT NULL,
           updated_at INTEGER NOT NULL,
           PRIMARY KEY(scope, seq)
         );
         CREATE TABLE IF NOT EXISTS hub_voice_played(
           scope TEXT NOT NULL,
           seq INTEGER NOT NULL,
           PRIMARY KEY(scope, seq)
         );
         CREATE TABLE IF NOT EXISTS hub_drive_sync_rules(
           scope TEXT NOT NULL,
           room_id TEXT NOT NULL,
           rule_json TEXT NOT NULL,
           updated_at INTEGER NOT NULL,
           PRIMARY KEY(scope, room_id)
         );",
    )?;
    Ok(conn)
}

pub fn load_snapshot(db_path: &Path, server: &str, account_id: &str) -> HubLocalSnapshot {
    if server.trim().is_empty() || account_id.trim().is_empty() {
        return HubLocalSnapshot::default();
    }
    let Ok(conn) = open_db(db_path) else {
        return HubLocalSnapshot::default();
    };
    let scope = scope_key(server, account_id);
    let (cursor, event_cursor) = conn
        .query_row(
            "SELECT cursor, event_cursor FROM hub_sync_state WHERE scope=?1",
            params![scope],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
        )
        .optional()
        .ok()
        .flatten()
        .unwrap_or((0, 0));

    let mails = conn
        .prepare(
            "SELECT seq, sender_id, room_id, sender_name, created_at, kind, body,
                    agent_id, agent_owner, agent_name, reply_to_seq, recalled_at
             FROM hub_messages
             WHERE scope=?1
             ORDER BY seq ASC",
        )
        .and_then(|mut stmt| {
            let rows = stmt.query_map(params![scope], |r| {
                Ok(CachedMail {
                    seq: r.get(0)?,
                    from: r.get(1)?,
                    room_id: r.get(2)?,
                    sender: r.get(3)?,
                    created_at: r.get(4)?,
                    kind: r.get(5)?,
                    text: r.get(6)?,
                    agent_id: r.get(7)?,
                    agent_owner: r.get(8)?,
                    agent_name: r.get(9)?,
                    reply_to_seq: r.get(10)?,
                    recalled_at: r.get(11)?,
                })
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
        })
        .unwrap_or_default();

    let deleted_seqs = conn
        .prepare("SELECT seq FROM hub_deleted_seqs WHERE scope=?1")
        .and_then(|mut stmt| {
            let rows = stmt.query_map(params![scope], |r| r.get::<_, i64>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
        })
        .unwrap_or_default();

    let reminders = conn
        .prepare(
            "SELECT id, room_id, seq, label, remind_at, fired
             FROM hub_reminders WHERE scope=?1 ORDER BY remind_at ASC",
        )
        .and_then(|mut stmt| {
            let rows = stmt.query_map(params![scope], |r| {
                Ok(HubReminder {
                    id: r.get(0)?,
                    room_id: r.get(1)?,
                    seq: r.get(2)?,
                    label: r.get(3)?,
                    remind_at: r.get(4)?,
                    fired: r.get::<_, i64>(5)? != 0,
                })
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
        })
        .unwrap_or_default();

    let mut translations = std::collections::HashMap::new();
    if let Ok(mut stmt) = conn.prepare(
        "SELECT seq, translated FROM hub_translations WHERE scope=?1",
    ) && let Ok(rows) = stmt.query_map(params![scope], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
    }) {
        for row in rows.flatten() {
            translations.insert(row.0, row.1);
        }
    }

    let voice_played = conn
        .prepare("SELECT seq FROM hub_voice_played WHERE scope=?1")
        .and_then(|mut stmt| {
            let rows = stmt.query_map(params![scope], |r| r.get::<_, i64>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
        })
        .unwrap_or_default();

    HubLocalSnapshot {
        cursor,
        event_cursor,
        mails,
        deleted_seqs,
        reminders,
        translations,
        voice_played,
    }
}

pub fn mark_voice_played(db_path: &Path, server: &str, account_id: &str, seq: i64) {
    if server.trim().is_empty() || account_id.trim().is_empty() {
        return;
    }
    let Ok(conn) = open_db(db_path) else { return };
    let scope = scope_key(server, account_id);
    let _ = conn.execute(
        "INSERT OR IGNORE INTO hub_voice_played(scope, seq) VALUES(?1, ?2)",
        params![scope, seq],
    );
}

pub fn upsert_reminder(db_path: &Path, server: &str, account_id: &str, reminder: &HubReminder) {
    if server.trim().is_empty() || account_id.trim().is_empty() {
        return;
    }
    let Ok(conn) = open_db(db_path) else { return };
    let scope = scope_key(server, account_id);
    let _ = conn.execute(
        "INSERT INTO hub_reminders(id, scope, room_id, seq, label, remind_at, fired)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(id) DO UPDATE SET
           label=excluded.label, remind_at=excluded.remind_at, fired=excluded.fired",
        params![
            reminder.id,
            scope,
            reminder.room_id,
            reminder.seq,
            reminder.label,
            reminder.remind_at,
            i64::from(reminder.fired),
        ],
    );
}

pub fn remove_reminder(db_path: &Path, id: &str) {
    let Ok(conn) = open_db(db_path) else { return };
    let _ = conn.execute("DELETE FROM hub_reminders WHERE id=?1", params![id]);
}

pub fn save_translation(db_path: &Path, server: &str, account_id: &str, seq: i64, translated: &str) {
    if server.trim().is_empty() || account_id.trim().is_empty() {
        return;
    }
    let Ok(conn) = open_db(db_path) else { return };
    let scope = scope_key(server, account_id);
    let now = chrono::Utc::now().timestamp_millis();
    let _ = conn.execute(
        "INSERT INTO hub_translations(scope, seq, translated, updated_at)
         VALUES(?1, ?2, ?3, ?4)
         ON CONFLICT(scope, seq) DO UPDATE SET translated=excluded.translated, updated_at=excluded.updated_at",
        params![scope, seq, translated, now],
    );
}

pub fn save_snapshot(
    db_path: &Path,
    server: &str,
    account_id: &str,
    cursor: i64,
    event_cursor: i64,
    mails: &[CachedMail],
    deleted_seqs: &[i64],
) {
    if server.trim().is_empty() || account_id.trim().is_empty() {
        return;
    }
    let Ok(mut conn) = open_db(db_path) else {
        return;
    };
    let Ok(tx) = conn.transaction() else {
        return;
    };
    let scope = scope_key(server, account_id);
    let _ = tx.execute(
        "INSERT INTO hub_sync_state(scope, cursor, event_cursor)
         VALUES(?1, ?2, ?3)
         ON CONFLICT(scope) DO UPDATE SET cursor=excluded.cursor, event_cursor=excluded.event_cursor",
        params![scope, cursor, event_cursor],
    );
    if let Ok(mut stmt) = tx.prepare(
        "INSERT INTO hub_messages(
           scope, seq, room_id, sender_id, sender_name, kind, body, created_at,
           agent_id, agent_owner, agent_name, reply_to_seq, recalled_at
         ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)
         ON CONFLICT(scope, seq) DO UPDATE SET
           body=excluded.body,
           recalled_at=excluded.recalled_at,
           reply_to_seq=excluded.reply_to_seq",
    ) {
        for m in mails {
            let _ = stmt.execute(params![
                scope,
                m.seq,
                m.room_id,
                m.from,
                m.sender,
                m.kind,
                m.text,
                m.created_at,
                m.agent_id,
                m.agent_owner,
                m.agent_name,
                m.reply_to_seq,
                m.recalled_at,
            ]);
        }
    }
    if let Ok(mut del_stmt) =
        tx.prepare("INSERT OR IGNORE INTO hub_deleted_seqs(scope, seq) VALUES(?1, ?2)")
    {
        for &seq in deleted_seqs {
            let _ = del_stmt.execute(params![scope, seq]);
        }
    }
    let _ = tx.commit();
}

pub fn load_drive_sync_rules(
    db_path: &Path,
    server: &str,
    account_id: &str,
) -> std::collections::HashMap<String, DriveSyncRule> {
    let mut out = std::collections::HashMap::new();
    if server.trim().is_empty() || account_id.trim().is_empty() {
        return out;
    }
    let Ok(conn) = open_db(db_path) else {
        return out;
    };
    let scope = scope_key(server, account_id);
    if let Ok(mut stmt) = conn
        .prepare("SELECT room_id, rule_json FROM hub_drive_sync_rules WHERE scope=?1")
        && let Ok(rows) = stmt.query_map(params![scope], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })
    {
        for (room_id, raw) in rows.flatten() {
            if let Ok(mut rule) = serde_json::from_str::<DriveSyncRule>(&raw) {
                rule.room_id = room_id.clone();
                out.insert(room_id, rule);
            }
        }
    }
    out
}

pub fn save_drive_sync_rule(
    db_path: &Path,
    server: &str,
    account_id: &str,
    rule: &DriveSyncRule,
) {
    if server.trim().is_empty() || account_id.trim().is_empty() || rule.room_id.trim().is_empty() {
        return;
    }
    let Ok(conn) = open_db(db_path) else {
        return;
    };
    let Ok(raw) = serde_json::to_string(rule) else {
        return;
    };
    let scope = scope_key(server, account_id);
    let now = chrono::Utc::now().timestamp_millis();
    let _ = conn.execute(
        "INSERT INTO hub_drive_sync_rules(scope, room_id, rule_json, updated_at)
         VALUES(?1, ?2, ?3, ?4)
         ON CONFLICT(scope, room_id) DO UPDATE SET rule_json=excluded.rule_json, updated_at=excluded.updated_at",
        params![scope, rule.room_id, raw, now],
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_db_persists_messages_recalls_deletes_and_isolates_scopes() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("hub-local.db");

        let m1 = CachedMail {
            seq: 1,
            from: "u1".into(),
            room_id: "dm:u1:u2".into(),
            sender: "Alice".into(),
            created_at: 1000,
            kind: "text".into(),
            text: "hi".into(),
            agent_id: None,
            agent_owner: None,
            agent_name: None,
            reply_to_seq: None,
            recalled_at: None,
        };
        let mut m2 = m1.clone();
        m2.seq = 2;
        m2.text = "reply".into();
        m2.reply_to_seq = Some(1);

        save_snapshot(&db, "https://hub.a", "u1", 2, 5, &[m1.clone(), m2.clone()], &[1]);
        save_snapshot(&db, "https://hub.b", "u9", 10, 11, &[], &[]);

        let loaded = load_snapshot(&db, "https://hub.a/", "u1");
        assert_eq!(loaded.cursor, 2);
        assert_eq!(loaded.event_cursor, 5);
        assert_eq!(loaded.mails.len(), 2);
        assert_eq!(loaded.mails[1].reply_to_seq, Some(1));
        assert_eq!(loaded.deleted_seqs, vec![1]);

        let other = load_snapshot(&db, "https://hub.b", "u9");
        assert_eq!(other.cursor, 10);
        assert!(other.mails.is_empty());

        // Recall update overwrites cached body/recalled_at cleanly
        let mut recalled = m2.clone();
        recalled.text.clear();
        recalled.recalled_at = Some(2000);
        save_snapshot(&db, "https://hub.a", "u1", 2, 6, &[recalled], &[1]);
        let after = load_snapshot(&db, "https://hub.a", "u1");
        assert_eq!(after.event_cursor, 6);
        assert_eq!(after.mails[1].recalled_at, Some(2000));
        assert_eq!(after.mails[1].text, "");

        let rule = DriveSyncRule {
            room_id: "drv_private_1".into(),
            auto_images: true,
            auto_files: true,
            local_dirs: vec!["D:/WorkDocs".into()],
            include_exts: "pdf,docx,png".into(),
            ..Default::default()
        };
        save_drive_sync_rule(&db, "https://hub.a", "u1", &rule);
        let rules = load_drive_sync_rules(&db, "https://hub.a/", "u1");
        assert_eq!(rules.get("drv_private_1"), Some(&rule));
        assert!(load_drive_sync_rules(&db, "https://hub.b", "u9").is_empty());
    }
}
