//! Pure-JS npm package manager (`libs.*`) and permission-guarded `node:fs` VM shims.
//!
//! Allows `run_js` and `BP.*` modules to `require("fs")`, `require("fs/promises")`,
//! and any smoke-tested pure-JS CJS/UMD package stored in `<workspace>/.quickagent/libs/`
//! or personal global `<chat-assets>/.quickagent/libs/` with zero external Node.js process.

use crate::server::{
    builtin_plugins::ToolHandler,
    plugin_protocol::{NativeContributions, NativeTool, ToolPermission},
    skill_packages::Package,
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

const MAX_PACKAGE_BYTES: usize = 2 * 1024 * 1024;

pub(crate) const BUILTIN_NODE_MODULES: &[&str] = &[
    "fs",
    "fs/promises",
    "crypto",
    "path",
    "url",
    "os",
    "querystring",
    "assert",
    "assert/strict",
    "yaml",
    "js-yaml",
];

/// Permission-guarded `node:fs` shim delegating 100% of filesystem operations to QuickAgent's
/// `io` and `io.promises` host libraries (preserving workspace bounds and approval gates).
pub(crate) const NODE_FS_SHIM: &str = r#"
function _extractText(res) {
  if (typeof res === "string") return res;
  if (res && typeof res.content === "string") return res.content;
  if (res && typeof res.text === "string") return res.text;
  return res == null ? "" : String(res);
}
function _extractEncoding(opts) {
  if (typeof opts === "string") return opts;
  if (opts && typeof opts === "object" && typeof opts.encoding === "string") return opts.encoding;
  return null;
}
function _toWriteText(data) {
  if (typeof data === "string") return data;
  if (Buffer.isBuffer(data) || Array.isArray(data)) return Buffer.from(data).toString("utf8");
  return String(data);
}
function _statEntry(p) {
  const res = io.stat({ paths: [p] });
  const entry = res && Array.isArray(res.entries) ? res.entries[0] : null;
  return entry || { exists: false, kind: "missing", size: 0 };
}
function _makeStats(entry) {
  const kind = String(entry.kind || "");
  return {
    size: Number(entry.size || 0),
    isFile() { return kind === "file"; },
    isDirectory() { return kind === "dir" || kind === "directory"; },
    isSymbolicLink() { return kind === "symlink"; },
  };
}
function readFileSync(p, opts) {
  const text = _extractText(io.read({ path: p }));
  const enc = _extractEncoding(opts);
  return enc ? text : Buffer.from(text, "utf8");
}
function writeFileSync(p, data) {
  io.write({ path: p, content: _toWriteText(data) });
}
function appendFileSync(p, data) {
  let prev = "";
  if (existsSync(p)) {
    prev = readFileSync(p, "utf8");
  }
  io.write({ path: p, content: prev + _toWriteText(data) });
}
function existsSync(p) {
  return Boolean(_statEntry(p).exists);
}
function statSync(p) {
  const entry = _statEntry(p);
  if (!entry.exists) {
    const e = new Error("ENOENT: no such file or directory, stat '" + p + "'");
    e.code = "ENOENT";
    throw e;
  }
  return _makeStats(entry);
}
function readdirSync(p, opts) {
  const res = io.list({ path: p });
  const entries = (res && Array.isArray(res.entries)) ? res.entries : [];
  if (opts && typeof opts === "object" && opts.withFileTypes) {
    return entries.map((e) => {
      const name = String(e.name || e.path || "").split("/").pop();
      const kind = String(e.kind || "");
      return {
        name,
        isFile() { return kind === "file"; },
        isDirectory() { return kind === "dir" || kind === "directory"; },
      };
    });
  }
  return entries.map((e) => String(e.name || e.path || "").split("/").pop());
}
function mkdirSync(p) {
  io.mkdir({ path: p });
}
function unlinkSync(p) {
  io.delete({ path: p });
}
function rmSync(p) {
  io.delete({ path: p });
}
function renameSync(from, to) {
  io.rename({ from, to });
}
function copyFileSync(from, to) {
  io.copy({ from, to });
}
const promises = {
  async readFile(p, opts) {
    const text = _extractText(await io.promises.read({ path: p }));
    const enc = _extractEncoding(opts);
    return enc ? text : Buffer.from(text, "utf8");
  },
  async writeFile(p, data) {
    await io.promises.write({ path: p, content: _toWriteText(data) });
  },
  async appendFile(p, data) {
    let prev = "";
    const st = await io.promises.stat({ paths: [p] });
    if (st && Array.isArray(st.entries) && st.entries[0] && st.entries[0].exists) {
      prev = _extractText(await io.promises.read({ path: p }));
    }
    await io.promises.write({ path: p, content: prev + _toWriteText(data) });
  },
  async stat(p) {
    const res = await io.promises.stat({ paths: [p] });
    const entry = res && Array.isArray(res.entries) ? res.entries[0] : null;
    if (!entry || !entry.exists) {
      const e = new Error("ENOENT: no such file or directory, stat '" + p + "'");
      e.code = "ENOENT";
      throw e;
    }
    return _makeStats(entry);
  },
  async readdir(p, opts) {
    const res = await io.promises.list({ path: p });
    const entries = (res && Array.isArray(res.entries)) ? res.entries : [];
    if (opts && typeof opts === "object" && opts.withFileTypes) {
      return entries.map((e) => {
        const name = String(e.name || e.path || "").split("/").pop();
        const kind = String(e.kind || "");
        return {
          name,
          isFile() { return kind === "file"; },
          isDirectory() { return kind === "dir" || kind === "directory"; },
        };
      });
    }
    return entries.map((e) => String(e.name || e.path || "").split("/").pop());
  },
  async mkdir(p) { await io.promises.mkdir({ path: p }); },
  async unlink(p) { await io.promises.delete({ path: p }); },
  async rm(p) { await io.promises.delete({ path: p }); },
  async rename(from, to) { await io.promises.rename({ from, to }); },
  async copyFile(from, to) { await io.promises.copy({ from, to }); },
};
module.exports = {
  readFileSync,
  writeFileSync,
  appendFileSync,
  existsSync,
  statSync,
  readdirSync,
  mkdirSync,
  unlinkSync,
  rmSync,
  renameSync,
  copyFileSync,
  promises,
};
"#;

pub(crate) const NODE_FS_PROMISES_SHIM: &str = r#"
function _extractText(res) {
  if (typeof res === "string") return res;
  if (res && typeof res.content === "string") return res.content;
  if (res && typeof res.text === "string") return res.text;
  return res == null ? "" : String(res);
}
function _extractEncoding(opts) {
  if (typeof opts === "string") return opts;
  if (opts && typeof opts === "object" && typeof opts.encoding === "string") return opts.encoding;
  return null;
}
function _toWriteText(data) {
  if (typeof data === "string") return data;
  if (Buffer.isBuffer(data) || Array.isArray(data)) return Buffer.from(data).toString("utf8");
  return String(data);
}
function _makeStats(entry) {
  const kind = String(entry.kind || "");
  return {
    size: Number(entry.size || 0),
    isFile() { return kind === "file"; },
    isDirectory() { return kind === "dir" || kind === "directory"; },
    isSymbolicLink() { return kind === "symlink"; },
  };
}
module.exports = {
  async readFile(p, opts) {
    const text = _extractText(await io.promises.read({ path: p }));
    const enc = _extractEncoding(opts);
    return enc ? text : Buffer.from(text, "utf8");
  },
  async writeFile(p, data) {
    await io.promises.write({ path: p, content: _toWriteText(data) });
  },
  async appendFile(p, data) {
    let prev = "";
    const st = await io.promises.stat({ paths: [p] });
    if (st && Array.isArray(st.entries) && st.entries[0] && st.entries[0].exists) {
      prev = _extractText(await io.promises.read({ path: p }));
    }
    await io.promises.write({ path: p, content: prev + _toWriteText(data) });
  },
  async stat(p) {
    const res = await io.promises.stat({ paths: [p] });
    const entry = res && Array.isArray(res.entries) ? res.entries[0] : null;
    if (!entry || !entry.exists) {
      const e = new Error("ENOENT: no such file or directory, stat '" + p + "'");
      e.code = "ENOENT";
      throw e;
    }
    return _makeStats(entry);
  },
  async readdir(p, opts) {
    const res = await io.promises.list({ path: p });
    const entries = (res && Array.isArray(res.entries)) ? res.entries : [];
    if (opts && typeof opts === "object" && opts.withFileTypes) {
      return entries.map((e) => {
        const name = String(e.name || e.path || "").split("/").pop();
        const kind = String(e.kind || "");
        return {
          name,
          isFile() { return kind === "file"; },
          isDirectory() { return kind === "dir" || kind === "directory"; },
        };
      });
    }
    return entries.map((e) => String(e.name || e.path || "").split("/").pop());
  },
  async mkdir(p) { await io.promises.mkdir({ path: p }); },
  async unlink(p) { await io.promises.delete({ path: p }); },
  async rm(p) { await io.promises.delete({ path: p }); },
  async rename(from, to) { await io.promises.rename({ from, to }); },
  async copyFile(from, to) { await io.promises.copy({ from, to }); },
};
"#;

/// Validate and normalize an npm / pure-JS package name (`dayjs`, `lodash`, `@scope/pkg`).
pub(crate) fn validate_pkg_name(raw: &str) -> Result<String> {
    let trimmed = raw.trim().replace('\\', "/");
    let clean = trimmed
        .strip_suffix(".js")
        .or_else(|| trimmed.strip_suffix(".cjs"))
        .unwrap_or(&trimmed)
        .trim_matches('/');
    ensure!(!clean.is_empty() && clean.len() <= 128, "invalid package name: {raw}");
    ensure!(
        !clean.contains("..") && !clean.contains(':') && !clean.starts_with('.'),
        "unsafe package name: {raw}"
    );
    let segments: Vec<&str> = clean.split('/').collect();
    ensure!(
        (1..=2).contains(&segments.len()),
        "package name must be '<name>' or '@scope/<name>': {raw}"
    );
    for (idx, seg) in segments.iter().enumerate() {
        ensure!(!seg.is_empty(), "empty package segment: {raw}");
        if idx == 0 && seg.starts_with('@') {
            ensure!(
                seg.len() > 1
                    && seg[1..]
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')),
                "invalid scope segment: {seg}"
            );
        } else {
            ensure!(
                seg.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')),
                "invalid package segment: {seg}"
            );
        }
    }
    Ok(segments.join("/"))
}

fn pkg_file_path(root: &Path, pkg: &str) -> PathBuf {
    root.join(".quickagent").join("libs").join(format!("{pkg}.js"))
}

fn read_pkg_under(root: &Path, pkg: &str) -> Option<String> {
    let libs_dir = root.join(".quickagent").join("libs");
    for candidate in [
        libs_dir.join(format!("{pkg}.js")),
        libs_dir.join(pkg).join("index.js"),
    ] {
        if let Ok(meta) = std::fs::metadata(&candidate)
            && meta.is_file()
            && (meta.len() as usize) <= MAX_PACKAGE_BYTES
            && let Ok(text) = std::fs::read_to_string(&candidate)
        {
            return Some(text);
        }
    }
    None
}

/// Resolve a pure-JS package source for `require("<pkg>")` from project workspace first,
/// then personal global library (`<chat-assets>/.quickagent/libs/`).
pub(crate) fn resolve_cjs_package(
    project_root: Option<&Path>,
    personal_root: Option<&Path>,
    pkg: &str,
) -> Option<String> {
    let clean = validate_pkg_name(pkg).ok()?;
    if let Some(root) = project_root
        && let Some(src) = read_pkg_under(root, &clean)
    {
        return Some(src);
    }
    if let Some(root) = personal_root
        && let Some(src) = read_pkg_under(root, &clean)
    {
        return Some(src);
    }
    None
}

fn list_pkgs_under(root: &Path) -> Vec<Value> {
    let base = root.join(".quickagent").join("libs");
    if !base.is_dir() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut stack = vec![base.clone()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = rd.flatten().map(|e| e.path()).collect();
        entries.sort();
        for p in entries {
            if p.is_dir() {
                stack.push(p);
            } else if p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("js") {
                if let Ok(rel) = p.strip_prefix(&base) {
                    let posix = rel.to_string_lossy().replace('\\', "/");
                    let name = posix
                        .strip_suffix("/index.js")
                        .or_else(|| posix.strip_suffix(".js"))
                        .unwrap_or(&posix)
                        .to_owned();
                    let bytes = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                    out.push(json!({ "name": name, "bytes": bytes, "file": posix }));
                }
            }
        }
    }
    out.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    out
}

fn personal_root_from_env() -> Option<PathBuf> {
    std::env::var_os("GROW_CHAT_ASSETS_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn target_root(workspace: &Path, scope: Option<&str>) -> (&'static str, PathBuf) {
    match scope.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("project") => ("project", workspace.to_path_buf()),
        Some("user") => match personal_root_from_env() {
            Some(pr) => ("user", pr),
            None => ("project", workspace.to_path_buf()),
        },
        _ => match personal_root_from_env() {
            Some(pr) => ("user", pr),
            None => ("project", workspace.to_path_buf()),
        },
    }
}

fn save_verified_package(root: &Path, pkg: &str, code: &str) -> Result<(String, Vec<String>, PathBuf)> {
    ensure!(
        !code.trim().is_empty() && code.len() <= MAX_PACKAGE_BYTES,
        "package source must be non-empty and <= {} KiB",
        MAX_PACKAGE_BYTES / 1024
    );
    let (kind, keys) = crate::runtime::agent_program::runtime::blueprint::smoke_test_cjs(pkg, code)?;
    let path = pkg_file_path(root, pkg);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&path, code)?;
    Ok((kind, keys, path))
}

