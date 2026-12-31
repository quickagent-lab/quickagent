// Copyright (c) 2026 hahaliangchen (QuickAgent)
// SPDX-License-Identifier: Apache-2.0
// Original repository: https://github.com/quickagent-lab/quickagent

//! Serializable identity-bearing values and lexical environments for the
//! JavaScript-subset interpreter. Closures are not yet connected to execution.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::OnceLock;
#[path="js_prototypes.rs"]
mod prototypes;
#[path="js_descriptors.rs"]
mod descriptors;
use descriptors::PropertyMeta;
#[path="js_symbols.rs"]
mod symbols;
#[path="js_classes.rs"]
mod class_support;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub(super) struct HeapId(u64);

impl HeapId {
    pub(super) fn raw(self) -> u64 {
        self.0
    }
    pub(super) fn from_raw(raw: u64) -> Self {
        Self(raw)
    }
}

/// IEEE-754 bits are stored directly so non-finite values and signed zero
/// survive snapshots independently of JSON's number representation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct JsNumber(u64);

impl JsNumber {
    pub(super) fn new(value: f64) -> Self {
        Self(value.to_bits())
    }
    pub(super) fn get(self) -> f64 {
        f64::from_bits(self.0)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) enum VmValue {
    Undefined,
    Symbol(u64),
    Null,
    Boolean(bool),
    Number(JsNumber),
    String(String),
    /// Only ill-formed UTF-16 strings use this variant. Do not replace their
    /// surrogate code units with U+FFFD while evaluating JavaScript.
    Utf16(Vec<u16>),
    Reference(HeapId),
    Promise(super::promise::PromiseId),
}

/// Node growth that always fits before a collection, so a small live heap
/// is not re-marked every few allocations.
const GC_MIN_NODE_GROWTH: usize = 4096;
/// Payload allocated between collections when node growth alone would miss it.
const GC_MIN_PRESSURE: usize = 32 * 1024 * 1024;
const GC_PRESSURE_PER_LIVE_NODE: usize = 64;
/// Plain JS objects with more than this many own properties lazily build an
/// O(1) `HashMap<String, usize>` lookup index (never serialized, zero cost for small objects).
const OBJECT_INDEX_THRESHOLD: usize = 32;
/// Hard JS VM heap safety guardrails (checked between instructions after GC,
/// with a 2x hard ceiling inside `allocate`/`append`/`set_property` so a
/// single runaway allocation can never exhaust host RAM).
pub(super) const MAX_HEAP_NODES: usize = 2_000_000;
pub(super) const MAX_HEAP_PAYLOAD_BYTES: usize = 256 * 1024 * 1024;
#[cfg(test)]
const HARD_ALLOC_BYTE_CEILING: usize = MAX_HEAP_PAYLOAD_BYTES * 2;

/// `VM_GC_STRESS=1 cargo test agent_program` collects on every heartbeat, so
/// a heap side table or runtime field missing from the roots fails quickly.
#[cfg(test)]
pub(super) fn gc_stress() -> bool {
    static STRESS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *STRESS.get_or_init(|| std::env::var_os("VM_GC_STRESS").is_some())
}

pub(super) fn value_bytes(value: &VmValue) -> usize {
    match value {
        VmValue::String(text) => text.len(),
        VmValue::Utf16(units) => units.len() * 2,
        _ => 0,
    }
}
fn items_bytes(items: &[VmValue]) -> usize {
    items.len() * std::mem::size_of::<VmValue>() + items.iter().map(value_bytes).sum::<usize>()
}
fn kv_bytes(properties: &[(String, VmValue)]) -> usize {
    properties
        .iter()
        .map(|(k, v)| k.len() + std::mem::size_of::<(String, VmValue)>() + value_bytes(v))
        .sum()
}
fn node_bytes(node: &HeapNode) -> usize {
    match node {
        HeapNode::Array(values) => items_bytes(values),
        HeapNode::Object(properties) => kv_bytes(properties),
        HeapNode::Environment { env, .. } => env.byte_size(),
        HeapNode::Collection(c) => {
            c.entries.len() * std::mem::size_of::<Option<(VmValue, VmValue)>>()
                + c.entries
                    .iter()
                    .flatten()
                    .map(|(k, v)| value_bytes(k) + value_bytes(v))
                    .sum::<usize>()
        }
        HeapNode::BoundFunction { args, name, .. } => name.len() + items_bytes(args),
        _ => 0,
    }
}

/// Compact cache-friendly indexed slot table for lexical environments.
/// Small scopes (2–24 bindings) scan linearly in L1 cache with zero BTreeMap overhead;
/// larger scopes lazily build a HashMap index for O(1) lookups. TDZ flags for the first
/// 64 slots live in a zero-allocation `u64` bitmask.
#[derive(Clone, Debug, Default)]
pub(super) struct EnvBindings {
    slots: Vec<(String, VmValue)>,
    index: Option<HashMap<String, usize>>,
    tdz_mask: u64,
    tdz_extra: Option<BTreeSet<String>>,
}

impl PartialEq for EnvBindings {
    fn eq(&self, other: &Self) -> bool {
        if self.slots.len() != other.slots.len() {
            return false;
        }
        for (i, (k, v)) in self.slots.iter().enumerate() {
            let Some(j) = other.find_slot(k) else {
                return false;
            };
            if other.slots[j].1 != *v || self.is_uninitialized_at(i, k) != other.is_uninitialized_at(j, k) {
                return false;
            }
        }
        true
    }
}

impl EnvBindings {
    const INDEX_THRESHOLD: usize = 24;

    pub(super) fn from_slots(
        mut slots: Vec<(String, VmValue)>,
        uninitialized: &[String],
    ) -> Self {
        let mut env = Self {
            slots: Vec::new(),
            index: None,
            tdz_mask: 0,
            tdz_extra: None,
        };
        if slots.len() <= Self::INDEX_THRESHOLD && uninitialized.is_empty() {
            env.slots = slots;
            return env;
        }
        env.slots = Vec::with_capacity(slots.len() + uninitialized.len());
        for (k, v) in slots.drain(..) {
            env.insert(k, v);
        }
        for name in uninitialized {
            let idx = if let Some(idx) = env.find_slot(name) {
                idx
            } else {
                let idx = env.slots.len();
                if let Some(map) = env.index.as_mut() {
                    map.insert(name.clone(), idx);
                }
                env.slots.push((name.clone(), VmValue::Undefined));
                env.maybe_build_index();
                idx
            };
            env.mark_uninitialized(idx, name);
        }
        env
    }

    pub(super) fn from_map(
        bindings: BTreeMap<String, VmValue>,
        uninitialized: BTreeSet<String>,
    ) -> Self {
        let mut slots = Vec::with_capacity(bindings.len() + uninitialized.len());
        for (k, v) in bindings {
            slots.push((k, v));
        }
        let mut env = Self {
            slots,
            index: None,
            tdz_mask: 0,
            tdz_extra: None,
        };
        env.maybe_build_index();
        for name in uninitialized {
            let idx = if let Some(idx) = env.find_slot(&name) {
                idx
            } else {
                let idx = env.slots.len();
                if let Some(map) = env.index.as_mut() {
                    map.insert(name.clone(), idx);
                }
                env.slots.push((name.clone(), VmValue::Undefined));
                env.maybe_build_index();
                idx
            };
            env.mark_uninitialized(idx, &name);
        }
        env
    }

    #[inline]
    fn maybe_build_index(&mut self) {
        if self.index.is_none() && self.slots.len() > Self::INDEX_THRESHOLD {
            let mut map = HashMap::with_capacity(self.slots.len());
            for (i, (k, _)) in self.slots.iter().enumerate() {
                map.insert(k.clone(), i);
            }
            self.index = Some(map);
        }
    }

    #[inline]
    fn mark_uninitialized(&mut self, idx: usize, name: &str) {
        if idx < 64 {
            self.tdz_mask |= 1u64 << idx;
        } else {
            self.tdz_extra
                .get_or_insert_with(BTreeSet::new)
                .insert(name.to_owned());
        }
    }

    #[inline]
    pub(super) fn clear_uninitialized(&mut self, idx: usize, name: &str) {
        if idx < 64 {
            self.tdz_mask &= !(1u64 << idx);
        } else if let Some(extra) = self.tdz_extra.as_mut() {
            extra.remove(name);
        }
    }

    #[inline]
    pub(super) fn is_uninitialized_at(&self, idx: usize, name: &str) -> bool {
        if idx < 64 {
            (self.tdz_mask & (1u64 << idx)) != 0
        } else {
            self.tdz_extra
                .as_ref()
                .is_some_and(|extra| extra.contains(name))
        }
    }

    #[inline]
    pub(super) fn find_slot(&self, name: &str) -> Option<usize> {
        if let Some(map) = &self.index {
            map.get(name).copied()
        } else {
            self.slots.iter().position(|(k, _)| k == name)
        }
    }

    #[inline]
    pub(super) fn len(&self) -> usize {
        self.slots.len()
    }

    #[inline]
    pub(super) fn iter(&self) -> std::slice::Iter<'_, (String, VmValue)> {
        self.slots.iter()
    }

    #[inline]
    pub(super) fn slot_value(&self, idx: usize) -> &VmValue {
        &self.slots[idx].1
    }

    #[inline]
    pub(super) fn set_slot_value(&mut self, idx: usize, value: VmValue) {
        self.slots[idx].1 = value;
    }

    pub(super) fn ensure_slot(&mut self, name: &str, default_val: VmValue) -> usize {
        if let Some(idx) = self.find_slot(name) {
            idx
        } else {
            let idx = self.slots.len();
            if let Some(map) = self.index.as_mut() {
                map.insert(name.to_owned(), idx);
            }
            self.slots.push((name.to_owned(), default_val));
            self.maybe_build_index();
            idx
        }
    }

    pub(super) fn remove_by_name(&mut self, name: &str) {
        let Some(idx) = self.find_slot(name) else {
            return;
        };
        self.clear_uninitialized(idx, name);
        let old_tdz_names: Vec<String> = self
            .slots
            .iter()
            .enumerate()
            .filter(|(i, (k, _))| *i != idx && self.is_uninitialized_at(*i, k))
            .map(|(_, (k, _))| k.clone())
            .collect();
        self.slots.remove(idx);
        self.tdz_mask = 0;
        self.tdz_extra = None;
        self.index = None;
        self.maybe_build_index();
        for k in old_tdz_names {
            if let Some(new_idx) = self.find_slot(&k) {
                self.mark_uninitialized(new_idx, &k);
            }
        }
    }

