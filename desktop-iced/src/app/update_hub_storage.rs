//! Hub credential, saved login profile, and local SQLite cache persistence.

use super::*;
use std::{fs, io::Write};

pub(super) fn legacy_path() -> std::path::PathBuf {
    desktop_data_dir().join("hub-device-v1.json")
}

pub(super) fn credentials() -> std::path::PathBuf {
    desktop_data_dir().join("hub-session-v2.json")
}

pub(super) fn receipts() -> std::path::PathBuf {
    desktop_data_dir().join("hub-read-v2.json")
}

pub(super) fn local_db_path() -> std::path::PathBuf {
    desktop_data_dir().join("hub-local.db")
}

pub(super) fn mail_to_cached(m: &HubMail) -> quickagent_bridge::hub_local_db::CachedMail {
    quickagent_bridge::hub_local_db::CachedMail {
        seq: m.seq,
        from: m.from.clone(),
        room_id: m.room_id.clone(),
        sender: m.sender.clone(),
        created_at: m.created_at,
        kind: m.kind.clone(),
        text: m.text.clone(),
        agent_id: m.agent_id.clone(),
        agent_owner: m.agent_owner.clone(),
        agent_name: m.agent_name.clone(),
        reply_to_seq: m.reply_to_seq,
        recalled_at: m.recalled_at,
    }
}

pub(super) fn cached_to_mail(c: quickagent_bridge::hub_local_db::CachedMail) -> HubMail {
    HubMail {
        seq: c.seq,
        from: c.from,
        room_id: c.room_id,
        sender: c.sender,
        created_at: c.created_at,
        kind: c.kind,
        text: c.text,
        agent_id: c.agent_id,
        agent_owner: c.agent_owner,
        agent_name: c.agent_name,
        reply_to_seq: c.reply_to_seq,
        recalled_at: c.recalled_at,
    }
}

pub(super) fn credentials_mirror() -> std::path::PathBuf {
    desktop_config_dir().join("hub-session-v2.json")
}

pub(super) fn login_profiles_path() -> std::path::PathBuf {
    desktop_data_dir().join("hub-login-profiles.json")
}

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
struct SavedHubLoginFile {
    #[serde(default = "default_remember_true")]
    remember_login: bool,
    #[serde(default)]
    profiles: Vec<HubSavedProfile>,
}

fn default_remember_true() -> bool {
    true
}

pub(super) fn load_saved_logins() -> (bool, Vec<HubSavedProfile>) {
    fs::read(login_profiles_path())
        .ok()
        .and_then(|b| serde_json::from_slice::<SavedHubLoginFile>(&b).ok())
        .map(|f| (f.remember_login, f.profiles))
        .unwrap_or((true, Vec::new()))
}

