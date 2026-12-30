//! Zero-RAM-buffering streaming client for QuickAgent Hub `file-relay-v1` (up to 10 GiB).
//! Uses `reqwest::blocking::Body::sized` over a custom 64 KiB `ProgressSha256Reader` for true
//! TCP backpressure, on-the-fly SHA-256 verification, atomic `.part` rename, and live progress.

use crate::kernel::hub::server_origin;
use crate::state::{HubLiveFileMeta, HubLiveTransfer, HubLiveTransferStatus};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::File,
    io::{self, Read, Write},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

struct LiveEntry {
    info: HubLiveTransfer,
    cancel: Arc<AtomicBool>,
}

#[derive(Clone, Default)]
pub(crate) struct LiveRelayStore {
    entries: Arc<Mutex<HashMap<String, LiveEntry>>>,
}

impl LiveRelayStore {
    pub fn snapshot(&self) -> HashMap<String, HubLiveTransfer> {
        self.entries
            .lock()
            .map(|m| m.iter().map(|(k, v)| (k.clone(), v.info.clone())).collect())
            .unwrap_or_default()
    }

    pub fn has_active(&self) -> bool {
        self.entries
            .lock()
            .map(|m| {
                m.values().any(|e| {
                    matches!(
                        e.info.status,
                        HubLiveTransferStatus::Waiting
                            | HubLiveTransferStatus::Transferring
                            | HubLiveTransferStatus::Verifying
                    )
                })
            })
            .unwrap_or(false)
    }

    fn insert(&self, info: HubLiveTransfer) -> Arc<AtomicBool> {
        let cancel = Arc::new(AtomicBool::new(false));
        if let Ok(mut m) = self.entries.lock() {
            m.insert(
                info.offer_id.clone(),
                LiveEntry {
                    info,
                    cancel: Arc::clone(&cancel),
                },
            );
        }
        cancel
    }

    fn update(&self, offer_id: &str, f: impl FnOnce(&mut HubLiveTransfer)) {
        if let Ok(mut m) = self.entries.lock()
            && let Some(e) = m.get_mut(offer_id)
        {
            f(&mut e.info);
        }
    }

    pub fn mark_cancelled(&self, offer_id: &str) {
        if let Ok(mut m) = self.entries.lock()
            && let Some(e) = m.get_mut(offer_id)
        {
            e.cancel.store(true, Ordering::Release);
            if !matches!(e.info.status, HubLiveTransferStatus::Done) {
                e.info.status = HubLiveTransferStatus::Cancelled;
                e.info.bytes_per_sec = 0;
            }
        }
    }

    pub fn cancel_all(&self) {
        if let Ok(mut m) = self.entries.lock() {
            for e in m.values_mut() {
                e.cancel.store(true, Ordering::Release);
            }
        }
    }
}

pub async fn offer_live_file(
    server: String,
    token: String,
    room_id: String,
    name: String,
    size: u64,
) -> Result<HubLiveFileMeta, String> {
    let server = server_origin(&server)?;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())?;
    let resp = client
        .post(format!("{server}/agent/hub/v2/file-relay/offer"))
        .bearer_auth(token)
        .json(&json!({ "room_id": room_id, "name": name, "size": size }))
        .send()
        .await
        .map_err(|_| "无法连接 Hub 发起在线闪传")?;
    let status = resp.status();
    let bytes = resp.bytes().await.map_err(|_| "Hub 连接中断")?;
    if !status.is_success() {
        let err = serde_json::from_slice::<Value>(&bytes).unwrap_or(json!({}));
        return Err(err["error"]
            .as_str()
            .map(String::from)
            .unwrap_or_else(|| format!("发起在线闪传失败 (HTTP {status})")));
    }
    serde_json::from_slice(&bytes).map_err(|_| "闪传回执格式无效".into())
}

pub async fn cancel_live_offer_remote(server: String, token: String, offer_id: String) {
    let Ok(server) = server_origin(&server) else {
        return;
    };
    let Ok(client) = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(8))
        .build()
    else {
        return;
    };
    let _ = client
        .post(format!(
            "{server}/agent/hub/v2/file-relay/{}/cancel",
            urlencoding::encode(&offer_id)
        ))
        .bearer_auth(token)
        .send()
        .await;
}