    pub(super) fn insert(&mut self, name: String, value: VmValue) {
        if let Some(idx) = self.find_slot(&name) {
            self.slots[idx].1 = value;
        } else {
            let idx = self.slots.len();
            if let Some(map) = self.index.as_mut() {
                map.insert(name.clone(), idx);
            }
            self.slots.push((name, value));
            self.maybe_build_index();
        }
    }

    pub(super) fn byte_size(&self) -> usize {
        self.slots
            .iter()
            .map(|(k, v)| k.len() + std::mem::size_of::<(String, VmValue)>() + value_bytes(v))
            .sum()
    }
}

#[derive(Serialize, Deserialize)]
struct EnvBindingsWire {
    bindings: BTreeMap<String, VmValue>,
    #[serde(default)]
    uninitialized: BTreeSet<String>,
}

impl Serialize for EnvBindings {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let mut bindings = BTreeMap::new();
        let mut uninitialized = BTreeSet::new();
        for (idx, (k, v)) in self.slots.iter().enumerate() {
            bindings.insert(k.clone(), v.clone());
            if self.is_uninitialized_at(idx, k) {
                uninitialized.insert(k.clone());
            }
        }
        EnvBindingsWire {
            bindings,
            uninitialized,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for EnvBindings {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let wire = EnvBindingsWire::deserialize(deserializer)?;
        Ok(Self::from_map(wire.bindings, wire.uninitialized))
    }
}

/// Direct-indexed O(1) heap node slab (`slots[id.0]`), falling back to a `BTreeMap`
/// only for sparse restored snapshots with IDs >= `MAX_DIRECT_SLOTS`.
/// Preserves 100% JSON wire compatibility with `BTreeMap<HeapId, HeapNode>`.
#[derive(Clone, Debug, Default)]
pub(super) struct HeapNodes {
    slots: Vec<Option<HeapNode>>,
    len: usize,
    overflow: BTreeMap<HeapId, HeapNode>,
}

impl HeapNodes {
    const MAX_DIRECT_SLOTS: usize = 1_048_576;

    #[inline]
    pub(super) fn len(&self) -> usize {
        self.len
    }

    #[inline]
    pub(super) fn get(&self, id: &HeapId) -> Option<&HeapNode> {
        let raw = id.0 as usize;
        if raw < self.slots.len() {
            self.slots[raw].as_ref()
        } else if raw < Self::MAX_DIRECT_SLOTS {
            None
        } else {
            self.overflow.get(id)
        }
    }

    #[inline]
    pub(super) fn get_mut(&mut self, id: &HeapId) -> Option<&mut HeapNode> {
        let raw = id.0 as usize;
        if raw < self.slots.len() {
            self.slots[raw].as_mut()
        } else if raw < Self::MAX_DIRECT_SLOTS {
            None
        } else {
            self.overflow.get_mut(id)
        }
    }

    #[inline]
    pub(super) fn insert(&mut self, id: HeapId, node: HeapNode) {
        let raw = id.0 as usize;
        if raw < Self::MAX_DIRECT_SLOTS {
            if raw >= self.slots.len() {
                self.slots.resize_with(raw + 1, || None);
            }
            if self.slots[raw].replace(node).is_none() {
                self.len += 1;
            }
        } else if self.overflow.insert(id, node).is_none() {
            self.len += 1;
        }
    }

    pub(super) fn retain<F>(&mut self, mut keep: F)
    where
        F: FnMut(&HeapId, &mut HeapNode) -> bool,
    {
        for (idx, slot) in self.slots.iter_mut().enumerate() {
            if let Some(node) = slot {
                let id = HeapId(idx as u64);
                if !keep(&id, node) {
                    *slot = None;
                    self.len = self.len.saturating_sub(1);
                }
            }
        }
        if !self.overflow.is_empty() {
            let before = self.overflow.len();
            self.overflow.retain(|id, node| keep(id, node));
            self.len = self.len.saturating_sub(before - self.overflow.len());
        }
    }

    pub(super) fn values(&self) -> impl Iterator<Item = &HeapNode> {
        self.slots
            .iter()
            .filter_map(Option::as_ref)
            .chain(self.overflow.values())
    }

    pub(super) fn values_mut(&mut self) -> impl Iterator<Item = &mut HeapNode> {
        self.slots
            .iter_mut()
            .filter_map(Option::as_mut)
            .chain(self.overflow.values_mut())
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (HeapId, &HeapNode)> {
        self.slots
            .iter()
            .enumerate()
            .filter_map(|(idx, slot)| slot.as_ref().map(|n| (HeapId(idx as u64), n)))
            .chain(self.overflow.iter().map(|(&id, n)| (id, n)))
    }

    pub(super) fn keys(&self) -> Vec<HeapId> {
        let mut out = Vec::with_capacity(self.len);
        for (idx, slot) in self.slots.iter().enumerate() {
            if slot.is_some() {
                out.push(HeapId(idx as u64));
            }
        }
        out.extend(self.overflow.keys().copied());
        out
    }
}

impl Serialize for HeapNodes {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(self.len))?;
        for (idx, slot) in self.slots.iter().enumerate() {
            if let Some(node) = slot {
                map.serialize_entry(&HeapId(idx as u64), node)?;
            }
        }
        for (id, node) in &self.overflow {
            map.serialize_entry(id, node)?;
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for HeapNodes {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let raw = BTreeMap::<HeapId, HeapNode>::deserialize(deserializer)?;
        let mut out = Self::default();
        if let Some((max_id, _)) = raw.last_key_value()
            && (max_id.0 as usize) < Self::MAX_DIRECT_SLOTS
        {
            out.slots.reserve((max_id.0 as usize) + 1);
        }
        for (id, node) in raw {
            out.insert(id, node);
        }
        Ok(out)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) enum HeapNode {
    Object(#[serde(deserialize_with = "deserialize_properties")] Vec<(String, VmValue)>),
    Array(Vec<VmValue>),
    Collection(super::js_collections::Collection),
    Iterator(super::js_collections::IteratorState),
    Environment {
        parent: Option<HeapId>,
        #[serde(flatten)]
        env: EnvBindings,
    },
    Closure {
        function: String,
        environment: HeapId,
    },
    BoundFunction { target: VmValue, receiver: VmValue, args: Vec<VmValue>, name: String, length: usize },
    /// Promise identity and reactions reside on the serialized heap.
    Promise {
        outcome: Option<super::promise::Outcome>,
        reactions: Vec<super::promise::ContinuationId>,
        handled: bool,
    },
    /// The shared already-resolved flag for a constructor's resolve/reject pair.
    PromiseCapability { promise: HeapId, resolved: bool },
    PromiseResolver { capability: HeapId, reject: bool },
    /// A built-in function or tool used as a value.
    Native(String),
}

fn deserialize_properties<'de, D>(
    deserializer: D,
) -> std::result::Result<Vec<(String, VmValue)>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Properties {
        Ordered(Vec<(String, VmValue)>),
        Legacy(BTreeMap<String, VmValue>),
    }
    Ok(match Properties::deserialize(deserializer)? {
        Properties::Ordered(values) => values,
        Properties::Legacy(values) => values.into_iter().collect(),
    })
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) enum PrivateElement {
    Field(VmValue),
    Method(VmValue),
    Accessor { get: VmValue, set: VmValue },
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct Heap {
    #[serde(default)]
    private_symbols: BTreeSet<u64>,
    #[serde(default)]
    private_elements: BTreeMap<HeapId, BTreeMap<String, PrivateElement>>,
    #[serde(default)]
    class_initializers: BTreeMap<HeapId, VmValue>,
    #[serde(default)]
    class_constructors: BTreeMap<HeapId,bool>,
    #[serde(default)]
    readonly_bindings: BTreeMap<HeapId,BTreeSet<String>>,
    #[serde(default)]
    method_homes: BTreeMap<HeapId,HeapId>,
    next_id: u64,
    nodes: HeapNodes,
    /// Collection schedule. Derived after the first collection, so it is
    /// never persisted and a restored heap simply collects once.
    #[serde(skip)]
    gc_live_nodes: usize,
    #[serde(skip)]
    gc_next_nodes: usize,
    #[serde(skip)]
    gc_pressure: usize,
    #[serde(skip)]
    gc_pressure_limit: usize,
    #[serde(skip)]
    live_payload_bytes: usize,
    /// Lazy O(1) key->slot index for large `HeapNode::Object` (> 32 properties).
    #[serde(skip)]
    object_indices: HashMap<HeapId, HashMap<String, usize>>,
    /// Optional per-instance heap limits (defaults to `MAX_HEAP_NODES` / `MAX_HEAP_PAYLOAD_BYTES`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    max_nodes: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    max_payload_bytes: Option<usize>,
    #[cfg(test)]
    #[serde(skip)]
    pub(super) gc_collections: usize,
    #[serde(default)]
    array_holes: BTreeMap<HeapId, BTreeSet<usize>>,
    /// Objects created by a built-in constructor such as Error keep their
    /// class here, outside their enumerable properties.
    #[serde(default)]
    classes: BTreeMap<HeapId, String>,
    /// One node per built-in function value, so `String === String`.
    #[serde(default)]
    natives: BTreeMap<String, HeapId>,
    #[serde(default)]
    // Also stores collection/iterator own properties; preserve the serialized
    // field name for existing array snapshots.
    array_properties: BTreeMap<HeapId, Vec<(String, VmValue)>>,
    #[serde(default)]
    frozen: BTreeSet<HeapId>,
    /// Date's internal time value is not an enumerable JavaScript property.
    #[serde(default)]
    dates: BTreeMap<HeapId, JsNumber>,
    #[serde(default)]
    function_lengths: BTreeMap<String, usize>,
    #[serde(default)]
    generator_functions: BTreeSet<String>,
    #[serde(default)]
    async_generator_functions: BTreeSet<String>,
    /// Internal slots, not enumerable properties or JSON tool data.
    #[serde(default)]
    pub(super) generators: BTreeMap<HeapId, super::runtime::Generator>,
    #[serde(default)]
    prototypes: BTreeMap<HeapId, Option<HeapId>>,
    #[serde(default)]
    intrinsics: BTreeMap<String, HeapId>,
    #[serde(default)]
    non_enumerable: BTreeMap<HeapId, BTreeSet<String>>,
    #[serde(default)]
    builtin_getters: BTreeMap<HeapId, BTreeMap<String,String>>,
    #[serde(default)]
    boxed: BTreeMap<HeapId, VmValue>,
    #[serde(default)]
    constructable: BTreeSet<String>,
    #[serde(default)]
    realm_ready: bool,
    #[serde(default)]
    descriptors: BTreeMap<HeapId,BTreeMap<String,PropertyMeta>>,
    #[serde(default)]
    deleted_properties: BTreeMap<HeapId,BTreeSet<String>>,
    #[serde(default)]
    non_extensible: BTreeSet<HeapId>,
    #[serde(default)]
    next_symbol:u64,
    #[serde(default)]
    symbols:BTreeMap<u64,Option<VmValue>>,
    #[serde(default)]
    symbol_registry:Vec<(Vec<u16>,u64)>,
    #[serde(default)]
    well_known_symbols:BTreeMap<String,u64>,
}

// The existing interpreter will be migrated to these values incrementally.
#[allow(dead_code)]
impl Heap {
    /// Clone a process-cached pre-initialized Heap containing all JS built-ins,
    /// intrinsic prototypes, well-known symbols, and seeded GC thresholds.
    /// Avoids rebuilding ~100+ intrinsic heap nodes & descriptors on every `Runtime::new`.
    pub(super) fn base_initialized() -> Result<Self> {
        static BASE: OnceLock<Heap> = OnceLock::new();
        if let Some(cached) = BASE.get() {
            return Ok(cached.clone());
        }
        let mut heap = Heap::default();
        super::js_functions::install(&mut heap)?;
        heap.initialize_intrinsics()?;
        let live_nodes = heap.nodes.len();
        heap.live_payload_bytes = heap.compute_payload_bytes();
        heap.gc_live_nodes = live_nodes;
        heap.gc_next_nodes = live_nodes + live_nodes.max(GC_MIN_NODE_GROWTH);
        heap.gc_pressure = 0;
        heap.gc_pressure_limit =
            GC_MIN_PRESSURE.max(live_nodes.saturating_mul(GC_PRESSURE_PER_LIVE_NODE));
        let _ = BASE.set(heap.clone());
        Ok(heap)
    }

    fn compute_payload_bytes(&self) -> usize {
        let node_total: usize = self.nodes.values().map(node_bytes).sum();
        let extra_props: usize = self.array_properties.values().map(|p| kv_bytes(p)).sum();
        node_total.saturating_add(extra_props)
    }

    pub(super) fn effective_max_nodes(&self) -> usize {
        self.max_nodes.unwrap_or(MAX_HEAP_NODES)
    }

    pub(super) fn effective_max_payload_bytes(&self) -> usize {
        self.max_payload_bytes.unwrap_or(MAX_HEAP_PAYLOAD_BYTES)
    }

    fn hard_node_ceiling(&self) -> usize {
        self.effective_max_nodes().saturating_mul(2)
    }

    fn hard_byte_ceiling(&self) -> usize {
        self.effective_max_payload_bytes().saturating_mul(2)
    }

    fn target_gc_pressure_limit(&self, live_nodes: usize) -> usize {
        let base = GC_MIN_PRESSURE.max(live_nodes.saturating_mul(GC_PRESSURE_PER_LIVE_NODE));
        let budget_cap = (self.effective_max_payload_bytes() / 4).max(64 * 1024);
        base.min(budget_cap)
    }

    fn target_gc_next_nodes(&self, live_nodes: usize) -> usize {
        let growth = live_nodes.max(GC_MIN_NODE_GROWTH);
        let budget_cap = (self.effective_max_nodes() / 4).max(512);
        live_nodes.saturating_add(growth.min(budget_cap))
    }

    /// Configure per-instance soft/hard memory limits for embedding in lightweight clients
    /// or multi-tenant hosts. Also tightens GC thresholds so collection fires well before OOM.
    pub(super) fn set_memory_limits(&mut self, max_payload_bytes: usize, max_nodes: usize) {
        self.max_payload_bytes = Some(max_payload_bytes.max(64 * 1024));
        self.max_nodes = Some(max_nodes.max(1024));
        let live_nodes = self.gc_live_nodes.max(self.nodes.len());
        self.gc_pressure_limit = self.target_gc_pressure_limit(live_nodes);
        self.gc_next_nodes = self.target_gc_next_nodes(live_nodes);
    }

    fn build_object_index(properties: &[(String, VmValue)]) -> HashMap<String, usize> {
        let mut index = HashMap::with_capacity(properties.len());
        for (slot, (key, _)) in properties.iter().enumerate() {
            index.insert(key.clone(), slot);
        }
        index
    }

    fn object_property_value<'a>(
        &self,
        id: HeapId,
        properties: &'a [(String, VmValue)],
        key: &str,
    ) -> Option<&'a VmValue> {
        if let Some(index) = self.object_indices.get(&id) {
            return index
                .get(key)
                .and_then(|&slot| properties.get(slot))
                .map(|(_, value)| value);
        }
        properties
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value)
    }

