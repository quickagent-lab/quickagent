//! Atomic upgrade: every legacy identity stays isolated until its owner claims it.
use rusqlite::Connection;

pub(super) fn init(db: &mut Connection) -> rusqlite::Result<()> {
    db.execute_batch("PRAGMA foreign_keys=ON;")?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let version: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version == 10 {
        super::drive::consolidate_all_duplicate_private_rooms(&tx)?;
        return tx.commit();
    }
    if version == 9 {
        v10_group_roles(&tx)?;
        super::drive::consolidate_all_duplicate_private_rooms(&tx)?;
        return tx.commit();
    }
    if version == 8 {
        v9_room_drive(&tx)?;
        v10_group_roles(&tx)?;
        return tx.commit();
    }
    if version == 7 {
        v8_phase2_tables(&tx)?;
        v9_room_drive(&tx)?;
        v10_group_roles(&tx)?;
        return tx.commit();
    }
    if version == 6 {
        v7_events_and_media(&tx)?;
        v8_phase2_tables(&tx)?;
        v9_room_drive(&tx)?;
        v10_group_roles(&tx)?;
        return tx.commit();
    }
    if version == 5 {
        avatars(&tx)?;
        v7_events_and_media(&tx)?;
        v8_phase2_tables(&tx)?;
        v9_room_drive(&tx)?;
        v10_group_roles(&tx)?;
        return tx.commit();
    }
    if version == 4 {
        contacts(&tx)?;
        avatars(&tx)?;
        v7_events_and_media(&tx)?;
        v8_phase2_tables(&tx)?;
        v9_room_drive(&tx)?;
        v10_group_roles(&tx)?;
        return tx.commit();
    }
    if version == 3 {
        attachments(&tx)?;
        contacts(&tx)?;
        avatars(&tx)?;
        v7_events_and_media(&tx)?;
        v8_phase2_tables(&tx)?;
        v9_room_drive(&tx)?;
        v10_group_roles(&tx)?;
        return tx.commit();
    }
    if version == 2 {
        collaboration(&tx)?;
        attachments(&tx)?;
        contacts(&tx)?;
        avatars(&tx)?;
        v7_events_and_media(&tx)?;
        v8_phase2_tables(&tx)?;
        v9_room_drive(&tx)?;
        v10_group_roles(&tx)?;
        return tx.commit();
    }
    if version != 0 {
        return Err(rusqlite::Error::InvalidQuery);
    }
    tx.execute_batch("CREATE TABLE accounts(
        id TEXT PRIMARY KEY, name TEXT UNIQUE COLLATE NOCASE, salt TEXT, digest BLOB,
        legacy_hash BLOB UNIQUE, legacy_label TEXT);
      CREATE TABLE sessions(token_hash BLOB PRIMARY KEY, account TEXT NOT NULL REFERENCES accounts,
        kind TEXT NOT NULL, seen INTEGER NOT NULL, expires INTEGER NOT NULL);
      CREATE INDEX session_presence ON sessions(account,seen);
      CREATE TABLE rooms(id TEXT PRIMARY KEY, kind TEXT NOT NULL CHECK(kind IN ('direct','meeting')),
        owner TEXT NOT NULL REFERENCES accounts, other TEXT REFERENCES accounts,
        code TEXT UNIQUE, expires INTEGER, UNIQUE(owner,other),
        CHECK((kind='direct' AND owner<other AND other IS NOT NULL AND code IS NULL) OR
              (kind='meeting' AND other IS NULL AND code IS NOT NULL)));
      CREATE TABLE members(room TEXT REFERENCES rooms, account TEXT REFERENCES accounts,
        after_seq INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(room,account));
      CREATE INDEX member_rooms ON members(account,room);
      CREATE TABLE invites(room TEXT REFERENCES rooms, account TEXT REFERENCES accounts,
        PRIMARY KEY(room,account));
      CREATE TABLE posts(seq INTEGER PRIMARY KEY AUTOINCREMENT, room TEXT NOT NULL REFERENCES rooms,
        sender TEXT NOT NULL REFERENCES accounts, client_id TEXT NOT NULL, kind TEXT NOT NULL,
        body TEXT NOT NULL, created INTEGER NOT NULL, UNIQUE(sender,client_id));
      CREATE INDEX room_history ON posts(room,seq);")?;
    let legacy: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='devices')",
        [],
        |row| row.get(0),
    )?;
    if legacy {
        tx.execute_batch("INSERT INTO accounts(id,legacy_hash,legacy_label) SELECT id,token_hash,name FROM devices;
          INSERT INTO rooms(id,kind,owner,other)
            SELECT 'dm:'||owner||':'||peer,'direct',owner,peer FROM contacts WHERE owner<peer;
          INSERT INTO members(room,account) SELECT id,owner FROM rooms UNION ALL SELECT id,other FROM rooms;
          INSERT INTO posts(seq,room,sender,client_id,kind,body,created)
            SELECT seq,'dm:'||min(sender,recipient)||':'||max(sender,recipient),sender,client_id,kind,body,created FROM mail;
          DROP TABLE mail; DROP TABLE contacts; DROP TABLE devices;")?;
    }
    collaboration(&tx)?;
    attachments(&tx)?;
    contacts(&tx)?;
    avatars(&tx)?;
    v7_events_and_media(&tx)?;
    v8_phase2_tables(&tx)?;
    v9_room_drive(&tx)?;
    v10_group_roles(&tx)?;
    tx.commit()
}

