use super::{model::*, store::Store, verify};
use serde_json::json;
use std::fs;

#[tokio::test]
#[ignore = "Playwright starts this isolated loopback fixture"]
async fn blueprint_playwright_fixture() -> anyhow::Result<()> {
    let root = Workspace::new();
    let mut source = "// fixture\n".repeat(15);
    source.push_str("export function onSubmit() { return 'blueprint fixture' }\n");
    fs::write(root.0.join("app.ts"), source)?;
    anyhow::ensure!(
        std::env::var_os("GROW_CONFIG_DIR").is_some(),
        "isolated config is required"
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let workspace = std::sync::Arc::new(crate::tools::Workspace::new(root.0.clone())?);
    println!(
        "BLUEPRINT_E2E_READY {}",
        serde_json::json!({"url":format!("http://{}",listener.local_addr()?),"root":root.0})
    );
    crate::server::ai_proxy::run(
        listener,
        &crate::server::ai_proxy::config_dir().join("config.yml"),
        workspace,
    )
    .await
}

struct Workspace(std::path::PathBuf);
impl Workspace {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "blueprint-test-{}",
            crate::server::agent_service::uuid_like()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn open(&self) -> Store {
        Store::open(&self.0).unwrap()
    }
}
impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn blueprint_checks_paths_and_does_not_initialize_on_read() {
    let root = Workspace::new();
    assert!(super::workspace_blueprint_hint(&root.0).is_none());
    {
        let store = root.open();
        assert!(store.upsert_js_module("../invalid", "export class A {}").is_err());
        assert!(verify::read_source_snippet(&store, "../../outside.txt", 1, 1, 0).is_err());
        assert!(store.manifest().unwrap().is_none());
        assert!(!root.0.join(".quickagent").exists());
        store
            .upsert_js_module("api.service", "export class ApiService {}")
            .unwrap();
    }
    let hint = super::workspace_blueprint_hint(&root.0).unwrap();
    assert!(hint.contains("1 JS classes") && hint.lines().count() == 1);
}

#[cfg(unix)]
#[test]
fn blueprint_refuses_out_of_scope_symlinks() {
    let root = Workspace::new();
    let outside = Workspace::new();
    fs::write(outside.0.join("marker.txt"), "outside workspace").unwrap();
    std::os::unix::fs::symlink(&outside.0, root.0.join("link")).unwrap();
    std::os::unix::fs::symlink(&outside.0, root.0.join(".quickagent")).unwrap();
    let store = root.open();
    assert!(store.source("link/marker.txt").is_err());
    assert!(store.upsert_js_module("test.mod", "export class A {}").is_err());
    assert!(!outside.0.join("blueprint").exists());
}

#[test]
fn blueprint_projects_endpoint_reports_unbuilt_synced_and_stale() {
    let unbuilt = Workspace::new();
    let built = Workspace::new();
    let stale = Workspace::new();
    let pure_js_no_manifest = Workspace::new();

    fs::write(built.0.join("app.ts"), "export function okFn() {}\n").unwrap();
    fs::write(stale.0.join("app.ts"), "export function missingLater() {}\n").unwrap();
    fs::write(pure_js_no_manifest.0.join("mod.ts"), "export function alive() {}\n").unwrap();

    {
        let s = built.open();
        s.upsert_js_module(
            "ui.app",
            "export class App { static anchors = ['app.ts#okFn']; }\n",
        )
        .unwrap();
    }
    {
        let s = stale.open();
        s.upsert_js_module(
            "ui.app",
            "export class App { static anchors = ['app.ts#missingLater']; }\n",
        )
        .unwrap();
        fs::write(stale.0.join("app.ts"), "export function renamed() {}\n").unwrap();
    }
    {
        let mod_dir = pure_js_no_manifest.0.join(".quickagent/blueprint/modules");
        fs::create_dir_all(&mod_dir).unwrap();
        fs::write(
            mod_dir.join("pure.js"),
            "export class PureMod { static anchors = ['mod.ts#alive']; }\n",
        )
        .unwrap();
    }

    let parsed = super::routes::scan_project_statuses(vec![
        unbuilt.0.clone(),
        built.0.clone(),
        stale.0.clone(),
        pure_js_no_manifest.0.clone(),
        built.0.clone(),
    ]);
    let items = parsed["projects"].as_array().unwrap();
    assert_eq!(items.len(), 4);
    assert_eq!(items[0]["status"], "unbuilt");
    assert_eq!(items[0]["exists"], false);
    assert!(!unbuilt.0.join(".quickagent").exists());

    assert_eq!(items[1]["status"], "synced");
    assert_eq!(items[1]["exists"], true);
    assert_eq!(items[1]["module_count"], 1);
    assert_eq!(items[1]["entity_count"], 1);
    assert!(items[1]["updated_at"].as_str().is_some_and(|s| !s.is_empty()));

    assert_eq!(items[2]["status"], "stale");
    assert_eq!(items[2]["stale"], true);

    assert_eq!(items[3]["status"], "synced");
    assert_eq!(items[3]["exists"], true);
    assert_eq!(items[3]["module_count"], 1);
    assert_eq!(items[3]["entity_count"], 1);
}

#[test]
fn executable_js_classes_build_knowledge_graph_and_run_chained_methods_in_vm() {
    let dir = tempfile::TempDir::new().unwrap();
    let store = Store::open(dir.path()).unwrap();

    store
        .upsert_js_module(
            "base.devices",
            r#"
// Base electric vehicle contract
export class ElectricVehicle {
  static anchors = ['ev/battery.ts'];
  static rules = ['禁止跳过 BMS 安全校验'];
  batteryPct = 88;
  chargeStatus() {
    return { kind: 'ev', batteryPct: this.batteryPct };
  }
}

// Base smartphone contract
export class Smartphone {
  static anchors = ['mobile/modem.ts'];
  signalDbm = -72;
  networkStatus() {
    return { kind: 'phone', signalDbm: this.signalDbm };
  }
}
"#,
        )
        .expect("base.devices module should parse & save");

    store
        .upsert_js_module(
            "xiaomi.eco",
            r#"
import { ElectricVehicle, Smartphone } from '../base/devices.js';

export class XiaomiSU7 extends ElectricVehicle {
  static anchors = ['ev/su7_drive.ts'];
  model = 'SU7 Max';
  evSummary() {
    return { model: this.model, status: this.chargeStatus() };
  }
}

export class Xiaomi15 extends Smartphone {
  static anchors = ['mobile/xm15.ts'];
  model = 'Xiaomi 15';
  phoneSummary() {
    return { model: this.model, status: this.networkStatus() };
  }
}

export class Xiaomi {
  ev = new XiaomiSU7();
  phone = new Xiaomi15();

  inspectEcosystem() {
    return {
      ev: this.ev.evSummary(),
      phone: this.phone.phoneSummary(),
    };
  }
}
"#,
        )
        .expect("xiaomi.eco module should parse & save");

    let bad = store.upsert_js_module("broken.mod", "export class Broken { bad( { }");
    assert!(bad.is_err(), "invalid JS syntax must be rejected");

    let kg = super::knowledge_graph::build_knowledge_graph(&store).unwrap();
    assert!(kg.namespaces.contains(&"base.devices".to_string()));
    assert!(kg.namespaces.contains(&"xiaomi.eco".to_string()));
    assert_eq!(kg.nodes.len(), 5);
    assert!(kg.edges.iter().any(|e| {
        e.relation == Relation::Extends
            && e.source_entity == "js:xiaomi.eco.XiaomiSU7"
            && e.target_entity == "js:base.devices.ElectricVehicle"
    }));
    assert!(kg.edges.iter().any(|e| {
        e.relation == Relation::Composes
            && e.source_entity == "js:xiaomi.eco.Xiaomi"
            && e.target_entity == "js:xiaomi.eco.XiaomiSU7"
            && e.source_port == "prop:ev"
    }));
    assert!(kg.edges.iter().any(|e| {
        e.relation == Relation::Calls
            && e.source_entity == "js:xiaomi.eco.Xiaomi"
            && e.source_port == "inspectEcosystem"
            && e.target_entity == "js:xiaomi.eco.XiaomiSU7"
            && e.target_port == "evSummary"
    }));

    let search = super::knowledge_graph::search_knowledge_graph(
        &store,
        Some("Xiaomi"),
        None,
        None,
        10,
    )
    .unwrap();
    assert!(search["classes"].as_array().unwrap().len() >= 3);
    let path = super::knowledge_graph::shortest_path(&store, "Xiaomi", "ElectricVehicle", 6).unwrap();
    assert_eq!(path["found"], json!(true));
    assert_eq!(path["hops"], json!(2));

    let bundle = super::workspace_blueprint_vm_bundle(dir.path()).expect("bundle should exist");
    let libs = crate::runtime::agent_program::libraries::builtin();
    let mut repl = crate::runtime::agent_program::Runtime::new_repl(libs.clone()).unwrap();
    repl.prepare_segment(&bundle, libs.clone(), false).unwrap();
    let boot = repl.next();
    assert!(matches!(boot, crate::runtime::agent_program::State::Returned(_)));

    repl.prepare_segment(
        "const xm = new BP.xiaomi.eco.Xiaomi(); return xm.inspectEcosystem();",
        libs,
        false,
    )
    .unwrap();
    let out = match repl.next() {
        crate::runtime::agent_program::State::Returned(val) => val,
        other => panic!("expected Returned, got {other:?}"),
    };
    assert_eq!(out["ev"]["model"], json!("SU7 Max"));
    assert_eq!(out["ev"]["status"]["batteryPct"], json!(88));
    assert_eq!(out["phone"]["model"], json!("Xiaomi 15"));
    assert_eq!(out["phone"]["status"]["signalDbm"], json!(-72));

    let tail = super::workspace_blueprint_tail(dir.path()).expect("tail should be present");
    assert!(tail.contains("BP.xiaomi.eco.Xiaomi"));
    assert!(tail.contains("禁止跳过 BMS 安全校验"));

    // Confirm legacy `memory.*` tools remain retired from ToolRegistry & default SDK declarations.
    assert!(
        crate::tools::tool_registry::ToolRegistry::all()
            .iter()
            .all(|spec| spec.library != "memory"),
        "legacy memory tools should no longer be exposed in ToolRegistry"
    );
    let builtin_libs = crate::runtime::agent_program::libraries::builtin();
    assert!(!builtin_libs.contains_key("memory"));
    let header = crate::runtime::agent_program::declarations::static_library_header(&builtin_libs);
    assert!(!header.contains("record_work_memory"));
    assert!(!header.contains("record_architecture_memory"));
    assert!(!header.contains("record_symbol_business_context"));
}

#[test]
fn js_module_parses_object_anchors_windows_paths_and_call_order_labels() {
    let code = r#"
export class QuickWorkbench {
  static anchors = [
    { file: 'frontend\\src\\App.tsx', symbol: 'App' },
    { path: 'frontend/src/api.ts', name: 'request' },
    'src\\main.rs#build_app',
    `src/server/mcp.rs`,
    { file: '\\\\?\\C:\\Windows\\win.ini', symbol: 'bad' },
    '../escape.rs',
  ];
  static rules = [
    '规则一',
    { rule: '规则二' },
  ];
  inspect() { return true; }
}
"#;
    let parsed = super::js_modules::parse_js_module("workbench.test", code).unwrap();
    assert_eq!(parsed.classes.len(), 1);
    let cls = &parsed.classes[0];
    assert_eq!(
        cls.anchors,
        vec![
            "frontend/src/App.tsx",
            "frontend/src/api.ts",
            "src/main.rs",
            "src/server/mcp.rs",
        ]
    );
    assert_eq!(cls.rules, vec!["规则一", "规则二"]);
    assert!(cls.properties.iter().any(|p| {
        p.kind == PropertyKind::Symbol && p.value == "frontend/src/App.tsx#App"
    }));
    assert!(cls.properties.iter().any(|p| {
        p.kind == PropertyKind::Symbol && p.value == "src/main.rs#build_app"
    }));

    let dir = tempfile::TempDir::new().unwrap();
    let store = Store::open(dir.path()).unwrap();
    store
        .upsert_js_module(
            "feature.flow",
            r#"
export class AgentService {
  handleAgentRequest() { return { ok: true }; }
}
export class QuickAgentArch {
  agentService = new AgentService();
  callGraph() { return ['entry']; }
  traceFlow() {
    const g = this.callGraph(); // 梳理整体调用图
    // 追踪后端 AgentService
    const b = this.agentService.handleAgentRequest();
    return { g, b };
  }
}
"#,
        )
        .unwrap();
    let kg = super::knowledge_graph::build_knowledge_graph(&store).unwrap();
    let call_edges: Vec<_> = kg
        .edges
        .iter()
        .filter(|e| e.source_entity == "js:feature.flow.QuickAgentArch" && e.relation == Relation::Calls)
        .collect();
    assert_eq!(call_edges.len(), 2);
    assert!(call_edges.iter().any(|e| e.label == "#1 梳理整体调用图"));
    assert!(call_edges.iter().any(|e| e.label == "#2 追踪后端 AgentService"));
}

#[test]
fn js_modules_support_default_namespace_imports_exports_and_bundle_cache() {
    let dir = tempfile::TempDir::new().unwrap();
    let store = Store::open(dir.path()).unwrap();

    store
        .upsert_js_module(
            "core.base",
            r#"
export default class BaseStore {
  static anchors = ['src/store.rs'];
  readKey() { return 'base-ok'; }
}
const helper = () => 42;
export { helper as getAnswer };
"#,
        )
        .unwrap();

    store
        .upsert_js_module(
            "core.config",
            r#"
export default { version: 3, mode: 'strict' };
"#,
        )
        .unwrap();

    store
        .upsert_js_module(
            "app.routes",
            r#"
import BaseStore from '../core/base.js';
import * as baseNs from '../core/base.js';
import cfg from '../core/config.js';

export class ApiRoutes extends BaseStore {
  static anchors = ['src/routes.rs'];
  inspect() {
    return `${this.readKey()}:${baseNs.getAnswer()}:${cfg.version}:${cfg.mode}`;
  }
}
"#,
        )
        .unwrap();

    let kg = super::knowledge_graph::build_knowledge_graph(&store).unwrap();
    let base_node = kg.nodes.iter().find(|n| n.name == "BaseStore").unwrap();
    assert_eq!(base_node.kind, EntityKind::Store);
    let route_node = kg.nodes.iter().find(|n| n.name == "ApiRoutes").unwrap();
    assert_eq!(route_node.kind, EntityKind::TriggerApi);

    let bundle_1 = super::workspace_blueprint_vm_bundle(dir.path()).expect("bundle present");
    let bundle_2 = super::workspace_blueprint_vm_bundle(dir.path()).expect("cached bundle");
    assert_eq!(bundle_1, bundle_2);

    let libs = crate::runtime::agent_program::libraries::builtin();
    let mut vm = crate::runtime::agent_program::Runtime::new_repl(libs.clone()).unwrap();
    vm.prepare_segment(&bundle_1, libs.clone(), false).unwrap();
    assert!(matches!(
        vm.next(),
        crate::runtime::agent_program::State::Returned(_)
    ));

    let state = vm
        .append_segment(
            r#"
            const r = new BP.app.routes.ApiRoutes();
            return {
                val: r.inspect(),
                ver: BP.core.config.default.version,
                ans: BP.core.base.getAnswer(),
            };
            "#,
            libs,
            true,
        )
        .unwrap();
    match state {
        crate::runtime::agent_program::State::Returned(val) => {
            assert_eq!(val["val"], "base-ok:42:3:strict");
            assert_eq!(val["ver"], 3);
            assert_eq!(val["ans"], 42);
        }
        other => panic!("unexpected VM state: {other:?}"),
    }

    store
        .upsert_js_module(
            "core.config",
            r#"
export default { version: 4, mode: 'turbo' };
"#,
        )
        .unwrap();
    let bundle_3 = super::workspace_blueprint_vm_bundle(dir.path()).expect("rebuilt bundle");
    assert_ne!(bundle_1, bundle_3);
    assert!(bundle_3.contains("turbo"));
}

#[test]
fn class_metadata_patch_preserves_bytes_and_rejects_stale_versions() {
    let workspace = Workspace::new();
    let store = workspace.open();
    let old = concat!(
        "// 蓝图\r\nexport default class Service {\r\n",
        "  static rules = ['删' /* comma, comment */, '保留',];\r\n",
        "  static summary = '旧';\r\n",
        "  check() { return '原样'; }\r\n}\r\n",
        "export class Other { static rules = ['不要改']; }\r\n",
    );
    store.upsert_js_module("app.core", old).unwrap();
    let patch = |hash: &str| serde_json::from_value(json!({
        "namespace": "app/core", "class_name": "Service", "expected_code_hash": hash,
        "remove_rules": ["删"], "add_rules": ["新增", "新增"], "summary": "用户登录",
    })).unwrap();
    let old_hash = super::ast_patch::code_hash(old);
    let result = store.patch_class_metadata(patch(&old_hash)).unwrap();
    let saved = store.read_js_module("app.core").unwrap().unwrap().code;
    let expected = old.replace("'删' /* comma, comment */,", " /* comma, comment */")
        .replace("'保留',", "'保留', \"新增\",")
        .replace("'旧'", "\"用户登录\"");
    assert_eq!(saved, expected);
    let result = serde_json::to_value(result).unwrap();
    assert_eq!(result["changed"], true);
    let fresh_hash = result["code_hash"].as_str().unwrap();
    assert!(store.patch_class_metadata(patch(&old_hash)).is_err());
    assert_eq!(serde_json::to_value(store.patch_class_metadata(patch(fresh_hash)).unwrap()).unwrap()["changed"], false);
    let parsed = super::js_modules::parse_js_module("app.core", &saved).unwrap();
    assert_eq!(parsed.classes[0].summary, "用户登录");
    assert_eq!(parsed.classes[0].rules, ["保留", "新增"]);
}

#[test]
fn class_metadata_patch_adds_missing_fields_and_never_rewrites_dynamic_values() {
    let workspace = Workspace::new();
    let store = workspace.open();
    let code = "export class A { run() { return 1; } }\nexport class B { static rules = [...items]; }\n";
    store.upsert_js_module("module", code).unwrap();
    let patch = |name, hash| serde_json::from_value(json!({
        "namespace": "module", "class_name": name, "expected_code_hash": hash,
        "add_rules": ["a rule"], "add_anchors": ["src/main.rs"],
    })).unwrap();
    let hash = super::ast_patch::code_hash(code);
    assert!(store.patch_class_metadata(patch("B", &hash)).is_err());
    assert_eq!(store.read_js_module("module").unwrap().unwrap().code, code);
    store.patch_class_metadata(patch("A", &hash)).unwrap();
    let saved = store.read_js_module("module").unwrap().unwrap().code;
    assert!(saved.contains("run() { return 1; }"));
    assert!(saved.contains("export class B { static rules = [...items]; }"));
    let parsed = super::js_modules::parse_js_module("module", &saved).unwrap();
    assert_eq!(parsed.classes[0].rules, ["a rule"]);
    assert_eq!(parsed.classes[0].anchors, ["src/main.rs"]);
}

#[test]
fn search_ranks_exact_cjk_before_mixed_token_matches() {
    let workspace = Workspace::new();
    let store = workspace.open();
    store.upsert_js_module("auth", r#"
        export class APartial { static summary = '用户登录与 Token 校验'; }
        export class ZExact { static summary = '登录鉴权失败'; }
        export class Irrelevant { static summary = '财务报告'; }
    "#).unwrap();
    let hits = |query| super::knowledge_graph::search_knowledge_graph(&store, Some(query), None, None, 10).unwrap();
    let ranked = hits("登录鉴权失败");
    let classes = ranked["classes"].as_array().unwrap();
    assert_eq!(classes.iter().map(|class| class["name"].as_str().unwrap()).collect::<Vec<_>>(), ["ZExact", "APartial"]);
    assert_eq!(hits("登录Token")["classes"][0]["name"], "APartial");
    assert_eq!(hits("账")["classes"].as_array().unwrap().len(), 0);
    assert_eq!(hits("登")["classes"].as_array().unwrap().len(), 2);
}

#[test]
fn graph_resolves_import_exports_without_cross_namespace_bare_fallback() {
    let workspace = Workspace::new();
    let store = workspace.open();
    for (ns, code) in [
        ("auth", "export default class Store {} export { Store as Backend };"),
        ("order", "export class Store {} export class Missing {}"),
        ("consumer", r#"
            import DefaultStore from './auth.js';
            import { Backend as NamedStore } from './auth.js';
            import * as Order from './order.js';
            export class Consumer extends DefaultStore { auth = new NamedStore(); orders = new Order.Store(); }
            export class Unresolved { x = new BP.auth.Missing(); y = new Missing(); }
        "#),
    ] {
        store.upsert_js_module(ns, code).unwrap();
    }
    let graph = super::knowledge_graph::build_knowledge_graph(&store).unwrap();
    let edges = graph.edges.iter().filter(|edge| edge.origin == "ast").collect::<Vec<_>>();
    assert_eq!(edges.len(), 3);
    assert!(edges.iter().any(|edge| edge.relation == Relation::Extends && edge.target_entity == "js:auth.Store"));
    assert!(edges.iter().any(|edge| edge.source_port == "prop:auth" && edge.target_entity == "js:auth.Store"));
    assert!(edges.iter().any(|edge| edge.source_port == "prop:orders" && edge.target_entity == "js:order.Store"));
}

fn ast_edit_args(namespace: &str, class: &str, old: &str, extra: serde_json::Value) -> serde_json::Value {
    let mut args = json!({
        "namespace": namespace, "class_name": class,
        "expected_code_hash": super::ast_patch::code_hash(old),
    });
    args.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    args
}

fn ast_module_code(store: &Store, namespace: &str) -> String {
    store.read_js_module(namespace).unwrap().unwrap().code
}

#[test]
fn class_metadata_patch_array_tail_and_remove_all_preserve_separators() {
    let workspace = Workspace::new();
    let store = workspace.open();
    for (before, remove, add, after) in [
        (r#"["a", "b"]"#, json!(["b"]), json!([]), r#"["a"]"#),
        (r#"["a", "b"]"#, json!(["b"]), json!(["c"]), r#"["a", "c"]"#),
        (r#"["a", "b"]"#, json!(["a", "b"]), json!(["c"]), r#"["c"]"#),
        (r#"["a", "b"]"#, json!(["a", "b"]), json!([]), "[]"),
        (r#"["a", "b", "c"]"#, json!(["b", "c"]), json!([]), r#"["a"]"#),
        (r#"["a", "b", "c"]"#, json!(["b"]), json!([]), r#"["a", "c"]"#),
        (r#"["a" /* keep , */, "b",]"#, json!(["b"]), json!([]), r#"["a" /* keep , */]"#),
    ] {
        let old = format!("export class A {{ static rules = {before}; }}\n");
        store.upsert_js_module("arrays", &old).unwrap();
        let args = ast_edit_args("arrays", "A", &old, json!({"remove_rules": remove, "add_rules": add}));
        store.patch_class_metadata(serde_json::from_value(args).unwrap()).unwrap();
        assert_eq!(ast_module_code(&store, "arrays"), old.replace(before, after));
    }
}

#[test]
fn class_metadata_patch_normalizes_anchor_add_dedup_and_remove() {
    let workspace = Workspace::new();
    let store = workspace.open();
    let before = "export class A { static anchors = []; }\n";
    store.upsert_js_module("anchors", before).unwrap();
    let patch = |source: &str, extra| {
        let args = ast_edit_args("anchors", "A", source, extra);
        serde_json::to_value(store.patch_class_metadata(serde_json::from_value(args).unwrap()).unwrap()).unwrap()
    };
    assert_eq!(patch(before, json!({"add_anchors": [r".\src\foo.rs"]}))["changed"], true);
    let after = before.replace("[]", r#"["src/foo.rs"]"#);
    assert_eq!(ast_module_code(&store, "anchors"), after);
    assert_eq!(patch(&after, json!({"add_anchors": ["src/foo.rs"]}))["changed"], false);
    let legacy = before.replace("[]", r#"[".\\src\\foo.rs"]"#);
    store.upsert_js_module("anchors", &legacy).unwrap();
    assert_eq!(patch(&legacy, json!({"add_anchors": ["src/foo.rs"]}))["changed"], false);
    assert_eq!(patch(&legacy, json!({"remove_anchors": ["src/foo.rs"]}))["changed"], true);
    assert_eq!(ast_module_code(&store, "anchors"), before);
    for path in [r"C:\src\foo.rs", r"\\?\C:\src\foo.rs", "../foo.rs"] {
        let args = ast_edit_args("anchors", "A", before, json!({"add_anchors": [path]}));
        assert!(store.patch_class_metadata(serde_json::from_value(args).unwrap()).is_err());
    }
}

#[test]
fn class_method_patch_inserts_and_replaces_only_targeted_bytes() {
    let workspace = Workspace::new();
    let store = workspace.open();
    let old = concat!(
        "// unchanged\r\nexport class A {\r\n",
        "\t// old\r\n\tasync run /* keep */(x) { return x; }\r\n",
        "\t/** other */\r\n\tother() { return 3; }\r\n}\r\n",
    );
    store.upsert_js_module("methods", old).unwrap();
    let edit = |source: &str, extra| {
        let args = ast_edit_args("methods", "A", source, extra);
        store.upsert_class_method(serde_json::from_value(args).unwrap()).map(|r| serde_json::to_value(r).unwrap())
    };
    let run = json!({"method_name": "run", "body": "return 2;", "summary": "updated"});
    assert_eq!(edit(old, run.clone()).unwrap()["changed"], true);
    let replaced = old.replace("// old", "// updated").replace(
        "async run /* keep */(x) { return x; }", "run /* keep */() {\r\n\t\treturn 2;\r\n\t}",
    );
    assert_eq!(ast_module_code(&store, "methods"), replaced);
    assert_eq!(edit(&replaced, run.clone()).unwrap()["changed"], false);
    assert!(edit(old, run).unwrap_err().to_string().contains("read it again"));
    let add = json!({"method_name": "fetch", "is_static": true, "is_async": true,
        "params": ["arg", "...rest"], "body": "return await arg;", "summary": "fetch it"});
    assert_eq!(edit(&replaced, add).unwrap()["changed"], true);
    let expected = replaced.replace("\r\n}\r\n", concat!(
        "\r\n\t// fetch it\r\n\tstatic async fetch(arg, ...rest) {\r\n",
        "\t\treturn await arg;\r\n\t}\r\n}\r\n",
    ));
    assert_eq!(ast_module_code(&store, "methods"), expected);
    for extra in [
        json!({"method_name": "run", "is_static": true, "body": ""}),
        json!({"method_name": "bad-name", "body": ""}),
        json!({"method_name": "constructor", "body": ""}),
        json!({"method_name": "run", "body": "} } export class Escaped { run() {"}),
        json!({"method_name": "run", "params": ["x, y"], "body": "return x;"}),
        json!({"method_name": "run", "body": "", "summary": "summary\ncode"}),
    ] {
        assert!(edit(&expected, extra).is_err());
        assert_eq!(ast_module_code(&store, "methods"), expected);
    }
}

fn ast_relation_edit(store: &Store, ns: &str, code: &str, extra: serde_json::Value) -> anyhow::Result<serde_json::Value> {
    let args = ast_edit_args(ns, "Child", code, extra);
    store.set_class_relation(serde_json::from_value(args)?).map(|result| serde_json::to_value(result).unwrap())
}

#[test]
fn class_relation_patch_extends_add_replace_remove_and_refuse_dynamic() {
    let workspace = Workspace::new();
    let store = workspace.open();
    let old = "class Base {}\nclass Second {}\nexport class Child /* keep */ {}\n";
    store.upsert_js_module("usage", old).unwrap();
    let edit = |source: &str, target| ast_relation_edit(&store, "usage", source, json!({"kind": "extends", "target_class": target}));
    edit(old, json!("Base")).unwrap();
    let added = old.replace("Child", "Child extends Base");
    assert_eq!(ast_module_code(&store, "usage"), added);
    assert!(edit(old, json!("Second")).unwrap_err().to_string().contains("read it again"));
    edit(&added, json!("Second")).unwrap();
    let changed = added.replace("extends Base", "extends Second");
    assert_eq!(ast_module_code(&store, "usage"), changed);
    edit(&changed, json!(null)).unwrap();
    assert_eq!(ast_module_code(&store, "usage"), old);
    assert_eq!(edit(old, json!("")).unwrap()["changed"], false);
    let annotated = old.replace("Child", "Child /*a*/ extends /*b*/ Base");
    store.upsert_js_module("usage", &annotated).unwrap();
    edit(&annotated, json!(null)).unwrap();
    assert_eq!(ast_module_code(&store, "usage"), annotated.replace("extends", "").replace("Base /* keep */", " /* keep */"));
    let dynamic = old.replace("Child", "Child extends choose(Base)");
    store.upsert_js_module("usage", &dynamic).unwrap();
    assert!(edit(&dynamic, json!(null)).is_err());
    assert_eq!(ast_module_code(&store, "usage"), dynamic);
}

#[test]
fn class_relation_patch_adds_merges_reuses_and_preserves_imports_on_removal() {
    let workspace = Workspace::new();
    let store = workspace.open();
    store.upsert_js_module("xiaomi.battery", "export class Battery {}\nexport class Spare {}\n").unwrap();
    let ns = "xiaomi.ev.car";
    let old = "'use strict';\r\n// class docs\r\nexport class Child {\r\n  keep() {}\r\n}\r\n";
    let merge = "import {\r\n  Spare, // keep }\r\n} from '../battery.js';\r\n";
    let alias = "import { Battery as Power } from '../battery.js';\r\n";
    let op = |source: &str, target, static_member| ast_relation_edit(&store, ns, source, json!({
        "kind": "composition", "target_namespace": "xiaomi/battery", "target_class": target,
        "property_name": "pack", "is_static": static_member,
    }));
    for (before, imported, binding) in [
        (old.to_owned(), old.replace("// class docs", "import { Battery } from \"../battery.js\";\r\n// class docs"), "Battery"),
        (format!("{merge}{old}"), format!("{}{old}", merge.replace("} from", "  Battery,\r\n} from")), "Battery"),
        (format!("{alias}{old}"), format!("{alias}{old}"), "Power"),
    ] {
        store.upsert_js_module(ns, &before).unwrap();
        op(&before, json!("Battery"), true).unwrap();
        let expected = imported.replace("  keep() {}\r\n", &format!("  keep() {{}}\r\n  static pack = new {binding}();\r\n"));
        assert_eq!(ast_module_code(&store, ns), expected);
        assert_eq!(op(&expected, json!("Battery"), true).unwrap()["changed"], false);
        assert_eq!(op(&expected, json!("Battery"), false).unwrap()["changed"], true);
        let instance = expected.replace("static pack", "pack");
        assert_eq!(ast_module_code(&store, ns), instance);
        op(&instance, json!(null), false).unwrap();
        assert_eq!(ast_module_code(&store, ns), imported);
        assert_eq!(op(&imported, json!(null), false).unwrap()["changed"], false);
    }
    for member in ["pack() {}", "[key] = 0;", "pack = init();", "pack = new Battery(...args);"] {
        let source = format!("export class Child {{ {member} }}");
        store.upsert_js_module(ns, &source).unwrap();
        assert!(op(&source, json!("Battery"), false).is_err());
        assert_eq!(ast_module_code(&store, ns), source);
    }
}

#[test]
fn class_ast_patches_are_immediately_visible_to_graph_and_vm() {
    use crate::runtime::agent_program::{Runtime, State, libraries, runtime::blueprint as runtime_blueprint};
    use super::knowledge_graph::{search_knowledge_graph, shortest_path};
    let workspace = Workspace::new();
    let store = workspace.open();
    let root = workspace.0.as_path();
    let before = "class Base { base() { return 2; } }\nexport class Child {}\n";
    store.upsert_js_module("app.entry", before).unwrap();
    store.upsert_js_module("service.engine", "export class Engine { run() { return 40; } }\n").unwrap();
    let original_bundle = super::workspace_blueprint_vm_bundle(root).unwrap();
    let args = ast_edit_args("app.entry", "Child", before, json!({"summary": "Runtime proof"}));
    store.patch_class_metadata(serde_json::from_value(args).unwrap()).unwrap();
    let code = ast_module_code(&store, "app.entry");
    ast_relation_edit(&store, "app.entry", &code, json!({"kind": "extends", "target_class": "Base"})).unwrap();
    let code = ast_module_code(&store, "app.entry");
    ast_relation_edit(&store, "app.entry", &code, json!({
        "kind": "composition", "target_namespace": "service.engine", "target_class": "Engine", "property_name": "engine",
    })).unwrap();
    let code = ast_module_code(&store, "app.entry");
    let args = ast_edit_args("app.entry", "Child", &code, json!({"method_name": "prove", "body": "return this.base() + this.engine.run();"}));
    store.upsert_class_method(serde_json::from_value(args).unwrap()).unwrap();
    let found = search_knowledge_graph(&store, Some("Runtime proof"), None, None, 10).unwrap();
    assert_eq!(found["classes"][0]["name"], "Child");
    let edges = found["edges"].as_array().unwrap();
    for (relation, port, target) in [("extends", "__extends__", "js:app.entry.Base"),
        ("composes", "prop:engine", "js:service.engine.Engine"), ("calls", "prove", "js:service.engine.Engine")]
    {
        assert!(edges.iter().any(|edge| edge["relation"] == relation && edge["source_port"] == port && edge["target_entity"] == target), "{relation}: {edges:?}");
        assert_eq!(shortest_path(&store, "app.entry.Child", target, 3).unwrap()["found"], true);
    }
    let bundle = super::workspace_blueprint_vm_bundle(root).unwrap();
    assert_ne!(bundle, original_bundle);
    let libs = libraries::builtin();
    let mut vm = Runtime::new_repl(libs.clone()).unwrap();
    let report = runtime_blueprint::preload(&mut vm, &libs, &bundle);
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    assert_eq!(report.loaded, 2);
    let state = vm.append_segment("return new BP.app.entry.Child().prove();", libs, true).unwrap();
    assert!(matches!(state, State::Returned(value) if value == json!(42)));
}

#[test]
fn personal_bp_user_library_loads_into_project_turns_without_colliding() {
    use crate::runtime::agent_program::{Runtime, State, libraries, runtime::blueprint as runtime_blueprint};
    let project = tempfile::TempDir::new().unwrap();
    let personal = tempfile::TempDir::new().unwrap();
    let p_store = Store::open(project.path()).unwrap();
    let u_store = Store::open(personal.path()).unwrap();

    p_store
        .upsert_js_module(
            "ops.build",
            "export class Build { static summary = '项目构建'; check() { return 10; } }\n",
        )
        .unwrap();
    u_store
        .upsert_js_module(
            "desktop.organizer",
            "export class Organizer { static summary = '桌面整理小工具'; count(n) { return n + 32; } }\n",
        )
        .unwrap();

    let bundle = super::turn_vm_bundle_with_personal(
        Some(project.path()),
        Some(personal.path()),
        false,
    )
    .expect("merged bundle");
    let libs = libraries::builtin();
    let mut vm = Runtime::new_repl(libs.clone()).unwrap();
    let report = runtime_blueprint::preload(&mut vm, &libs, &bundle);
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    assert_eq!(report.loaded, 2);
    assert!(report.namespaces.contains(&"ops.build".to_owned()));
    assert!(report.namespaces.contains(&"user.desktop.organizer".to_owned()));

    let state = vm
        .append_segment(
            "const a = new BP.ops.build.Build().check(); return new BP.user.desktop.organizer.Organizer().count(a);",
            libs,
            true,
        )
        .unwrap();
    assert!(matches!(state, State::Returned(value) if value == json!(42)));

    let tail = super::workspace_blueprint_tail_with_personal(
        project.path(),
        Some(personal.path()),
    )
    .expect("merged tail");
    assert!(tail.contains("BP.ops.build.Build"));
    assert!(tail.contains("BP.user.desktop.organizer.Organizer"));
}