    /// Charge bytes for an in-place container growth (e.g., `Map.set` / `Set.add`)
    /// against both GC pressure and the hard RAM safety ceiling.
    pub(super) fn charge_allocation_bytes(&mut self, added_bytes: usize, what: &str) -> Result<()> {
        let ceiling = self.hard_byte_ceiling();
        ensure!(
            self.estimated_bytes().saturating_add(added_bytes) <= ceiling,
            "VM_MEMORY_LIMIT_EXCEEDED: {what} exceeded JS VM hard memory ceiling ({:.1} MiB)",
            ceiling as f64 / (1024.0 * 1024.0),
        );
        self.add_pressure(added_bytes);
        Ok(())
    }
    /// The conformance helper is a test facility, not a new language type.
    #[cfg(test)]
    pub(crate) fn install_test_error(&mut self)->Result<()> {
        let ctor=self.native("test262.error")?;
        let proto=self.allocate(HeapNode::Object(vec![]))?;
        self.define_builtin(ctor,"prototype",VmValue::Reference(proto))?;
        self.define_builtin(proto,"constructor",VmValue::Reference(ctor))?;
        self.intrinsics.insert("Test262Error.prototype".into(),proto);
        Ok(())
    }
    pub(super) fn register_function_length(&mut self, id: &str, length: usize) {self.function_lengths.insert(id.into(),length);}
    pub(super) fn function_length(&self, id: &str) -> usize {
        self.function_lengths.get(id).copied().unwrap_or_else(||super::js_functions::native_length(id))
    }
    pub(super) fn native_reference(&self,name:&str)->Option<VmValue> {
        self.natives.get(name).copied().map(VmValue::Reference)
    }
    pub(super) fn ensure_json_cloneable(&self,value:&VmValue,seen:&mut BTreeSet<HeapId>)->Result<()> {
        let mut pending=if let VmValue::Reference(id)=value{vec![*id]}else{vec![]};
        while let Some(id)=pending.pop() {
            if !seen.insert(id){continue;}
            ensure!(!self.generators.contains_key(&id), "TypeError: structuredClone cannot clone a generator; Runtime snapshots preserve its continuation");
            let mut visit=|value:&VmValue|if let VmValue::Reference(id)=value{pending.push(*id);};
            match self.get(id)? {
                HeapNode::Collection(_) | HeapNode::Iterator(_)=>bail!("TypeError: structuredClone currently supports JSON values only; collection and iterator cloning is not implemented. Runtime snapshots preserve them in full."),
                HeapNode::Array(values)=>for value in values {visit(value);},
                HeapNode::Object(properties)=>for (_,value) in properties {visit(value);},
                _=>{},
            }
        }
        Ok(())
    }
    #[cfg(test)]
    pub(super) fn test_native(&self,name:&str)->Option<VmValue> {
        self.natives.get(name).map(|id|VmValue::Reference(*id))
    }
    /// Import a host JSON value into identity-bearing VM values. Each object
    /// or array becomes its own heap node; JSON itself cannot express aliases.
    pub(super) fn from_json(&mut self, input: &Value) -> Result<VmValue> {
        let first_new_id = self.next_id;
        let result = self.import_json(input, 0);
        if result.is_err() {
            self.nodes.retain(|id, _| id.0 < first_new_id);
            self.next_id = first_new_id;
        } else if let Ok(VmValue::Reference(root_id)) = result {
            self.attach_blueprint_registry(root_id);
        }
        result
    }

    /// Tag imported `__blueprint_graph` handles with a non-cyclic numeric pointer to
    /// their `class_map` heap ID so live class method chaining resolves targets in O(1).
    fn attach_blueprint_registry(&mut self, root_id: HeapId) {
        let (is_graph, class_map_id, child_nodes) = match self.nodes.get(&root_id) {
            Some(HeapNode::Object(props)) => {
                let is_graph = props
                    .iter()
                    .any(|(k, v)| k == "__blueprint_graph" && *v == VmValue::Boolean(true));
                let class_map_id = props.iter().find_map(|(k, v)| match (k.as_str(), v) {
                    ("class_map", VmValue::Reference(id)) => Some(*id),
                    _ => None,
                });
                let children: Vec<HeapId> = props
                    .iter()
                    .filter_map(|(_, v)| match v {
                        VmValue::Reference(id) => Some(*id),
                        _ => None,
                    })
                    .collect();
                (is_graph, class_map_id, children)
            }
            _ => return,
        };
        if !is_graph {
            return;
        }
        let Some(classes_id) = class_map_id else {
            return;
        };
        let mut node_ids = child_nodes;
        if let Some(HeapNode::Object(map_props)) = self.nodes.get(&classes_id) {
            for (_, v) in map_props {
                if let VmValue::Reference(id) = v {
                    node_ids.push(*id);
                }
            }
        }
        let tag_val = VmValue::Number(JsNumber::new(classes_id.raw() as f64));
        for target_id in node_ids {
            if let Some(HeapNode::Object(props)) = self.nodes.get_mut(&target_id)
                && props
                    .iter()
                    .any(|(k, v)| k == "__blueprint_node" && *v == VmValue::Boolean(true))
                && !props.iter().any(|(k, _)| k == "__bp_classes_id")
            {
                props.push(("__bp_classes_id".to_owned(), tag_val.clone()));
                self.object_indices.remove(&target_id);
            }
        }
    }

    fn import_json(&mut self, input: &Value, depth: usize) -> Result<VmValue> {
        if depth > 128 {
            bail!("JSON value exceeds maximum nesting depth");
        }
        Ok(match input {
            Value::Null => VmValue::Null,
            Value::Bool(value) => VmValue::Boolean(*value),
            Value::Number(value) => VmValue::Number(JsNumber::new(
                value.as_f64().context("invalid JSON number")?,
            )),
            Value::String(value) => VmValue::String(value.clone()),
            Value::Array(values) => {
                let values = values
                    .iter()
                    .map(|v| self.import_json(v, depth + 1))
                    .collect::<Result<Vec<_>>>()?;
                VmValue::Reference(self.allocate(HeapNode::Array(values))?)
            }
            Value::Object(values) => {
                let mut properties = Vec::new();
                for (key, value) in values {
                    properties.push((Self::string_key(key), self.import_json(value, depth + 1)?));
                }
                VmValue::Reference(self.allocate(HeapNode::Object(properties))?)
            }
        })
    }

