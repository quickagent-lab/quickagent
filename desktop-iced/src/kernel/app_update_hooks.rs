//! Registers QuickAgent desktop self-update & network-diagnosis hooks into the
//! embedded Agent kernel so users can ask AI to check, apply, or diagnose app updates.

use anyhow::Result;
use qa_iced_kernel::{
    CURRENT_APP_VERSION, UpdateCheckResult, apply_staged_update_and_relaunch, check_for_updates,
    current_install_target, diagnose_update_network, download_and_stage_update, load_ui_prefs,
};
use quickagent_bridge::plugin_host::{AppUpdateHooks, register_app_update_hooks};
use serde_json::{Value, json};
use std::time::Duration;

fn resolve_source(source_override: Option<&str>) -> String {
    if let Some(raw) = source_override.map(str::trim).filter(|s| !s.is_empty()) {
        return raw.to_owned();
    }
    load_ui_prefs().update_source_url.unwrap_or_default()
}

fn install_target_json() -> Option<Value> {
    current_install_target().ok().map(|t| {
        json!({
            "install_root": t.install_root.display().to_string(),
            "executable_path": t.executable_path.display().to_string(),
            "can_self_replace": t.can_self_replace,
            "reason": t.reason,
        })
    })
}

fn hook_check(source_override: Option<&str>) -> Result<Value> {
    let source = resolve_source(source_override);
    let target = current_install_target().ok();
    let target_json = install_target_json();
    match check_for_updates(&source) {
        Ok(UpdateCheckResult::Available(info)) => {
            let can_auto = if info.archive_kind.supports_in_place_replace() {
                target.as_ref().is_some_and(|t| t.can_self_replace)
            } else {
                true
            };
            Ok(json!({
                "status": "available",
                "current_version": CURRENT_APP_VERSION,
                "latest_version": info.version,
                "update_source": info.source_url,
                "can_auto_update": can_auto,
                "release": {
                    "version": info.version,
                    "notes": info.notes,
                    "published_at": info.published_at,
                    "release_page_url": info.release_page_url,
                    "asset_name": info.asset_name,
                    "download_url": info.download_url,
                    "expected_sha256": info.expected_sha256,
                    "asset_size": info.asset_size,
                },
                "install_target": target_json,
                "error": null,
                "diagnosis": null,
            }))
        }
        Ok(UpdateCheckResult::UpToDate {
            current_version,
            latest_version,
            source_url,
        }) => Ok(json!({
            "status": "up_to_date",
            "current_version": current_version,
            "latest_version": latest_version,
            "update_source": source_url,
            "can_auto_update": target.as_ref().is_some_and(|t| t.can_self_replace),
            "release": null,
            "install_target": target_json,
            "error": null,
            "diagnosis": null,
        })),
        Err(err) => {
            let diag = diagnose_update_network(&source);
            Ok(json!({
                "status": "error",
                "current_version": CURRENT_APP_VERSION,
                "latest_version": null,
                "update_source": source,
                "can_auto_update": false,
                "release": null,
                "install_target": target_json,
                "error": format!("{err:#}"),
                "diagnosis": diag,
            }))
        }
    }
}

fn hook_diagnose(source_override: Option<&str>) -> Result<Value> {
    let source = resolve_source(source_override);
    Ok(diagnose_update_network(&source))
}

