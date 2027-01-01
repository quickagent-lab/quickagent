//! Authenticated cloud retro-game ROM library (`games-library-v1`).
//!
//! Serves ROMs stored under `HUB_GAMES_DIR` (or `<hub-db-dir>/roms`) organized by
//! platform subdirectories: `nes/`, `gba/`, `arcade/`, and optional `bios/gba_bios.bin`.
//! Supports HTTP `Range` resumable downloads and strict path-traversal containment.

use super::{Result, Store, error, run};
use axum::{
    Extension, Json,
    body::Body,
    extract::{Path as AxumPath, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::Response,
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

#[derive(Clone)]
pub(super) struct GamesLibrary {
    root: PathBuf,
}

impl GamesLibrary {
    pub(super) fn from_db_path(db_path: &Path) -> Self {
        let root = std::env::var("HUB_GAMES_DIR")
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                db_path
                    .parent()
                    .map(|p| p.join("roms"))
                    .unwrap_or_else(|| PathBuf::from("roms"))
            });
        Self { root }
    }

    pub(super) fn root(&self) -> &Path {
        &self.root
    }
}

fn is_allowed_platform(platform: &str) -> bool {
    matches!(platform, "nes" | "gba" | "arcade" | "bios")
}

fn is_rom_filename(platform: &str, name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    match platform {
        "nes" => lower.ends_with(".nes") || lower.ends_with(".zip"),
        "gba" => lower.ends_with(".gba") || lower.ends_with(".zip"),
        "arcade" => lower.ends_with(".zip"),
        "bios" => lower.ends_with(".bin"),
        _ => false,
    }
}

fn safe_rom_path(root: &Path, platform: &str, file: &str) -> std::result::Result<PathBuf, &'static str> {
    if !is_allowed_platform(platform) {
        return Err("不支持的游戏平台");
    }
    if file.is_empty()
        || file.len() > 240
        || file.contains('/')
        || file.contains('\\')
        || file.contains('\0')
        || file == "."
        || file == ".."
        || file.contains("..")
    {
        return Err("非法文件名");
    }
    if !is_rom_filename(platform, file) {
        return Err("不支持的 ROM 文件类型");
    }
    let plat_dir = root.join(platform);
    let cand = plat_dir.join(file);
    let canon_dir = std::fs::canonicalize(&plat_dir).map_err(|_| "游戏目录不存在")?;
    let canon_file = std::fs::canonicalize(&cand).map_err(|_| "游戏文件不存在")?;
    let clean_dir = crate::tools::file_edit::strip_verbatim_prefix(&canon_dir);
    let clean_file = crate::tools::file_edit::strip_verbatim_prefix(&canon_file);
    if !clean_file.starts_with(&clean_dir) || !clean_file.is_file() {
        return Err("文件路径越界");
    }
    Ok(clean_file)
}

fn display_title_from_filename(file: &str) -> String {
    let p = Path::new(file);
    p.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| file.to_owned())
}

async fn authenticate(db: Store, headers: HeaderMap) -> Result<String> {
    let val = run(db, Some(headers), |_, me, _| Ok(json!({ "me": me }))).await?;
    val.0["me"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| error(StatusCode::UNAUTHORIZED, "请先登录"))
}

pub(super) async fn list_games(
    State(db): State<Store>,
    Extension(lib): Extension<GamesLibrary>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let _me = authenticate(db, headers).await?;
    let root = lib.root().to_path_buf();
    let payload = tokio::task::spawn_blocking(move || {
        let mut games: Vec<Value> = Vec::new();
        for platform in ["nes", "gba", "arcade"] {
            let dir = root.join(platform);
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            let mut items: Vec<(String, u64)> = entries
                .filter_map(std::result::Result::ok)
                .filter_map(|e| {
                    let meta = e.metadata().ok()?;
                    if !meta.is_file() {
                        return None;
                    }
                    let name = e.file_name().to_string_lossy().into_owned();
                    if !is_rom_filename(platform, &name) {
                        return None;
                    }
                    Some((name, meta.len()))
                })
                .collect();
            items.sort_by(|a, b| a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase()));
            let cover_dir = root.join("covers").join(platform);
            for (file, size) in items {
                let has_cover = cover_dir.join(format!("{file}.png")).is_file();
                games.push(json!({
                    "platform": platform,
                    "file": file,
                    "title": display_title_from_filename(&file),
                    "size": size,
                    "has_cover": has_cover,
                }));
            }
        }
        let has_gba_bios = root.join("bios").join("gba_bios.bin").is_file();
        json!({
            "ok": true,
            "has_gba_bios": has_gba_bios,
            "games": games,
        })
    })
    .await
    .map_err(|e| error(StatusCode::INTERNAL_SERVER_ERROR, &format!("扫描游戏库失败：{e}")))?;

    Ok(Json(payload))
}

