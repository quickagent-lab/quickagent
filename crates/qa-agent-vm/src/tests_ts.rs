// Copyright (c) 2026 hahaliangchen (QuickAgent)
// SPDX-License-Identifier: Apache-2.0
// Original repository: https://github.com/quickagent-lab/quickagent

use super::*;

fn eval_ts(source: &str) -> Value {
    let program = compile_with_libraries(source, libraries::builtin())
        .unwrap_or_else(|err| panic!("failed to compile TS source:\n{source}\nerror: {err:#}"));
    let mut rt = Runtime::new(program, ENTRY, Vec::new()).expect("runtime init");
    match rt.next() {
        State::Returned(val) => val,
        other => panic!("expected Returned, got {other:?}"),
    }
}

#[test]
fn ts_types_interfaces_generics_overloads_and_assertions_run_cleanly() {
    let result = eval_ts(
        r#"
        import type { Foo } from "io";
        declare const ambientUnused: number;
        interface Point {
            x: number;
            y: number;
            label?: string;
        }
        type Pair<T, U = T> = [T, U];

        function wrap(v: number): string;
        function wrap(v: string): string;
        function wrap(v: number | string): string {
            return String(v);
        }

        function identity<T>(this: unknown, value: T): T {
            return value;
        }

        const p = { x: 3, y: 4 } satisfies Point;
        const tuple: Pair<number> = [p.x as number, (<number>p.y)!];
        const readonlyArr = [10, 20] as const;
        const boxed = identity<number>(tuple[0] + tuple[1]);
        const obj: { count?: number } = {};
        (obj.count as number) = boxed + readonlyArr[1];
        return {
            wrapped: [wrap(7), wrap("ok")],
            total: obj.count!,
        };
        "#,
    );
    assert_eq!(result, json!({ "wrapped": ["7", "ok"], "total": 27 }));
}

#[test]
fn ts_parameter_properties_work_in_base_and_derived_classes() {
    let result = eval_ts(
        r#"
        interface Named {
            readonly name: string;
        }
        abstract class Entity implements Named {
            abstract describe(): string;
            constructor(public readonly name: string, protected level: number = 1) {}
        }
        class Hero extends Entity {
            override describe(): string {
                return `${this.name}:${this.level}:${this.role}:${this.power}`;
            }
            constructor(
                name: string,
                private readonly role: string,
                public power: number = 99,
            ) {
                super(name, 5);
            }
        }
        const h = new Hero("Ada", "mage");
        return [h.name, h.power, h.describe()];
        "#,
    );
    assert_eq!(result, json!(["Ada", 99, "Ada:5:mage:99"]));
}

#[test]
fn ts_numeric_string_and_const_enums_and_namespaces_work() {
    let result = eval_ts(
        r#"
        enum Status {
            Idle,
            Running = 10,
            Done,
            Failed = -1,
        }
        enum Dir {
            Up = "UP",
            Down = "DOWN",
        }
        const enum Flags {
            Read = 1,
            Write = 2,
        }
        namespace MathUtil {
            export const factor: number = 3;
            export function scale(v: number): number {
                return v * factor;
            }
        }
        return {
            vals: [Status.Idle, Status.Running, Status.Done, Status.Failed],
            rev: [Status[0], Status[10], Status[11], Status[-1]],
            dir: [Dir.Up, Dir.Down],
            flags: Flags.Read | Flags.Write,
            scaled: MathUtil.scale(7),
        };
        "#,
    );
    assert_eq!(
        result,
        json!({
            "vals": [0, 10, 11, -1],
            "rev": ["Idle", "Running", "Done", "Failed"],
            "dir": ["UP", "DOWN"],
            "flags": 3,
            "scaled": 21,
        })
    );
}

#[test]
fn esm_exports_and_default_export_work_and_populate_commonjs_exports() {
    let result = eval_ts(
        r#"
        export type UserId = string;
        export interface User { id: UserId; name: string; }
        export const version: number = 2;
        export function greet(u: User): string {
            return `hi ${u.name}`;
        }
        export enum Role { Admin = "admin" }
        const hidden = 42;
        export { hidden as answer };
        export default function mainExport(): string {
            return greet({ id: "1", name: "QA" });
        }
        return {
            version: exports.version,
            greeted: exports.default(),
            role: module.exports.Role.Admin,
            answer: exports.answer,
        };
        "#,
    );
    assert_eq!(
        result,
        json!({
            "version": 2,
            "greeted": "hi QA",
            "role": "admin",
            "answer": 42,
        })
    );
}

