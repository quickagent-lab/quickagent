//! Pure-Rust FromSoftware / Elden Ring Mod Studio plugin (`qa-plugin-soulsmod`).
//!
//! Unifies `regulation.bin` (AES-256-CBC + DCX + BND4 + PARAM + Paramdex),
//! HKS/Lua 3-way function merging + Havok memory-slot & `SpEffect` conflict auditing,
//! container unpack/repack, and ModEngine2 pack generation into one AI-drivable pipeline.

pub mod bhd5;
pub mod bnd4;
pub mod dcx;
pub mod diagnose;
pub mod flver;
pub mod flver_writer;
pub mod hks_audit;
pub mod map_catalog;
pub mod msb;
pub mod msb_writer;
pub mod pipeline;
pub mod regulation;
pub mod routes;
pub mod tpf;
pub mod workspace;

pub use workspace::{SoulsModSnapshot, SoulsModWorkspace, global_workspace};

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};

    #[test]
    fn bnd4_and_dflt_dcx_roundtrip() {
        let tc = dcx::ExternalToolchain::default();
        let archive = bnd4::Bnd4Archive {
            version: "07D7R6".into(),
            format: 0x16,
            extended: 0,
            unicode: true,
            big_endian: false,
            bit_big_endian: true,
            files: vec![
                bnd4::Bnd4Entry {
                    id: 0,
                    flags: 0x40,
                    name: "SpEffectParam.param".into(),
                    data: vec![1, 2, 3, 4, 5, 6, 7, 8],
                },
                bnd4::Bnd4Entry {
                    id: 1,
                    flags: 0x40,
                    name: "action/script/c0000.hks".into(),
                    data: b"function Idle_onUpdate()\nend\n".to_vec(),
                },
            ],
        };
        let raw_bnd = archive.write();
        let dcx_bytes = dcx::compress_dcx(&raw_bnd, &dcx::DcxCodec::Dflt, &tc).unwrap();
        assert!(dcx::is_dcx(&dcx_bytes));
        let (decompressed, codec) = dcx::decompress_dcx(&dcx_bytes, &tc).unwrap();
        assert_eq!(codec, dcx::DcxCodec::Dflt);
        let reparsed = bnd4::Bnd4Archive::parse(&decompressed).unwrap();
        assert_eq!(reparsed.files.len(), 2);
        assert_eq!(reparsed.files[0].name, "SpEffectParam.param");
        assert_eq!(reparsed.files[1].data, b"function Idle_onUpdate()\nend\n");
    }

    #[test]
    fn regulation_aes_crypto_roundtrip() {
        let plain = b"DCX\0hello-elden-ring-regulation-payload-test-1234567890";
        let enc = regulation::encrypt_regulation_bytes(plain).unwrap();
        assert_ne!(&enc[16..20], b"DCX\0");
        let dec = regulation::decrypt_regulation_bytes(&enc).unwrap();
        assert!(dec.starts_with(plain));
    }

    #[test]
    fn hks_auditor_catches_memory_slot_clash_ride_dismount_loss_and_missing_speffect() {
        let vanilla = r#"
function RideIdle_onUpdate()
    SetVariable("RideState", 1)
    if env(100) == TRUE then
        Fire("W_RideDismount")
    end
end
"#;
        let mod_a = r#"
function RideIdle_onUpdate()
    SetVariable("RideState", 1)
    act(AddSpEffect, 8000200)
    if env(100) == TRUE then
        Fire("W_RideDismount")
    end
end
"#;
        let mod_b = r#"
function RideIdle_onUpdate()
    SetVariable("RideState", 7)
    act(AddSpEffect, 150812)
end
"#;
        let mut known_sp = BTreeSet::new();
        known_sp.insert(8000200);
        // Prefer B drops W_RideDismount and references 150812 which is missing from known_sp!
        let (merged, report) =
            hks_audit::audit_and_merge_hks(Some(vanilla), mod_a, mod_b, "b", Some(&known_sp));
        assert_eq!(report.conflicting_functions.len(), 1);
        assert!(report.conflicting_functions[0].is_critical_state);
        assert!(
            report
                .memory_slot_clashes
                .iter()
                .any(|c| c.variable == "RideState" && c.severity == "critical"),
            "expected critical RideState clash: {:?}",
            report.memory_slot_clashes
        );
        assert!(
            report
                .redline_warnings
                .iter()
                .any(|w| w.category == "ride_dismount"),
            "expected ride_dismount loss warning: {:?}",
            report.redline_warnings
        );
        assert!(
            report
                .redline_warnings
                .iter()
                .any(|w| w.category == "speffect_missing"),
            "expected speffect_missing warning: {:?}",
            report.redline_warnings
        );

        // Surgical function replacement fixes it and passes Lua balance check
        let fixed_fn = r#"function RideIdle_onUpdate()
    SetVariable("RideState", 1)
    act(AddSpEffect, 8000200)
    act(AddSpEffect, 150812)
    if env(100) == TRUE then
        Fire("W_RideDismount")
    end
end"#;
        let fixed = hks_audit::replace_hks_function(&merged, "RideIdle_onUpdate", fixed_fn).unwrap();
        assert!(fixed.contains("W_RideDismount"));
        assert!(fixed.contains("150812"));
    }

    #[test]
    fn param_table_roundtrip_and_3way_merge_with_id_remap() {
        let make_row = |id: i64, name: &str, v: u8| regulation::ParamRow {
            id,
            name: name.into(),
            data: vec![v, 0, 0, 0],
        };
        let mut rows_v = BTreeMap::new();
        rows_v.insert(100, make_row(100, "VanillaEffect", 1));
        let mut rows_a = rows_v.clone();
        rows_a.insert(100, make_row(100, "ModAEffect", 2));
        rows_a.insert(200, make_row(200, "OnlyA", 9));
        let mut rows_b = rows_v.clone();
        rows_b.insert(100, make_row(100, "ModBEffect", 7));
        rows_b.insert(300, make_row(300, "OnlyB", 5));

        let mk_table = |rows| regulation::ParamTable {
            param_name: "SpEffectParam".into(),
            param_type: "SP_EFFECT_PARAM_ST".into(),
            format2d: 0x06,
            format2e: 0x01,
            paramdef_data_version: 5,
            paramdef_format_version: 2,
            row_size: 4,
            rows,
            raw_header_tail: vec![0; 0x40],
        };

        let bytes = mk_table(rows_a.clone()).write();
        let reparsed = regulation::ParamTable::parse("SpEffectParam".into(), &bytes).unwrap();
        assert_eq!(reparsed.rows.len(), 2);
        assert_eq!(reparsed.rows[&100].name, "ModAEffect");
        assert_eq!(reparsed.rows[&200].data[0], 9);

        let mk_reg = |rows| regulation::RegulationFile {
            codec: dcx::DcxCodec::Dflt,
            bnd4: bnd4::Bnd4Archive {
                version: "07D7R6".into(),
                format: 0x16,
                extended: 0,
                unicode: true,
                big_endian: false,
                bit_big_endian: true,
                files: vec![],
            },
            tables: BTreeMap::from([("SpEffectParam".into(), mk_table(rows))]),
            dirty_tables: BTreeSet::new(),
        };

        let mut remaps = BTreeMap::new();
        remaps.insert("SpEffectParam".into(), BTreeMap::from([(100, 990100)]));
        let (merged, report) = regulation::merge_regulations(
            Some(&mk_reg(rows_v)),
            &mk_reg(rows_a),
            &mk_reg(rows_b),
            "a",
            &remaps,
            None,
        );
        assert_eq!(report.conflict_rows, 0);
        let sp = &merged.tables["SpEffectParam"];
        assert!(sp.rows.contains_key(&100));
        assert!(sp.rows.contains_key(&200));
        assert!(sp.rows.contains_key(&300));
        assert!(sp.rows.contains_key(&990100));
    }

    #[test]
    fn clean_path_display_strips_windows_verbatim_prefix() {
        let p = std::path::Path::new(r"\\?\D:\downloads\Main-5494\regulation.bin");
        assert_eq!(
            dcx::clean_path_display(p),
            "D:/downloads/Main-5494/regulation.bin"
        );
    }

    #[test]
    fn live_real_elden_ring_mods_parse_and_audit_when_present() {
        let mod_a = std::path::Path::new(r"D:\downloads\Main-5494-0-06-1745012445");
        let reg_path = mod_a.join(r"mod\regulation.bin");
        if !reg_path.is_file() {
            return;
        }
        let tc = dcx::discover_toolchain(&[std::path::PathBuf::from(r"D:\downloads")]);
        println!("Discovered toolchain: {tc:?}");
        assert!(tc.oo2core_dll.is_some(), "oo2core_6_win64.dll should be found");
        assert!(tc.libzstd_dll.is_some(), "libzstd.dll should be found");
        assert!(tc.paramdex_path.is_some(), "Paramdex should be found");

        let reg = regulation::RegulationFile::load(&reg_path, &tc)
            .expect("parse real Elden Ring regulation.bin");
        println!("Parsed real regulation.bin: codec={:?}, tables={}", reg.codec, reg.tables.len());
        assert!(reg.tables.len() > 100, "expected >100 PARAM tables, got {}", reg.tables.len());
        let sp = reg.tables.get("SpEffectParam").expect("SpEffectParam present");
        println!("SpEffectParam: rows={}, row_size={}, type={}", sp.rows.len(), sp.row_size, sp.param_type);
        assert!(sp.rows.len() > 1000);

        if let Some(pd) = tc.paramdex_path.as_deref() {
            let layout = regulation::load_paramdef(pd, &sp.param_type)
                .expect("load Paramdex SpEffectParam.xml");
            let first_row = sp.rows.values().next().unwrap();
            let decoded = layout.decode_row(first_row, 16);
            println!("Decoded Paramdex row {} ({}): {} fields -> {:?}", first_row.id, first_row.name, decoded.len(), decoded);
            assert!(!decoded.is_empty());

            let (wl_lua, wl_count) = regulation::generate_weapon_id_list_lua(&reg, pd)
                .expect("auto-generate WeaponIDList.lua from EquipParamWeapon");
            println!("Auto-generated WeaponIDList.lua: {} weapons ({} bytes)", wl_count, wl_lua.len());
            assert!(wl_count > 3000, "expected >3000 weapons, got {wl_count}");
            assert!(wl_lua.contains("WeaponIDList = {"));
        }

        // Also test real KRAK (.behbnd.dcx) and DFLT (.anibnd.dcx) BND4 containers!
        let beh = mod_a.join(r"mod\chr\c0000.behbnd.dcx");
        if beh.is_file() {
            let m = pipeline::inspect_container_file("chr/c0000.behbnd.dcx", "mod_a", &beh, &tc)
                .expect("parse real KRAK c0000.behbnd.dcx");
            println!("c0000.behbnd.dcx: codec={}, entries={}", m.codec, m.entry_count);
            assert!(m.entry_count > 0);
        }
        let ani = mod_a.join(r"mod\chr\c0000.anibnd.dcx");
        if ani.is_file() {
            let m = pipeline::inspect_container_file("chr/c0000.anibnd.dcx", "mod_a", &ani, &tc)
                .expect("parse real DFLT c0000.anibnd.dcx");
            println!("c0000.anibnd.dcx: codec={}, entries={}", m.codec, m.entry_count);
            assert!(m.entry_count > 0);
        }

        // Also test real 53,000-line HKS signal & memory-slot auditor!
        let hks_a = std::fs::read_to_string(mod_a.join(r"mod\action\script\c0000.hks")).unwrap();
        let hks_b_path = std::path::Path::new(r"D:\downloads\merged_c0000.hks");
        if hks_b_path.is_file() {
            let hks_b = std::fs::read_to_string(hks_b_path).unwrap();
            let known_sp: BTreeSet<i64> = sp.rows.keys().copied().collect();
            let (_, rep) = hks_audit::audit_and_merge_hks(None, &hks_a, &hks_b, "a", Some(&known_sp));
            println!(
                "Real HKS audit: lines={}/{}, funcs={}, conflicts={}, mem_clashes={}, redlines={}",
                rep.mod_a_lines,
                rep.mod_b_lines,
                rep.total_functions,
                rep.conflicting_functions.len(),
                rep.memory_slot_clashes.len(),
                rep.redline_warnings.len()
            );
            assert!(rep.total_functions > 100);
        }
    }

    #[test]
    fn simulate_convergence_plus_vizzo_006_when_present() {
        let conv_dir = std::path::Path::new(r"D:\BaiduNetdiskDownload\法魂与弹刀合并");
        let vizzo_dir = std::path::Path::new(r"D:\downloads\Main-5494-0-06-1745012445");
        if !conv_dir.is_dir() || !vizzo_dir.is_dir() {
            return;
        }
        let tc = dcx::discover_toolchain(&[std::path::PathBuf::from(r"D:\downloads")]);
        let cfg = pipeline::ModProjectConfig {
            vanilla_dir: None,
            mod_a_dir: Some(dcx::clean_path_display(conv_dir)),
            mod_b_dir: Some(dcx::clean_path_display(vizzo_dir)),
            output_dir: None,
            mod_a_label: "法魂+旧弹刀".into(),
            mod_b_label: "VIZZO 弹刀 0.06".into(),
            toolchain: tc,
        };
        let scan = pipeline::scan_mod_registry(&cfg).expect("simulate scan");
        println!(
            "SIMULATION: total_assets={}, conflicts={}, regA_tables={}, regB_tables={}, containers={}",
            scan.total_assets,
            scan.conflict_assets,
            scan.regulation_a_tables.len(),
            scan.regulation_b_tables.len(),
            scan.containers.len()
        );
        for a in scan.assets.iter().filter(|a| a.status == "conflict") {
            println!("  [CONFLICT ASSET] ({}) {}", a.category, a.rel_path);
        }
        if let Some(ref pm) = scan.param_merge_preview {
            println!(
                "PARAM 2-WAY PREVIEW: total_tables={}, touched_tables={}, auto_merged_rows={}, conflict_rows={}",
                pm.total_tables, pm.touched_tables, pm.auto_merged_rows, pm.conflict_rows
            );
            for t in pm.tables.iter().take(12) {
                println!(
                    "  [PARAM] {}: +A={} +B={} conflicts={}",
                    t.param_name, t.added_in_a, t.added_in_b, t.conflicting_row_ids.len()
                );
            }
        }
        if let Some(ref ha) = scan.hks_audit {
            println!(
                "HKS AUDIT: lines={}/{}, funcs={}, conflicts={}, mem_clashes={}, redlines={}",
                ha.mod_a_lines,
                ha.mod_b_lines,
                ha.total_functions,
                ha.conflicting_functions.len(),
                ha.memory_slot_clashes.len(),
                ha.redline_warnings.len()
            );
            for c in ha.conflicting_functions.iter().take(15) {
                println!(
                    "  [HKS CONFLICT] {} (critical={}, vars={:?}, sp={:?})",
                    c.function_name, c.is_critical_state, c.touches_memory_slots, c.touches_speffects
                );
            }
            for cl in ha.memory_slot_clashes.iter().take(10) {
                println!("  [MEM CLASH] {} ({}): {}", cl.variable, cl.severity, cl.reason);
            }
            for w in ha.redline_warnings.iter().take(8) {
                println!("  [REDLINE] [{}] {}: {}", w.category, w.title, w.detail);
            }
        }
    }

    #[test]
    fn param_field_edit_bitfields_and_csv_roundtrip() {
        let xml = r#"<PARAMDEF>
            <ParamType>TEST_PARAM_ST</ParamType>
            <Fields>
                <Field Def="s32 atk = 100" />
                <Field Def="f32 scale = 1.5" />
                <Field Def="u8 flagA:1" />
                <Field Def="u8 flagB:3" />
                <Field Def="u8 flagC:4" />
                <Field Def="u16 stamina = 40" />
            </Fields>
        </PARAMDEF>"#;
        let layout = regulation::parse_paramdef_xml(xml).unwrap();
        let mut table = regulation::ParamTable {
            param_name: "TestParam".into(),
            param_type: "TEST_PARAM_ST".into(),
            format2d: 0x06,
            format2e: 0x01,
            paramdef_data_version: 1,
            paramdef_format_version: 0,
            row_size: 11,
            rows: BTreeMap::new(),
            raw_header_tail: vec![0u8; 0x40],
        };
        table.rows.insert(
            1000,
            regulation::ParamRow {
                id: 1000,
                name: "Moonveil".into(),
                data: vec![0u8; 11],
            },
        );
        let mut edits = serde_json::Map::new();
        edits.insert("atk".into(), serde_json::json!(250));
        edits.insert("scale".into(), serde_json::json!(2.25));
        edits.insert("flagA".into(), serde_json::json!(1));
        edits.insert("flagB".into(), serde_json::json!(5));
        edits.insert("flagC".into(), serde_json::json!(9));
        edits.insert("stamina".into(), serde_json::json!(75));

        let applied = layout
            .apply_field_edits(table.rows.get_mut(&1000).unwrap(), &edits)
            .unwrap();
        assert_eq!(applied, 6);

        let full = layout.decode_row_full(&table.rows[&1000]);
        let map: BTreeMap<String, String> = full
            .into_iter()
            .map(|f| (f.name, f.value_str))
            .collect();
        assert_eq!(map["atk"], "250");
        assert_eq!(map["scale"], "2.25");
        assert_eq!(map["flagA"], "1");
        assert_eq!(map["flagB"], "5");
        assert_eq!(map["flagC"], "9");
        assert_eq!(map["stamina"], "75");

        // CSV export + import into a brand new row
        let csv = regulation::export_table_csv(&table, &layout, None);
        assert!(csv.contains("ID;Name;atk;scale;flagA;flagB;flagC;stamina"));
        assert!(csv.contains("1000;Moonveil;250;2.25;1;5;9;75"));
        let csv_with_new = format!("{csv}2000;RiversOfBlood;310;1.5;0;3;7;90\n");
        let (upd, ins) = regulation::import_table_csv(&mut table, &layout, &csv_with_new).unwrap();
        assert_eq!(upd, 1);
        assert_eq!(ins, 1);
        let full2 = layout.decode_row_full(&table.rows[&2000]);
        let map2: BTreeMap<String, String> = full2.into_iter().map(|f| (f.name, f.value_str)).collect();
        assert_eq!(map2["atk"], "310");
        assert_eq!(map2["flagB"], "3");
        assert_eq!(map2["stamina"], "90");
    }

    #[test]
    fn flver2_extract_real_convergence_weapon_to_obj() {
        let wp = std::path::Path::new(r"D:\downloads\ConvergenceER-3.0.4\ConvergenceER\mod\parts\wp_a_0104.partsbnd.dcx");
        if !wp.is_file() {
            return;
        }
        let tc = dcx::discover_toolchain(&[
            std::path::PathBuf::from(r"E:\SteamLibrary\steamapps\common\ELDEN RING\Game"),
            std::path::PathBuf::from(r"D:\downloads"),
        ]);
        let out = std::env::temp_dir().join("qa_soulsmod_test_wp_a_0104.obj");
        let rep = flver::extract_flver_to_obj(wp, None, &out, &tc).expect("extract FLVER2 weapon");
        println!(
            "FLVER2 EXTRACT OK: {} -> {} verts, {} tris, {} meshes, {} bones, bbox={:?}..{:?}",
            rep.entry_name, rep.vertex_count, rep.triangle_count, rep.mesh_count, rep.bone_count, rep.bbox_min, rep.bbox_max
        );
        assert!(rep.vertex_count > 50);
        assert!(rep.triangle_count > 50 && rep.triangle_count < rep.vertex_count * 10);
        assert!(out.is_file());
        let _ = std::fs::remove_file(&out);

        let chr = std::path::Path::new(r"D:\downloads\ConvergenceER-3.0.4\ConvergenceER\mod\chr\c2030.chrbnd.dcx");
        if chr.is_file() {
            let out_c = std::env::temp_dir().join("qa_soulsmod_test_c2030.obj");
            let rep_c = flver::extract_flver_to_obj(chr, None, &out_c, &tc).expect("extract FLVER2 character");
            println!(
                "FLVER2 CHR OK: {} -> {} verts, {} tris, {} meshes, {} bones",
                rep_c.entry_name, rep_c.vertex_count, rep_c.triangle_count, rep_c.mesh_count, rep_c.bone_count
            );
            assert!(rep_c.vertex_count > 500);
            assert!(rep_c.triangle_count > 500 && rep_c.triangle_count < rep_c.vertex_count * 10);
            let _ = std::fs::remove_file(&out_c);
        }
    }

    #[test]
    fn bnd4_extended_4_hash_table_matches_fromsoft_spec() {
        assert_eq!(bnd4::from_path_hash("a"), 0x0000_072C);
        assert_eq!(bnd4::from_path_hash("ab"), 0x0001_09BE);
        assert_eq!(
            bnd4::from_path_hash(r"N:\GR\data\INTERROOT_win64\chr\c0000\hkx\Behaviors\c0000.hkx"),
            0xA423_FD81
        );
        assert_eq!(
            bnd4::from_path_hash(r"N:\GR\data\INTERROOT_win64\param\GameParam\SpEffectParam.param"),
            0x38FF_FB4D
        );
        assert_eq!(
            bnd4::from_path_hash(r"N:\GR\data\INTERROOT_win64\param\GameParam\EquipParamWeapon.param"),
            0x68BD_2727
        );
        assert_eq!(bnd4::from_path_hash("SpEffectParam.param"), 0xE34C_3817);

        let archive = bnd4::Bnd4Archive {
            version: "07D7R6".into(),
            format: 0x2E,
            extended: 4,
            unicode: true,
            big_endian: false,
            bit_big_endian: true,
            files: vec![
                bnd4::Bnd4Entry {
                    id: 0,
                    flags: 0x40,
                    name: r"N:\GR\data\INTERROOT_win64\param\GameParam\SpEffectParam.param".into(),
                    data: vec![1, 2, 3, 4],
                },
                bnd4::Bnd4Entry {
                    id: 1,
                    flags: 0x40,
                    name: r"N:\GR\data\INTERROOT_win64\param\GameParam\EquipParamWeapon.param".into(),
                    data: vec![5, 6, 7, 8, 9],
                },
            ],
        };
        let bytes = archive.write();
        assert_eq!(bytes[0x32], 4, "BND4 header Extended byte must be 4");
        let reparsed = bnd4::Bnd4Archive::parse(&bytes).unwrap();
        assert_eq!(reparsed.extended, 4);
        assert_eq!(reparsed.files.len(), 2);
        assert_eq!(reparsed.files[1].data, vec![5, 6, 7, 8, 9]);
    }

    #[test]
    fn diagnose_catches_bad_dcx_mid_bom_corrupt_float_and_dummy_trap() {
        let tmp = std::env::temp_dir().join(format!(
            "qa_soulsmod_diag_synth_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        let mod_dir = tmp.join("mod");
        std::fs::create_dir_all(mod_dir.join("action/script/modules/modding/deflection/tables"))
            .unwrap();
        std::fs::create_dir_all(mod_dir.join("chr")).unwrap();

        // 1. Mid-file UTF-8 BOM in c9997.hks (freezes all enemies!)
        let mut c9997 = b"-- injected header\r\n".to_vec();
        c9997.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
        c9997.extend_from_slice(b"function Update()\nend\n");
        std::fs::write(mod_dir.join("action/script/c9997.hks"), &c9997).unwrap();

        // 2. Corrupt -1.7e38 float in EquipParamWeapon.hks
        std::fs::write(
            mod_dir.join("action/script/modules/modding/deflection/tables/EquipParamWeapon.hks"),
            "EquipParamWeapon = { [100] = { LIGHTNING = -170141183460469231731687303715884105728 } }\n",
        )
        .unwrap();

        // 3. _G dummy metatable trap (`DelayCount == nil`) in DeflectionHelpers.hks
        std::fs::write(
            mod_dir.join("action/script/modules/modding/deflection/DeflectionHelpers.hks"),
            "function DelayCall()\n    if DelayCount == nil then DelayCount = 0 end\nend\n",
        )
        .unwrap();

        // 4. Bad DCX_ZSTD container with 0x40..0x44 = 0x00000000 instead of 0x00010100
        let mut bad_dcx = vec![0u8; 0x58];
        bad_dcx[0..4].copy_from_slice(b"DCX\0");
        bad_dcx[0x24..0x28].copy_from_slice(b"ZSTD");
        // leave 0x40..0x44 as 0 (broken magic!)
        std::fs::write(mod_dir.join("chr/c0000.behbnd.dcx"), &bad_dcx).unwrap();

        let tc = dcx::ExternalToolchain::default();
        let report = diagnose::diagnose_mod_pack(&tmp, None, None, &tc);

        let container_check = report
            .checks
            .iter()
            .find(|c| c.id == "container_integrity")
            .unwrap();
        assert_eq!(
            container_check.severity, "error",
            "expected bad DCX ZSTD 0x40 magic to be flagged as error: {container_check:?}"
        );

        let hks_check = report
            .checks
            .iter()
            .find(|c| c.id == "hks_lua_hygiene")
            .unwrap();
        assert_eq!(
            hks_check.severity, "error",
            "expected mid-file BOM + corrupt float to be flagged as error: {hks_check:?}"
        );
        let joined = hks_check.details.join("\n");
        assert!(joined.contains("BOM"), "should mention mid-file BOM: {joined}");
        assert!(
            joined.contains("17014118") || joined.contains("浮点") || joined.contains("corrupt") || joined.contains("1e38"),
            "should mention corrupt float: {joined}"
        );
        assert!(
            joined.contains("DelayCount") || joined.contains("dummy") || joined.contains("nil"),
            "should mention _G dummy metatable trap: {joined}"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn diagnose_real_merged_pack_when_present() {
        let pack = std::path::Path::new(r"D:\downloads\Convergence304-Deflection114-Merged");
        if !pack.is_dir() {
            return;
        }
        let vanilla = std::path::Path::new(r"E:\SteamLibrary\steamapps\common\ELDEN RING\Game");
        let mod_a = std::path::Path::new(r"D:\downloads\ConvergenceER-3.0.4\ConvergenceER");
        let tc = dcx::discover_toolchain(&[
            vanilla.to_path_buf(),
            std::path::PathBuf::from(r"D:\downloads"),
        ]);
        let report = diagnose::diagnose_mod_pack(
            pack,
            vanilla.is_dir().then_some(vanilla),
            mod_a.is_dir().then_some(mod_a),
            &tc,
        );
        println!(
            "LIVE DIAGNOSE: overall={}, err={}, warn={}, ok={}, exe={:?}",
            report.overall_status,
            report.error_count,
            report.warning_count,
            report.passed_count,
            report.game_exe_info
        );
        for c in &report.checks {
            println!("  [{}] {}: {}", c.severity, c.title, c.summary);
            for d in c.details.iter().take(4) {
                println!("      - {d}");
            }
        }
        assert_eq!(
            report.error_count, 0,
            "verified playable merged pack should have 0 blocking errors: {:#?}",
            report.checks
        );
    }

    #[test]
    fn zero_unpack_bhd5_vfs_reads_vanilla_dlc_and_convergence_when_present() {
        let game_dir = std::path::Path::new(r"E:\SteamLibrary\steamapps\common\ELDEN RING\Game");
        if !game_dir.join("eldenring.exe").is_file() || !game_dir.join("Data0.bhd").is_file() {
            return;
        }
        let mod_a = std::path::Path::new(r"D:\downloads\ConvergenceER-3.0.4\ConvergenceER");
        let t0 = std::time::Instant::now();
        let vfs = bhd5::EldenVfs::mount(
            game_dir,
            mod_a.is_dir().then_some(mod_a),
            None,
        )
        .expect("mount zero-unpack EldenVfs");
        let st = vfs.status();
        println!(
            "ZERO-UNPACK VFS MOUNTED in {} ms: {:.2} GB across {} archives, {} vanilla entries",
            t0.elapsed().as_millis(),
            st.total_bdt_gb,
            st.archives.len(),
            st.total_vanilla_entries
        );
        for a in &st.archives {
            println!("  [{}] salt={} entries={} size={:.1} MB", a.name, a.salt, a.entry_count, a.bdt_size_mb);
        }
        assert!(st.total_vanilla_entries > 40_000, "expected >40k vanilla BHD5 entries");

        // 1. Stream Midra's Manse MSB directly from Vanilla DLC.bdt (0 GB disk unpack!)
        let tc = dcx::discover_toolchain(&[game_dir.to_path_buf()]);
        let (van_msb, src) = vfs
            .read_vanilla_only("map/mapstudio/m28_00_00_00.msb.dcx")
            .expect("stream m28_00_00_00.msb.dcx directly from DLC.bdt");
        println!("Streamed vanilla Midra's Manse MSB from {src:?}: {} bytes", van_msb.len());
        assert!(dcx::is_dcx(&van_msb), "decrypted BDT bytes must start with DCX magic");
        let doc = msb::MsbeDocument::from_dcx_bytes(&van_msb, &tc).expect("parse vanilla m28_00_00_00 MSB");
        let sum = doc.summarize("m28_00_00_00", "vanilla", None, 4);
        println!(
            "Vanilla m28_00_00_00: models={}, parts={}, regions={}, coll_disable_torrent={}",
            sum.model_count, sum.part_count, sum.region_count, sum.collision_disable_torrent_count
        );
        assert!(sum.part_count > 1000);

        // 2. Stream full Midra's Manse MapPieces + AEG Architecture FLVER2 meshes straight from DLC/Data1.bdt!
        let out_obj = std::env::temp_dir().join("qa_zero_unpack_m28_preview.obj");
        let exp = msb::export_map_scene_for_studio3d(
            &vfs,
            "m28_00_00_00",
            &out_obj,
            16,
            220,
            true,
            true,
            14.0,
            &tc,
        )
        .expect("zero-unpack Studio3D map export");
        println!(
            "ZERO-UNPACK STUDIO3D MAP EXPORT: src={} pieces={} aeg_models={} aeg_inst={} regions={} enemies={} verts={} tris={} scale={:.4}",
            exp.msb_source,
            exp.map_pieces_loaded,
            exp.asset_models_decoded,
            exp.asset_instances_loaded,
            exp.region_boxes_added,
            exp.enemy_markers_added,
            exp.total_vertices,
            exp.total_triangles,
            exp.scale_applied
        );
        assert!(exp.map_pieces_loaded >= 1, "expected at least 1 MapPiece FLVER2 streamed from BDT");
        assert!(exp.asset_instances_loaded >= 20, "expected architectural AEG assets streamed from BDT");
        assert!(exp.total_triangles > 10_000, "expected rich architectural triangles");
        let _ = std::fs::remove_file(&out_obj);
    }

    #[test]
    fn ai_smithbox_batch_audit_all_634_convergence_maps_and_roundtrip_patch() {
        let conv = std::path::Path::new(r"D:\downloads\ConvergenceER-3.0.4\ConvergenceER");
        if !conv.join("mod/map/mapstudio").is_dir() {
            return;
        }
        let tc = dcx::discover_toolchain(&[
            std::path::PathBuf::from(r"E:\SteamLibrary\steamapps\common\ELDEN RING\Game"),
            std::path::PathBuf::from(r"D:\downloads"),
        ]);

        // 1. Multi-core dry-run scan across ALL 634 Convergence 3.0.4 maps!
        let rep = msb::batch_process_maps(
            conv,
            None,
            "unlock_riding_everywhere",
            None,
            None,
            true,
            &tc,
        )
        .expect("batch scan all 634 Convergence maps");
        println!(
            "AI SMITHBOX BATCH SCAN ({} ms): scanned={} maps, affected={} maps, HorseRideOverride(Block)={}, Collision(DisableTorrent)={}",
            rep.elapsed_ms,
            rep.scanned_maps,
            rep.affected_maps,
            rep.total_horse_block_regions,
            rep.total_collision_disable_torrent
        );
        for h in rep.hits.iter().take(10) {
            println!(
                "  [{}] horse_block={} coll_disable_torrent={}",
                h.map_id, h.horse_block_regions_patched, h.collision_disable_torrent_patched
            );
        }
        assert!(rep.scanned_maps >= 600);
        assert!(rep.total_horse_block_regions > 0, "expected HorseRideOverride Block cubes");
        assert!(rep.total_collision_disable_torrent > 0, "expected Collision DisableTorrent floors");

        // 2. Real lossless write + re-parse roundtrip in temp dir on m11_10_00_00 + m28_00_00_00!
        let tmp_out = std::env::temp_dir().join(format!("qa_msb_patch_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_out);
        let patch_rep = msb::batch_process_maps(
            conv,
            Some(&tmp_out),
            "unlock_riding_everywhere",
            Some("m28_00_00_00"),
            None,
            false,
            &tc,
        )
        .expect("patch m28_00_00_00");
        assert_eq!(patch_rep.affected_maps, 1);
        let patched_file = tmp_out.join("mod/map/mapstudio/m28_00_00_00.msb.dcx");
        assert!(patched_file.is_file());
        let reparsed = msb::MsbeDocument::load_file(&patched_file, &tc).expect("reparse patched m28");
        let after = reparsed.summarize("m28_00_00_00", "patched", None, 2);
        assert_eq!(after.horse_block_regions, 0, "all HorseRideOverride Block cubes must be cleared");
        assert_eq!(after.collision_disable_torrent_count, 0, "all Collision.DisableTorrent must be cleared");
        let _ = std::fs::remove_dir_all(&tmp_out);
    }

    #[test]
    fn tpf_bc1_and_textured_castle_morne_glb_when_present() {
        // 1. Offline pure-Rust synthetic BC1 4x4 DDS decode unit test (always runs on CI!)
        let mut dds = vec![0u8; 128 + 8];
        dds[0..4].copy_from_slice(b"DDS ");
        dds[12..16].copy_from_slice(&4u32.to_le_bytes()); // height
        dds[16..20].copy_from_slice(&4u32.to_le_bytes()); // width
        dds[28..32].copy_from_slice(&1u32.to_le_bytes()); // mips
        dds[80..84].copy_from_slice(&0x4u32.to_le_bytes()); // DDPF_FOURCC
        dds[84..88].copy_from_slice(b"DXT1");
        // c0 = pure green (0x07E0), c1 = pure red (0xF800) -> opaque 4-color block
        dds[128..130].copy_from_slice(&0xF800u16.to_le_bytes());
        dds[130..132].copy_from_slice(&0x07E0u16.to_le_bytes());
        dds[132..136].copy_from_slice(&0x5555_0000u32.to_le_bytes()); // top 8 red, bottom 8 green
        let decoded = tpf::decode_dds_to_rgba(&dds, 256).expect("decode synthetic DXT1 DDS");
        assert_eq!((decoded.width, decoded.height), (4, 4));
        assert_eq!(&decoded.rgba[0..4], &[255, 0, 0, 255]);
        assert_eq!(&decoded.rgba[8 * 4..8 * 4 + 4], &[0, 255, 0, 255]);

        // 2. Live zero-unpack Castle Morne (m60_43_31_00 + m60_21_15_01) textured GLB export!
        let game_dir = std::path::Path::new(r"E:\SteamLibrary\steamapps\common\ELDEN RING\Game");
        if !game_dir.join("eldenring.exe").is_file() || !game_dir.join("Data0.bhd").is_file() {
            return;
        }
        let mod_a = std::path::Path::new(r"D:\downloads\ConvergenceER-3.0.4\ConvergenceER");
        let vfs = bhd5::EldenVfs::mount(game_dir, mod_a.is_dir().then_some(mod_a), None).unwrap();
        let tc = dcx::discover_toolchain(&[game_dir.to_path_buf()]);
        let out_glb = std::env::temp_dir().join("qa_test_castle_morne_textured.glb");
        let t0 = std::time::Instant::now();
        let rep = msb::export_map_scene_for_studio3d(
            &vfs,
            "m60_43_31_00",
            &out_glb,
            24,
            4000,
            true,
            false,
            18.0,
            &tc,
        )
        .expect("export textured Castle Morne GLB");
        let glb_mb = std::fs::metadata(&out_glb).unwrap().len() as f64 / (1024.0 * 1024.0);
        println!(
            "CASTLE MORNE TEXTURED GLB ({} ms, {:.2} MB): companion={:?} pieces={} aeg_inst={} mats={} texs={} tris={} scale={:.5} bbox={:?}..{:?}",
            t0.elapsed().as_millis(),
            glb_mb,
            rep.companion_tile_merged,
            rep.map_pieces_loaded,
            rep.asset_instances_loaded,
            rep.materials_count,
            rep.textures_embedded,
            rep.total_triangles,
            rep.scale_applied,
            rep.bbox_min,
            rep.bbox_max
        );
        assert_eq!(rep.companion_tile_merged.as_deref(), Some("m60_21_15_01"));
        assert!(rep.textures_embedded >= 15, "expected >=15 real Elden Ring PBR textures embedded, got {}", rep.textures_embedded);
        assert!(rep.scale_applied > 0.01 && rep.scale_applied < 1.0, "bbox must not be squashed by outlier vertices: scale={}", rep.scale_applied);
        assert!(rep.total_triangles > 40_000, "expected rich Castle Morne geometry");
        let _ = std::fs::remove_file(&out_glb);
    }

    #[test]
    fn region_3x3_castle_morne_stitch_when_present() {
        let game_dir = std::path::Path::new(r"E:\SteamLibrary\steamapps\common\ELDEN RING\Game");
        if !game_dir.join("eldenring.exe").is_file() || !game_dir.join("Data0.bhd").is_file() {
            return;
        }
        let mod_a = std::path::Path::new(r"D:\downloads\ConvergenceER-3.0.4\ConvergenceER");
        let vfs = bhd5::EldenVfs::mount(game_dir, mod_a.is_dir().then_some(mod_a), None).unwrap();
        let tc = dcx::discover_toolchain(&[game_dir.to_path_buf()]);
        let out_glb = std::env::temp_dir().join("qa_test_castle_morne_3x3.glb");
        let t0 = std::time::Instant::now();
        let rep = msb::export_map_region_for_studio3d(
            &vfs,
            "m60_43_31_00",
            &out_glb,
            64,
            12000,
            true,
            false,
            24.0,
            1,
            &tc,
        )
        .expect("export 3x3 Castle Morne GLB");
        let glb_mb = std::fs::metadata(&out_glb).unwrap().len() as f64 / (1024.0 * 1024.0);
        println!(
            "CASTLE MORNE 3x3 GLB ({} ms, {:.2} MB): tiles={} ({:?}) companion={:?} pieces={} aeg_inst={} unique_aeg={} mats={} texs={} tris={} scale={:.5}",
            t0.elapsed().as_millis(),
            glb_mb,
            rep.tiles_merged.len(),
            rep.tiles_merged,
            rep.companion_tile_merged,
            rep.map_pieces_loaded,
            rep.asset_instances_loaded,
            rep.asset_models_decoded,
            rep.materials_count,
            rep.textures_embedded,
            rep.total_triangles,
            rep.scale_applied,
        );
        assert!(
            rep.tiles_merged.len() >= 5,
            "expected >=5 populated contiguous tiles around Castle Morne, got {:?}",
            rep.tiles_merged
        );
        assert!(
            rep.tiles_merged.iter().any(|t| t == "m60_43_30_00"),
            "must include southern Morne Moangrave boss beach m60_43_30_00"
        );
        assert!(
            rep.tiles_merged.iter().any(|t| t == "m60_43_32_00"),
            "must include northern Castle Morne Approach m60_43_32_00"
        );
        assert!(
            rep.asset_instances_loaded >= 2500,
            "expected >=2500 GPU-instanced AEG objects across 3x3 region, got {}",
            rep.asset_instances_loaded
        );
        assert!(
            rep.scale_applied > 0.01 && rep.scale_applied < 1.0,
            "3x3 bbox must stay clean without outlier vertices: scale={}",
            rep.scale_applied
        );
        let _ = std::fs::remove_file(&out_glb);
    }

    #[test]
    fn flver2_tpf_compile_and_sidecar_coord_roundtrip_offline() {
        // 1. Verify Studio3D <-> Elden Ring 3x3 reverse coordinate mapping
        let sidecar = msb_writer::MapStudio3dSidecar {
            center_map_id: "m60_43_31_00".into(),
            tiles: vec![
                msb_writer::MapTileOffset { map_id: "m60_43_31_00".into(), offset_xz: [0.0, 0.0] },
                msb_writer::MapTileOffset { map_id: "m60_43_30_00".into(), offset_xz: [0.0, -256.0] },
                msb_writer::MapTileOffset { map_id: "m60_43_32_00".into(), offset_xz: [0.0, 256.0] },
            ],
            scale_applied: 0.03,
            world_center_offset: [12.0, -40.0, 8.0],
            fit_extent: 24.0,
        };
        let s3d = msb_writer::elden_ring_to_studio3d_coords(&sidecar, "m60_43_32_00", [15.5, 22.0, -30.25]);
        let resolved = msb_writer::studio3d_to_elden_ring_coords(
            &sidecar,
            s3d,
            [0.0, 45.0, 0.0],
            [0.06, 0.06, 0.06],
            true,
        );
        assert_eq!(resolved.target_map_id, "m60_43_32_00");
        assert!((resolved.tile_local_position[0] - 15.5).abs() < 1e-3);
        assert!((resolved.tile_local_position[1] - 22.0).abs() < 1e-3);
        assert!((resolved.tile_local_position[2] - (-30.25)).abs() < 1e-3);
        assert!((resolved.world_scale[0] - 2.0).abs() < 1e-3);

        // 2. Verify pure-Rust FLVER2 (v0x2001A) + DXT1 DDS + TPF\0 compile & parse roundtrip
        let mut rgba = Vec::with_capacity(64 * 64 * 4);
        for y in 0..64u8 {
            for x in 0..64u8 {
                rgba.extend_from_slice(&[235u8.saturating_sub(x / 2), 180u8.saturating_sub(y / 2), 48, 255]);
            }
        }
        let prim = flver_writer::CustomMeshPrimitive {
            name: "golden_obelisk".into(),
            positions: vec![
                [-1.0, 0.0, -1.0],
                [1.0, 0.0, -1.0],
                [1.0, 0.0, 1.0],
                [-1.0, 0.0, 1.0],
                [0.0, 4.0, 0.0],
            ],
            normals: Vec::new(),
            uvs: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.5, 0.5]],
            triangles: vec![[0, 1, 4], [1, 2, 4], [2, 3, 4], [3, 0, 4], [0, 2, 1], [0, 3, 2]],
            base_color: [0.95, 0.72, 0.22, 1.0],
            albedo_rgba: Some((64, 64, rgba)),
        };
        let (flver_bytes, tpf_bytes, bmin, bmax, vcnt, tcnt) =
            flver_writer::compile_primitives_to_flver2_and_tpf("aeg099_901", &[prim], [2.5, 2.5, 2.5])
                .expect("compile FLVER2 + TPF");
        assert_eq!(vcnt, 5);
        assert_eq!(tcnt, 6);
        assert!((bmin[0] - (-2.5)).abs() < 1e-4 && (bmax[1] - 10.0).abs() < 1e-4);

        // Round-trip parse our compiled FLVER2!
        let parsed = flver::Flver2SceneMesh::parse(&flver_bytes).expect("parse compiled FLVER2");
        assert_eq!(parsed.version, 0x2001A);
        assert_eq!(parsed.submeshes.len(), 1);
        assert_eq!(parsed.submeshes[0].positions.len(), 5);
        assert_eq!(parsed.submeshes[0].triangles.len(), 6);
        assert_eq!(parsed.submeshes[0].mtd_path, "C[AMSN].matxml");
        assert!(parsed.submeshes[0].albedo_tex_hint.as_deref().unwrap_or("").contains("aeg099_901_a"));

        // Round-trip parse our compiled TPF + DXT1 DDS!
        let tpf_entries = tpf::parse_tpf(&tpf_bytes).expect("parse compiled TPF");
        assert_eq!(tpf_entries.len(), 1);
        assert_eq!(tpf_entries[0].name, "aeg099_901_a");
        let dec = tpf::decode_dds_to_rgba(&tpf_entries[0].dds_bytes, 256).expect("decode compiled DXT1");
        assert_eq!((dec.width, dec.height), (64, 64));
        assert!(dec.rgba[0] > 180 && dec.rgba[1] > 120, "expected golden pixel albedo, got {:?}", &dec.rgba[0..4]);
    }

    #[test]
    fn end_to_end_inject_custom_model_into_castle_morne_when_present() {
        let game_dir = std::path::Path::new(r"E:\SteamLibrary\steamapps\common\ELDEN RING\Game");
        if !game_dir.join("eldenring.exe").is_file() || !game_dir.join("Data0.bhd").is_file() {
            return;
        }
        let mod_a = std::path::Path::new(r"D:\downloads\ConvergenceER-3.0.4\ConvergenceER");
        let vfs = bhd5::EldenVfs::mount(game_dir, mod_a.is_dir().then_some(mod_a), None).unwrap();
        let tc = dcx::discover_toolchain(&[game_dir.to_path_buf()]);

        let tmp = std::env::temp_dir().join("qa_test_inject_custom_aeg999");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        // Create a real custom 3D obelisk .obj (like one built in Studio3D)
        let obj_path = tmp.join("frenzied_sunflower_statue.obj");
        std::fs::write(
            &obj_path,
            "v -1.5 0.0 -1.5\nv 1.5 0.0 -1.5\nv 1.5 0.0 1.5\nv -1.5 0.0 1.5\nv 0.0 8.0 0.0\n\
             vt 0.0 0.0\nvt 1.0 0.0\nvt 1.0 1.0\nvt 0.0 1.0\nvt 0.5 0.5\n\
             f 1/1 2/2 5/5\nf 2/2 3/3 5/5\nf 3/3 4/4 5/5\nf 4/4 1/1 5/5\nf 1/1 3/3 2/2\nf 1/1 4/4 3/3\n",
        )
        .unwrap();

        let (orig_bytes, _) = vfs.read_file("map/mapstudio/m60_43_31_00.msb.dcx").unwrap();
        let orig_doc = msb::MsbeDocument::from_dcx_bytes(&orig_bytes, &tc).unwrap();
        let orig_parts = orig_doc.parts.len();
        let orig_models = orig_doc.models.len();
        let orig_regions = orig_doc.regions.len();

        let fallbacks: Vec<&std::path::Path> = if mod_a.is_dir() { vec![mod_a, game_dir] } else { vec![game_dir] };
        let rep = flver_writer::inject_custom_model_into_map(
            &vfs,
            &obj_path,
            &tmp,
            &fallbacks,
            "m60_43_31_00",
            "AEG099_901",
            Some("AEG099_901_Studio3D_001"),
            [12.5, 48.0, -18.25],
            [0.0, 35.0, 0.0],
            [1.0, 1.0, 1.0],
            true,
            0,
            Some("aeg099_001"),
            true,
            &tc,
        )
        .expect("inject custom Studio3D model into Castle Morne");

        println!(
            "CUSTOM MODEL INJECTED: asset={} row={} geombnd={} ({}B) reg_updated={} msb={}",
            rep.asset_id, rep.asset_param_row_id, rep.geombnd_path, rep.geombnd_bytes, rep.regulation_updated, rep.written_msb_path
        );
        assert_eq!(rep.asset_id, "AEG099_901");
        assert_eq!(rep.asset_param_row_id, 99901);
        assert!(std::path::Path::new(&rep.geombnd_path).is_file());
        assert!(std::path::Path::new(&rep.written_msb_path).is_file());
        assert!(rep.regulation_updated, "expected AssetEnvironmentGeometryParam row 99901 added");

        // Re-mount VFS with our output mod dir on top and verify lossless round-trip!
        let vfs2 = bhd5::EldenVfs::mount(game_dir, mod_a.is_dir().then_some(mod_a), Some(&tmp)).unwrap();
        let (new_msb_bytes, _) = vfs2.read_file("map/mapstudio/m60_43_31_00.msb.dcx").unwrap();
        let new_doc = msb::MsbeDocument::from_dcx_bytes(&new_msb_bytes, &tc).unwrap();
        assert_eq!(new_doc.regions.len(), orig_regions, "all original regions must stay intact");
        assert_eq!(new_doc.models.len(), orig_models + 1, "1 new AEG099_901 model appended");
        assert_eq!(new_doc.parts.len(), orig_parts + 1, "1 new AEG099_901 part appended");
        let added = new_doc.parts.last().unwrap();
        assert_eq!(added.name, "AEG099_901_Studio3D_001");
        assert_eq!(added.model_name.as_deref(), Some("AEG099_901"));
        assert!((added.position[0] - 12.5).abs() < 1e-3);
        assert!((added.position[1] - 48.0).abs() < 1e-3);
        assert!((added.position[2] - (-18.25)).abs() < 1e-3);

        // Verify the injected geombnd.dcx streams back out of VFS cleanly!
        let (geo_bytes, _) = vfs2.read_file("asset/aeg/aeg099/aeg099_901.geombnd.dcx").unwrap();
        let (bnd_raw, _) = dcx::decompress_dcx(&geo_bytes, &tc).unwrap();
        let bnd = bnd4::Bnd4Archive::parse(&bnd_raw).unwrap();
        assert_eq!(bnd.files.len(), 2);
        let flver_back = flver::Flver2SceneMesh::parse(&bnd.files[0].data).unwrap();
        assert_eq!(flver_back.submeshes[0].triangles.len(), 6);

        // Verify regulation.bin contains our registered AssetEnvironmentGeometryParam row 99901!
        let reg_path = std::path::Path::new(rep.regulation_path.as_deref().unwrap());
        let reg = regulation::RegulationFile::load(reg_path, &tc).unwrap();
        assert!(reg.tables["AssetEnvironmentGeometryParam"].rows.contains_key(&99901));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn map_catalog_lists_hundreds_of_maps_with_chinese_names_when_present() {
        // Offline sanity check on landmark naming
        let (name, region, lm) = map_catalog::describe_map_id("m60_43_31_00");
        assert!(name.contains("摩恩城") && region == "宁姆格福/啜泣半岛" && lm);
        let (name2, region2, lm2) = map_catalog::describe_map_id("m21_00_00_00");
        assert!(name2.contains("幽影城") && region2 == "DLC 黄金树幽影" && lm2);

        let game_dir = std::path::Path::new(r"E:\SteamLibrary\steamapps\common\ELDEN RING\Game");
        if !game_dir.join("eldenring.exe").is_file() || !game_dir.join("Data0.bhd").is_file() {
            return;
        }
        let mod_a = std::path::Path::new(r"D:\downloads\ConvergenceER-3.0.4\ConvergenceER");
        let vfs = bhd5::EldenVfs::mount(game_dir, mod_a.is_dir().then_some(mod_a), None).unwrap();
        let t0 = std::time::Instant::now();
        let rep = map_catalog::list_vfs_maps(&vfs, None, None, false, false);
        println!(
            "VFS MAP CATALOG ({} ms): total={} regions={:?} sample_top5={:?}",
            t0.elapsed().as_millis(),
            rep.total_maps,
            rep.region_counts,
            rep.maps.iter().take(5).map(|m| format!("{} {}", m.map_id, m.display_name)).collect::<Vec<_>>()
        );
        assert!(rep.total_maps >= 350, "expected >=350 Elden Ring maps, got {}", rep.total_maps);
        let search = map_catalog::list_vfs_maps(&vfs, Some("圣树"), None, false, false);
        assert!(search.maps.iter().any(|m| m.map_id == "m15_00_00_00"));
    }
}
