use super::model::*;
use anyhow::{Context, Result, ensure};
use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt};
use cap_std::{
    ambient_authority,
    fs::{Dir, OpenOptions},
};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    collections::BTreeMap,
    io::{ErrorKind, Read, Write},
    path::{Component, Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, RwLock, RwLockReadGuard, RwLockWriteGuard},
};

const LIMIT: u64 = 8 * 1024 * 1024;
static WORKSPACE_LOCKS: LazyLock<Mutex<BTreeMap<PathBuf, Arc<RwLock<()>>>>> =
    LazyLock::new(|| Mutex::new(BTreeMap::new()));

fn lock_for_workspace(root: &Path) -> Arc<RwLock<()>> {
    let key = crate::tools::file_edit::strip_verbatim_prefix(root);
    let mut map = WORKSPACE_LOCKS.lock().unwrap_or_else(|e| e.into_inner());
    map.entry(key)
        .or_insert_with(|| Arc::new(RwLock::new(())))
        .clone()
}

pub(super) struct Store {
    pub root: PathBuf,
    root_dir: Dir,
    lock: Arc<RwLock<()>>,
}

fn subdir(dir: &Dir, name: &str, create: bool) -> Result<Option<Dir>> {
    match dir.open_dir_nofollow(name) {
        Ok(dir) => Ok(Some(dir)),
        Err(e) if e.kind() == ErrorKind::NotFound && create => {
            match dir.create_dir(name) {
                Ok(()) => (),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => (),
                Err(e) => return Err(e.into()),
            }
            Ok(Some(dir.open_dir_nofollow(name)?))
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}
pub(super) fn read<T: DeserializeOwned>(dir: &Dir, name: &str) -> Result<Option<T>> {
    let file = match dir.open_with(
        name,
        OpenOptions::new().read(true).follow(FollowSymlinks::No),
    ) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    ensure!(
        file.metadata()?.is_file(),
        "blueprint entry is not a regular file"
    );
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= LIMIT,
        "blueprint JSON exceeds size limit"
    );
    Ok(Some(serde_json::from_slice(&bytes).with_context(|| {
        format!("invalid blueprint file {name}")
    })?))
}
pub(super) fn write(dir: &Dir, name: &str, value: &impl Serialize) -> Result<()> {
    // Serialize through Value so object keys are ordered regardless of struct field order.
    let mut bytes = serde_json::to_vec_pretty(&serde_json::to_value(value)?)?;
    bytes.push(b'\n');
    ensure!(
        bytes.len() as u64 <= LIMIT,
        "blueprint JSON exceeds size limit"
    );
    let temp = format!(".{}.tmp", crate::server::agent_service::uuid_like());
    let result = (|| {
        let mut file = dir.open_with(&temp, OpenOptions::new().write(true).create_new(true))?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        dir.rename(&temp, dir, name)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = dir.remove_file(temp);
    }
    result
}

// Canonicalize every existing prefix as well as the final path: a missing file
// below an out-of-workspace symlink is not a valid future source anchor either.
pub(super) fn source_path(root: &Path, raw: &str) -> Result<Option<PathBuf>> {
    let trimmed = raw.trim();
    ensure!(!trimmed.is_empty(), "source path must be workspace-relative");
    // Reject Windows drive prefixes or root prefixes on all platforms before normalizing separators.
    let raw_path = Path::new(trimmed);
    let posix = trimmed.replace('\\', "/");
    let posix_path = Path::new(&posix);
    let has_drive_prefix = trimmed.len() >= 2
        && trimmed.as_bytes()[0].is_ascii_alphabetic()
        && trimmed.as_bytes()[1] == b':';
    ensure!(
        !has_drive_prefix
            && !posix.starts_with('/')
            && raw_path
                .components()
                .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
            && posix_path
                .components()
                .all(|c| matches!(c, Component::Normal(_) | Component::CurDir)),
        "source path must be workspace-relative"
    );
    let mut path = root.to_owned();
    for component in posix_path.components() {
        path.push(component);
        match path.canonicalize() {
            Ok(resolved) => {
                ensure!(
                    resolved.starts_with(root),
                    "source path is outside workspace"
                );
                path = resolved;
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {
                ensure!(
                    std::fs::symlink_metadata(&path).is_err(),
                    "source link cannot be resolved"
                );
                return Ok(None);
            }
            Err(e) => return Err(e.into()),
        }
    }
    Ok(Some(path))
}

impl Store {
    pub fn open(root: &Path) -> Result<Self> {
        ensure!(!root.as_os_str().is_empty(), "workspace_root is required");
        let root = root.canonicalize().context("invalid workspace root")?;
        let root_dir = Dir::open_ambient_dir(&root, ambient_authority())?;
        let lock = lock_for_workspace(&root);
        Ok(Self {
            root,
            root_dir,
            lock,
        })
    }
    pub(super) fn read_lock(&self) -> RwLockReadGuard<'_, ()> {
        self.lock.read().unwrap_or_else(|e| e.into_inner())
    }
    pub(super) fn write_lock(&self) -> RwLockWriteGuard<'_, ()> {
        self.lock.write().unwrap_or_else(|e| e.into_inner())
    }
    pub fn source(&self, raw: &str) -> Result<Option<String>> {
        let Some(path) = source_path(&self.root, raw)? else {
            return Ok(None);
        };
        let relative = path.strip_prefix(&self.root)?;
        ensure!(
            !relative.as_os_str().is_empty() && self.root_dir.metadata(relative)?.is_file(),
            "source is not a regular file"
        );
        let mut bytes = Vec::new();
        self.root_dir
            .open(relative)?
            .take(LIMIT + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= LIMIT,
            "source file exceeds size limit"
        );
        Ok(Some(
            String::from_utf8(bytes).context("source is not UTF-8")?,
        ))
    }
    pub(super) fn dir(&self, create: bool) -> Result<Option<Dir>> {
        let Some(parent) = subdir(&self.root_dir, ".quickagent", create)? else {
            return Ok(None);
        };
        subdir(&parent, "blueprint", create)
    }
    fn modules_dir(&self, create: bool) -> Result<Option<Dir>> {
        let Some(dir) = self.dir(create)? else {
            return Ok(None);
        };
        subdir(&dir, "modules", create)
    }
    fn list_js_modules_in(
        dir: &Dir,
        prefix: &str,
        out: &mut Vec<super::js_modules::JsModuleFile>,
    ) -> Result<()> {
        let mut entries: Vec<String> = Vec::new();
        for entry in dir.entries()? {
            let entry = entry?;
            if let Some(name) = entry.file_name().to_str() {
                if !name.starts_with('.') {
                    entries.push(name.to_owned());
                }
            }
        }
        entries.sort();
        for name in entries {
            let meta = match dir.symlink_metadata(&name) {
                Ok(m) => m,
                Err(_) => continue,
            };
            if meta.is_symlink() {
                continue;
            }
            if meta.is_dir() {
                if let Ok(child) = dir.open_dir_nofollow(&name) {
                    let next_prefix = if prefix.is_empty() {
                        name
                    } else {
                        format!("{prefix}/{name}")
                    };
                    Self::list_js_modules_in(&child, &next_prefix, out)?;
                }
            } else if meta.is_file() && name.ends_with(".js") {
                let rel_file = if prefix.is_empty() {
                    name.clone()
                } else {
                    format!("{prefix}/{name}")
                };
                let Ok((dot_ns, norm_rel)) = super::js_modules::normalize_namespace(&rel_file)
                else {
                    continue;
                };
                let file = dir.open_with(
                    &name,
                    OpenOptions::new().read(true).follow(FollowSymlinks::No),
                )?;
                let mut bytes = Vec::new();
                file.take(super::js_modules::MAX_MODULE_BYTES as u64 + 1)
                    .read_to_end(&mut bytes)?;
                if bytes.len() > super::js_modules::MAX_MODULE_BYTES {
                    continue;
                }
                if let Ok(code) = String::from_utf8(bytes) {
                    out.push(super::js_modules::JsModuleFile {
                        namespace: dot_ns,
                        rel_file: norm_rel,
                        code,
                        updated_at: String::new(),
                    });
                }
            }
        }
        Ok(())
    }
    fn list_js_modules_unlocked(&self) -> Result<Vec<super::js_modules::JsModuleFile>> {
        let Some(dir) = self.modules_dir(false)? else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        Self::list_js_modules_in(&dir, "", &mut out)?;
        out.sort_by(|a, b| a.namespace.cmp(&b.namespace));
        Ok(out)
    }
    pub fn list_js_modules(&self) -> Result<Vec<super::js_modules::JsModuleFile>> {
        let _r = self.read_lock();
        self.list_js_modules_unlocked()
    }
    pub(super) fn read_js_module_unlocked(
        &self,
        namespace: &str,
    ) -> Result<Option<super::js_modules::JsModuleFile>> {
        let (dot_ns, rel_file) = super::js_modules::normalize_namespace(namespace)?;
        let Some(mut dir) = self.modules_dir(false)? else {
            return Ok(None);
        };
        let parts: Vec<&str> = rel_file.split('/').collect();
        for seg in &parts[..parts.len() - 1] {
            let Some(next) = subdir(&dir, seg, false)? else {
                return Ok(None);
            };
            dir = next;
        }
        let file_name = *parts.last().unwrap();
        let file = match dir.open_with(
            file_name,
            OpenOptions::new().read(true).follow(FollowSymlinks::No),
        ) {
            Ok(f) => f,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        ensure!(file.metadata()?.is_file(), "blueprint module is not a file");
        let mut bytes = Vec::new();
        file.take(super::js_modules::MAX_MODULE_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() <= super::js_modules::MAX_MODULE_BYTES,
            "blueprint JS module exceeds size limit"
        );
        let code = String::from_utf8(bytes).context("blueprint module is not UTF-8")?;
        Ok(Some(super::js_modules::JsModuleFile {
            namespace: dot_ns,
            rel_file,
            code,
            updated_at: String::new(),
        }))
    }
    pub fn read_js_module(&self, namespace: &str) -> Result<Option<super::js_modules::JsModuleFile>> {
        let _r = self.read_lock();
        self.read_js_module_unlocked(namespace)
    }
    pub(super) fn write_js_module_unlocked(
        &self,
        namespace: &str,
        code: &str,
    ) -> Result<super::js_modules::ParsedJsModule> {
        let parsed = super::js_modules::parse_js_module(namespace, code)?;
        self.write_js_module_file_unlocked(&parsed, None)?;
        // Ensure manifest exists so last_synced_commit and project_kind are tracked.
        if self.manifest_unlocked()?.is_none() {
            self.save_manifest(Manifest::default(), None, None)?;
        }
        Ok(parsed)
    }
    pub(super) fn replace_existing_js_module_unlocked(
        &self,
        namespace: &str,
        code: &str,
        expected_code_hash: &str,
    ) -> Result<()> {
        let parsed = super::js_modules::parse_js_module(namespace, code)?;
        self.write_js_module_file_unlocked(&parsed, Some(expected_code_hash))
    }

    fn write_js_module_file_unlocked(
        &self,
        parsed: &super::js_modules::ParsedJsModule,
        expected_code_hash: Option<&str>,
    ) -> Result<()> {
        let create = expected_code_hash.is_none();
        let mut dir = self.modules_dir(create)?.context("blueprint modules directory not found")?;
        let parts: Vec<&str> = parsed.rel_file.split('/').collect();
        for seg in &parts[..parts.len() - 1] {
            dir = subdir(&dir, seg, create)?.context("blueprint module directory not found")?;
        }
        let file_name = *parts.last().unwrap();
        let temp = format!(".{}.tmp", crate::server::agent_service::uuid_like());
        let bytes = parsed.code.as_bytes();
        let result = (|| -> Result<()> {
            let mut file =
                dir.open_with(&temp, OpenOptions::new().write(true).create_new(true))?;
            file.write_all(bytes)?;
            file.sync_all()?;
            drop(file);
            if let Some(expected) = expected_code_hash {
                let current = self.read_js_module_unlocked(&parsed.namespace)?
                    .context("blueprint module was removed before write")?;
                ensure!(super::ast_patch::code_hash(&current.code) == expected,
                    "blueprint module changed; read it again before patching");
            }
            dir.rename(&temp, &dir, file_name)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = dir.remove_file(&temp);
        }
        result
    }
    pub fn upsert_js_module(
        &self,
        namespace: &str,
        code: &str,
    ) -> Result<super::js_modules::ParsedJsModule> {
        let _w = self.write_lock();
        self.write_js_module_unlocked(namespace, code)
    }
    pub(super) fn delete_js_module_unlocked(&self, namespace: &str) -> Result<()> {
        let (_, rel_file) = super::js_modules::normalize_namespace(namespace)?;
        let Some(mut dir) = self.modules_dir(false)? else {
            return Ok(());
        };
        let parts: Vec<&str> = rel_file.split('/').collect();
        for seg in &parts[..parts.len() - 1] {
            let Some(next) = subdir(&dir, seg, false)? else {
                return Ok(());
            };
            dir = next;
        }
        let file_name = *parts.last().unwrap();
        match dir.remove_file(file_name) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
    pub fn delete_js_module(&self, namespace: &str) -> Result<()> {
        let _w = self.write_lock();
        self.delete_js_module_unlocked(namespace)
    }
    pub(super) fn relations_unlocked(&self) -> Result<SemanticRelationStore> {
        let Some(dir) = self.dir(false)? else {
            return Ok(SemanticRelationStore::default());
        };
        Ok(read(&dir, "relations.json")?.unwrap_or_default())
    }
    pub fn relations(&self) -> Result<SemanticRelationStore> {
        let _r = self.read_lock();
        self.relations_unlocked()
    }
    pub fn upsert_relations(
        &self,
        incoming: Vec<SemanticRelation>,
        replace_all: bool,
    ) -> Result<SemanticRelationStore> {
        let _w = self.write_lock();
        let dir = self.dir(true)?.unwrap();
        let mut store = if replace_all {
            SemanticRelationStore::default()
        } else {
            self.relations_unlocked()?
        };
        for mut rel in incoming {
            rel.source_entity = rel.source_entity.trim().to_owned();
            rel.target_entity = rel.target_entity.trim().to_owned();
            if rel.source_entity.is_empty() || rel.target_entity.is_empty() {
                continue;
            }
            if rel.id.trim().is_empty() {
                rel.id = format!("rel-{}", &crate::server::agent_service::uuid_like()[..8]);
            }
            if let Some(existing) = store.relations.iter_mut().find(|existing|
                existing.id == rel.id || (existing.source_entity == rel.source_entity
                    && existing.source_port == rel.source_port
                    && existing.target_entity == rel.target_entity
                    && existing.target_port == rel.target_port
                    && existing.relation == rel.relation)) {
                for provenance in std::mem::take(&mut rel.provenance) {
                    TurnProvenance::merge_recent(&mut existing.provenance, provenance);
                }
                rel.provenance = existing.provenance.clone();
            }
            store.relations.retain(|existing| {
                existing.id != rel.id
                    && !(existing.source_entity == rel.source_entity
                        && existing.source_port == rel.source_port
                        && existing.target_entity == rel.target_entity
                        && existing.target_port == rel.target_port
                        && existing.relation == rel.relation)
            });
            store.relations.push(rel);
        }
        write(&dir, "relations.json", &store)?;
        Ok(store)
    }
    pub fn delete_relation(&self, id: &str) -> Result<SemanticRelationStore> {
        let _w = self.write_lock();
        let Some(dir) = self.dir(false)? else {
            return Ok(SemanticRelationStore::default());
        };
        let mut store = self.relations_unlocked()?;
        store.relations.retain(|r| r.id != id);
        write(&dir, "relations.json", &store)?;
        Ok(store)
    }
    pub(super) fn manifest_unlocked(&self) -> Result<Option<Manifest>> {
        let Some(dir) = self.dir(false)? else {
            return Ok(None);
        };
        let manifest: Option<Manifest> = read(&dir, "manifest.json")?;
        if let Some(m) = &manifest {
            ensure!(m.version == 1, "unsupported blueprint version");
        }
        Ok(manifest)
    }
    pub fn manifest(&self) -> Result<Option<Manifest>> {
        let _r = self.read_lock();
        self.manifest_unlocked()
    }
    pub(super) fn save_manifest(
        &self,
        mut m: Manifest,
        kind: Option<ProjectKind>,
        commit: Option<String>,
    ) -> Result<()> {
        if let Some(kind) = kind {
            m.project_kind = kind;
        }
        if commit.is_some() {
            m.last_synced_commit = commit;
        }
        m.updated_at = chrono::Utc::now().to_rfc3339();
        write(&self.dir(true)?.unwrap(), "manifest.json", &m)
    }
}