#[test]
fn ts_program_suspends_snapshots_and_resumes_across_host_effect() {
    let source = r#"
        import { type ReadResult, read } from "io";
        interface Summary { path: string; bytes: number; }
        class Report {
            constructor(public readonly path: string, public readonly content: string) {}
            toSummary(): Summary {
                return { path: this.path, bytes: this.content.length };
            }
        }
        const raw = read({ path: "demo.ts" }) as string;
        const rep = new Report("demo.ts", raw);
        return rep.toSummary();
    "#;
    let program = compile_with_libraries(source, libraries::builtin()).expect("compile TS");
    let mut rt = Runtime::new(program, ENTRY, Vec::new()).expect("new runtime");
    let action = match rt.next() {
        State::Action(a) => a,
        other => panic!("expected Action, got {other:?}"),
    };
    match &action.kind {
        ActionKind::Tool { name, .. } => assert_eq!(name, "read_file"),
        other => panic!("expected Tool(read_file), got {other:?}"),
    }
    let snap = serde_json::to_string(&rt).expect("serialize suspended TS VM");
    let mut restored: Runtime = serde_json::from_str(&snap).expect("restore suspended TS VM");
    restored.resume(json!("hello ts"), false).expect("resume");
    let finished = match restored.next() {
        State::Returned(v) => v,
        other => panic!("expected Returned, got {other:?}"),
    };
    assert_eq!(finished, json!({ "path": "demo.ts", "bytes": 8 }));
}

#[test]
fn ts_uncalled_functions_respects_overloads_ambient_and_exports() {
    uncalled_functions(
        r#"
        declare function hostOnly(x: number): void;
        export function exportedHelper(x: number): number { return x + 1; }
        function overloaded(x: number): number;
        function overloaded(x: string): string;
        function overloaded(x: number | string): number | string { return x; }
        return overloaded(1);
        "#,
        None,
    )
    .expect("exported, ambient, and called overloaded functions must pass");
}

#[test]
fn ts_works_in_repl_segments_with_exports() {
    let mut rt = Runtime::new_repl(libraries::builtin()).expect("new repl runtime");
    let state = rt
        .append_segment(
            r#"
            export interface Item { n: number }
            export const item: Item = { n: 21 };
            export function double(x: Item): number { return x.n * 2; }
            return double(item);
            "#,
            libraries::builtin(),
            true,
        )
        .expect("append TS segment");
    match state {
        State::Returned(val) => assert_eq!(val, json!(42)),
        other => panic!("expected Returned(42), got {other:?}"),
    }
}

#[test]
fn ts_generic_calls_and_constructors_are_not_misparsed_as_comparisons() {
    // Deliberately contains NO other TS-only syntax (no `: type`, `interface`, etc.)
    // so the ES-first parser would otherwise silently parse `id<number>(42)` as `(id < number) > 42`.
    let val = eval_ts(
        r#"
        function id(x) { return x; }
        function wrap(x) { return { wrapped: x }; }
        const a = id<number>(42);
        const b = Array.from<string>(["x", "y"]);
        const c = new Map<string, number>([["k", 7]]);
        const d = wrap<Array<number>>([1, 2]);
        // Genuine JS chained comparison must still parse and evaluate normally.
        const cmp = (1 < 2) > (0);
        return { a, b, c: c.get("k"), d, cmp };
        "#,
    );
    assert_eq!(
        val,
        json!({
            "a": 42,
            "b": ["x", "y"],
            "c": 7,
            "d": { "wrapped": [1, 2] },
            "cmp": true
        })
    );
}

#[test]
fn cached_repl_bootstrap_isolates_heap_and_globals_across_instances() {
    let mut rt1 = Runtime::new_repl(libraries::builtin()).expect("rt1");
    let mut rt2 = Runtime::new_repl(libraries::builtin()).expect("rt2");

    let s1 = rt1
        .append_segment(
            r#"
            (Object.prototype as any).__leaked_test_prop = 999;
            (globalThis as any).__leaked_global = "mutated";
            return ({} as any).__leaked_test_prop;
            "#,
            libraries::builtin(),
            true,
        )
        .expect("rt1 segment");
    assert!(matches!(s1, State::Returned(v) if v == json!(999)));

    let s2 = rt2
        .append_segment(
            r#"
            return {
                protoLeaked: ("__leaked_test_prop" in {}),
                globalLeaked: ("__leaked_global" in globalThis),
            };
            "#,
            libraries::builtin(),
            true,
        )
        .expect("rt2 segment");
    assert!(matches!(
        s2,
        State::Returned(v) if v == json!({ "protoLeaked": false, "globalLeaked": false })
    ));
}