struct ProgressSha256Reader {
    file: File,
    hasher: Sha256,
    store: LiveRelayStore,
    offer_id: String,
    cancel: Arc<AtomicBool>,
    sent: u64,
    last_tick: Instant,
    last_sent: u64,
    final_hex: Arc<Mutex<Option<String>>>,
}

impl Read for ProgressSha256Reader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.cancel.load(Ordering::Acquire) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "用户已取消发送"));
        }
        let max_len = buf.len().min(64 * 1024);
        let n = self.file.read(&mut buf[..max_len])?;
        if n == 0 {
            let hex = format!("{:x}", self.hasher.clone().finalize());
            if let Ok(mut g) = self.final_hex.lock() {
                *g = Some(hex);
            }
            self.store.update(&self.offer_id, |t| {
                t.transferred = self.sent;
                t.bytes_per_sec = 0;
            });
            return Ok(0);
        }
        self.hasher.update(&buf[..n]);
        self.sent = self.sent.saturating_add(n as u64);
        let elapsed = self.last_tick.elapsed();
        if elapsed >= Duration::from_millis(160) {
            let delta = self.sent.saturating_sub(self.last_sent);
            let bps = ((delta as f64) / elapsed.as_secs_f64().max(0.001)) as u64;
            self.last_tick = Instant::now();
            self.last_sent = self.sent;
            let sent = self.sent;
            self.store.update(&self.offer_id, |t| {
                t.transferred = sent;
                t.bytes_per_sec = bps;
            });
        }
        Ok(n)
    }
}

pub(crate) fn spawn_live_sender(
    store: LiveRelayStore,
    server: String,
    token: String,
    meta: HubLiveFileMeta,
    local_path: PathBuf,
) {
    let cancel = store.insert(HubLiveTransfer {
        offer_id: meta.offer_id.clone(),
        name: meta.name.clone(),
        size: meta.size,
        is_sender: true,
        transferred: 0,
        bytes_per_sec: 0,
        status: HubLiveTransferStatus::Waiting,
        saved_path: Some(local_path.clone()),
        peer_name: None,
    });

    std::thread::Builder::new()
        .name(format!("hub-relay-send-{}", &meta.offer_id[..meta.offer_id.len().min(10)]))
        .spawn(move || {
            let res = run_sender_blocking(&store, &server, &token, &meta, &local_path, &cancel);
            if let Err(err) = res {
                if cancel.load(Ordering::Acquire) {
                    store.update(&meta.offer_id, |t| {
                        t.status = HubLiveTransferStatus::Cancelled;
                        t.bytes_per_sec = 0;
                    });
                } else {
                    store.update(&meta.offer_id, |t| {
                        t.status = HubLiveTransferStatus::Failed(err);
                        t.bytes_per_sec = 0;
                    });
                }
            }
        })
        .ok();
}