pub(super) fn save_saved_logins(remember_login: bool, profiles: &[HubSavedProfile]) {
    let Ok(payload) = serde_json::to_vec(&SavedHubLoginFile {
        remember_login,
        profiles: profiles.to_vec(),
    }) else {
        return;
    };
    let path = login_profiles_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut opts = fs::OpenOptions::new();
    opts.create(true).truncate(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    if let Ok(mut f) = opts.open(&path) {
        let _ = f.write_all(&payload);
        let _ = f.sync_all();
    }
}

pub(super) fn upsert_saved_profile(
    profiles: &mut Vec<HubSavedProfile>,
    server: String,
    name: String,
    password: String,
) {
    let srv = server.trim().to_owned();
    let nm = name.trim().to_owned();
    if srv.is_empty() || nm.is_empty() {
        return;
    }
    profiles.retain(|p| {
        !(p.server.trim().eq_ignore_ascii_case(&srv) && p.name.trim().eq_ignore_ascii_case(&nm))
    });
    profiles.insert(
        0,
        HubSavedProfile {
            server: srv,
            name: nm,
            password,
        },
    );
    profiles.truncate(12);
}

pub(super) fn save_device(device: &HubDevice) -> std::io::Result<()> {
    fs::create_dir_all(desktop_data_dir())?;
    let payload = serde_json::to_vec(device)?;
    let write_secure = |path: &std::path::Path| -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut opts = fs::OpenOptions::new();
        opts.create(true).truncate(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(path)?;
        file.write_all(&payload)?;
        file.sync_all()
    };
    write_secure(&credentials())?;
    let _ = write_secure(&credentials_mirror());
    Ok(())
}

pub(super) fn valid_name(name: &str) -> bool {
    (1..=32).contains(&name.chars().count())
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

impl Hub {
    pub fn load(persist: bool) -> Self {
        let mut hub = Self {
            remember_login: true,
            ..Self::default()
        };
        if persist {
            let (remember, profiles) = load_saved_logins();
            hub.remember_login = remember;
            hub.saved_profiles = profiles;
            hub.device = fs::read(credentials())
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok());
            hub.legacy = fs::read(legacy_path())
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok());
            hub.seen = fs::read(receipts())
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_default();
            hub.inbox = super::super::update_hub_inbox::load_desktop_inbox();
            hub.policy = super::super::update_hub_inbox::load_desktop_policy();
            if let Some(d) = hub.device.as_ref().or(hub.legacy.as_ref()) {
                hub.server = d.server.clone();
                hub.name = d.name.clone();
            } else if let Some(first) = hub.saved_profiles.first().cloned() {
                hub.server = first.server;
                hub.name = first.name;
                if hub.remember_login {
                    hub.password = first.password;
                }
            }
            if let Some(d) = hub.device.as_ref() {
                let _ = save_device(d);
                hub.load_local_cache();
            }
            hub.status = "正在连接…".into();
        }
        hub
    }

    pub(in crate::app) fn load_local_cache(&mut self) {
        let Some(dev) = &self.device else { return };
        let snap = quickagent_bridge::hub_local_db::load_snapshot(
            &local_db_path(),
            &dev.server,
            &dev.id,
        );
        self.cursor = snap.cursor;
        self.event_cursor = snap.event_cursor;
        self.mails = snap.mails.into_iter().map(cached_to_mail).collect();
        self.deleted_seqs = snap.deleted_seqs.into_iter().collect();
        self.reminders = snap.reminders;
        self.translations = snap.translations;
        self.voice_played = snap.voice_played.into_iter().collect();
    }

    pub(in crate::app) fn persist_voice_played(&self, seq: i64) {
        let Some(dev) = &self.device else { return };
        quickagent_bridge::hub_local_db::mark_voice_played(
            &local_db_path(),
            &dev.server,
            &dev.id,
            seq,
        );
    }

    pub(in crate::app) fn persist_reminder(
        &self,
        r: &quickagent_bridge::hub_local_db::HubReminder,
    ) {
        let Some(dev) = &self.device else { return };
        quickagent_bridge::hub_local_db::upsert_reminder(
            &local_db_path(),
            &dev.server,
            &dev.id,
            r,
        );
    }

    pub(in crate::app) fn delete_reminder(&self, id: &str) {
        quickagent_bridge::hub_local_db::remove_reminder(&local_db_path(), id);
    }

    pub(in crate::app) fn persist_translation(&self, seq: i64, translated: &str) {
        let Some(dev) = &self.device else { return };
        quickagent_bridge::hub_local_db::save_translation(
            &local_db_path(),
            &dev.server,
            &dev.id,
            seq,
            translated,
        );
    }

    pub(in crate::app) fn persist_local_cache(&self) {
        let Some(dev) = &self.device else { return };
        let cached: Vec<_> = self.mails.iter().map(mail_to_cached).collect();
        let deleted: Vec<i64> = self.deleted_seqs.iter().copied().collect();
        quickagent_bridge::hub_local_db::save_snapshot(
            &local_db_path(),
            &dev.server,
            &dev.id,
            self.cursor,
            self.event_cursor,
            &cached,
            &deleted,
        );
    }
}
