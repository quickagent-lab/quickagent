//! Update handlers for Smithbox-grade SoulsMod Studio (魂游 Mod 工坊).

use crate::QuickAgentApp;
use crate::state::*;
use iced::Task;
use serde_json::{Map, Value, json};

const ROW_PAGE_SIZE: usize = 80;

impl QuickAgentApp {
    pub(crate) fn update_soulsmod(&mut self, msg: SoulsModMessage) -> Task<Message> {
        match msg {
            SoulsModMessage::Enter => {
                self.state.active_dock = ActiveDock::SoulsMod;
                self.state.last_office_dock = Some(ActiveDock::SoulsMod);
                self.state.studio_home_slot = None;
                self.update_soulsmod(SoulsModMessage::RefreshState)
            }
            SoulsModMessage::RefreshState => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                self.state.soulsmod_studio.busy = true;
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client.soulsmod_get_state().map_err(|e| e.to_string())
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()))
                    },
                    |r| Message::SoulsMod(SoulsModMessage::StateLoaded(r)),
                )
            }
            SoulsModMessage::StateLoaded(res) => {
                self.state.soulsmod_studio.busy = false;
                match res {
                    Ok(snap) => {
                        self.state.soulsmod_studio.last_error = None;
                        let focus_table = snap["focus_table"].as_str().map(ToOwned::to_owned);
                        let focus_row = snap["focus_row_id"].as_i64();
                        self.state.soulsmod_studio.sync_fields_from_snapshot(&snap);
                        self.state.soulsmod_studio.snapshot = Some(snap);

                        // Auto-sync into AI's focused table & row so live AI edits are immediately visible!
                        let mut follow = Vec::new();
                        if let Some(ft) = focus_table {
                            let need_table = self.state.soulsmod_studio.selected_table.as_deref() != Some(ft.as_str())
                                || self.state.soulsmod_studio.row_list.is_empty();
                            if need_table {
                                self.state.soulsmod_studio.selected_table = Some(ft.clone());
                                self.state.soulsmod_studio.row_offset = 0;
                                follow.push(self.fetch_param_rows());
                            }
                            if let Some(rid) = focus_row {
                                self.state.soulsmod_studio.selected_row_id = Some(rid);
                                follow.push(self.fetch_param_row_detail(ft, rid));
                            }
                        }
                        if !follow.is_empty() {
                            return Task::batch(follow);
                        }
                    }
                    Err(e) => {
                        self.state.soulsmod_studio.last_error = Some(e);
                    }
                }
                Task::none()
            }
            SoulsModMessage::ActionPoll(res) => {
                self.state.soulsmod_studio.action_polling = false;
                let Ok(val) = res else {
                    return Task::none();
                };
                if let Some(seq) = val["latest_seq"].as_u64() {
                    if seq > self.state.soulsmod_studio.action_seq {
                        self.state.soulsmod_studio.action_seq = seq;
                    }
                }
                let mut should_refresh = false;
                let mut should_focus = false;
                if let Some(actions) = val["actions"].as_array() {
                    for act in actions {
                        let seq = act["seq"].as_u64().unwrap_or(0);
                        if seq > self.state.soulsmod_studio.action_seq {
                            self.state.soulsmod_studio.action_seq = seq;
                        }
                        should_refresh = true;
                        let focus = act["params"]["focus"]
                            .as_bool()
                            .or_else(|| act["payload"]["focus"].as_bool())
                            .unwrap_or(false);
                        if focus {
                            should_focus = true;
                        }
                    }
                }
                if should_focus {
                    self.state.active_dock = ActiveDock::SoulsMod;
                    self.state.last_office_dock = Some(ActiveDock::SoulsMod);
                    self.state.studio_home_slot = None;
                }
                if should_refresh {
                    self.update_soulsmod(SoulsModMessage::RefreshState)
                } else {
                    Task::none()
                }
            }
            SoulsModMessage::SetTab(tab) => {
                let is_maps = tab == "maps";
                self.state.soulsmod_studio.active_tab = tab;
                if is_maps && self.state.soulsmod_studio.vfs_maps.is_empty() {
                    return self.update_soulsmod(SoulsModMessage::LoadMapCatalog);
                }
                Task::none()
            }
            SoulsModMessage::ToggleConfigStrip => {
                self.state.soulsmod_studio.show_config_strip =
                    !self.state.soulsmod_studio.show_config_strip;
                Task::none()
            }
            SoulsModMessage::SetRadarFilter(f) => {
                self.state.soulsmod_studio.radar_filter = f;
                Task::none()
            }
            SoulsModMessage::FieldChanged(field, val) => {
                let st = &mut self.state.soulsmod_studio;
                match field {
                    SoulsModField::VanillaDir => st.vanilla_dir = val,
                    SoulsModField::ModADir => st.mod_a_dir = val,
                    SoulsModField::ModBDir => st.mod_b_dir = val,
                    SoulsModField::OutputDir => st.output_dir = val,
                    SoulsModField::ToolsDir => st.tools_dir = val,
                    SoulsModField::RadarQuery => st.radar_query = val,
                    SoulsModField::ParamQuery => st.param_query = val,
                    SoulsModField::RowQuery => {
                        st.row_query = val;
                        st.row_offset = 0;
                        return self.fetch_param_rows();
                    }
                    SoulsModField::FieldQuery => st.field_query = val,
                    SoulsModField::EditRowName => st.edit_row_name = val,
                    SoulsModField::CloneNewId => st.clone_new_id = val,
                    SoulsModField::CsvPath => st.csv_path = val,
                    SoulsModField::HksQuery => st.hks_query = val,
                    SoulsModField::ContainerPath => st.container_path = val,
                    SoulsModField::ContainerQuery => st.container_query = val,
                    SoulsModField::MapId => st.map_id = val,
                    SoulsModField::MapFilter => st.map_filter = val,
                    SoulsModField::MapSearchQuery => st.map_search_query = val,
                    SoulsModField::InjectModelPath => st.inject_model_path = val,
                    SoulsModField::InjectAssetId => st.inject_asset_id = val,
                    SoulsModField::InjectPosX => st.inject_pos_x = val,
                    SoulsModField::InjectPosY => st.inject_pos_y = val,
                    SoulsModField::InjectPosZ => st.inject_pos_z = val,
                    SoulsModField::InjectYaw => st.inject_yaw = val,
                    SoulsModField::InjectScale => st.inject_scale = val,
                    SoulsModField::InjectCollisionTpl => st.inject_collision_tpl = val,
                }
                Task::none()
            }
            SoulsModMessage::ConfigureAndScan => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let st = &mut self.state.soulsmod_studio;
                st.busy = true;
                st.last_error = None;
                st.status_text = "正在解析 regulation.bin、BND4 容器与 HKS 内存槽位…".into();
                let cfg_payload = json!({
                    "action": "configure",
                    "vanilla_dir": st.vanilla_dir,
                    "mod_a_dir": st.mod_a_dir,
                    "mod_b_dir": st.mod_b_dir,
                    "output_dir": st.output_dir,
                    "tools_dir": st.tools_dir,
                });
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .soulsmod_action(cfg_payload)
                                .and_then(|_| client.soulsmod_action(json!({ "action": "scan" })))
                                .map_err(|e| e.to_string())
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()))
                    },
                    |r| Message::SoulsMod(SoulsModMessage::StateLoaded(r)),
                )
            }
            // === Smithbox 3-Column Param Editor ===
            SoulsModMessage::SetParamSource(src) => {
                self.state.soulsmod_studio.param_source = src;
                self.state.soulsmod_studio.row_offset = 0;
                self.fetch_param_rows()
            }
            SoulsModMessage::ToggleOnlyDiffTables => {
                self.state.soulsmod_studio.param_only_diff_tables =
                    !self.state.soulsmod_studio.param_only_diff_tables;
                Task::none()
            }
            SoulsModMessage::InspectTable(table_name) => {
                self.state.soulsmod_studio.active_tab = "params".into();
                self.state.soulsmod_studio.selected_table = Some(table_name);
                self.state.soulsmod_studio.row_offset = 0;
                self.state.soulsmod_studio.selected_row_id = None;
                self.state.soulsmod_studio.row_detail = None;
                self.fetch_param_rows()
            }
            SoulsModMessage::RowListLoaded(res) => {
                self.state.soulsmod_studio.busy = false;
                match res {
                    Ok(v) => {
                        self.state.soulsmod_studio.last_error = None;
                        self.state.soulsmod_studio.row_list_total =
                            v["total_matched"].as_u64().unwrap_or(0) as usize;
                        self.state.soulsmod_studio.row_list =
                            v["rows"].as_array().cloned().unwrap_or_default();
                        if let Some(p) = v["active_regulation_path"].as_str() {
                            self.state.soulsmod_studio.active_regulation_path = Some(p.to_owned());
                        }
                        // Auto-select first row if none selected
                        if self.state.soulsmod_studio.selected_row_id.is_none() {
                            if let (Some(tname), Some(first_id)) = (
                                self.state.soulsmod_studio.selected_table.clone(),
                                self.state.soulsmod_studio.row_list.first().and_then(|r| r["id"].as_i64()),
                            ) {
                                self.state.soulsmod_studio.selected_row_id = Some(first_id);
                                return self.fetch_param_row_detail(tname, first_id);
                            }
                        }
                    }
                    Err(e) => {
                        self.state.soulsmod_studio.last_error = Some(e);
                    }
                }
                Task::none()
            }
            SoulsModMessage::SetRowFilter(f) => {
                self.state.soulsmod_studio.row_filter = f;
                self.state.soulsmod_studio.row_offset = 0;
                self.fetch_param_rows()
            }
            SoulsModMessage::RowPageDelta(delta) => {
                let cur = self.state.soulsmod_studio.row_offset as isize;
                let max_off = self
                    .state
                    .soulsmod_studio
                    .row_list_total
                    .saturating_sub(1) as isize;
                let next = (cur + delta * ROW_PAGE_SIZE as isize).clamp(0, max_off) as usize;
                self.state.soulsmod_studio.row_offset = next;
                self.fetch_param_rows()
            }
            SoulsModMessage::SelectRow(row_id) => {
                self.state.soulsmod_studio.selected_row_id = Some(row_id);
                if let Some(tname) = self.state.soulsmod_studio.selected_table.clone() {
                    self.fetch_param_row_detail(tname, row_id)
                } else {
                    Task::none()
                }
            }
            SoulsModMessage::RowDetailLoaded(res) => {
                match res {
                    Ok(v) => {
                        self.state.soulsmod_studio.last_error = None;
                        self.state.soulsmod_studio.load_row_detail(v);
                    }
                    Err(e) => {
                        self.state.soulsmod_studio.last_error = Some(e);
                    }
                }
                Task::none()
            }
            SoulsModMessage::ToggleFieldNonZero => {
                self.state.soulsmod_studio.field_only_nonzero =
                    !self.state.soulsmod_studio.field_only_nonzero;
                Task::none()
            }
            SoulsModMessage::ToggleFieldOnlyDiff => {
                self.state.soulsmod_studio.field_only_diff =
                    !self.state.soulsmod_studio.field_only_diff;
                Task::none()
            }
            SoulsModMessage::FieldEditChanged(fname, val) => {
                self.state.soulsmod_studio.field_edits.insert(fname, val);
                Task::none()
            }
            SoulsModMessage::ApplyRowEdits => {
                let Some(table) = self.state.soulsmod_studio.selected_table.clone() else {
                    return Task::none();
                };
                let Some(row_id) = self.state.soulsmod_studio.selected_row_id else {
                    return Task::none();
                };
                let mut changed = Map::new();
                for (k, v) in &self.state.soulsmod_studio.field_edits {
                    if self.state.soulsmod_studio.field_originals.get(k) != Some(v) {
                        changed.insert(k.clone(), Value::String(v.clone()));
                    }
                }
                let new_name = self.state.soulsmod_studio.edit_row_name.clone();
                self.run_param_mutation(json!({
                    "action": "param_edit_row",
                    "table": table,
                    "row_id": row_id,
                    "new_name": new_name,
                    "fields": changed,
                }))
            }
            SoulsModMessage::CloneRow => {
                let Some(table) = self.state.soulsmod_studio.selected_table.clone() else {
                    return Task::none();
                };
                let Ok(new_id) = self.state.soulsmod_studio.clone_new_id.trim().parse::<i64>() else {
                    self.state.soulsmod_studio.last_error = Some("请在「新行 ID」输入框填写整数 ID".into());
                    return Task::none();
                };
                let src_id = self.state.soulsmod_studio.selected_row_id;
                self.state.soulsmod_studio.selected_row_id = Some(new_id);
                self.run_param_mutation(json!({
                    "action": "param_clone_row",
                    "table": table,
                    "source_row_id": src_id,
                    "new_row_id": new_id,
                }))
            }
            SoulsModMessage::DeleteRow => {
                let (Some(table), Some(row_id)) = (
                    self.state.soulsmod_studio.selected_table.clone(),
                    self.state.soulsmod_studio.selected_row_id,
                ) else {
                    return Task::none();
                };
                self.state.soulsmod_studio.selected_row_id = None;
                self.state.soulsmod_studio.row_detail = None;
                self.run_param_mutation(json!({
                    "action": "param_delete_row",
                    "table": table,
                    "row_id": row_id,
                }))
            }
            SoulsModMessage::ApplySideRow(side) => {
                let (Some(table), Some(row_id)) = (
                    self.state.soulsmod_studio.selected_table.clone(),
                    self.state.soulsmod_studio.selected_row_id,
                ) else {
                    return Task::none();
                };
                self.run_param_mutation(json!({
                    "action": "param_apply_side",
                    "table": table,
                    "row_id": row_id,
                    "side": side,
                }))
            }
            SoulsModMessage::ApplySideField(side, field) => {
                let (Some(table), Some(row_id)) = (
                    self.state.soulsmod_studio.selected_table.clone(),
                    self.state.soulsmod_studio.selected_row_id,
                ) else {
                    return Task::none();
                };
                self.run_param_mutation(json!({
                    "action": "param_apply_side",
                    "table": table,
                    "row_id": row_id,
                    "side": side,
                    "field": field,
                }))
            }
            SoulsModMessage::SaveRegulation => {
                self.run_param_mutation(json!({ "action": "param_save" }))
            }
            SoulsModMessage::ExportTableCsv => {
                let Some(table) = self.state.soulsmod_studio.selected_table.clone() else {
                    return Task::none();
                };
                let p = self.state.soulsmod_studio.csv_path.trim().to_owned();
                self.run_param_mutation(json!({
                    "action": "param_export_csv",
                    "table": table,
                    "path": if p.is_empty() { Value::Null } else { json!(p) },
                }))
            }
            SoulsModMessage::ImportTableCsv => {
                let Some(table) = self.state.soulsmod_studio.selected_table.clone() else {
                    return Task::none();
                };
                let p = self.state.soulsmod_studio.csv_path.trim().to_owned();
                self.run_param_mutation(json!({
                    "action": "param_import_csv",
                    "table": table,
                    "path": if p.is_empty() { Value::Null } else { json!(p) },
                }))
            }
            SoulsModMessage::ParamMutationDone(res) => {
                self.state.soulsmod_studio.busy = false;
                match res {
                    Ok(v) => {
                        self.state.soulsmod_studio.last_error = None;
                        if let Some(p) = v["path"].as_str() {
                            self.state.soulsmod_studio.csv_path = p.to_owned();
                        }
                        let mut tasks = vec![self.update_soulsmod(SoulsModMessage::RefreshState)];
                        if let Some(tname) = self.state.soulsmod_studio.selected_table.clone() {
                            tasks.push(self.fetch_param_rows());
                            if let Some(rid) = self.state.soulsmod_studio.selected_row_id {
                                tasks.push(self.fetch_param_row_detail(tname, rid));
                            }
                        }
                        return Task::batch(tasks);
                    }
                    Err(e) => {
                        self.state.soulsmod_studio.last_error = Some(e);
                    }
                }
                Task::none()
            }
            // === Tab 3: HKS Studio ===
            SoulsModMessage::RunHksAudit => {
                let (Some(pa), Some(pb)) = (
                    find_hks_file(&self.state.soulsmod_studio.mod_a_dir),
                    find_hks_file(&self.state.soulsmod_studio.mod_b_dir),
                ) else {
                    self.state.soulsmod_studio.last_error = Some("未在 Mod A 与 Mod B 目录中同时找到 c0000.hks".into());
                    return Task::none();
                };
                let pv = find_hks_file(&self.state.soulsmod_studio.vanilla_dir);
                self.run_param_mutation(json!({
                    "action": "hks_audit",
                    "mod_a_hks": pa,
                    "mod_b_hks": pb,
                    "vanilla_hks": pv,
                    "prefer": "a",
                }))
            }
            SoulsModMessage::InspectHksFunction(fn_name) => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                self.state.soulsmod_studio.selected_hks_fn = Some(fn_name.clone());
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .soulsmod_action(json!({
                                    "action": "hks_inspect_function",
                                    "function_name": fn_name,
                                }))
                                .map_err(|e| e.to_string())
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()))
                    },
                    |r| Message::SoulsMod(SoulsModMessage::HksFnLoaded(r)),
                )
            }
            SoulsModMessage::HksFnLoaded(res) => {
                match res {
                    Ok(v) => {
                        self.state.soulsmod_studio.hks_fn_detail = Some(v);
                        self.state.soulsmod_studio.last_error = None;
                    }
                    Err(e) => {
                        self.state.soulsmod_studio.last_error = Some(e);
                    }
                }
                Task::none()
            }
            SoulsModMessage::ApplyHksSide(side) => {
                let (Some(fn_name), Some(detail)) = (
                    self.state.soulsmod_studio.selected_hks_fn.clone(),
                    self.state.soulsmod_studio.hks_fn_detail.as_ref(),
                ) else {
                    return Task::none();
                };
                let body_key = if side == "b" { "mod_b_body" } else { "mod_a_body" };
                let Some(body) = detail[body_key].as_str().map(ToOwned::to_owned) else {
                    self.state.soulsmod_studio.last_error = Some("所选侧不含该函数实现".into());
                    return Task::none();
                };
                self.run_param_mutation(json!({
                    "action": "hks_merge_function",
                    "function_name": fn_name,
                    "new_body": body,
                }))
            }
            SoulsModMessage::GenerateWeaponList => {
                let Some(reg_path) = self
                    .state
                    .soulsmod_studio
                    .active_regulation_path
                    .clone()
                    .or_else(|| find_configured_regulation(&self.state.soulsmod_studio))
                else {
                    self.state.soulsmod_studio.last_error = Some("未找到 regulation.bin".into());
                    return Task::none();
                };
                let out_lua = if self.state.soulsmod_studio.output_dir.trim().is_empty() {
                    Value::Null
                } else {
                    json!(format!(
                        "{}/mod/WeaponIDList.lua",
                        self.state.soulsmod_studio.output_dir.trim().trim_end_matches(['/', '\\'])
                    ))
                };
                self.run_param_mutation(json!({
                    "action": "generate_weapon_list_lua",
                    "regulation_path": reg_path,
                    "write_to": out_lua,
                }))
            }
            // === Tab 4: BND4 Container Explorer & FLVER2 → Studio3D Bridge ===
            SoulsModMessage::BrowseContainer(path) => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                self.state.soulsmod_studio.active_tab = "containers".into();
                self.state.soulsmod_studio.container_path = path.clone();
                self.state.soulsmod_studio.busy = true;
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .soulsmod_action(json!({
                                    "action": "container_io",
                                    "op": "inspect",
                                    "container_path": path,
                                }))
                                .map_err(|e| e.to_string())
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()))
                    },
                    |r| Message::SoulsMod(SoulsModMessage::ContainerLoaded(r)),
                )
            }
            SoulsModMessage::ContainerLoaded(res) => {
                self.state.soulsmod_studio.busy = false;
                match res {
                    Ok(v) => {
                        self.state.soulsmod_studio.container_detail = Some(v);
                        self.state.soulsmod_studio.last_error = None;
                    }
                    Err(e) => {
                        self.state.soulsmod_studio.last_error = Some(e);
                    }
                }
                Task::none()
            }
            SoulsModMessage::UnpackContainer(path) => {
                let stem = std::path::Path::new(&path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("container")
                    .replace('.', "_");
                let base = if self.state.soulsmod_studio.output_dir.trim().is_empty() {
                    std::env::temp_dir()
                        .join("quickagent-soulsmod-unpack")
                        .to_string_lossy()
                        .replace('\\', "/")
                } else {
                    format!(
                        "{}/unpacked",
                        self.state.soulsmod_studio.output_dir.trim().trim_end_matches(['/', '\\'])
                    )
                };
                self.run_param_mutation(json!({
                    "action": "container_io",
                    "op": "unpack",
                    "container_path": path,
                    "out_dir": format!("{base}/{stem}"),
                }))
            }
            SoulsModMessage::SendFlverToStudio3D(container_path, entry_idx) => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                self.state.soulsmod_studio.busy = true;
                self.state.soulsmod_studio.last_error = None;
                self.state.soulsmod_studio.status_text = "正在纯 Rust 解析 FLVER2 网格并送入 Studio3D…".into();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .soulsmod_action(json!({
                                    "action": "flver_export_obj",
                                    "container_path": container_path,
                                    "entry_index": entry_idx,
                                }))
                                .map_err(|e| e.to_string())
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()))
                    },
                    |r| Message::SoulsMod(SoulsModMessage::FlverExported(r)),
                )
            }
            SoulsModMessage::FlverExported(res) => {
                self.state.soulsmod_studio.busy = false;
                match res {
                    Ok(v) => {
                        self.state.soulsmod_studio.last_error = None;
                        if let Some(obj_path) = v["output_obj_path"].as_str().map(ToOwned::to_owned) {
                            let verts = v["vertex_count"].as_u64().unwrap_or(0);
                            let tris = v["triangle_count"].as_u64().unwrap_or(0);
                            self.state.soulsmod_studio.last_exported_obj = Some(obj_path.clone());
                            self.state.soulsmod_studio.status_text = format!(
                                "FLVER2 已送入 Studio3D（{verts} 顶点 · {tris} 面）"
                            );
                            // Switch straight into Studio3D and load the extracted Elden Ring OBJ!
                            self.state.active_dock = ActiveDock::Studio3D;
                            self.state.last_office_dock = Some(ActiveDock::Studio3D);
                            self.state.studio_home_slot = None;
                            let state = &mut self.state.studio3d;
                            state.import_asset_request = state.import_asset_request.wrapping_add(1);
                            let request = state.import_asset_request;
                            let doc_gen = state.document_generation;
                            let task = self.update_studio3d(Studio3DMessage::ImportAssetPath {
                                request,
                                doc_gen,
                                path: Some(obj_path),
                            });
                            // Clear active selection so XYZ gizmo arrows don't clutter the panoramic map view
                            self.state.studio3d.scene.select_one(None);
                            return task;
                        }
                    }
                    Err(e) => {
                        self.state.soulsmod_studio.last_error = Some(e);
                    }
                }
                Task::none()
            }
            SoulsModMessage::BuildPack => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                self.state.soulsmod_studio.busy = true;
                self.state.soulsmod_studio.last_error = None;
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .soulsmod_action(json!({ "action": "build_pack", "prefer": "a" }))
                                .map_err(|e| e.to_string())
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()))
                    },
                    |r| Message::SoulsMod(SoulsModMessage::PackBuilt(r)),
                )
            }
            SoulsModMessage::PackBuilt(res) => {
                self.state.soulsmod_studio.busy = false;
                match res {
                    Ok(v) => {
                        let out = v["output_mod_dir"].as_str().unwrap_or("");
                        self.state.soulsmod_studio.status_text =
                            format!("ModEngine 整合包已生成：{out}");
                        self.state.soulsmod_studio.active_tab = "containers".into();
                        return self.update_soulsmod(SoulsModMessage::RefreshState);
                    }
                    Err(e) => {
                        self.state.soulsmod_studio.last_error = Some(e);
                    }
                }
                Task::none()
            }
            SoulsModMessage::RunDiagnose => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let st = &mut self.state.soulsmod_studio;
                st.busy = true;
                st.last_error = None;
                st.active_tab = "diagnose".into();
                st.status_text = "正在执行 6 维整合包体检（容器/Oodle/Havok/DLL/HKS/ME3崩溃日志）…".into();
                let payload = json!({
                    "action": "diagnose_pack",
                    "pack_dir": st.output_dir,
                    "vanilla_dir": st.vanilla_dir,
                    "mod_a_dir": st.mod_a_dir,
                });
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client.soulsmod_action(payload).map_err(|e| e.to_string())
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()))
                    },
                    |r| Message::SoulsMod(SoulsModMessage::DiagnoseDone(r)),
                )
            }
            SoulsModMessage::DiagnoseDone(res) => {
                self.state.soulsmod_studio.busy = false;
                match res {
                    Ok(v) => {
                        self.state.soulsmod_studio.last_error = None;
                        let errs = v["error_count"].as_u64().unwrap_or(0);
                        let warns = v["warning_count"].as_u64().unwrap_or(0);
                        let oks = v["passed_count"].as_u64().unwrap_or(0);
                        self.state.soulsmod_studio.status_text =
                            format!("深度体检完成：{errs} 阻断 · {warns} 警告 · {oks} 通过");
                        self.state.soulsmod_studio.last_diagnosis = Some(v);
                        self.state.soulsmod_studio.active_tab = "diagnose".into();
                        return self.update_soulsmod(SoulsModMessage::RefreshState);
                    }
                    Err(e) => {
                        self.state.soulsmod_studio.last_error = Some(e);
                    }
                }
                Task::none()
            }
            SoulsModMessage::MountVfs => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let st = &mut self.state.soulsmod_studio;
                st.busy = true;
                st.last_error = None;
                st.active_tab = "maps".into();
                st.status_text = "正在免 UXM 挂载原版 Data0~3 + DLC 零解包 VFS…".into();
                let payload = json!({
                    "action": "vfs_status",
                    "vanilla_dir": st.vanilla_dir,
                    "mod_a_dir": st.mod_a_dir,
                    "output_dir": st.output_dir,
                });
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client.soulsmod_action(payload).map_err(|e| e.to_string())
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()))
                    },
                    |r| Message::SoulsMod(SoulsModMessage::VfsLoaded(r)),
                )
            }
            SoulsModMessage::VfsLoaded(res) => {
                self.state.soulsmod_studio.busy = false;
                match res {
                    Ok(v) => {
                        self.state.soulsmod_studio.last_error = None;
                        let gb = v["total_bdt_gb"].as_f64().unwrap_or(0.0);
                        let n = v["total_vanilla_entries"].as_u64().unwrap_or(0);
                        self.state.soulsmod_studio.status_text = format!(
                            "零解包 VFS 已就绪：{gb:.2} GB 原版+DLC（{n} 条资产 · 0 GB 占盘）"
                        );
                        self.state.soulsmod_studio.vfs_status = Some(v);
                        return self.update_soulsmod(SoulsModMessage::LoadMapCatalog);
                    }
                    Err(e) => {
                        self.state.soulsmod_studio.last_error = Some(e);
                    }
                }
                Task::none()
            }
            SoulsModMessage::LoadMapCatalog => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let st = &self.state.soulsmod_studio;
                let payload = json!({
                    "action": "vfs_list_maps",
                    "vanilla_dir": st.vanilla_dir,
                    "mod_a_dir": st.mod_a_dir,
                    "output_dir": st.output_dir,
                });
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client.soulsmod_action(payload).map_err(|e| e.to_string())
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()))
                    },
                    |r| Message::SoulsMod(SoulsModMessage::MapCatalogLoaded(r)),
                )
            }
            SoulsModMessage::MapCatalogLoaded(res) => {
                if let Ok(v) = res {
                    let total = v["total_maps"].as_u64().unwrap_or(0) as usize;
                    let maps = v["maps"].as_array().cloned().unwrap_or_default();
                    self.state.soulsmod_studio.vfs_maps_total = total;
                    self.state.soulsmod_studio.vfs_maps = maps;
                }
                Task::none()
            }
            SoulsModMessage::SetMapRegionFilter(reg) => {
                self.state.soulsmod_studio.map_region_filter = reg;
                Task::none()
            }
            SoulsModMessage::InspectMap(map_id) => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let st = &mut self.state.soulsmod_studio;
                st.busy = true;
                st.last_error = None;
                st.map_id = map_id.clone();
                st.active_tab = "maps".into();
                st.status_text = format!("正在通过零解包 VFS 读取地图 {map_id}.msb.dcx…");
                let payload = json!({
                    "action": "msb_inspect",
                    "map_id": map_id,
                    "filter": st.map_filter,
                    "max_samples": 32,
                    "vanilla_dir": st.vanilla_dir,
                    "mod_a_dir": st.mod_a_dir,
                    "output_dir": st.output_dir,
                });
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client.soulsmod_action(payload).map_err(|e| e.to_string())
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()))
                    },
                    |r| Message::SoulsMod(SoulsModMessage::MapInspected(r)),
                )
            }
            SoulsModMessage::MapInspected(res) => {
                self.state.soulsmod_studio.busy = false;
                match res {
                    Ok(v) => {
                        self.state.soulsmod_studio.last_error = None;
                        let mid = v["map_id"].as_str().unwrap_or("");
                        let parts = v["part_count"].as_u64().unwrap_or(0);
                        let regs = v["region_count"].as_u64().unwrap_or(0);
                        let hb = v["horse_block_regions"].as_u64().unwrap_or(0);
                        let cd = v["collision_disable_torrent_count"].as_u64().unwrap_or(0);
                        self.state.soulsmod_studio.status_text = format!(
                            "地图 {mid}：{parts} 部件 · {regs} 区域 · 禁马立方体 {hb} · 禁马地面 {cd}"
                        );
                        self.state.soulsmod_studio.map_summary = Some(v);
                    }
                    Err(e) => {
                        self.state.soulsmod_studio.last_error = Some(e);
                    }
                }
                Task::none()
            }
            SoulsModMessage::BatchEditMaps { preset, dry_run } => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let st = &mut self.state.soulsmod_studio;
                st.busy = true;
                st.last_error = None;
                st.active_tab = "maps".into();
                st.status_text = if dry_run {
                    "正在多核并行扫描全图所有 .msb.dcx 禁马限制…".into()
                } else {
                    "正在多核无损改写全图禁马立方体与禁马地面…".into()
                };
                let payload = json!({
                    "action": "msb_batch_edit",
                    "preset": preset,
                    "dry_run": dry_run,
                    "source_dir": st.mod_a_dir,
                    "output_dir": st.output_dir,
                    "name_filter": st.map_filter,
                });
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client.soulsmod_action(payload).map_err(|e| e.to_string())
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()))
                    },
                    |r| Message::SoulsMod(SoulsModMessage::BatchMapsDone(r)),
                )
            }
            SoulsModMessage::BatchMapsDone(res) => {
                self.state.soulsmod_studio.busy = false;
                match res {
                    Ok(v) => {
                        self.state.soulsmod_studio.last_error = None;
                        let ms = v["elapsed_ms"].as_u64().unwrap_or(0);
                        let sc = v["scanned_maps"].as_u64().unwrap_or(0);
                        let af = v["affected_maps"].as_u64().unwrap_or(0);
                        let hb = v["total_horse_block_regions"].as_u64().unwrap_or(0);
                        let cd = v["total_collision_disable_torrent"].as_u64().unwrap_or(0);
                        let dry = v["dry_run"].as_bool().unwrap_or(true);
                        self.state.soulsmod_studio.status_text = format!(
                            "全图批量{}完成（{ms} ms）：{sc} 张图 · 命中 {af} 张 · 禁马立方体 {hb} · 禁马地面 {cd}",
                            if dry { "预演" } else { "解锁写回" }
                        );
                        self.state.soulsmod_studio.batch_map_report = Some(v);
                    }
                    Err(e) => {
                        self.state.soulsmod_studio.last_error = Some(e);
                    }
                }
                Task::none()
            }
            SoulsModMessage::LoadMapToStudio3D(map_id) => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let st = &mut self.state.soulsmod_studio;
                st.busy = true;
                st.last_error = None;
                st.map_id = map_id.clone();
                st.status_text = format!(
                    "正在零解包流式解码 {map_id} 地形 + 建筑 + 树木 + PBR 贴图并送入 Studio3D…"
                );
                let payload = json!({
                    "action": "msb_export_studio3d",
                    "map_id": map_id,
                    "max_map_pieces": 24,
                    "max_assets": 4000,
                    "include_regions": true,
                    "include_enemies": false,
                    "fit_extent": 18.0,
                    "vanilla_dir": st.vanilla_dir,
                    "mod_a_dir": st.mod_a_dir,
                    "output_dir": st.output_dir,
                });
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client.soulsmod_action(payload).map_err(|e| e.to_string())
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()))
                    },
                    |r| Message::SoulsMod(SoulsModMessage::MapExportedToStudio3D(r)),
                )
            }
            SoulsModMessage::LoadMapRegion3x3ToStudio3D(map_id) => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let st = &mut self.state.soulsmod_studio;
                st.busy = true;
                st.last_error = None;
                st.map_id = map_id.clone();
                st.status_text = format!(
                    "正在零解包拼接 {map_id} 周边 3×3 开放世界区块（768m×768m GPU 硬件实例化）…"
                );
                let payload = json!({
                    "action": "msb_export_studio3d",
                    "map_id": map_id,
                    "stitch_3x3": true,
                    "neighbor_radius": 1,
                    "max_map_pieces": 64,
                    "max_assets": 12000,
                    "include_regions": true,
                    "include_enemies": false,
                    "fit_extent": 24.0,
                    "vanilla_dir": st.vanilla_dir,
                    "mod_a_dir": st.mod_a_dir,
                    "output_dir": st.output_dir,
                });
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client.soulsmod_action(payload).map_err(|e| e.to_string())
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()))
                    },
                    |r| Message::SoulsMod(SoulsModMessage::MapExportedToStudio3D(r)),
                )
            }
            SoulsModMessage::MapExportedToStudio3D(res) => {
                self.state.soulsmod_studio.busy = false;
                match res {
                    Ok(v) => {
                        self.state.soulsmod_studio.last_error = None;
                        if let Some(obj_path) = v["obj_path"].as_str().map(ToOwned::to_owned) {
                            let mid = v["map_id"].as_str().unwrap_or("");
                            let aeg = v["asset_instances_loaded"].as_u64().unwrap_or(0);
                            let tris = v["total_triangles"].as_u64().unwrap_or(0);
                            let texs = v["textures_embedded"].as_u64().unwrap_or(0);
                            let tiles_cnt = v["tiles_merged"]
                                .as_array()
                                .map(|a| a.len())
                                .unwrap_or(1);
                            let sidecar = v["sidecar_path"]
                                .as_str()
                                .map(ToOwned::to_owned)
                                .unwrap_or_else(|| format!("{obj_path}.soulsmod_map.json"));
                            let map_label = if tiles_cnt > 1 {
                                format!("艾尔登法环 · 3×3 全景 {mid} ({tiles_cnt} 区块)")
                            } else {
                                format!("艾尔登法环 · {mid}")
                            };
                            self.state.soulsmod_studio.last_exported_obj = Some(obj_path.clone());
                            self.state.soulsmod_studio.map_sidecar_path = Some(sidecar);
                            self.state.soulsmod_studio.map_3d_label = map_label.clone();

                            // Load directly into SoulsMod's embedded quick3d WGPU viewport (staying inside SoulsMod!)
                            let mut map_vp = Studio3DState::default();
                            map_vp.scene = qa_3d_core::Scene3D::new(&map_label);
                            map_vp.scene.show_grid = false;
                            map_vp.scene.show_gizmo = false;
                            let path = std::path::Path::new(&obj_path);
                            let load_res = qa_3d_core::import_glb_into_scene(path, &mut map_vp.scene, 24.0);
                            match load_res {
                                Ok(report) => {
                                    map_vp.scene.select_one(None);
                                    map_vp.scene.bump_revision();
                                    if report.bounds.is_valid() {
                                        map_vp.scene.camera.frame_bounds(report.bounds, 16.0 / 9.0);
                                        map_vp.initial_camera = Some(map_vp.scene.camera);
                                    }
                                    if self.state.graphics.software() {
                                        if let Ok(rgba) = qa_3d_renderer::render_scene_offscreen_rgba(&map_vp.scene, 960, 540) {
                                            map_vp.offscreen_frame = Some(iced::widget::image::Handle::from_rgba(960, 540, rgba));
                                            map_vp.offscreen_sig = map_vp.visual_signature();
                                        }
                                    }
                                    self.state.soulsmod_studio.map_3d = Some(Box::new(map_vp));
                                    self.state.soulsmod_studio.active_tab = "maps".into();
                                    self.state.soulsmod_studio.status_text = format!(
                                        "{map_label} 已加载进法环专用 3D 视口（{aeg} 建筑/树木 · {texs} 张贴图 · {tris} 面）"
                                    );
                                }
                                Err(err) => {
                                    self.state.soulsmod_studio.last_error = Some(format!("加载地图 GLB 失败：{err:#}"));
                                }
                            }
                        }
                    }
                    Err(e) => {
                        self.state.soulsmod_studio.last_error = Some(e);
                    }
                }
                Task::none()
            }
            SoulsModMessage::MapViewportOrbit(dx, dy) => {
                if let Some(ref mut vp) = self.state.soulsmod_studio.map_3d {
                    vp.scene.camera.orbit(dx, dy);
                    self.refresh_soulsmod_map_offscreen();
                }
                Task::none()
            }
            SoulsModMessage::MapViewportPan(dx, dy) => {
                if let Some(ref mut vp) = self.state.soulsmod_studio.map_3d {
                    vp.scene.camera.pan(dx, dy);
                    self.refresh_soulsmod_map_offscreen();
                }
                Task::none()
            }
            SoulsModMessage::MapViewportZoom(delta) => {
                if let Some(ref mut vp) = self.state.soulsmod_studio.map_3d {
                    vp.scene.camera.zoom(delta);
                    self.refresh_soulsmod_map_offscreen();
                }
                Task::none()
            }
            SoulsModMessage::MapViewportSetShading(mode) => {
                if let Some(ref mut vp) = self.state.soulsmod_studio.map_3d {
                    vp.scene.shading = mode;
                    vp.scene.bump_revision();
                    self.refresh_soulsmod_map_offscreen();
                }
                Task::none()
            }
            SoulsModMessage::MapViewportResetView => {
                if let Some(ref mut vp) = self.state.soulsmod_studio.map_3d {
                    if let Some(cam) = vp.initial_camera {
                        vp.scene.camera = cam;
                        self.refresh_soulsmod_map_offscreen();
                    }
                }
                Task::none()
            }
            SoulsModMessage::OpenCurrentMapInStudio3D => {
                if let Some(obj_path) = self.state.soulsmod_studio.last_exported_obj.clone() {
                    let title = self.state.soulsmod_studio.map_3d_label.clone();
                    self.state.active_dock = ActiveDock::Studio3D;
                    self.state.last_office_dock = Some(ActiveDock::Studio3D);
                    self.state.studio_home_slot = None;
                    let _ = self.update_studio3d(Studio3DMessage::Edit(
                        qa_3d_core::Edit::NewScene {
                            title: Some(if title.is_empty() { "艾尔登法环地图".into() } else { title }),
                        },
                    ));
                    self.state.studio3d.scene.show_grid = false;
                    let state = &mut self.state.studio3d;
                    state.import_asset_request = state.import_asset_request.wrapping_add(1);
                    let request = state.import_asset_request;
                    let doc_gen = state.document_generation;
                    let task = self.update_studio3d(Studio3DMessage::ImportAssetPath {
                        request,
                        doc_gen,
                        path: Some(obj_path),
                    });
                    self.state.studio3d.scene.select_one(None);
                    return task;
                }
                Task::none()
            }
            SoulsModMessage::InjectFromStudio3DModel => {
                let target_node = self
                    .state
                    .studio3d
                    .scene
                    .selected_node()
                    .or_else(|| self.state.studio3d.scene.nodes.first())
                    .cloned();
                let Some(node) = target_node else {
                    self.state.soulsmod_studio.last_error = Some("通用 Studio3D 当前没有可导出的 3D 模型".into());
                    return Task::none();
                };
                let mut isolated = qa_3d_core::Scene3D::new(&node.name);
                isolated.textures = self.state.studio3d.scene.textures.clone();
                let mut local_node = node.clone();
                local_node.parent_id = None;
                local_node.instances.clear();
                local_node.transform = qa_3d_core::Transform3D::default();
                isolated.nodes.push(local_node);
                let tmp_glb = std::env::temp_dir().join(format!("qa_souls_from_studio3d_{}.glb", node.id));
                if let Err(err) = qa_3d_core::export_scene_glb(&isolated, &tmp_glb) {
                    self.state.soulsmod_studio.last_error = Some(format!("从 Studio3D 导出模型失败：{err:#}"));
                    return Task::none();
                }
                self.state.soulsmod_studio.inject_model_path = tmp_glb.to_string_lossy().replace('\\', "/");
                self.trigger_soulsmod_custom_inject()
            }
            SoulsModMessage::InjectCustomModelFile => {
                self.trigger_soulsmod_custom_inject()
            }
            SoulsModMessage::InjectCustomModelDone(res) => {
                self.state.soulsmod_studio.inject_busy = false;
                match res {
                    Ok(v) => {
                        let aid = v["asset_id"].as_str().unwrap_or("AEG099_901");
                        let mid = v["map_id"].as_str().unwrap_or("");
                        let tris = v["triangle_count"].as_u64().unwrap_or(0);
                        let pos = v["position"].as_array();
                        let px = pos.and_then(|a| a.first()).and_then(|x| x.as_f64()).unwrap_or(0.0);
                        let py = pos.and_then(|a| a.get(1)).and_then(|x| x.as_f64()).unwrap_or(0.0);
                        let pz = pos.and_then(|a| a.get(2)).and_then(|x| x.as_f64()).unwrap_or(0.0);
                        let msg = format!(
                            "已灌入法环 {mid} ✓（{aid} · {tris} 面 · [{px:.1}, {py:.1}, {pz:.1}] · 已写入 geombnd/regulation/msb）"
                        );
                        self.state.soulsmod_studio.last_error = None;
                        self.state.soulsmod_studio.status_text = msg.clone();
                        return self.notify_toast(msg, false);
                    }
                    Err(e) => {
                        self.state.soulsmod_studio.last_error = Some(format!("灌入失败：{e}"));
                    }
                }
                Task::none()
            }
        }
    }

    fn fetch_param_rows(&mut self) -> Task<Message> {
        let Some(client) = self.state.client.clone() else {
            return Task::none();
        };
        let Some(table) = self.state.soulsmod_studio.selected_table.clone() else {
            return Task::none();
        };
        let source = self.state.soulsmod_studio.param_source.clone();
        let query = self.state.soulsmod_studio.row_query.clone();
        let filter = self.state.soulsmod_studio.row_filter.clone();
        let offset = self.state.soulsmod_studio.row_offset;
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    client
                        .soulsmod_action(json!({
                            "action": "param_list_rows",
                            "table": table,
                            "source": source,
                            "query": query,
                            "filter": filter,
                            "offset": offset,
                            "limit": ROW_PAGE_SIZE,
                        }))
                        .map_err(|e| e.to_string())
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()))
            },
            |r| Message::SoulsMod(SoulsModMessage::RowListLoaded(r)),
        )
    }

    fn fetch_param_row_detail(&mut self, table: String, row_id: i64) -> Task<Message> {
        let Some(client) = self.state.client.clone() else {
            return Task::none();
        };
        let source = self.state.soulsmod_studio.param_source.clone();
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    client
                        .soulsmod_action(json!({
                            "action": "param_get_row",
                            "table": table,
                            "row_id": row_id,
                            "source": source,
                        }))
                        .map_err(|e| e.to_string())
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()))
            },
            |r| Message::SoulsMod(SoulsModMessage::RowDetailLoaded(r)),
        )
    }

    fn run_param_mutation(&mut self, payload: Value) -> Task<Message> {
        let Some(client) = self.state.client.clone() else {
            return Task::none();
        };
        self.state.soulsmod_studio.busy = true;
        self.state.soulsmod_studio.last_error = None;
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    client.soulsmod_action(payload).map_err(|e| e.to_string())
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()))
            },
            |r| Message::SoulsMod(SoulsModMessage::ParamMutationDone(r)),
        )
    }

    fn refresh_soulsmod_map_offscreen(&mut self) {
        if !self.state.graphics.software() {
            return;
        }
        if let Some(ref mut vp) = self.state.soulsmod_studio.map_3d {
            let sig = vp.visual_signature();
            if vp.offscreen_sig == sig && vp.offscreen_frame.is_some() {
                return;
            }
            if let Ok(rgba) = qa_3d_renderer::render_scene_offscreen_rgba(&vp.scene, 960, 540) {
                vp.offscreen_frame = Some(iced::widget::image::Handle::from_rgba(960, 540, rgba));
                vp.offscreen_sig = sig;
            }
        }
    }

    fn trigger_soulsmod_custom_inject(&mut self) -> Task<Message> {
        let Some(client) = self.state.client.clone() else {
            return Task::none();
        };
        let st = &mut self.state.soulsmod_studio;
        let model_path = st.inject_model_path.trim().to_owned();
        if model_path.is_empty() {
            st.last_error = Some("请先填写 .glb/.obj 模型路径，或点击「取通用 Studio3D 当前模型一键灌入」".into());
            return Task::none();
        }
        let px: f32 = st.inject_pos_x.trim().parse().unwrap_or(0.0);
        let py: f32 = st.inject_pos_y.trim().parse().unwrap_or(0.0);
        let pz: f32 = st.inject_pos_z.trim().parse().unwrap_or(0.0);
        let ry: f32 = st.inject_yaw.trim().parse().unwrap_or(0.0);
        let sc: f32 = st.inject_scale.trim().parse::<f32>().unwrap_or(1.0).max(0.05);
        st.inject_busy = true;
        st.last_error = None;
        st.status_text = format!("正在编译自定义模型为 {} (FLVER2+TPF+MSB) 并写入 {}…", st.inject_asset_id, st.map_id);
        let payload = json!({
            "action": "inject_custom_model",
            "model_path": model_path,
            "map_id": st.map_id,
            "asset_id": st.inject_asset_id,
            "position": [px, py, pz],
            "rotation": [0.0, ry, 0.0],
            "scale": [sc, sc, sc],
            "bake_scale_into_flver": true,
            "collision_template": st.inject_collision_tpl,
            "update_regulation": true,
            "vanilla_dir": st.vanilla_dir,
            "mod_a_dir": st.mod_a_dir,
            "output_dir": st.output_dir,
        });
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    client.soulsmod_action(payload).map_err(|e| e.to_string())
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()))
            },
            |r| Message::SoulsMod(SoulsModMessage::InjectCustomModelDone(r)),
        )
    }
}

fn find_configured_regulation(st: &SoulsModStudioState) -> Option<String> {
    for raw in [&st.output_dir, &st.mod_a_dir, &st.mod_b_dir, &st.vanilla_dir] {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let base = std::path::Path::new(trimmed);
        for candidate in [base.join("mod").join("regulation.bin"), base.join("regulation.bin")] {
            if candidate.is_file() {
                return Some(candidate.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    None
}

fn find_hks_file(dir: &str) -> Option<String> {
    let trimmed = dir.trim();
    if trimmed.is_empty() {
        return None;
    }
    let base = std::path::Path::new(trimmed);
    for cand in [
        base.join("mod").join("action").join("script").join("c0000.hks"),
        base.join("action").join("script").join("c0000.hks"),
    ] {
        if cand.is_file() {
            return Some(cand.to_string_lossy().replace('\\', "/"));
        }
    }
    None
}
