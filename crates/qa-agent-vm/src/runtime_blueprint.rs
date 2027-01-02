// Copyright (c) 2026 hahaliangchen (QuickAgent)
// SPDX-License-Identifier: Apache-2.0
// Original repository: https://github.com/quickagent-lab/quickagent

//! Blueprint preload uses ordinary VM segments, but never dispatches host actions.
use super::{Runtime, State};
use crate::libraries::Libraries;
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

const HEADER: &str = "/* quickagent-blueprint-vm-v1 ";
const HEADER_END: &str = " */\n";
const BOOTSTRAP: &str = r#"const BP = Object.create(null);
globalThis.BP = BP;
const __qa_blueprint_namespace = (path) => {
  let cur = BP;
  for (const segment of path.split('.')) {
    if (!cur[segment]) cur[segment] = Object.create(null);
    if (typeof cur[segment] !== 'object') throw new Error('Blueprint namespace collision: ' + path);
    cur = cur[segment];
  }
  return cur;
};
"#;

pub struct ModuleSegment {
    pub namespace: String,
    pub dependencies: Vec<String>,
    pub source: String,
}

#[derive(Serialize, Deserialize)]
struct Manifest {
    diagnostics: Vec<String>,
    modules: Vec<ModuleEntry>,
}

#[derive(Serialize, Deserialize)]
struct ModuleEntry {
    namespace: String,
    dependencies: Vec<String>,
    bytes: usize,
}

// The concatenation still runs as a regular script for callers that only have the string.
// The runtime uses byte lengths rather than finding delimiters in user-controlled source.
pub fn encode_bundle(
    segments: Vec<ModuleSegment>,
    diagnostics: Vec<String>,
) -> Result<String> {
    let mut source = String::from(BOOTSTRAP);
    let modules = segments
        .into_iter()
        .map(|module| {
            source.push_str(&module.source);
            ModuleEntry {
                namespace: module.namespace,
                dependencies: module.dependencies,
                bytes: module.source.len(),
            }
        })
        .collect();
    let manifest = serde_json::to_string(&Manifest {
        diagnostics,
        modules,
    })?
    .replace("*/", "*\\/");
    Ok(format!("{HEADER}{manifest}{HEADER_END}{source}"))
}

fn decode_bundle(bundle: &str) -> Result<(Manifest, Vec<&str>)> {
    let (manifest, body) = bundle
        .strip_prefix(HEADER)
        .and_then(|rest| rest.split_once(HEADER_END))
        .context("missing Blueprint VM bundle manifest")?;
    let manifest: Manifest = serde_json::from_str(manifest)?;
    let mut remaining = body
        .strip_prefix(BOOTSTRAP)
        .context("missing Blueprint VM bootstrap")?;
    let mut sources = Vec::with_capacity(manifest.modules.len());
    for module in &manifest.modules {
        let (source, rest) = remaining
            .split_at_checked(module.bytes)
            .context("invalid Blueprint VM segment length")?;
        sources.push(source);
        remaining = rest;
    }
    ensure!(
        remaining.is_empty(),
        "unexpected trailing Blueprint VM bundle source"
    );
    Ok((manifest, sources))
}

const RELOAD_RESET: &str = r#"if (typeof BP !== 'object' || BP === null || typeof __qa_blueprint_namespace !== 'function') {
  throw new Error('Blueprint VM not initialized');
}
for (const __qa_bp_k of Object.keys(BP)) {
  delete BP[__qa_bp_k];
}
"#;

#[derive(Default)]
pub struct PreloadReport {
    pub loaded: usize,
    pub namespaces: Vec<String>,
    pub diagnostics: Vec<String>,
}

fn run_segment(repl: &mut Runtime, libs: &Libraries, source: &str) -> Result<()> {
    repl.prepare_segment(source, libs.clone(), false)
        .context("could not compile VM segment")?;
    match repl.next() {
        State::Returned(_) => Ok(()),
        State::Failed(error) => {
            let message = error.get("message").and_then(|v| v.as_str());
            match message {
                Some(message) => bail!("initialization failed: {message}"),
                None => bail!("initialization failed: {error}"),
            }
        }
        State::Action(_) => bail!("host actions are not allowed during module preload"),
        State::Waiting => bail!("waiting is not allowed during module preload"),
    }
}