fn parse_byte_range(raw: &str, total: u64) -> Option<(u64, u64)> {
    let spec = raw.trim().strip_prefix("bytes=")?;
    let (start_s, end_s) = spec.split_once('-')?;
    if total == 0 {
        return None;
    }
    let start: u64 = start_s.trim().parse().ok()?;
    if start >= total {
        return None;
    }
    let end: u64 = if end_s.trim().is_empty() {
        total - 1
    } else {
        end_s.trim().parse::<u64>().ok()?.min(total - 1)
    };
    if end < start {
        return None;
    }
    Some((start, end))
}

fn safe_cover_path(root: &Path, platform: &str, file: &str) -> std::result::Result<PathBuf, &'static str> {
    if !matches!(platform, "nes" | "gba" | "arcade") {
        return Err("不支持的游戏平台");
    }
    if file.is_empty()
        || file.len() > 240
        || file.contains('/')
        || file.contains('\\')
        || file.contains('\0')
        || file == "."
        || file == ".."
        || file.contains("..")
    {
        return Err("非法文件名");
    }
    let cover_dir = root.join("covers").join(platform);
    let cand = cover_dir.join(format!("{file}.png"));
    let canon_dir = std::fs::canonicalize(&cover_dir).map_err(|_| "封面目录不存在")?;
    let canon_file = std::fs::canonicalize(&cand).map_err(|_| "游戏封面不存在")?;
    let clean_dir = crate::tools::file_edit::strip_verbatim_prefix(&canon_dir);
    let clean_file = crate::tools::file_edit::strip_verbatim_prefix(&canon_file);
    if !clean_file.starts_with(&clean_dir) || !clean_file.is_file() {
        return Err("封面路径越界");
    }
    Ok(clean_file)
}

pub(super) async fn download_cover(
    State(db): State<Store>,
    Extension(lib): Extension<GamesLibrary>,
    headers: HeaderMap,
    AxumPath((platform, file)): AxumPath<(String, String)>,
) -> Result<Response> {
    let _me = authenticate(db, headers).await?;
    let path = safe_cover_path(lib.root(), &platform, &file)
        .map_err(|msg| error(StatusCode::NOT_FOUND, msg))?;
    let bytes = tokio::fs::read(&path)
        .await
        .map_err(|_| error(StatusCode::NOT_FOUND, "无法读取游戏封面"))?;
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "image/png")
        .header(header::CACHE_CONTROL, "private, max-age=604800")
        .header(header::CONTENT_LENGTH, bytes.len().to_string())
        .body(Body::from(bytes))
        .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "构建封面响应失败"))
}

pub(super) async fn download_game(
    State(db): State<Store>,
    Extension(lib): Extension<GamesLibrary>,
    headers: HeaderMap,
    AxumPath((platform, file)): AxumPath<(String, String)>,
) -> Result<Response> {
    let _me = authenticate(db, headers.clone()).await?;
    let path = safe_rom_path(lib.root(), &platform, &file)
        .map_err(|msg| error(StatusCode::NOT_FOUND, msg))?;

    let mut f = tokio::fs::File::open(&path)
        .await
        .map_err(|_| error(StatusCode::NOT_FOUND, "无法读取游戏文件"))?;
    let meta = f
        .metadata()
        .await
        .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "无法读取文件信息"))?;
    let total = meta.len();

    let range_hdr = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|raw| parse_byte_range(raw, total));

    let (status, start, len, content_range) = if let Some((s, e)) = range_hdr {
        f.seek(std::io::SeekFrom::Start(s))
            .await
            .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "文件定位失败"))?;
        (
            StatusCode::PARTIAL_CONTENT,
            s,
            e - s + 1,
            Some(format!("bytes {s}-{e}/{total}")),
        )
    } else {
        (StatusCode::OK, 0, total, None)
    };

    let _ = start;
    let stream = tokio_util::io::ReaderStream::new(f.take(len));
    let mut builder = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, len.to_string());
    if let Some(cr) = content_range
        && let Ok(val) = HeaderValue::from_str(&cr)
    {
        builder = builder.header(header::CONTENT_RANGE, val);
    }
    builder
        .body(Body::from_stream(stream))
        .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "构建响应失败"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_traversal_and_resolves_valid_roms() {
        let dir = std::env::temp_dir().join(format!("qa_games_test_{}", std::process::id()));
        let nes_dir = dir.join("nes");
        std::fs::create_dir_all(&nes_dir).unwrap();
        std::fs::write(nes_dir.join("contra.nes"), b"NES\x1a").unwrap();

        assert!(safe_rom_path(&dir, "nes", "contra.nes").is_ok());
        assert!(safe_rom_path(&dir, "nes", "../secret.nes").is_err());
        assert!(safe_rom_path(&dir, "nes", r"..\secret.nes").is_err());
        assert!(safe_rom_path(&dir, "nes", "readme.txt").is_err());
        assert!(safe_rom_path(&dir, "ps5", "game.iso").is_err());

        assert_eq!(parse_byte_range("bytes=0-99", 500), Some((0, 99)));
        assert_eq!(parse_byte_range("bytes=100-", 500), Some((100, 499)));
        assert_eq!(parse_byte_range("bytes=500-", 500), None);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