fn run_sender_blocking(
    store: &LiveRelayStore,
    server: &str,
    token: &str,
    meta: &HubLiveFileMeta,
    local_path: &PathBuf,
    cancel: &Arc<AtomicBool>,
) -> Result<(), String> {
    let server = server_origin(server)?;
    let enc_id = urlencoding::encode(&meta.offer_id);
    let wait_client = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(11 * 60))
        .build()
        .map_err(|e| e.to_string())?;

    // 1. Long-poll wait until receiver clicks "另存为并接收"
    let wait_resp = wait_client
        .get(format!("{server}/agent/hub/v2/file-relay/{enc_id}/wait"))
        .bearer_auth(token)
        .send()
        .map_err(|_| "等待接收连接中断".to_owned())?;
    if !wait_resp.status().is_success() {
        return Err(format!("闪传任务已失效 (HTTP {})", wait_resp.status()));
    }
    let wait_json: Value = wait_resp
        .json()
        .map_err(|_| "解析闪传状态失败".to_owned())?;
    if wait_json["accepted"] != true {
        let reason = wait_json["reason"]
            .as_str()
            .unwrap_or("已取消或超时")
            .to_owned();
        store.update(&meta.offer_id, |t| {
            t.status = HubLiveTransferStatus::Cancelled;
        });
        return Err(reason);
    }
    let receiver_name = wait_json["receiver_name"].as_str().map(String::from);
    store.update(&meta.offer_id, |t| {
        t.status = HubLiveTransferStatus::Transferring;
        t.peer_name = receiver_name;
    });

    // 2. Stream file directly with backpressure and on-the-fly SHA-256
    let file = File::open(local_path).map_err(|e| format!("无法打开源文件：{e}"))?;
    let actual_size = file
        .metadata()
        .map_err(|e| format!("无法读取文件大小：{e}"))?
        .len();
    if actual_size != meta.size {
        return Err("源文件大小在等待期间发生变化，已中止".into());
    }
    let final_hex = Arc::new(Mutex::new(None::<String>));
    let reader = ProgressSha256Reader {
        file,
        hasher: Sha256::new(),
        store: store.clone(),
        offer_id: meta.offer_id.clone(),
        cancel: Arc::clone(cancel),
        sent: 0,
        last_tick: Instant::now(),
        last_sent: 0,
        final_hex: Arc::clone(&final_hex),
    };

    let stream_client = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(None)
        .connect_timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())?;

    let up_resp = stream_client
        .post(format!("{server}/agent/hub/v2/file-relay/{enc_id}/upload"))
        .bearer_auth(token)
        .body(reqwest::blocking::Body::sized(reader, meta.size))
        .send()
        .map_err(|e| {
            if cancel.load(Ordering::Acquire) {
                "已取消发送".to_owned()
            } else {
                format!("发送流中断：{e}")
            }
        })?;
    if !up_resp.status().is_success() {
        let txt = up_resp.text().unwrap_or_default();
        return Err(
            serde_json::from_str::<Value>(&txt)
                .ok()
                .and_then(|v| v["error"].as_str().map(String::from))
                .unwrap_or_else(|| "对方中断接收或传输失败".into()),
        );
    }

    // 3. Seal SHA-256 digest so receiver verifies integrity before atomic rename.
    store.update(&meta.offer_id, |t| {
        t.status = HubLiveTransferStatus::Verifying;
        t.transferred = meta.size;
        t.bytes_per_sec = 0;
    });
    if let Some(hex) = final_hex.lock().ok().and_then(|g| g.clone()) {
        let seal_client = reqwest::blocking::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(10))
            .build()
            .map_err(|e| e.to_string())?;
        let _ = seal_client
            .post(format!("{server}/agent/hub/v2/file-relay/{enc_id}/seal"))
            .bearer_auth(token)
            .json(&json!({ "sha256": hex }))
            .send();
    }

    store.update(&meta.offer_id, |t| {
        t.status = HubLiveTransferStatus::Done;
        t.transferred = meta.size;
        t.bytes_per_sec = 0;
    });
    Ok(())
}

pub(crate) fn spawn_live_receiver(
    store: LiveRelayStore,
    server: String,
    token: String,
    offer_id: String,
    name: String,
    size: u64,
    dest_path: PathBuf,
) {
    let cancel = store.insert(HubLiveTransfer {
        offer_id: offer_id.clone(),
        name: name.clone(),
        size,
        is_sender: false,
        transferred: 0,
        bytes_per_sec: 0,
        status: HubLiveTransferStatus::Transferring,
        saved_path: Some(dest_path.clone()),
        peer_name: None,
    });

    std::thread::Builder::new()
        .name(format!("hub-relay-recv-{}", &offer_id[..offer_id.len().min(10)]))
        .spawn(move || {
            let res = run_receiver_blocking(&store, &server, &token, &offer_id, size, &dest_path, &cancel);
            if let Err(err) = res {
                if cancel.load(Ordering::Acquire) {
                    store.update(&offer_id, |t| {
                        t.status = HubLiveTransferStatus::Cancelled;
                        t.bytes_per_sec = 0;
                    });
                } else {
                    store.update(&offer_id, |t| {
                        t.status = HubLiveTransferStatus::Failed(err);
                        t.bytes_per_sec = 0;
                    });
                }
            }
        })
        .ok();
}

