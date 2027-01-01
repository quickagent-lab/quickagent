import 'dart:convert';
import 'package:shared_preferences/shared_preferences.dart';

import '../models/hub_models.dart';
import '../theme/paper_tone.dart';

class StorageService {
  static const _kTone = 'qa_paper_tone';
  static const _kRemember = 'qa_hub_remember_login';
  static const _kProfiles = 'qa_hub_saved_profiles';
  static const _kActiveDevice = 'qa_hub_active_device';
  static const _kQuickBoxUri = 'qa_quickbox_vless_uri';
  static const _kQuickBoxEnabled = 'qa_quickbox_enabled';

  static const defaultPresets = <HubSavedProfile>[
    HubSavedProfile(
      label: 'anql.top (QuickBox)',
      server: 'http://10.254.0.1:41201',
      name: '梁辰',
      useQuickBox: true,
    ),
    HubSavedProfile(
      label: '内网 122 (OpenVPN)',
      server: 'http://192.168.99.122:14201',
      name: '梁辰',
      useQuickBox: false,
    ),
    HubSavedProfile(
      label: 'Vultr 洛杉矶 (QuickBox)',
      server: 'http://10.254.0.1:41201',
      name: '梁辰',
      useQuickBox: true,
    ),
  ];

  Future<String> loadQuickBoxUri() async {
    final sp = await SharedPreferences.getInstance();
    return sp.getString(_kQuickBoxUri) ?? '';
  }

  Future<void> saveQuickBoxUri(String uri) async {
    final sp = await SharedPreferences.getInstance();
    await sp.setString(_kQuickBoxUri, uri.trim());
  }

  Future<bool> loadQuickBoxEnabled() async {
    final sp = await SharedPreferences.getInstance();
    return sp.getBool(_kQuickBoxEnabled) ?? false;
  }

  Future<void> saveQuickBoxEnabled(bool enabled) async {
    final sp = await SharedPreferences.getInstance();
    await sp.setBool(_kQuickBoxEnabled, enabled);
  }

  Future<PaperTone> loadTone() async {
    final sp = await SharedPreferences.getInstance();
    return PaperTone.fromKey(sp.getString(_kTone));
  }

  Future<void> saveTone(PaperTone tone) async {
    final sp = await SharedPreferences.getInstance();
    await sp.setString(_kTone, tone.key);
  }

  Future<bool> loadRememberLogin() async {
    final sp = await SharedPreferences.getInstance();
    return sp.getBool(_kRemember) ?? true;
  }

  Future<void> saveRememberLogin(bool value) async {
    final sp = await SharedPreferences.getInstance();
    await sp.setBool(_kRemember, value);
  }

  Future<List<HubSavedProfile>> loadProfiles() async {
    final sp = await SharedPreferences.getInstance();
    final raw = sp.getString(_kProfiles);
    if (raw == null || raw.isEmpty) {
      return List<HubSavedProfile>.from(defaultPresets);
    }
    try {
      final list = (jsonDecode(raw) as List)
          .whereType<Map<String, dynamic>>()
          .map(HubSavedProfile.fromJson)
          .toList();
      return list.isEmpty ? List<HubSavedProfile>.from(defaultPresets) : list;
    } catch (_) {
      return List<HubSavedProfile>.from(defaultPresets);
    }
  }

  Future<void> saveProfiles(List<HubSavedProfile> profiles) async {
    final sp = await SharedPreferences.getInstance();
    await sp.setString(
      _kProfiles,
      jsonEncode(profiles.map((p) => p.toJson()).toList()),
    );
  }

  Future<HubDevice?> loadActiveDevice() async {
    final sp = await SharedPreferences.getInstance();
    final raw = sp.getString(_kActiveDevice);
    if (raw == null || raw.isEmpty) return null;
    try {
      final map = jsonDecode(raw);
      if (map is Map<String, dynamic>) {
        final d = HubDevice.fromJson(map);
        if (d.token.isNotEmpty && d.server.isNotEmpty) return d;
      }
    } catch (_) {}
    return null;
  }

  Future<void> saveActiveDevice(HubDevice? device) async {
    final sp = await SharedPreferences.getInstance();
    if (device == null) {
      await sp.remove(_kActiveDevice);
    } else {
      await sp.setString(_kActiveDevice, jsonEncode(device.toJson()));
    }
  }
}