#[test]
fn vm_memory_limit_exceeded_is_classified_as_uncatchable_resource_error() {
    assert!(crate::runtime::is_resource_error(&json!({
        "name": "RangeError",
        "code": "VM_MEMORY_LIMIT_EXCEEDED",
        "message": "JS VM heap exceeded memory limit"
    })));
}

#[test]
fn large_object_lazy_hash_index_handles_insert_overwrite_delete_and_snapshot() {
    let val = eval_ts(
        r#"
        const dict: Record<string, number> = {};
        for (let i = 0; i < 400; i++) {
            dict["k_" + i] = i;
        }
        // Overwrite existing keys while indexed
        for (let i = 0; i < 400; i += 2) {
            dict["k_" + i] = i * 10;
        }
        // Delete some keys (invalidates index cleanly) and add new ones
        delete dict["k_10"];
        delete dict["k_399"];
        dict["k_new"] = 777;
        dict["k_10"] = 1000;
        return {
            k0: dict["k_0"],
            k1: dict["k_1"],
            k10: dict["k_10"],
            k200: dict["k_200"],
            has399: ("k_399" in dict),
            kNew: dict["k_new"],
            totalKeys: Object.keys(dict).length,
        };
        "#,
    );
    assert_eq!(
        val,
        json!({
            "k0": 0,
            "k1": 1,
            "k10": 1000,
            "k200": 2000,
            "has399": false,
            "kNew": 777,
            "totalKeys": 400
        })
    );
}

#[test]
fn compile_lru_cache_hits_on_repeated_identical_sources() {
    let src = r#"
        const tag = "compile_lru_cache_unique_probe_v1";
        function sq(n: number): number { return n * n; }
        return { tag, value: sq(13) };
    "#;
    let libs = libraries::builtin();
    let (hits_before, _) = compile_cache_stats();
    let p1 = compile_with_libraries(src, libs.clone()).expect("first compile");
    let p2 = compile_with_libraries(src, libs).expect("second compile");
    let (hits_after, _) = compile_cache_stats();
    assert!(
        hits_after > hits_before,
        "expected compile cache hit to increase (before={hits_before}, after={hits_after})"
    );
    assert_eq!(p1.functions.len(), p2.functions.len());
    let mut rt = Runtime::new(p2, ENTRY, Vec::new()).expect("runtime");
    assert!(matches!(
        rt.next(),
        State::Returned(v) if v == json!({"tag": "compile_lru_cache_unique_probe_v1", "value": 169})
    ));
}

#[test]
fn per_instance_memory_and_buffer_limits_are_enforced_and_uncatchable() {
    // 1. Tight per-instance heap limit cannot be bypassed or swallowed by JS try/catch.
    let program = compile_with_libraries(
        r#"
        try {
            const chunks: string[] = [];
            const block = "x".repeat(64 * 1024);
            for (let i = 0; i < 64; i++) {
                chunks.push(block + i);
            }
            return chunks.length;
        } catch (e) {
            return "SWALLOWED";
        }
        "#,
        libraries::builtin(),
    )
    .expect("compile OOM probe");

    let mut rt = Runtime::new(program, ENTRY, Vec::new()).expect("new runtime");
    rt.set_memory_limits(512 * 1024, 50_000);
    rt.set_buffer_limit(16 * 1024);

    // Limits survive snapshot round-trip.
    let restored_json = serde_json::to_string(&rt).expect("serialize");
    let mut restored: Runtime = serde_json::from_str(&restored_json).expect("deserialize");
    assert_eq!(restored.memory_limits(), (512 * 1024, 50_000, 16 * 1024));

    // Buffer limit enforcement
    let buf_err = restored
        .mount_buffers(BTreeMap::from([("big".into(), "a".repeat(32 * 1024))]))
        .unwrap_err()
        .to_string();
    assert!(
        buf_err.contains("VM_BUFFER_LIMIT_EXCEEDED"),
        "expected VM_BUFFER_LIMIT_EXCEEDED, got: {buf_err}"
    );

    // Heap limit enforcement — must NOT return "SWALLOWED"!
    match restored.next() {
        State::Failed(err) => {
            assert_eq!(err["code"], json!("VM_MEMORY_LIMIT_EXCEEDED"), "got: {err}");
            assert!(crate::runtime::is_resource_error(&err));
        }
        other => panic!("expected State::Failed(VM_MEMORY_LIMIT_EXCEEDED), got: {other:?}"),
    }
}
