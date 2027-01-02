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
}