fn load_segments(
    repl: &mut Runtime,
    libs: &Libraries,
    modules: Vec<ModuleEntry>,
    sources: Vec<&str>,
    mut diagnostics: Vec<String>,
) -> PreloadReport {
    let mut loaded = BTreeSet::new();
    for (module, source) in modules.into_iter().zip(sources) {
        let missing = module
            .dependencies
            .iter()
            .find(|dep| !loaded.contains(*dep));
        let result = if let Some(dep) = missing {
            Err(anyhow!("dependency `{dep}` did not load"))
        } else {
            // Runtime rollback alone does not undo changes to the heap or drop pending
            // actions. Execute on a copy and only commit a completed, successful segment.
            let mut candidate = repl.clone();
            run_segment(&mut candidate, libs, source).map(|()| *repl = candidate)
        };
        match result {
            Ok(()) => {
                loaded.insert(module.namespace);
            }
            Err(error) => diagnostics.push(format!("{}: {error:#}", module.namespace)),
        }
    }
    let namespaces: Vec<String> = loaded.into_iter().collect();
    PreloadReport {
        loaded: namespaces.len(),
        namespaces,
        diagnostics,
    }
}

pub fn preload(repl: &mut Runtime, libs: &Libraries, bundle: &str) -> PreloadReport {
    let (manifest, sources) = match decode_bundle(bundle) {
        Ok(decoded) => decoded,
        Err(error) => {
            return PreloadReport {
                loaded: 0,
                namespaces: Vec::new(),
                diagnostics: vec![format!("{error:#}")],
            };
        }
    };
    let mut diagnostics = manifest.diagnostics;
    let mut boot = repl.clone();
    if let Err(error) = run_segment(&mut boot, libs, BOOTSTRAP) {
        diagnostics.push(format!("Blueprint VM bootstrap: {error:#}"));
        return PreloadReport {
            loaded: 0,
            namespaces: Vec::new(),
            diagnostics,
        };
    }
    *repl = boot;
    load_segments(repl, libs, manifest.modules, sources, diagnostics)
}

/// Hot-reload `BP.*` modules into an already-running turn REPL without disturbing
/// any existing top-level variables or handles. If `BP` was not bootstrapped yet
/// (e.g., workspace created its first module mid-turn), bootstraps it cleanly.
pub fn reload(repl: &mut Runtime, libs: &Libraries, bundle: &str) -> PreloadReport {
    let (manifest, sources) = match decode_bundle(bundle) {
        Ok(decoded) => decoded,
        Err(error) => {
            return PreloadReport {
                loaded: 0,
                namespaces: Vec::new(),
                diagnostics: vec![format!("{error:#}")],
            };
        }
    };
    let mut diagnostics = manifest.diagnostics;
    let mut reset = repl.clone();
    if run_segment(&mut reset, libs, RELOAD_RESET).is_ok() {
        *repl = reset;
    } else {
        let mut boot = repl.clone();
        if let Err(error) = run_segment(&mut boot, libs, BOOTSTRAP) {
            diagnostics.push(format!("Blueprint VM bootstrap: {error:#}"));
            return PreloadReport {
                loaded: 0,
                namespaces: Vec::new(),
                diagnostics,
            };
        }
        *repl = boot;
    }
    load_segments(repl, libs, manifest.modules, sources, diagnostics)
}