async fn fetch_package_bundle(pkg: &str, explicit_url: Option<&str>) -> Result<(String, String)> {
    let candidates: Vec<String> = if let Some(u) = explicit_url.map(str::trim).filter(|s| !s.is_empty()) {
        ensure!(
            u.starts_with("https://") || u.starts_with("http://"),
            "url must start with http:// or https://"
        );
        vec![u.to_owned()]
    } else {
        vec![
            format!("https://cdn.jsdelivr.net/npm/{pkg}"),
            format!("https://unpkg.com/{pkg}"),
        ]
    };

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent("QuickAgent-JS-Libs/1.0")
        .build()?;
    let mut last_err = String::new();
    for url in candidates {
        match client.get(&url).send().await {
            Ok(resp) if resp.status().is_success() => {
                let text = resp.text().await.unwrap_or_default();
                if text.len() > MAX_PACKAGE_BYTES {
                    last_err = format!("{url}: response exceeds {} KiB limit", MAX_PACKAGE_BYTES / 1024);
                    continue;
                }
                if text.trim().is_empty() {
                    last_err = format!("{url}: empty response");
                    continue;
                }
                return Ok((url, text));
            }
            Ok(resp) => {
                last_err = format!("{url}: HTTP {}", resp.status());
            }
            Err(err) => {
                last_err = format!("{url}: {err}");
            }
        }
    }
    bail!("failed to download pure-JS bundle for '{pkg}': {last_err}")
}