    /// Tool arguments and results use JSON. Inside objects and arrays this
    /// follows JSON.stringify: undefined and functions are omitted from
    /// objects and become null in arrays. A cycle, a non-finite number or a
    /// top-level value without a JSON form is an error.
    pub(super) fn to_json(&self, value: &VmValue) -> Result<Value> {
        self.export_json(value, &mut BTreeSet::new(), 0)
    }

    /// Values that JSON.stringify leaves out of objects and writes as null in
    /// arrays: undefined and functions.
    pub(super) fn json_absent(&self, value: &VmValue) -> bool {
        match value {
            VmValue::Undefined | VmValue::Symbol(_) => true,
            VmValue::Reference(id) => matches!(
                self.nodes.get(id),
                Some(HeapNode::Closure { .. } | HeapNode::BoundFunction { .. } | HeapNode::Native(_) | HeapNode::PromiseResolver { .. })
            ),
            _ => false,
        }
    }

    /// The function value of a built-in or tool, the same node for every use.
    pub(super) fn native(&mut self, name: &str) -> Result<HeapId> {
        if let Some(id) = self.natives.get(name) {
            return Ok(*id);
        }
        let id = self.allocate(HeapNode::Native(name.to_owned()))?;
        self.natives.insert(name.to_owned(), id);
        Ok(id)
    }

    /// Add an initialized binding to one environment, such as a hoisted function.
    pub(super) fn define_binding(&mut self, environment: HeapId, name: &str, value: VmValue) -> Result<()> {
        self.add_pressure(value_bytes(&value));
        let env = self.environment_mut(environment)?;
        let idx = env.ensure_slot(name, VmValue::Undefined);
        env.clear_uninitialized(idx, name);
        env.set_slot_value(idx, value);
        Ok(())
    }

    /// Register a lexical name before executing an appended REPL segment.
    /// Existing names are deliberately reused.  The parser still rejects a
    /// duplicate declaration inside one segment, while a later segment gets
    /// the V8-console behaviour of updating the live binding.
    pub(super) fn declare_segment_binding(
        &mut self,
        environment: HeapId,
        name: &str,
        uninitialized: bool,
    ) -> Result<Option<(VmValue, bool)>> {
        let was_readonly = self
            .readonly_bindings
            .get_mut(&environment)
            .is_some_and(|set| set.remove(name));
        let env = self.environment_mut(environment)?;
        let previous = env.find_slot(name).and_then(|idx| {
            (!env.is_uninitialized_at(idx, name))
                .then(|| (env.slot_value(idx).clone(), was_readonly))
        });
        let idx = env.ensure_slot(name, VmValue::Undefined);
        if uninitialized {
            env.mark_uninitialized(idx, name);
        } else {
            env.clear_uninitialized(idx, name);
        }
        Ok(previous)
    }

    /// Remove or restore a binding that remained in its temporal dead zone
    /// after a segment failed.  Previously initialized bindings from earlier
    /// segments are restored intact rather than erased.
    pub(super) fn rollback_segment_binding(
        &mut self,
        environment: HeapId,
        name: &str,
        previous: Option<(VmValue, bool)>,
    ) -> Result<()> {
        let removed_tdz = {
            let env = self.environment_mut(environment)?;
            if let Some(idx) = env.find_slot(name)
                && env.is_uninitialized_at(idx, name)
            {
                env.clear_uninitialized(idx, name);
                match &previous {
                    Some((prev_value, _)) => {
                        env.set_slot_value(idx, prev_value.clone());
                    }
                    None => {
                        env.remove_by_name(name);
                    }
                }
                true
            } else {
                false
            }
        };
        if removed_tdz && let Some((_, true)) = previous {
            self.readonly_bindings
                .entry(environment)
                .or_default()
                .insert(name.to_owned());
        }
        Ok(())
    }

    fn export_json(
        &self,
        value: &VmValue,
        active: &mut BTreeSet<HeapId>,
        depth: usize,
    ) -> Result<Value> {
        if depth > 128 {
            bail!("value exceeds maximum JSON nesting depth");
        }
        Ok(match value {
            VmValue::Symbol(_) => bail!("symbol cannot cross the JSON host boundary; use String or a data representation"),
            VmValue::Undefined => bail!("undefined cannot cross the JSON host boundary"),
            VmValue::Null => Value::Null,
            VmValue::Boolean(value) => Value::Bool(*value),
            VmValue::Number(value) => {
                let number = value.get();
                if !number.is_finite() {
                    bail!("non-finite number cannot cross the JSON host boundary");
                }
                super::number_value(number)
            }
            VmValue::String(value) => Value::String(value.clone()),
            VmValue::Utf16(_) => bail!("unpaired UTF-16 surrogate cannot cross the Unicode JSON host boundary; use JSON.stringify to preserve escaped code units"),
            VmValue::Promise(_) => bail!("promise cannot cross the JSON host boundary"),
            VmValue::Reference(id) => {
                if let Some((pattern, flags)) = self.regex_parts(*id) {
                    return Ok(json!({"$flow_regex": {"pattern": pattern, "flags": flags}}));
                }
                if let Some(value)=self.boxed_value(*id).filter(|v|!matches!(v,VmValue::Symbol(_))){return self.export_json(value,active,depth+1);}
                if let Some(ms) = self.date_value(*id) {
                    return Ok(if ms.is_finite() { Value::String(super::js_date::iso(ms)?) } else { Value::Null });
                }
                for key in self.own_names(*id)?.into_iter().filter(|k|!Self::is_symbol_key(k)&&self.enumerable(*id,k)) {
                    ensure!(self.own_descriptor(*id,&key)?.is_none_or(|d|d.accessor.is_none()),"TypeError: accessor cannot cross the JSON host boundary; read its value or use JSON.stringify first");
                }
                if let HeapNode::Array(items)=self.get(*id)?{for i in 0..items.len(){ensure!(self.descriptor_owner(*id,&i.to_string())?.is_none_or(|(_,d)|d.accessor.is_none()),"TypeError: accessor cannot cross the JSON host boundary; materialize with Array.from or JSON.stringify first");}}
                if !active.insert(*id) {
                    bail!("cyclic value cannot cross the JSON host boundary");
                }
                let result = match self.get(*id)? {
                    HeapNode::Object(properties) => {
                        let mut output = serde_json::Map::new();
                        for (key, item) in properties {
                            if !Self::is_symbol_key(key) && !Self::is_private_key(key) && self.enumerable(*id,key) && !self.json_absent(item) {
                                let VmValue::String(key)=self.key_value(key) else{unreachable!()};
                                output.insert(key, self.export_json(item, active, depth + 1)?);
                            }
                        }
                        Value::Object(output)
                    }
                    HeapNode::Collection(_) | HeapNode::Iterator(_)=>{
                        let mut output=serde_json::Map::new();
                        for (key,item) in self.array_properties(*id) {
                            if !Self::is_symbol_key(key) && !Self::is_private_key(key) && self.enumerable(*id,key) && !self.json_absent(item){let VmValue::String(key)=self.key_value(key) else{unreachable!()};output.insert(key,self.export_json(item,active,depth+1)?);}
                        }
                        Value::Object(output)
                    }
                    HeapNode::Array(items) => Value::Array(
                        items
                            .iter()
                            .enumerate()
                            .map(|(index, item)| {
                                let inherited=if self.array_holes.get(id).is_some_and(|holes|holes.contains(&index)){self.lookup_property(*id,&index.to_string())?}else{None};
                                let item=inherited.as_ref().unwrap_or(item);
                                if self.json_absent(item)
                                    || self
                                        .array_holes
                                        .get(id)
                                        .is_some_and(|holes| holes.contains(&index)) && inherited.is_none()
                                {
                                    Ok(Value::Null)
                                } else {
                                    self.export_json(item, active, depth + 1)
                                }
                            })
                            .collect::<Result<Vec<_>>>()?,
                    ),
                    HeapNode::Promise { .. } => bail!("promise cannot cross the JSON host boundary"),
                    HeapNode::Environment { .. } | HeapNode::Closure { .. } | HeapNode::BoundFunction { .. } | HeapNode::Native(_) | HeapNode::PromiseCapability { .. } | HeapNode::PromiseResolver { .. } => {
                        bail!("function or environment cannot cross the JSON host boundary")
                    }
                };
                active.remove(id);
                result
            }
        })
    }

    pub(super) fn allocate(&mut self, node: HeapNode) -> Result<HeapId> {
        let added_bytes = node_bytes(&node);
        let node_ceiling = self.hard_node_ceiling();
        let byte_ceiling = self.hard_byte_ceiling();
        ensure!(
            self.nodes.len() < node_ceiling
                && self.estimated_bytes().saturating_add(added_bytes) <= byte_ceiling,
            "VM_MEMORY_LIMIT_EXCEEDED: JS VM heap allocation exceeded hard ceiling ({:.1} MiB / {} nodes); clear large variables and process in smaller chunks",
            byte_ceiling as f64 / (1024.0 * 1024.0),
            node_ceiling,
        );
        let id = HeapId(self.next_id);
        self.next_id = self.next_id.checked_add(1).context("heap id exhausted")?;
        self.add_pressure(added_bytes);
        if let HeapNode::Object(properties) = &node
            && properties.len() > OBJECT_INDEX_THRESHOLD
        {
            self.object_indices.insert(id, Self::build_object_index(properties));
        }
        self.nodes.insert(id, node);
        self.initialize_node(id)?;
        Ok(id)
    }

    pub(super) fn node_count(&self) -> usize {
        self.nodes.len()
    }

    pub(super) fn estimated_bytes(&self) -> usize {
        self.live_payload_bytes
            .saturating_add(self.gc_pressure)
            .saturating_add(self.nodes.len().saturating_mul(std::mem::size_of::<HeapNode>()))
    }

    pub(super) fn exceeds_memory_limit(&self) -> bool {
        self.nodes.len() > self.effective_max_nodes()
            || self.estimated_bytes() > self.effective_max_payload_bytes()
    }

    pub(super) fn get(&self, id: HeapId) -> Result<&HeapNode> {
        self.nodes.get(&id).context("unknown heap reference")
    }
    pub(super) fn get_mut(&mut self, id: HeapId) -> Result<&mut HeapNode> {
        self.nodes.get_mut(&id).context("unknown heap reference")
    }