fn run_receiver_blocking(
    store: &LiveRelayStore,
    server: &str,
    token: &str,
    offer_id: &str,
    expected_size: u64,
    dest_path: &PathBuf,
    cancel: &Arc<AtomicBool>,
) -> Result<(), String> {
    let server = server_origin(server)?;
    let enc_id = urlencoding::encode(offer_id);
    let client = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(None)
        .connect_timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())?;

    let mut resp = client
        .get(format!("{server}/agent/hub/v2/file-relay/{enc_id}/download"))
        .bearer_auth(token)
        .send()
        .map_err(|_| "无法连接 Hub 接收文件".to_owned())?;
    if !resp.status().is_success() {
        let status = resp.status();
        let txt = resp.text().unwrap_or_default();
        return Err(
            serde_json::from_str::<Value>(&txt)
                .ok()
                .and_then(|v| v["error"].as_str().map(String::from))
                .unwrap_or_else(|| format!("接收失败 (HTTP {status})，发送方可能已离线")),
        );
    }

    if let Some(parent) = dest_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let part_path = PathBuf::from(format!("{}.part", dest_path.display()));
    let mut out = File::create(&part_path).map_err(|e| format!("无法创建目标文件：{e}"))?;

    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut got: u64 = 0;
    let mut last_tick = Instant::now();
    let mut last_got: u64 = 0;

    loop {
        if cancel.load(Ordering::Acquire) {
            drop(out);
            let _ = std::fs::remove_file(&part_path);
            return Err("已取消接收".into());
        }
        let n = match resp.read(&mut buf) {
            Ok(n) => n,
            Err(e) => {
                drop(out);
                let _ = std::fs::remove_file(&part_path);
                return Err(format!("接收流中断：{e}"));
            }
        };
        if n == 0 {
            break;
        }
        if let Err(e) = out.write_all(&buf[..n]) {
            drop(out);
            let _ = std::fs::remove_file(&part_path);
            return Err(format!("写入磁盘失败：{e}"));
        }
        hasher.update(&buf[..n]);
        got = got.saturating_add(n as u64);
        let elapsed = last_tick.elapsed();
        if elapsed >= Duration::from_millis(160) {
            let delta = got.saturating_sub(last_got);
            let bps = ((delta as f64) / elapsed.as_secs_f64().max(0.001)) as u64;
            last_tick = Instant::now();
            last_got = got;
            store.update(offer_id, |t| {
                t.transferred = got;
                t.bytes_per_sec = bps;
            });
        }
    }

    let _ = out.flush();
    drop(out);

    if got != expected_size {
        let _ = std::fs::remove_file(&part_path);
        return Err(format!(
            "文件接收不完整（收到 {got} / {expected_size} B），已自动清理临时文件"
        ));
    }

    // Verify SHA-256 against sender's seal (wait briefly up to 2s for seal to land).
    store.update(offer_id, |t| {
        t.status = HubLiveTransferStatus::Verifying;
        t.transferred = got;
        t.bytes_per_sec = 0;
    });
    let local_sha = format!("{:x}", hasher.finalize());
    let status_client = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(6))
        .build()
        .ok();
    if let Some(sc) = status_client {
        for _ in 0..8 {
            if let Ok(r) = sc
                .get(format!("{server}/agent/hub/v2/file-relay/{enc_id}/status"))
                .bearer_auth(token)
                .send()
                && let Ok(v) = r.json::<Value>()
                && let Some(remote_sha) = v["sha256"].as_str()
            {
                if !remote_sha.eq_ignore_ascii_case(&local_sha) {
                    let _ = std::fs::remove_file(&part_path);
                    return Err("SHA-256 完整性校验失败，已清理损坏文件".into());
                }
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    if let Err(e) = std::fs::rename(&part_path, dest_path) {
        let _ = std::fs::remove_file(dest_path);
        if let Err(e2) = std::fs::rename(&part_path, dest_path) {
            let _ = std::fs::remove_file(&part_path);
            return Err(format!("保存最终文件失败：{e} / {e2}"));
        }
    }

    store.update(offer_id, |t| {
        t.status = HubLiveTransferStatus::Done;
        t.transferred = expected_size;
        t.bytes_per_sec = 0;
        t.saved_path = Some(dest_path.clone());
    });
    Ok(())
}