fn definitions() -> Vec<Value> {
    serde_json::from_str(include_str!("tool.json")).expect("compiled js_libs tool definitions")
}

fn execute(workspace: &Path, name: &str, args: Value) -> Result<Value> {
    match name {
        "libs__list" => {
            let scope = args["scope"].as_str().unwrap_or("all");
            let project_pkgs = if scope == "user" {
                Vec::new()
            } else {
                list_pkgs_under(workspace)
            };
            let user_pkgs = if scope == "project" {
                Vec::new()
            } else {
                personal_root_from_env()
                    .filter(|pr| {
                        crate::tools::file_edit::strip_verbatim_prefix(pr)
                            != crate::tools::file_edit::strip_verbatim_prefix(workspace)
                    })
                    .map(|pr| list_pkgs_under(&pr))
                    .unwrap_or_default()
            };
            Ok(json!({
                "builtin_node_modules": BUILTIN_NODE_MODULES,
                "project_packages": project_pkgs,
                "user_packages": user_pkgs,
            }))
        }
        "libs__save" => {
            let pkg = validate_pkg_name(args["name"].as_str().context("name is required")?)?;
            let code = args["code"].as_str().context("code is required")?;
            let (scope_label, root) = target_root(workspace, args["scope"].as_str());
            let (export_type, export_keys, saved_path) = save_verified_package(&root, &pkg, code)?;
            Ok(json!({
                "ok": true,
                "name": pkg,
                "scope": scope_label,
                "export_type": export_type,
                "export_keys": export_keys,
                "bytes": code.len(),
                "path": crate::tools::file_edit::display_path(&saved_path).replace('\\', "/"),
                "usage": format!("const pkg = require(\"{pkg}\");"),
            }))
        }
        "libs__install" => {
            bail!("libs__install must be invoked asynchronously");
        }
        "libs__remove" => {
            let pkg = validate_pkg_name(args["name"].as_str().context("name is required")?)?;
            let (scope_label, root) = target_root(workspace, args["scope"].as_str());
            let path = pkg_file_path(&root, &pkg);
            let existed = path.is_file();
            if existed {
                std::fs::remove_file(&path)?;
            }
            Ok(json!({ "ok": true, "name": pkg, "scope": scope_label, "removed": existed }))
        }
        other => bail!("unknown js_libs tool: {other}"),
    }
}