/// Smoke-test a CommonJS/UMD pure-JS package inside an isolated `qa-agent-vm` REPL
/// (zero host actions allowed) and return its export type & top-level keys.
pub fn smoke_test_cjs(name: &str, cjs_source: &str) -> Result<(String, Vec<String>)> {
    let libs = Libraries::default();
    let mut repl = Runtime::new_repl(libs.clone())?;
    let probe = format!("const __m = require({name:?});\nreturn {{ kind: typeof __m, keys: (__m && (typeof __m === 'object' || typeof __m === 'function')) ? Object.keys(__m).slice(0, 32) : [] }};");
    repl.prepare_segment(&probe, libs, false)?;
    match repl.next() {
        State::Action(action) => {
            repl.resume_action(&action.id, serde_json::json!({ "cjs_source": cjs_source }), false)?;
            match repl.next() {
                State::Returned(val) => {
                    let kind = val["kind"].as_str().unwrap_or("unknown").to_owned();
                    let keys = val["keys"]
                        .as_array()
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|v| v.as_str().map(str::to_owned))
                                .collect()
                        })
                        .unwrap_or_default();
                    Ok((kind, keys))
                }
                State::Failed(err) => {
                    let msg = err.get("message").and_then(|v| v.as_str()).unwrap_or("unknown error");
                    bail!("package '{name}' failed smoke test: {msg}")
                }
                State::Action(_) | State::Waiting => {
                    bail!("package '{name}' attempted a host action during top-level smoke test")
                }
            }
        }
        State::Failed(err) => {
            let msg = err.get("message").and_then(|v| v.as_str()).unwrap_or("unknown error");
            bail!("package '{name}' failed to prepare: {msg}")
        }
        _ => bail!("unexpected VM state during smoke test of '{name}'"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::libraries::Libraries;

    fn make_bundle(ns: &str, body: &str) -> String {
        let src = format!(
            "(() => {{\n  const __ns = __qa_blueprint_namespace({ns:?});\n  {body}\n}})();\n"
        );
        encode_bundle(
            vec![ModuleSegment {
                namespace: ns.to_owned(),
                dependencies: Vec::new(),
                source: src,
            }],
            Vec::new(),
        )
        .unwrap()
    }

    #[test]
    fn reload_hot_swaps_bp_modules_while_preserving_live_repl_bindings() {
        let libs = Libraries::default();
        let mut repl = Runtime::new_repl(libs.clone()).unwrap();

        // User already defined a top-level variable before any Blueprint module existed.
        repl.prepare_segment("const keepMe = 41;", libs.clone(), false).unwrap();
        assert!(matches!(repl.next(), State::Returned(_)));

        // Mid-turn reload bootstraps BP even if preload never ran.
        let v1 = make_bundle(
            "ops.check",
            "class Runner { ping(n) { return n + 1; } } __ns.Runner = Runner;",
        );
        let r1 = reload(&mut repl, &libs, &v1);
        assert_eq!(r1.loaded, 1);
        assert_eq!(r1.namespaces, vec!["ops.check"]);

        repl.prepare_segment("return new BP.ops.check.Runner().ping(keepMe);", libs.clone(), false).unwrap();
        match repl.next() {
            State::Returned(v) => assert_eq!(v, serde_json::json!(42)),
            other => panic!("expected Returned(42), got {other:?}"),
        }

        // Second mid-turn reload replaces method logic and still preserves `keepMe`.
        let v2 = make_bundle(
            "ops.check",
            "class Runner { ping(n) { return n + 100; } } __ns.Runner = Runner;",
        );
        let r2 = reload(&mut repl, &libs, &v2);
        assert_eq!(r2.loaded, 1);
        assert!(r2.diagnostics.is_empty());

        repl.prepare_segment("return new BP.ops.check.Runner().ping(keepMe);", libs.clone(), false).unwrap();
        match repl.next() {
            State::Returned(v) => assert_eq!(v, serde_json::json!(141)),
            other => panic!("expected Returned(141), got {other:?}"),
        }
    }

    #[test]
    fn node_compat_crypto_assert_querystring_os_and_cjs_packages_work_in_vm() {
        let libs = Libraries::default();
        let mut repl = Runtime::new_repl(libs.clone()).unwrap();
        let script = r#"
const crypto = require("node:crypto");
const { strictEqual, deepStrictEqual, ok } = require("node:assert/strict");
const qs = require("node:querystring");
const os = require("node:os");
const mini = require("mini-dayjs");

const sha = crypto.createHash("sha256").update("hello ").update("world").digest("hex");
strictEqual(sha, "b94d27b9934d3e08a52e52d7da7dabfac484efe37a5380ee9088f7ace2efcde9");

const md5 = crypto.createHash("md5").update("abc").digest("hex");
strictEqual(md5, "900150983cd24fb0d6963f7d28e17f72");

const mac = crypto.createHmac("sha256", "key").update("The quick brown fox jumps over the lazy dog").digest("hex");
strictEqual(mac, "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8");

const id = crypto.randomUUID();
strictEqual(id.length, 36);
const rnd = crypto.randomBytes(16).toString("hex");
strictEqual(rnd.length, 32);
strictEqual(crypto.timingSafeEqual("abc", "abc"), true);
strictEqual(crypto.timingSafeEqual("abc", "abd"), false);

const parsed = qs.parse("a=1&b=hello+world&a=2");
deepStrictEqual(parsed, { a: ["1", "2"], b: "hello world" });
ok(qs.stringify({ x: 1, y: "ok" }).includes("x=1"));
ok(os.arch().length > 0 && os.type().length > 0 && os.eol().length > 0);

// Test CJS package returning a callable factory function with chainable instance methods
strictEqual(mini(10).add(5).mul(2).value(), 30);
return { ok: true, sha, idLen: id.length };
"#;
        let mini_pkg = r#"
function Mini(v) {
  return {
    add(n) { return Mini(v + n); },
    mul(n) { return Mini(v * n); },
    value() { return v; },
  };
}
Mini.version = "1.0.0";
module.exports = Mini;
"#;
        repl.prepare_segment(script, libs.clone(), false).unwrap();
        let state = repl.next();
        let State::Action(action) = state else {
            panic!("expected Require action for mini-dayjs, got {state:?}");
        };
        assert!(matches!(&action.kind, super::super::ActionKind::Require { library } if library == "mini-dayjs"));
        repl.resume_action(&action.id, serde_json::json!({ "cjs_source": mini_pkg }), false).unwrap();
        match repl.next() {
            State::Returned(val) => {
                assert_eq!(val["ok"], true);
                assert_eq!(val["idLen"], 36);
            }
            other => panic!("expected Returned(ok), got {other:?}"),
        }

        let (kind, keys) = smoke_test_cjs("mini-dayjs", mini_pkg).unwrap();
        assert_eq!(kind, "function");
        assert!(keys.contains(&"version".to_owned()));
    }
}