    /// A full mark costs time proportional to the live heap, so collect only
    /// after the heap has grown by about its own size or a lot of payload
    /// bytes were allocated. A few nodes can hold very large arrays or strings.
    pub(super) fn collection_due(&self) -> bool {
        #[cfg(test)]
        if gc_stress() { return true; }
        self.nodes.len() >= self.gc_next_nodes || self.gc_pressure >= self.gc_pressure_limit
    }
    /// Anything allocated since the last collection, for compaction before a snapshot.
    pub(super) fn has_uncollected(&self) -> bool {
        self.nodes.len() > self.gc_live_nodes || self.gc_pressure > 0
    }
    fn add_pressure(&mut self, bytes: usize) {
        self.gc_pressure = self.gc_pressure.saturating_add(bytes);
    }

    /// Reclaim unreachable nodes between instructions, when the interpreter
    /// has no unsaved temporary Rust values on its stack.
    /// Supports ephemeron semantics for `WeakMap`/`WeakSet` so unreachable keys
    /// and their associated values are collected instead of leaking.
    pub(super) fn collect(&mut self, roots: &[VmValue]) -> Result<usize> {
        let mut pending = Vec::with_capacity(roots.len() + self.natives.len() + self.intrinsics.len());
        for value in roots {
            if let VmValue::Reference(id) = value {
                pending.push(*id);
            }
        }
        // Built-in function values stay interned for the life of the program.
        pending.extend(self.natives.values().copied());
        pending.extend(self.intrinsics.values().copied());
        let mut live = HashSet::with_capacity(self.nodes.len());
        let mut weak_maps: Vec<HeapId> = Vec::new();

        let mark_reachable = |heap: &Heap,
                              pending: &mut Vec<HeapId>,
                              live: &mut HashSet<HeapId>,
                              weak_maps: &mut Vec<HeapId>|
         -> Result<()> {
            while let Some(id) = pending.pop() {
                if !live.insert(id) {
                    continue;
                }
                if let Some(Some(proto)) = heap.prototypes.get(&id) {
                    pending.push(*proto);
                }
                if let Some(home) = heap.method_homes.get(&id) {
                    pending.push(*home);
                }
                if let Some(VmValue::Reference(init)) = heap.class_initializers.get(&id) {
                    pending.push(*init);
                }
                if let Some(elements) = heap.private_elements.get(&id) {
                    for element in elements.values() {
                        match element {
                            PrivateElement::Field(v) | PrivateElement::Method(v) => {
                                if let VmValue::Reference(child) = v {
                                    pending.push(*child);
                                }
                            }
                            PrivateElement::Accessor { get, set } => {
                                if let VmValue::Reference(child) = get {
                                    pending.push(*child);
                                }
                                if let VmValue::Reference(child) = set {
                                    pending.push(*child);
                                }
                            }
                        }
                    }
                }
                if let Some(generator) = heap.generators.get(&id) {
                    for v in generator.roots() {
                        if let VmValue::Reference(child) = v {
                            pending.push(child);
                        }
                    }
                }
                if let Some(props) = heap.descriptors.get(&id) {
                    for d in props.values() {
                        if let Some((g, s)) = &d.accessor {
                            if let VmValue::Reference(child) = g {
                                pending.push(*child);
                            }
                            if let VmValue::Reference(child) = s {
                                pending.push(*child);
                            }
                        }
                    }
                }
                if let Some(VmValue::Reference(value)) = heap.boxed.get(&id) {
                    pending.push(*value);
                }
                if let Some(properties) = heap.array_properties.get(&id) {
                    for (_, value) in properties {
                        if let VmValue::Reference(child) = value {
                            pending.push(*child);
                        }
                    }
                }
                let mut visit = |value: &VmValue| {
                    if let VmValue::Reference(child) = value {
                        pending.push(*child);
                    }
                };
                match heap.get(id)? {
                    HeapNode::Object(properties) => {
                        for (_, value) in properties {
                            visit(value);
                        }
                    }
                    HeapNode::Array(values) => {
                        for value in values {
                            visit(value);
                        }
                    }
                    HeapNode::Collection(c) => {
                        if c.kind.weak() {
                            if c.kind.map() {
                                weak_maps.push(id);
                            }
                        } else {
                            for (key, value) in c.entries.iter().flatten() {
                                visit(key);
                                visit(value);
                            }
                        }
                    }
                    HeapNode::Iterator(it) => {
                        if let Some(source) = &it.source {
                            visit(source);
                        }
                    }
                    HeapNode::Environment { parent, env } => {
                        if let Some(parent) = parent {
                            pending.push(*parent);
                        }
                        for (_, value) in env.iter() {
                            if let VmValue::Reference(child) = value {
                                pending.push(*child);
                            }
                        }
                    }
                    HeapNode::Closure { environment, .. } => pending.push(*environment),
                    HeapNode::BoundFunction {
                        target,
                        receiver,
                        args,
                        ..
                    } => {
                        visit(target);
                        visit(receiver);
                        for arg in args {
                            visit(arg);
                        }
                    }
                    HeapNode::Promise { outcome, .. } => {
                        if let Some(
                            super::promise::Outcome::Fulfilled(value)
                            | super::promise::Outcome::Rejected(value),
                        ) = outcome
                        {
                            visit(value);
                        }
                    }
                    HeapNode::PromiseCapability { promise, .. } => pending.push(*promise),
                    HeapNode::PromiseResolver { capability, .. } => pending.push(*capability),
                    HeapNode::Native(_) => {}
                }
            }
            Ok(())
        };

        mark_reachable(self, &mut pending, &mut live, &mut weak_maps)?;

        // Ephemeron fixpoint: for live WeakMaps, if a key is live, its value becomes live too.
        loop {
            let mut discovered = false;
            for &wm_id in &weak_maps {
                if let Ok(HeapNode::Collection(c)) = self.get(wm_id) {
                    for (k, v) in c.entries.iter().flatten() {
                        if let VmValue::Reference(key_id) = k
                            && live.contains(key_id)
                            && let VmValue::Reference(val_id) = v
                            && !live.contains(val_id)
                        {
                            pending.push(*val_id);
                            discovered = true;
                        }
                    }
                }
            }
            if !discovered {
                break;
            }
            mark_reachable(self, &mut pending, &mut live, &mut weak_maps)?;
        }

        let before = self.nodes.len();
        self.nodes.retain(|id, _| live.contains(id));
        // Prune dead keys from surviving WeakMap / WeakSet instances so they never leak.
        for node in self.nodes.values_mut() {
            if let HeapNode::Collection(c) = node
                && c.kind.weak()
            {
                c.prune_dead_weak_entries(&live);
            }
        }
        self.array_holes.retain(|id, _| live.contains(id));
        self.classes.retain(|id, _| live.contains(id));
        self.array_properties.retain(|id, _| live.contains(id));
        self.frozen.retain(|id| live.contains(id));
        self.dates.retain(|id, _| live.contains(id));
        self.generators.retain(|id, _| live.contains(id));
        self.prototypes.retain(|id, _| live.contains(id));
        self.class_constructors.retain(|id, _| live.contains(id));
        self.readonly_bindings.retain(|id, _| live.contains(id));
        self.method_homes.retain(|id, _| live.contains(id));
        self.class_initializers.retain(|id, _| live.contains(id));
        self.private_elements.retain(|id, _| live.contains(id));
        self.non_enumerable.retain(|id, _| live.contains(id));
        self.builtin_getters.retain(|id, _| live.contains(id));
        self.boxed.retain(|id, _| live.contains(id));
        self.descriptors.retain(|id, _| live.contains(id));
        self.deleted_properties.retain(|id, _| live.contains(id));
        self.non_extensible.retain(|id| live.contains(id));
        self.object_indices.retain(|id, _| live.contains(id));
        for (id, node) in self.nodes.iter() {
            if let HeapNode::Object(props) = node
                && props.len() > OBJECT_INDEX_THRESHOLD
                && !self.object_indices.contains_key(&id)
            {
                self.object_indices.insert(id, Self::build_object_index(props));
            }
        }
        let live_nodes = self.nodes.len();
        self.live_payload_bytes = self.compute_payload_bytes();
        self.gc_live_nodes = live_nodes;
        self.gc_next_nodes = self.target_gc_next_nodes(live_nodes);
        self.gc_pressure = 0;
        self.gc_pressure_limit = self.target_gc_pressure_limit(live_nodes);
        #[cfg(test)]
        {
            self.gc_collections += 1;
        }
        Ok(before - live_nodes)
    }

    pub(super) fn append(&mut self, id: HeapId, items: Vec<VmValue>) -> Result<usize> {
        self.ensure_writable(id)?;
        let added_bytes = items_bytes(&items);
        let ceiling = self.hard_byte_ceiling();
        ensure!(
            self.estimated_bytes().saturating_add(added_bytes) <= ceiling,
            "VM_MEMORY_LIMIT_EXCEEDED: array append exceeded JS VM hard memory ceiling ({:.1} MiB)",
            ceiling as f64 / (1024.0 * 1024.0),
        );
        self.add_pressure(added_bytes);
        match self.nodes.get_mut(&id).context("unknown heap reference")? {
            HeapNode::Array(values) => {
                values.extend(items);
                Ok(values.len())
            }
            _ => bail!("result collection requires an array"),
        }
    }