fn collaboration(tx: &Connection) -> rusqlite::Result<()> {
    tx.execute_batch(
        "ALTER TABLE rooms ADD COLUMN project TEXT;
      CREATE TABLE agents(id TEXT PRIMARY KEY, room TEXT NOT NULL, owner TEXT NOT NULL,
        name TEXT NOT NULL COLLATE NOCASE, enabled INTEGER NOT NULL DEFAULT 1,
        FOREIGN KEY(room,owner) REFERENCES members(room,account), UNIQUE(room,name));
      CREATE UNIQUE INDEX one_agent_per_member ON agents(room,owner) WHERE enabled=1;
      ALTER TABLE posts ADD COLUMN agent TEXT REFERENCES agents;
      PRAGMA user_version=3;",
    )
}

fn attachments(tx: &Connection) -> rusqlite::Result<()> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS attachments(
        id TEXT PRIMARY KEY,
        room TEXT NOT NULL REFERENCES rooms,
        uploader TEXT NOT NULL REFERENCES accounts,
        name TEXT NOT NULL,
        mime TEXT NOT NULL,
        size INTEGER NOT NULL,
        is_image INTEGER NOT NULL DEFAULT 0,
        sha256 BLOB NOT NULL,
        created INTEGER NOT NULL);
      CREATE INDEX IF NOT EXISTS attachment_room ON attachments(room, created);
      PRAGMA user_version=4;",
    )
}

fn contacts(tx: &Connection) -> rusqlite::Result<()> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS friend_requests(
        id TEXT PRIMARY KEY,
        requester TEXT NOT NULL REFERENCES accounts,
        recipient TEXT NOT NULL REFERENCES accounts,
        note TEXT NOT NULL DEFAULT '',
        created INTEGER NOT NULL,
        UNIQUE(requester, recipient),
        CHECK(requester <> recipient));
      CREATE INDEX IF NOT EXISTS friend_req_recipient ON friend_requests(recipient, created);
      CREATE INDEX IF NOT EXISTS friend_req_requester ON friend_requests(requester, created);
      PRAGMA user_version=5;",
    )
}

fn avatars(tx: &Connection) -> rusqlite::Result<()> {
    tx.execute_batch(
        "ALTER TABLE accounts ADD COLUMN avatar TEXT NOT NULL DEFAULT '';
      PRAGMA user_version=6;",
    )
}

fn v7_events_and_media(tx: &Connection) -> rusqlite::Result<()> {
    tx.execute_batch(
        "ALTER TABLE posts ADD COLUMN reply_to_seq INTEGER;
      ALTER TABLE posts ADD COLUMN recalled_at INTEGER;
      ALTER TABLE attachments ADD COLUMN remote_ref TEXT NOT NULL DEFAULT '';
      CREATE INDEX IF NOT EXISTS attachment_sha256 ON attachments(sha256);
      CREATE TABLE IF NOT EXISTS room_events(
        event_id INTEGER PRIMARY KEY AUTOINCREMENT,
        room TEXT NOT NULL REFERENCES rooms,
        kind TEXT NOT NULL,
        payload TEXT NOT NULL,
        created INTEGER NOT NULL);
      CREATE INDEX IF NOT EXISTS room_events_room_id ON room_events(room, event_id);
      PRAGMA user_version=7;",
    )
}