fn hook_apply(source_override: Option<&str>, dry_run: bool) -> Result<Value> {
    let source = resolve_source(source_override);
    let release = match check_for_updates(&source) {
        Ok(UpdateCheckResult::Available(info)) => info,
        Ok(UpdateCheckResult::UpToDate {
            current_version,
            latest_version,
            ..
        }) => {
            return Ok(json!({
                "status": "up_to_date",
                "current_version": current_version,
                "target_version": latest_version,
                "sha256": null,
                "message": format!("当前已是最新版本（v{current_version}），无需更新。"),
                "error": null,
                "release_page_url": null,
                "diagnosis": null,
            }));
        }
        Err(err) => {
            let diag = diagnose_update_network(&source);
            return Ok(json!({
                "status": "error",
                "current_version": CURRENT_APP_VERSION,
                "target_version": null,
                "sha256": null,
                "message": null,
                "error": format!("检查更新失败：{err:#}"),
                "release_page_url": null,
                "diagnosis": diag,
            }));
        }
    };

    let target = match current_install_target() {
        Ok(t) => t,
        Err(err) => {
            return Ok(json!({
                "status": "blocked",
                "current_version": CURRENT_APP_VERSION,
                "target_version": release.version,
                "sha256": null,
                "message": null,
                "error": format!("无法定位当前应用安装目录：{err:#}"),
                "release_page_url": release.release_page_url,
                "diagnosis": null,
            }));
        }
    };

    if release.archive_kind.supports_in_place_replace() && !target.can_self_replace {
        return Ok(json!({
            "status": "blocked",
            "current_version": CURRENT_APP_VERSION,
            "target_version": release.version,
            "sha256": null,
            "message": null,
            "error": target.reason.unwrap_or_else(|| "当前安装目录不支持应用内自动覆盖更新".into()),
            "release_page_url": release.release_page_url,
            "diagnosis": null,
        }));
    }

    if dry_run {
        return Ok(json!({
            "status": "dry_run_ready",
            "current_version": CURRENT_APP_VERSION,
            "target_version": release.version,
            "sha256": release.expected_sha256,
            "message": format!("已确认可更新至 v{}（dry_run 未执行下载与重启）", release.version),
            "error": null,
            "release_page_url": release.release_page_url,
            "diagnosis": null,
        }));
    }

    let staged = match download_and_stage_update(&release) {
        Ok(s) => s,
        Err(err) => {
            let diag = diagnose_update_network(&source);
            return Ok(json!({
                "status": "error",
                "current_version": CURRENT_APP_VERSION,
                "target_version": release.version,
                "sha256": null,
                "message": null,
                "error": format!("{err:#}"),
                "release_page_url": release.release_page_url,
                "diagnosis": diag,
            }));
        }
    };

    match apply_staged_update_and_relaunch(&staged, &target) {
        Ok(true) => {
            let version = staged.version.clone();
            let sha256 = staged.computed_sha256.clone();
            // Give the embedded kernel ~2.5s to flush the final assistant response
            // to the UI before exiting so the OS swap script replaces & relaunches QuickAgent.
            std::thread::spawn(|| {
                std::thread::sleep(Duration::from_millis(2500));
                std::process::exit(0);
            });
            Ok(json!({
                "status": "restarting",
                "current_version": CURRENT_APP_VERSION,
                "target_version": version,
                "sha256": sha256,
                "message": format!(
                    "已下载并校验 QuickAgent v{}（SHA-256 通过），应用将在约 2.5 秒后自动重启完成更新。",
                    staged.version
                ),
                "error": null,
                "release_page_url": release.release_page_url,
                "diagnosis": null,
            }))
        }
        Ok(false) => Ok(json!({
            "status": "opened_installer",
            "current_version": CURRENT_APP_VERSION,
            "target_version": staged.version,
            "sha256": staged.computed_sha256,
            "message": "更新安装包已下载校验完成并由系统打开，请按系统引导完成安装。",
            "error": null,
            "release_page_url": release.release_page_url,
            "diagnosis": null,
        })),
        Err(err) => Ok(json!({
            "status": "error",
            "current_version": CURRENT_APP_VERSION,
            "target_version": release.version,
            "sha256": staged.computed_sha256,
            "message": null,
            "error": format!("应用更新失败：{err:#}"),
            "release_page_url": release.release_page_url,
            "diagnosis": null,
        })),
    }
}

pub fn register() {
    register_app_update_hooks(AppUpdateHooks {
        check: hook_check,
        apply: hook_apply,
        diagnose: hook_diagnose,
    });
}