pub(in crate::server::builtin_plugins) fn package() -> Result<Package> {
    let tools = definitions()
        .into_iter()
        .map(|definition| {
            let name = definition["name"]
                .as_str()
                .expect("js_libs tool name")
                .to_owned();
            let permission = if name == "libs__list" {
                ToolPermission::ReadOnly
            } else {
                ToolPermission::WorkspaceWrite
            };
            let target = name.clone();
            let handler: ToolHandler = Arc::new(move |workspace, _, args| {
                let target = target.clone();
                Box::pin(async move {
                    if target == "libs__install" {
                        let raw_pkg = args["package"].as_str().context("package is required")?.to_owned();
                        let explicit_url = args["url"].as_str().map(str::to_owned);
                        let scope_opt = args["scope"].as_str().map(str::to_owned);
                        let local_name = if let Some(rest) = raw_pkg.strip_prefix('@') {
                            match rest.find('/') {
                                Some(slash) => {
                                    let after = &rest[slash + 1..];
                                    match after.find('@') {
                                        Some(ver) => format!("@{}", &rest[..slash + 1 + ver]),
                                        None => raw_pkg.clone(),
                                    }
                                }
                                None => raw_pkg.clone(),
                            }
                        } else {
                            raw_pkg.split('@').next().unwrap_or(&raw_pkg).to_owned()
                        };
                        let pkg = validate_pkg_name(&local_name)?;
                        let (scope_label, root) = target_root(workspace.root(), scope_opt.as_deref());
                        let (source_url, code) = fetch_package_bundle(raw_pkg.trim(), explicit_url.as_deref()).await?;
                        return tokio::task::spawn_blocking(move || {
                            let (export_type, export_keys, saved_path) = save_verified_package(&root, &pkg, &code)?;
                            Ok(json!({
                                "ok": true,
                                "name": pkg,
                                "scope": scope_label,
                                "source_url": source_url,
                                "export_type": export_type,
                                "export_keys": export_keys,
                                "bytes": code.len(),
                                "path": crate::tools::file_edit::display_path(&saved_path).replace('\\', "/"),
                                "usage": format!("const pkg = require(\"{pkg}\");"),
                            }))
                        })
                        .await?;
                    }
                    tokio::task::spawn_blocking(move || execute(workspace.root(), &target, args))
                        .await?
                })
            });
            (
                name,
                NativeTool {
                    definition,
                    handler,
                    permission,
                },
            )
        })
        .collect::<BTreeMap<_, _>>();
    let root = crate::resources::root();
    crate::server::skill_packages::load_builtin(
        &root.join("src/server/builtin_plugins/js_libs"),
        Arc::new(NativeContributions {
            tools,
            frontend_entries: Vec::new(),
            on_unmount: None,
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::agent_program::{Action, Runtime, State, libraries, runtime::ActionKind};

    #[test]
    fn save_list_resolve_and_remove_pure_js_package_roundtrips() {
        let project = tempfile::TempDir::new().unwrap();
        let code = "module.exports = { slugify(s) { return String(s).trim().toLowerCase().replace(/\\s+/g, '-'); } };";
        let saved = execute(
            project.path(),
            "libs__save",
            json!({ "name": "@acme/slug", "code": code, "scope": "project" }),
        )
        .unwrap();
        assert_eq!(saved["ok"], true);
        assert_eq!(saved["export_type"], "object");
        assert_eq!(saved["export_keys"], json!(["slugify"]));

        let listed = execute(project.path(), "libs__list", json!({ "scope": "project" })).unwrap();
        assert_eq!(listed["project_packages"][0]["name"], "@acme/slug");

        let resolved = resolve_cjs_package(Some(project.path()), None, "@acme/slug").unwrap();
        assert!(resolved.contains("slugify"));

        let removed = execute(
            project.path(),
            "libs__remove",
            json!({ "name": "@acme/slug", "scope": "project" }),
        )
        .unwrap();
        assert_eq!(removed["removed"], true);
        assert!(resolve_cjs_package(Some(project.path()), None, "@acme/slug").is_none());
    }

    #[test]
    fn node_fs_shim_routes_through_permission_guarded_io_tools() {
        let libs = libraries::builtin();
        let mut repl = Runtime::new_repl(libs.clone()).unwrap();
        let script = r#"
const fs = require("node:fs");
const has = fs.existsSync("README.md");
const txt = fs.readFileSync("README.md", "utf8");
fs.writeFileSync("out.txt", txt + "!");
return { has, txt };
"#;
        repl.prepare_segment(script, libs, false).unwrap();

        // 1. require("fs") -> host supplies NODE_FS_SHIM
        let State::Action(Action { id, kind: ActionKind::Require { library }, .. }) = repl.next() else {
            panic!("expected Require(fs)");
        };
        assert_eq!(library, "fs");
        repl.resume_action(&id, json!({ "cjs_source": NODE_FS_SHIM }), false).unwrap();

        // 2. fs.existsSync -> io.stat (`stat_paths`)
        let State::Action(Action { id, kind: ActionKind::Tool { name, .. }, .. }) = repl.next() else {
            panic!("expected Tool(stat_paths)");
        };
        assert_eq!(name, "stat_paths");
        repl.resume_action(&id, json!({ "entries": [{ "exists": true, "kind": "file", "size": 5 }] }), false).unwrap();

        // 3. fs.readFileSync -> io.read (`read_file`)
        let State::Action(Action { id, kind: ActionKind::Tool { name, .. }, .. }) = repl.next() else {
            panic!("expected Tool(read_file)");
        };
        assert_eq!(name, "read_file");
        repl.resume_action(&id, json!({ "content": "hello" }), false).unwrap();

        // 4. fs.writeFileSync -> io.write (`write_file`)
        let State::Action(Action { id, kind: ActionKind::Tool { name, args }, .. }) = repl.next() else {
            panic!("expected Tool(write_file)");
        };
        assert_eq!(name, "write_file");
        assert_eq!(args["path"], "out.txt");
        assert_eq!(args["content"], "hello!");
        repl.resume_action(&id, json!({ "ok": true }), false).unwrap();

        match repl.next() {
            State::Returned(v) => assert_eq!(v, json!({ "has": true, "txt": "hello" })),
            other => panic!("expected Returned, got {other:?}"),
        }
    }
}