fn v8_phase2_tables(tx: &Connection) -> rusqlite::Result<()> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS room_pins(
        room TEXT NOT NULL REFERENCES rooms,
        seq INTEGER NOT NULL,
        pinned_by TEXT NOT NULL REFERENCES accounts,
        pinned_at INTEGER NOT NULL,
        PRIMARY KEY(room, seq));
      CREATE TABLE IF NOT EXISTS post_reactions(
        room TEXT NOT NULL REFERENCES rooms,
        seq INTEGER NOT NULL,
        account TEXT NOT NULL REFERENCES accounts,
        emoji TEXT NOT NULL,
        created INTEGER NOT NULL,
        PRIMARY KEY(room, seq, account, emoji));
      CREATE INDEX IF NOT EXISTS post_reactions_room ON post_reactions(room, seq);
      CREATE TABLE IF NOT EXISTS forward_bundles(
        id TEXT PRIMARY KEY,
        room TEXT NOT NULL REFERENCES rooms,
        creator TEXT NOT NULL REFERENCES accounts,
        title TEXT NOT NULL,
        payload TEXT NOT NULL,
        created INTEGER NOT NULL);
      CREATE TABLE IF NOT EXISTS user_favorites(
        id TEXT PRIMARY KEY,
        account TEXT NOT NULL REFERENCES accounts,
        room TEXT NOT NULL,
        seq INTEGER NOT NULL,
        kind TEXT NOT NULL,
        title TEXT NOT NULL DEFAULT '',
        payload TEXT NOT NULL,
        created INTEGER NOT NULL);
      CREATE INDEX IF NOT EXISTS user_favorites_acct ON user_favorites(account, created DESC);
      CREATE TABLE IF NOT EXISTS user_blocks(
        blocker TEXT NOT NULL REFERENCES accounts,
        blocked TEXT NOT NULL REFERENCES accounts,
        created INTEGER NOT NULL,
        PRIMARY KEY(blocker, blocked),
        CHECK(blocker <> blocked));
      CREATE INDEX IF NOT EXISTS user_blocks_blocked ON user_blocks(blocked);
      CREATE TABLE IF NOT EXISTS user_room_prefs(
        account TEXT NOT NULL REFERENCES accounts,
        room TEXT NOT NULL REFERENCES rooms,
        read_seq INTEGER NOT NULL DEFAULT 0,
        pinned INTEGER NOT NULL DEFAULT 0,
        muted INTEGER NOT NULL DEFAULT 0,
        updated INTEGER NOT NULL,
        PRIMARY KEY(account, room));
      PRAGMA user_version=8;",
    )
}

fn v9_room_drive(tx: &Connection) -> rusqlite::Result<()> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS room_drive_nodes(
        id TEXT PRIMARY KEY,
        room TEXT NOT NULL REFERENCES rooms,
        parent_id TEXT NOT NULL DEFAULT '',
        name TEXT NOT NULL,
        is_dir INTEGER NOT NULL DEFAULT 0,
        size INTEGER NOT NULL DEFAULT 0,
        mime TEXT NOT NULL DEFAULT '',
        sha256 BLOB NOT NULL DEFAULT X'',
        remote_ref TEXT NOT NULL DEFAULT '',
        uploader TEXT NOT NULL REFERENCES accounts,
        created INTEGER NOT NULL,
        updated INTEGER NOT NULL,
        deleted_at INTEGER);
      CREATE INDEX IF NOT EXISTS drive_nodes_room_parent ON room_drive_nodes(room, parent_id, deleted_at);
      CREATE INDEX IF NOT EXISTS drive_nodes_sha256 ON room_drive_nodes(sha256);
      CREATE TABLE IF NOT EXISTS room_drive_uploads(
        id TEXT PRIMARY KEY,
        room TEXT NOT NULL REFERENCES rooms,
        parent_id TEXT NOT NULL DEFAULT '',
        name TEXT NOT NULL,
        mime TEXT NOT NULL DEFAULT 'application/octet-stream',
        total_size INTEGER NOT NULL,
        uploaded_bytes INTEGER NOT NULL DEFAULT 0,
        chunk_size INTEGER NOT NULL,
        uploader TEXT NOT NULL REFERENCES accounts,
        gdrive_session_uri TEXT NOT NULL DEFAULT '',
        temp_path TEXT NOT NULL DEFAULT '',
        sha256_hint TEXT NOT NULL DEFAULT '',
        created INTEGER NOT NULL,
        updated INTEGER NOT NULL);
      CREATE INDEX IF NOT EXISTS drive_uploads_room ON room_drive_uploads(room, uploader);
      PRAGMA user_version=9;",
    )
}

fn v10_group_roles(tx: &Connection) -> rusqlite::Result<()> {
    let has_role: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('members') WHERE name='role')",
        [],
        |r| r.get(0),
    )?;
    if !has_role {
        tx.execute_batch("ALTER TABLE members ADD COLUMN role TEXT NOT NULL DEFAULT 'member';")?;
    }
    tx.execute_batch(
        "UPDATE members SET role='owner'
         WHERE EXISTS(SELECT 1 FROM rooms r WHERE r.id=members.room AND r.kind='meeting' AND r.owner=members.account);
         PRAGMA user_version=10;",
    )
}