    pub(super) fn set_property(&mut self, id: HeapId, key: String, value: VmValue) -> Result<()> {
        let added_bytes = key.len().saturating_add(value_bytes(&value));
        let ceiling = self.hard_byte_ceiling();
        ensure!(
            self.estimated_bytes().saturating_add(added_bytes) <= ceiling,
            "VM_MEMORY_LIMIT_EXCEEDED: property write exceeded JS VM hard memory ceiling ({:.1} MiB)",
            ceiling as f64 / (1024.0 * 1024.0),
        );
        self.add_pressure(added_bytes);
        if key == "lastIndex" {
            if let Some(descriptor) = self.regex_descriptor(id) {
                return self.set_property(descriptor, key, value);
            }
        }
        let d=self.descriptor_owner(id,&key)?;
        if let Some((_,d))=d {ensure!(d.accessor.is_none()&&d.writable,"TypeError: Cannot assign to read-only property {key}");}
        let own=self.own_descriptor(id,&key)?.is_some();
        ensure!(own||self.extensible(id),"TypeError: Cannot add property {key}, object is not extensible");
        if matches!(self.get(id)?,HeapNode::Array(_))&&let Ok(index)=key.parse::<usize>() {
            let len=match self.get(id)?{HeapNode::Array(a)=>a.len(),_=>0};
            ensure!(index<len||self.own_descriptor(id,"length")?.unwrap().writable,"TypeError: Cannot extend a read-only array length");
        }
        if key=="length" && matches!(self.get(id)?,HeapNode::Array(_)) {
            let patch=self.allocate(HeapNode::Object(vec![("value".into(),value)]))?;
            ensure!(self.define_own(id,&key,patch)?,"TypeError: Cannot shrink array past a nonconfigurable property");return Ok(());
        }
        if let Some(keys)=self.deleted_properties.get_mut(&id){keys.remove(&key);}
        self.raw_set_property(id,key,value)
    }
    pub(super) fn raw_set_property(&mut self,id:HeapId,key:String,value:VmValue)->Result<()> {
        if matches!(self.get(id)?,HeapNode::Closure{..}|HeapNode::Native(_)|HeapNode::BoundFunction{..}|HeapNode::PromiseResolver{..}|HeapNode::Promise{..}) {
            let properties=self.array_properties.entry(id).or_default();
            if let Some((_,old))=properties.iter_mut().find(|(name,_)|*name==key){*old=value;}else{properties.push((key,value));}
            return Ok(());
        }
        match self.nodes.get_mut(&id).context("unknown heap reference")? {
            HeapNode::Object(properties) => {
                if let Some(index) = self.object_indices.get_mut(&id) {
                    if let Some(&slot) = index.get(&key)
                        && let Some((_, existing)) = properties.get_mut(slot)
                    {
                        *existing = value;
                    } else {
                        let slot = properties.len();
                        index.insert(key.clone(), slot);
                        properties.push((key, value));
                    }
                } else if let Some((_, existing)) = properties.iter_mut().find(|(name, _)| name == &key) {
                    *existing = value;
                } else {
                    properties.push((key, value));
                    if properties.len() > OBJECT_INDEX_THRESHOLD {
                        let index = Self::build_object_index(properties);
                        self.object_indices.insert(id, index);
                    }
                }
                Ok(())
            }
            HeapNode::Array(items) => {
                if key == "length" {
                    let VmValue::Number(length) = value else {
                        bail!("array length must be a number")
                    };
                    let length = length.get();
                    if !length.is_finite()
                        || length < 0.0
                        || length.fract() != 0.0
                        || length > 1_000_000.0
                    {
                        bail!("invalid array length");
                    }
                    let length = length as usize;
                    let holes = self.array_holes.entry(id).or_default();
                    if length > items.len() {
                        holes.extend(items.len()..length);
                        items.resize(length, VmValue::Undefined);
                    } else {
                        items.truncate(length);
                        holes.retain(|index| *index < length);
                    }
                    return Ok(());
                }
                let Some(index) = key.parse::<u32>().ok().filter(|n| *n != u32::MAX && n.to_string() == key).map(|n| n as usize) else {
                    let properties = self.array_properties.entry(id).or_default();
                    if let Some((_, existing)) = properties.iter_mut().find(|(name, _)| *name == key) { *existing = value; }
                    else { properties.push((key, value)); }
                    return Ok(());
                };
                if index > 1_000_000 {
                    bail!("array index exceeds runtime limit");
                }
                let holes = self.array_holes.entry(id).or_default();
                if index >= items.len() {
                    holes.extend(items.len()..index);
                    items.resize(index + 1, VmValue::Undefined);
                }
                holes.remove(&index);
                items[index] = value;
                Ok(())
            }
            HeapNode::Collection(_) | HeapNode::Iterator(_)=>{
                if !self.realm_ready && matches!(self.nodes.get(&id),Some(HeapNode::Collection(c)) if !c.kind.weak()) && key=="size" {
                    bail!("TypeError: Cannot set read-only collection size");
                }
                let properties=self.array_properties.entry(id).or_default();
                if let Some((_,old))=properties.iter_mut().find(|(name,_)|*name==key){*old=value;}else{properties.push((key,value));}
                Ok(())
            }
            _ => bail!("property assignment requires an object"),
        }
    }

    pub(super) fn class_of(&self, id: HeapId) -> Option<&str> {
        self.classes.get(&id).map(String::as_str)
    }

    pub(super) fn new_date(&mut self, ms: f64) -> Result<VmValue> {
        let id = self.allocate(HeapNode::Object(Vec::new()))?;
        self.set_class(id, "Date");
        self.dates.insert(id, JsNumber::new(ms));
        Ok(VmValue::Reference(id))
    }

    pub(super) fn date_value(&self, id: HeapId) -> Option<f64> {
        self.dates.get(&id).map(|n| n.get())
    }

    pub(super) fn freeze(&mut self, id: HeapId) { self.integrity(id,true).expect("valid heap integrity"); }

    pub(super) fn ensure_writable(&self, id: HeapId) -> Result<()> {
        if self.frozen.contains(&id) { bail!("TypeError: Cannot modify a frozen object"); }
        Ok(())
    }

    pub(super) fn array_properties(&self, id: HeapId) -> &[(String, VmValue)] {
        self.array_properties.get(&id).map(Vec::as_slice).unwrap_or(&[])
    }

    pub(super) fn set_class(&mut self, id: HeapId, class: &str) {
        if let Some(proto)=self.intrinsics.get(&format!("{class}.prototype")).copied(){self.prototypes.insert(id,Some(proto));}
        self.classes.insert(id, class.to_owned());
    }

    /// A regular expression value is the object `{"$flow_regex": {pattern, flags}}`.
    fn regex_descriptor(&self, id: HeapId) -> Option<HeapId> {
        let HeapNode::Object(properties) = self.get(id).ok()? else {
            return None;
        };
        let Some((_, VmValue::Reference(descriptor))) = properties.iter().find(|(key, _)| key == "$flow_regex") else {
            return None;
        };
        Some(*descriptor)
    }

    pub(super) fn regex_last_index(&self, id: HeapId) -> VmValue {
        self.regex_descriptor(id)
            .and_then(|descriptor| self.property(descriptor, "lastIndex").ok())
            .filter(|value| !matches!(value, VmValue::Undefined))
            .unwrap_or(VmValue::Number(JsNumber::new(0.0)))
    }

    pub(super) fn regex_parts(&self, id: HeapId) -> Option<(String, String)> {
        let descriptor = self.regex_descriptor(id)?;
        let pattern = self.property(descriptor, "pattern").ok()?;
        let flags = self.property(descriptor, "flags").ok()?;
        match (pattern, flags) {
            (VmValue::String(pattern), VmValue::String(flags)) => Some((pattern, flags)),
            _ => None,
        }
    }

    pub(crate) fn well_known_symbol(&self, name: &str) -> Option<VmValue> {
        self.well_known_symbols.get(name).copied().map(VmValue::Symbol)
    }

    /// Mark an index as a hole after removing or never assigning it.
    pub(super) fn set_hole(&mut self, id: HeapId, index: usize) {
        self.array_holes.entry(id).or_default().insert(index);
    }

    /// Replace an array's elements and holes in one step.
    pub(super) fn replace_array(&mut self, id: HeapId, items: Vec<VmValue>, holes: BTreeSet<usize>) -> Result<()> {
        self.ensure_writable(id)?;
        self.add_pressure(items_bytes(&items));
        match self.nodes.get_mut(&id).context("unknown heap reference")? {
            HeapNode::Array(values) => {
                *values = items;
                if holes.is_empty() {
                    self.array_holes.remove(&id);
                } else {
                    self.array_holes.insert(id, holes);
                }
                Ok(())
            }
            _ => bail!("receiver must be an array"),
        }
    }

    pub(super) fn holes(&self, id: HeapId) -> BTreeSet<usize> {
        self.array_holes.get(&id).cloned().unwrap_or_default()
    }

    /// The `delete` operator: an object loses the property, an array index
    /// becomes a hole. Other keys and values are left unchanged.
    pub(super) fn delete_property(&mut self, id: HeapId, key: &str) -> Result<()> {
        ensure!(self.own_descriptor(id,key)?.is_none_or(|d|d.configurable),"TypeError: Cannot delete nonconfigurable property {key}");
        self.raw_delete_property(id,key)?;
        self.descriptors.entry(id).or_default().remove(key);
        self.deleted_properties.entry(id).or_default().insert(key.into());
        if let Some(props)=self.builtin_getters.get_mut(&id){props.remove(key);}
        Ok(())
    }
    pub(super) fn raw_delete_property(&mut self,id:HeapId,key:&str)->Result<()> {
        if let Some(keys)=self.non_enumerable.get_mut(&id){keys.remove(key);}
        match self.nodes.get_mut(&id).context("unknown heap reference")? {
            HeapNode::Object(properties) => {
                properties.retain(|(name, _)| name != key);
                self.object_indices.remove(&id);
            }
            HeapNode::Collection(_) | HeapNode::Iterator(_) | HeapNode::Closure {..} | HeapNode::Native(_) | HeapNode::BoundFunction {..} | HeapNode::PromiseResolver {..}=>if let Some(props)=self.array_properties.get_mut(&id){props.retain(|(name,_)|name!=key);},
            HeapNode::Array(items) => {
                if key == "length" { bail!("TypeError: Cannot delete array length"); }
                if let Some(properties) = self.array_properties.get_mut(&id) { properties.retain(|(name, _)| name != key); }
                if let Ok(index) = key.parse::<usize>()
                    && index.to_string() == key
                    && index < items.len()
                {
                    items[index] = VmValue::Undefined;
                    self.array_holes.entry(id).or_default().insert(index);
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub(super) fn has_array_index(&self, id: HeapId, index: usize) -> Result<bool> {
        let HeapNode::Array(items) = self.get(id)? else {
            bail!("receiver must be an array")
        };
        Ok(index < items.len()
            && !self
                .array_holes
                .get(&id)
                .is_some_and(|holes| holes.contains(&index)))
    }

    /// An object's own property, or None when it has no such property.
    pub(super) fn own_property(&self, id: HeapId, key: &str) -> Result<Option<VmValue>> {
        if self.deleted_properties.get(&id).is_some_and(|keys|keys.contains(key)){return Ok(None);}
        if self.descriptors.get(&id).and_then(|m|m.get(key)).is_some_and(|d|d.accessor.is_some()){return Ok(Some(VmValue::Undefined));}
        if key=="lastIndex" && self.regex_parts(id).is_some(){return Ok(Some(self.regex_last_index(id)));}
        if self.builtin_getters.get(&id).is_some_and(|getters|getters.contains_key(key)){return Ok(Some(VmValue::Undefined));}
        if let Some(value)=self.boxed.get(&id).filter(|v|matches!(v,VmValue::String(_)|VmValue::Utf16(_))) {
            let text=super::js_value::string_units(self,value)?;
            if key=="length"{return Ok(Some(VmValue::Number(JsNumber::new(text.len() as f64))));}
            if let Ok(i)=key.parse::<usize>()&&i.to_string()==key&&let Some(c)=text.get(i){return Ok(Some(super::js_value::from_utf16(vec![*c])));}
        }
        if matches!(self.get(id)?,HeapNode::Closure{..}|HeapNode::Native(_)|HeapNode::BoundFunction{..}|HeapNode::PromiseResolver{..}) {
            if let Some((_,value))=self.array_properties(id).iter().find(|(name,_)|name==key){return Ok(Some(value.clone()));}
            return Ok(match (self.get(id)?,key) {
                (HeapNode::BoundFunction{name,..},"name")=>Some(VmValue::String(name.clone())),
                (HeapNode::BoundFunction{length,..},"length")=>Some(VmValue::Number(JsNumber::new(*length as f64))),
                (HeapNode::Closure{function,..}|HeapNode::Native(function),"name")=>Some(VmValue::String(super::js_value::function_name(function).into())),
                (HeapNode::Closure{function,..},"length")=>Some(VmValue::Number(JsNumber::new(self.function_length(function) as f64))),
                (HeapNode::Native(function),"length")=>Some(VmValue::Number(JsNumber::new(super::js_functions::native_length(function) as f64))),
                (HeapNode::PromiseResolver{..},"name")=>Some(VmValue::String(String::new())),
                (HeapNode::PromiseResolver{..},"length")=>Some(VmValue::Number(JsNumber::new(1.0))),
                _=>None,
            });
        }
        Ok(match self.get(id)? {
            HeapNode::Object(properties) => self
                .object_property_value(id, properties, key)
                .cloned(),
            HeapNode::Collection(_) | HeapNode::Iterator(_)=>self.array_properties(id).iter().find(|(name,_)|name==key).map(|(_,value)|value.clone()),
            HeapNode::Array(items) => {
                if key == "length" { Some(VmValue::Number(JsNumber::new(items.len() as f64))) }
                else if let Some(index) = key.parse::<usize>().ok().filter(|n| n.to_string() == key) {
                    if self.has_array_index(id, index)? { Some(items[index].clone()) } else { None }
                } else { self.array_properties(id).iter().find(|(name, _)| name == key).map(|(_, value)| value.clone()) }
            },
            _ => None,
        })
    }

    pub(super) fn property(&self, id: HeapId, key: &str) -> Result<VmValue> {
        match self.get(id)? {
            HeapNode::Object(properties) => Ok(self
                .object_property_value(id, properties, key)
                .cloned()
                .unwrap_or(VmValue::Undefined)),
            _ => bail!("property lookup requires an object"),
        }
    }

    /// A new environment whose `uninitialized` names stay in their temporal
    /// dead zone until declared.
    pub(super) fn new_environment(
        &mut self,
        parent: Option<HeapId>,
        bindings: BTreeMap<String, VmValue>,
        uninitialized: BTreeSet<String>,
    ) -> Result<HeapId> {
        self.allocate(HeapNode::Environment {
            parent,
            env: EnvBindings::from_map(bindings, uninitialized),
        })
    }

    /// Fast indexed-slot environment allocation avoiding intermediate `BTreeMap` / `BTreeSet`.
    pub(super) fn new_environment_slots(
        &mut self,
        parent: Option<HeapId>,
        slots: Vec<(String, VmValue)>,
        uninitialized: &[String],
    ) -> Result<HeapId> {
        self.allocate(HeapNode::Environment {
            parent,
            env: EnvBindings::from_slots(slots, uninitialized),
        })
    }

    pub(super) fn is_plain_iterable_array(&self, id: HeapId) -> bool {
        if !matches!(self.get(id), Ok(HeapNode::Array(_))) {
            return false;
        }
        if self.array_holes.get(&id).is_some_and(|h| !h.is_empty()) {
            return false;
        }
        if self
            .descriptors
            .get(&id)
            .is_some_and(|m| m.values().any(|d| d.accessor.is_some()))
        {
            return false;
        }
        let Some(&array_proto) = self.intrinsics.get("Array.prototype") else {
            return false;
        };
        if self.prototype_of(id) != Some(array_proto) {
            return false;
        }
        let Some(&iter_sym) = self.well_known_symbols.get("iterator") else {
            return false;
        };
        let iter_key = Self::symbol_storage_key(iter_sym);
        if self.own_property(id, &iter_key).ok().flatten().is_some() {
            return false;
        }
        let Some(&native_values) = self.natives.get("method:Array.values") else {
            return false;
        };
        self.own_property(array_proto, &iter_key)
            .ok()
            .flatten()
            .is_some_and(|v| v == VmValue::Reference(native_values))
    }

    pub(super) fn is_native_promise_then_intact(&self, id: HeapId) -> bool {
        if !matches!(self.get(id), Ok(HeapNode::Promise { .. })) {
            return false;
        }
        if self.own_property(id, "then").ok().flatten().is_some() {
            return false;
        }
        let Some(&proto) = self.intrinsics.get("Promise.prototype") else {
            return false;
        };
        if self.prototype_of(id) != Some(proto) {
            return false;
        }
        if self
            .own_descriptor(proto, "then")
            .ok()
            .flatten()
            .is_some_and(|d| d.accessor.is_some())
        {
            return false;
        }
        let Some(&native_then) = self.natives.get("method:Promise.then") else {
            return false;
        };
        self.own_property(proto, "then")
            .ok()
            .flatten()
            .is_some_and(|v| v == VmValue::Reference(native_then))
    }

    pub(super) fn environment_parent(&self, environment: HeapId) -> Result<Option<HeapId>> {
        match self.get(environment)? {
            HeapNode::Environment { parent, .. } => Ok(*parent),
            _ => bail!("reference is not a lexical environment"),
        }
    }

    /// A fresh copy with the same parent, for the per-iteration bindings of
    /// `for (let …)`: closures made in earlier iterations keep the old copy.
    pub(super) fn copy_environment(&mut self, environment: HeapId) -> Result<HeapId> {
        let node = match self.get(environment)? {
            node @ HeapNode::Environment { .. } => node.clone(),
            _ => bail!("reference is not a lexical environment"),
        };
        self.allocate(node)
    }

    /// Bindings of one environment that have been initialized, without its parents.
    pub(super) fn initialized_bindings(&self, environment: HeapId) -> Result<Vec<(String, VmValue)>> {
        match self.get(environment)? {
            HeapNode::Environment { env, .. } => Ok(env
                .iter()
                .enumerate()
                .filter(|(idx, (name, _))| !env.is_uninitialized_at(*idx, name))
                .map(|(_, (name, value))| (name.clone(), value.clone()))
                .collect()),
            _ => bail!("reference is not a lexical environment"),
        }
    }

    /// Names declared in one environment, including lexical bindings still
    /// in their temporal dead zone.
    pub(super) fn binding_names(&self, environment: HeapId) -> Result<Vec<String>> {
        match self.get(environment)? {
            HeapNode::Environment { env, .. } => {
                Ok(env.iter().map(|(name, _)| name.clone()).collect())
            }
            _ => bail!("reference is not a lexical environment"),
        }
    }

    fn binding_owner(&self, environment: HeapId, name: &str) -> Result<HeapId> {
        Ok(self.binding_owner_slot(environment, name)?.0)
    }

    /// The environment that binds `name` along with its slot index, innermost first.
    /// Zero-allocation fast path for normal scope depths (<= 64); falls back to
    /// cycle tracking only if a corrupted snapshot creates deep/cyclic links.
    fn binding_owner_slot(&self, mut environment: HeapId, name: &str) -> Result<(HeapId, usize)> {
        let mut depth = 0usize;
        let mut visited: Option<BTreeSet<HeapId>> = None;
        loop {
            depth += 1;
            if depth > 64 {
                let set = visited.get_or_insert_with(BTreeSet::new);
                if !set.insert(environment) {
                    bail!("cyclic lexical environment");
                }
            }
            match self.get(environment)? {
                HeapNode::Environment { parent, env } => {
                    if let Some(slot) = env.find_slot(name) {
                        return Ok((environment, slot));
                    }
                    environment = match parent {
                        Some(parent) => *parent,
                        None => {
                            if let Some(qualified) = crate::host_qualified_hint(name) {
                                bail!("ReferenceError: {name} is not defined (did you mean `{qualified}(...)`?)");
                            }
                            bail!("ReferenceError: {name} is not defined");
                        }
                    };
                }
                _ => bail!("reference is not a lexical environment"),
            }
        }
    }

    fn environment_mut(&mut self, environment: HeapId) -> Result<&mut EnvBindings> {
        match self
            .nodes
            .get_mut(&environment)
            .context("unknown heap reference")?
        {
            HeapNode::Environment { env, .. } => Ok(env),
            _ => bail!("reference is not a lexical environment"),
        }
    }

    pub(super) fn lookup_binding(&self, environment: HeapId, name: &str) -> Result<VmValue> {
        let (owner, slot) = self.binding_owner_slot(environment, name)?;
        let HeapNode::Environment { env, .. } = self.get(owner)? else {
            bail!("reference is not a lexical environment")
        };
        if env.is_uninitialized_at(slot, name) {
            bail!("ReferenceError: Cannot access '{name}' before initialization");
        }
        Ok(env.slot_value(slot).clone())
    }

    /// Assignment to an existing binding; a let/const in its dead zone throws.
    pub(super) fn assign_binding(
        &mut self,
        environment: HeapId,
        name: &str,
        value: VmValue,
    ) -> Result<()> {
        let (owner, slot) = self.binding_owner_slot(environment, name)?;
        if self.readonly_bindings.get(&owner).is_some_and(|names| names.contains(name)) {
            bail!("TypeError: Assignment to constant class binding {name}");
        }
        self.add_pressure(value_bytes(&value));
        let env = self.environment_mut(owner)?;
        if env.is_uninitialized_at(slot, name) {
            bail!("ReferenceError: Cannot access '{name}' before initialization");
        }
        env.set_slot_value(slot, value);
        Ok(())
    }

    /// The declaration itself: initialize the nearest binding and end its dead zone.
    pub(super) fn initialize_binding(
        &mut self,
        environment: HeapId,
        name: &str,
        value: VmValue,
    ) -> Result<()> {
        self.add_pressure(value_bytes(&value));
        let (owner, slot) = self.binding_owner_slot(environment, name)?;
        let env = self.environment_mut(owner)?;
        env.clear_uninitialized(slot, name);
        env.set_slot_value(slot, value);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn previous_object_snapshot_format_remains_readable() {
        let value = json!({"next_id":1,"nodes":{"0":{"Object":{"x":"Null"}}}});
        let heap: Heap = serde_json::from_value(value).unwrap();
        assert_eq!(heap.property(HeapId(0), "x").unwrap(), VmValue::Null);
    }

    #[test]
    fn collection_preserves_reachable_cycles_and_removes_unreachable_nodes() {
        let mut heap = Heap::default();
        let live = heap.allocate(HeapNode::Object(Vec::new())).unwrap();
        let dead = heap.allocate(HeapNode::Object(Vec::new())).unwrap();
        heap.set_property(live, "self".into(), VmValue::Reference(live))
            .unwrap();
        heap.set_property(dead, "self".into(), VmValue::Reference(dead))
            .unwrap();
        assert_eq!(heap.collect(&[VmValue::Reference(live)]).unwrap(), 1);
        assert!(heap.get(live).is_ok());
        assert!(heap.get(dead).is_err());
    }

    #[test]
    fn javascript_numbers_survive_snapshot_without_json_number_loss() {
        let heap = Heap::default();
        for number in [-0.0, f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
            let original = VmValue::Number(JsNumber::new(number));
            let encoded = serde_json::to_vec(&original).unwrap();
            let restored: VmValue = serde_json::from_slice(&encoded).unwrap();
            assert_eq!(original, restored);
            if !number.is_finite() {
                assert!(heap.to_json(&restored).is_err());
            }
        }
    }

    #[test]
    fn failed_import_does_not_leave_partial_heap_nodes() {
        let mut heap = Heap::default();
        let existing = heap.from_json(&json!({"existing": true})).unwrap();
        let initial_count = heap.nodes.len();
        let mut deep = json!(0);
        for _ in 0..130 {
            deep = json!([deep]);
        }
        assert!(heap.from_json(&json!([{}, deep])).is_err());
        assert_eq!(heap.nodes.len(), initial_count);
        assert_eq!(heap.to_json(&existing).unwrap(), json!({"existing": true}));
    }

    #[test]
    fn json_boundary_preserves_shared_references_and_rejects_cycles() {
        let mut heap = Heap::default();
        let shared = heap
            .from_json(&json!({"name":"before", "items":[1,2]}))
            .unwrap();
        let id = match shared {
            VmValue::Reference(id) => id,
            _ => panic!("expected object"),
        };
        let alias = shared.clone();
        heap.set_property(id, "name".into(), VmValue::String("after".into()))
            .unwrap();
        let root = VmValue::Reference(heap.allocate(HeapNode::Array(vec![shared, alias])).unwrap());
        let restored: Heap = serde_json::from_slice(&serde_json::to_vec(&heap).unwrap()).unwrap();
        assert_eq!(
            restored.to_json(&root).unwrap(),
            json!([
                {"name":"after", "items":[1,2]}, {"name":"after", "items":[1,2]}
            ])
        );
        heap.set_property(id, "self".into(), VmValue::Reference(id))
            .unwrap();
        assert!(
            heap.to_json(&root)
                .unwrap_err()
                .to_string()
                .contains("cyclic")
        );
        assert!(heap.to_json(&VmValue::Undefined).is_err());
    }

    #[test]
    fn json_boundary_follows_json_stringify_for_undefined() {
        // As JSON.stringify: omitted from objects, null in arrays.
        let mut heap = Heap::default();
        let object = heap
            .allocate(HeapNode::Object(vec![
                ("kept".into(), VmValue::Null),
                ("dropped".into(), VmValue::Undefined),
            ]))
            .unwrap();
        let array = heap
            .allocate(HeapNode::Array(vec![
                VmValue::Undefined,
                VmValue::Reference(object),
            ]))
            .unwrap();
        assert_eq!(
            heap.to_json(&VmValue::Reference(array)).unwrap(),
            json!([null, {"kept": null}])
        );
    }

    #[test]
    fn shared_object_identity_and_cycles_survive_restore() {
        let mut heap = Heap::default();
        let object = heap.allocate(HeapNode::Object(Vec::new())).unwrap();
        let alias = object;
        heap.set_property(object, "self".into(), VmValue::Reference(object))
            .unwrap();
        heap.set_property(alias, "value".into(), VmValue::String("updated".into()))
            .unwrap();
        let bytes = serde_json::to_vec(&heap).unwrap();
        let restored: Heap = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            restored.property(object, "self").unwrap(),
            VmValue::Reference(object)
        );
        assert_eq!(
            restored.property(object, "value").unwrap(),
            VmValue::String("updated".into())
        );
        assert_eq!(
            restored.property(object, "missing").unwrap(),
            VmValue::Undefined
        );
    }

    #[test]
    fn closures_share_captured_bindings_after_restore() {
        let mut heap = Heap::default();
        let outer = heap
            .new_environment(
                None,
                [("count".into(), VmValue::Number(JsNumber::new(0.0)))].into(),
                BTreeSet::new(),
            )
            .unwrap();
        let inner = heap
            .new_environment(Some(outer), BTreeMap::new(), BTreeSet::new())
            .unwrap();
        let closure = heap
            .allocate(HeapNode::Closure {
                function: "increment".into(),
                environment: inner,
            })
            .unwrap();
        let bytes = serde_json::to_vec(&heap).unwrap();
        let mut restored: Heap = serde_json::from_slice(&bytes).unwrap();
        restored
            .assign_binding(inner, "count", VmValue::Number(JsNumber::new(1.0)))
            .unwrap();
        assert_eq!(
            restored.lookup_binding(outer, "count").unwrap(),
            VmValue::Number(JsNumber::new(1.0))
        );
        assert_eq!(
            restored.get(closure).unwrap(),
            &HeapNode::Closure {
                function: "increment".into(),
                environment: inner
            }
        );
    }

    #[test]
    fn dead_zone_shadowing_and_per_iteration_copies() {
        let mut heap = Heap::default();
        let outer = heap
            .new_environment(None, [("x".into(), VmValue::String("outer".into()))].into(), BTreeSet::new())
            .unwrap();
        // An inner let shadows the outer binding even before it is declared.
        let inner = heap
            .new_environment(Some(outer), BTreeMap::new(), ["x".to_owned()].into())
            .unwrap();
        let error = heap.lookup_binding(inner, "x").unwrap_err().to_string();
        assert!(error.contains("before initialization"), "{error}");
        assert!(heap.assign_binding(inner, "x", VmValue::Null).is_err());
        heap.initialize_binding(inner, "x", VmValue::String("inner".into())).unwrap();
        assert_eq!(heap.lookup_binding(inner, "x").unwrap(), VmValue::String("inner".into()));
        assert_eq!(heap.lookup_binding(outer, "x").unwrap(), VmValue::String("outer".into()));
        let copy = heap.copy_environment(inner).unwrap();
        heap.assign_binding(copy, "x", VmValue::String("next".into())).unwrap();
        assert_eq!(heap.lookup_binding(inner, "x").unwrap(), VmValue::String("inner".into()));
        assert_eq!(heap.environment_parent(copy).unwrap(), Some(outer));
        let missing = heap.lookup_binding(inner, "nothing").unwrap_err().to_string();
        assert!(missing.starts_with("ReferenceError: nothing is not defined"), "{missing}");
    }

    #[test]
    fn memory_accounting_tracks_small_strings_collections_and_enforces_hard_ceiling() {
        let mut heap = Heap::default();
        let baseline = heap.compute_payload_bytes();

        // Small strings (< 1024 bytes) must contribute to payload accounting.
        let mut items = Vec::new();
        for _ in 0..200 {
            items.push(VmValue::String("short-payload-16".into()));
        }
        let arr = heap.allocate(HeapNode::Array(items)).unwrap();
        let after_small_strings = heap.compute_payload_bytes();
        assert!(
            after_small_strings >= baseline + 200 * 16,
            "small strings should be counted: baseline={baseline}, after={after_small_strings}"
        );

        // Map entries must contribute to payload accounting via node_bytes + charge_allocation_bytes.
        let map = super::super::js_collections::construct(&mut heap, "Map", &[]).unwrap();
        for i in 0..50 {
            let k = VmValue::String(format!("key-{i:04}"));
            let v = VmValue::String("v".repeat(128));
            super::super::js_collections::call(&mut heap, map.clone(), "set", &[k, v]).unwrap();
        }
        let after_map = heap.compute_payload_bytes();
        assert!(
            after_map >= after_small_strings + 50 * 128,
            "Map entries should be counted: before={after_small_strings}, after={after_map}"
        );

        // Single huge collection allocation must be stopped by HARD_ALLOC_BYTE_CEILING.
        let err = heap
            .charge_allocation_bytes(HARD_ALLOC_BYTE_CEILING + 1, "Map")
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("VM_MEMORY_LIMIT_EXCEEDED"),
            "expected VM_MEMORY_LIMIT_EXCEEDED, got: {err}"
        );

        // Keep arr alive only to silence any unused warning.
        assert!(heap.get(arr).is_ok());
    }

    #[test]
    fn weak_collections_ephemeron_gc_reclaims_dead_and_keeps_transitive_live_values() {
        let mut heap = Heap::default();
        let live_key = heap.from_json(&json!({"k": "live"})).unwrap();
        let dead_key = heap.from_json(&json!({"k": "dead"})).unwrap();
        let live_nested = heap.from_json(&json!({"nested": [1, 2, 3]})).unwrap();
        let dead_nested = heap.from_json(&json!({"nested": [9, 9, 9]})).unwrap();

        let weak_map = super::super::js_collections::construct(&mut heap, "WeakMap", &[]).unwrap();
        super::super::js_collections::call(
            &mut heap,
            weak_map.clone(),
            "set",
            &[live_key.clone(), live_nested.clone()],
        )
        .unwrap();
        super::super::js_collections::call(
            &mut heap,
            weak_map.clone(),
            "set",
            &[dead_key.clone(), dead_nested.clone()],
        )
        .unwrap();

        let weak_set = super::super::js_collections::construct(&mut heap, "WeakSet", &[]).unwrap();
        super::super::js_collections::call(&mut heap, weak_set.clone(), "add", &[live_key.clone()])
            .unwrap();
        super::super::js_collections::call(&mut heap, weak_set.clone(), "add", &[dead_key.clone()])
            .unwrap();

        // Only weak_map, weak_set, and live_key are rooted; dead_key & dead_nested must be reclaimed.
        heap.collect(&[weak_map.clone(), weak_set.clone(), live_key.clone()])
            .unwrap();

        assert!(heap.to_json(&dead_key).is_err(), "dead WeakMap/WeakSet key must be collected");
        assert!(heap.to_json(&dead_nested).is_err(), "dead WeakMap value must be collected");
        assert_eq!(heap.to_json(&live_key).unwrap(), json!({"k": "live"}));
        assert_eq!(heap.to_json(&live_nested).unwrap(), json!({"nested": [1, 2, 3]}));
        assert_eq!(
            super::super::js_collections::call(&mut heap, weak_map.clone(), "get", &[live_key.clone()]).unwrap(),
            live_nested
        );
        assert_eq!(
            super::super::js_collections::call(&mut heap, weak_set.clone(), "has", &[live_key.clone()]).unwrap(),
            VmValue::Boolean(true)
        );
    }
}
