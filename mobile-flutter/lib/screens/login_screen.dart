import 'package:flutter/material.dart';

import '../models/hub_models.dart';
import '../services/quickbox_service.dart';
import '../state/app_state.dart';
import '../theme/paper_tone.dart';
import '../widgets/common_widgets.dart';

class LoginScreen extends StatefulWidget {
  final AppState state;
  const LoginScreen({super.key, required this.state});

  @override
  State<LoginScreen> createState() => _LoginScreenState();
}

class _LoginScreenState extends State<LoginScreen> {
  late final TextEditingController _serverCtrl;
  late final TextEditingController _nameCtrl;
  late final TextEditingController _pwdCtrl;
  late final TextEditingController _vlessCtrl;
  bool _obscure = true;
  bool _useQuickBox = false;

  @override
  void initState() {
    super.initState();
    final first = widget.state.savedProfiles.isNotEmpty
        ? widget.state.savedProfiles.first
        : const HubSavedProfile(
            server: 'http://10.254.0.1:41201',
            name: '梁辰',
            useQuickBox: true,
          );
    _serverCtrl = TextEditingController(text: first.server);
    _nameCtrl = TextEditingController(text: first.name);
    _pwdCtrl = TextEditingController(text: first.password);
    _useQuickBox = first.useQuickBox || widget.state.quickBoxEnabled;
    _vlessCtrl = TextEditingController(
      text: first.vlessUri.isNotEmpty
          ? first.vlessUri
          : widget.state.quickBoxUri,
    );
  }

  @override
  void dispose() {
    _serverCtrl.dispose();
    _nameCtrl.dispose();
    _pwdCtrl.dispose();
    _vlessCtrl.dispose();
    super.dispose();
  }

  void _applyProfile(HubSavedProfile profile) {
    _serverCtrl.text = profile.server;
    _nameCtrl.text = profile.name;
    _pwdCtrl.text = profile.password;
    _useQuickBox = profile.useQuickBox;
    if (profile.vlessUri.isNotEmpty) {
      _vlessCtrl.text = profile.vlessUri;
    }
    setState(() {});
  }

  Future<void> _submit() async {
    await widget.state.login(
      server: _serverCtrl.text,
      name: _nameCtrl.text,
      password: _pwdCtrl.text,
      useQuickBox: _useQuickBox,
      vlessUri: _vlessCtrl.text,
    );
  }

  @override
  Widget build(BuildContext context) {
    final s = widget.state;
    final p = s.palette;

    return Scaffold(
      backgroundColor: p.bgCanvas,
      body: StarrySkyBackdrop(
        palette: p,
        child: SafeArea(
          child: Center(
            child: SingleChildScrollView(
              padding: const EdgeInsets.symmetric(horizontal: 24, vertical: 24),
              child: ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 400),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Row(
                      children: [
                        const QLeafLogo(size: 42),
                        const SizedBox(width: 13),
                        Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(
                              'QuickAgent',
                              style: TextStyle(
                                color: p.ink1,
                                fontSize: 23,
                                fontWeight: FontWeight.w700,
                                letterSpacing: -0.5,
                              ),
                            ),
                            Text(
                              '云端 AI · 远程控电脑 · 团队聊天',
                              style: TextStyle(color: p.ink3, fontSize: 12.5),
                            ),
                          ],
                        ),
                      ],
                    ),
                    const SizedBox(height: 28),
                    Text(
                      '已记住的服务器',
                      style: TextStyle(
                        color: p.ink3,
                        fontSize: 12,
                        fontWeight: FontWeight.w500,
                      ),
                    ),
                    const SizedBox(height: 10),
                    Row(
                      children: List.generate(s.savedProfiles.take(2).length, (i) {
                        final prof = s.savedProfiles[i];
                        final selected =
                            _serverCtrl.text.trim() == prof.server.trim();
                        return Expanded(
                          child: Padding(
                            padding: EdgeInsets.only(right: i == 0 ? 10 : 0),
                            child: ShadowPaperCard(
                              palette: p,
                              active: selected,
                              color: selected ? p.brandMist : p.bgPaper,
                              radius: 16,
                              padding: const EdgeInsets.symmetric(
                                horizontal: 13,
                                vertical: 11,
                              ),
                              onTap: () => _applyProfile(prof),
                              child: Column(
                                crossAxisAlignment: CrossAxisAlignment.start,
                                children: [
                                  Row(
                                    children: [
                                      if (selected) ...[
                                        Container(
                                          width: 6,
                                          height: 6,
                                          decoration: BoxDecoration(
                                            color: p.brand,
                                            shape: BoxShape.circle,
                                          ),
                                        ),
                                        const SizedBox(width: 6),
                                      ],
                                      Expanded(
                                        child: Text(
                                          prof.displayLabel,
                                          overflow: TextOverflow.ellipsis,
                                          style: TextStyle(
                                            color: selected
                                                ? p.brandDeep
                                                : p.ink1,
                                            fontSize: 12.5,
                                            fontWeight: FontWeight.w600,
                                          ),
                                        ),
                                      ),
                                    ],
                                  ),
                                  const SizedBox(height: 3),
                                  Text(
                                    prof.server
                                        .replaceFirst('http://', '')
                                        .replaceFirst('https://', ''),
                                    overflow: TextOverflow.ellipsis,
                                    style: TextStyle(
                                      color: p.ink3,
                                      fontSize: 11,
                                      fontFamily: 'monospace',
                                    ),
                                  ),
                                ],
                              ),
                            ),
                          ),
                        );
                      }),
                    ),
                    const SizedBox(height: 20),
                    // Colorful 2.5D Server Icon Input (Borderless floating shadow)
                    _ShadowInputField(
                      palette: p,
                      controller: _serverCtrl,
                      hint: '服务器地址（如 http://192.168.99.122:41201）',
                      prefix: const QaAssetIcon(
                        'assets/ui/icon_server_25d.png',
                        size: 24,
                      ),
                      mono: true,
                    ),
                    const SizedBox(height: 12),
                    // Generic colorful 2.5D User Profile Icon Input
                    _ShadowInputField(
                      palette: p,
                      controller: _nameCtrl,
                      hint: '账号用户名',
                      prefix: const QaAssetIcon(
                        'assets/ui/icon_user_25d.png',
                        size: 24,
                      ),
                    ),
                    const SizedBox(height: 12),
                    // Colorful 2.5D Padlock Icon Input
                    _ShadowInputField(
                      palette: p,
                      controller: _pwdCtrl,
                      hint: '密码',
                      obscure: _obscure,
                      prefix: const QaAssetIcon(
                        'assets/ui/icon_password_25d.png',
                        size: 24,
                      ),
                      suffix: IconButton(
                        onPressed: () => setState(() => _obscure = !_obscure),
                        icon: Icon(
                          _obscure
                              ? Icons.visibility_off_outlined
                              : Icons.visibility_outlined,
                          size: 18,
                          color: p.ink3,
                        ),
                      ),
                      onSubmitted: (_) => _submit(),
                    ),
                    const SizedBox(height: 14),
                    // Built-in QuickBox Encrypted Tunnel Card (VLESS · Reality, app-local)
                    ShadowPaperCard(
                      palette: p,
                      active: _useQuickBox,
                      color: _useQuickBox ? p.brandMist : p.bgPaper,
                      radius: 18,
                      padding: const EdgeInsets.fromLTRB(14, 10, 12, 12),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Row(
                            children: [
                              Container(
                                width: 26,
                                height: 26,
                                decoration: BoxDecoration(
                                  color: _useQuickBox
                                      ? p.brand
                                      : p.bgCanvas,
                                  borderRadius: BorderRadius.circular(8),
                                ),
                                child: Icon(
                                  Icons.bolt_rounded,
                                  size: 16,
                                  color: _useQuickBox
                                      ? p.brandInk
                                      : p.brandDeep,
                                ),
                              ),
                              const SizedBox(width: 9),
                              Expanded(
                                child: Column(
                                  crossAxisAlignment: CrossAxisAlignment.start,
                                  children: [
                                    Text(
                                      'QuickBox 加密通道',
                                      style: TextStyle(
                                        color: _useQuickBox
                                            ? p.brandDeep
                                            : p.ink1,
                                        fontSize: 13,
                                        fontWeight: FontWeight.w600,
                                      ),
                                    ),
                                    Text(
                                      _useQuickBox
                                          ? 'VLESS · Reality 仅本 App 内加密，不抢手机 VPN'
                                          : '内网直连免代理（公网建议开启）',
                                      style: TextStyle(
                                        color: p.ink3,
                                        fontSize: 10.5,
                                      ),
                                    ),
                                  ],
                                ),
                              ),
                              Switch.adaptive(
                                value: _useQuickBox,
                                activeThumbColor: p.brand,
                                onChanged: (val) {
                                  setState(() {
                                    _useQuickBox = val;
                                    if (val &&
                                        _serverCtrl.text
                                            .contains('192.168.99.122')) {
                                      _serverCtrl.text =
                                          'http://10.254.0.1:41201';
                                    }
                                  });
                                },
                              ),
                            ],
                          ),
                          if (_useQuickBox) ...[
                            const SizedBox(height: 8),
                            Container(
                              padding: const EdgeInsets.symmetric(
                                horizontal: 11,
                                vertical: 2,
                              ),
                              decoration: BoxDecoration(
                                color: p.bgPaper,
                                borderRadius: BorderRadius.circular(12),
                                boxShadow: p.cardShadow,
                              ),
                              child: TextField(
                                key: const Key('login_vless_input'),
                                controller: _vlessCtrl,
                                maxLines: 2,
                                minLines: 1,
                                onChanged: (_) => setState(() {}),
                                style: TextStyle(
                                  color: p.ink1,
                                  fontSize: 11.5,
                                  fontFamily: 'monospace',
                                ),
                                decoration: InputDecoration(
                                  isDense: true,
                                  border: InputBorder.none,
                                  hintText: '粘贴 vless:// 或 qb:// 链接…',
                                  hintStyle: TextStyle(
                                    color: p.ink4,
                                    fontSize: 11.5,
                                  ),
                                ),
                              ),
                            ),
                            if (VlessEndpoint.tryParse(_vlessCtrl.text)
                                case final parsed?) ...[
                              const SizedBox(height: 6),
                              Row(
                                children: [
                                  Icon(
                                    Icons.verified_user_rounded,
                                    size: 13,
                                    color: p.brandDeep,
                                  ),
                                  const SizedBox(width: 5),
                                  Expanded(
                                    child: Text(
                                      '${parsed.protocolBadge} · ${parsed.host}:${parsed.port} (${parsed.displayLabel})',
                                      overflow: TextOverflow.ellipsis,
                                      style: TextStyle(
                                        color: p.brandDeep,
                                        fontSize: 11,
                                        fontWeight: FontWeight.w500,
                                      ),
                                    ),
                                  ),
                                ],
                              ),
                            ],
                          ],
                        ],
                      ),
                    ),
                    const SizedBox(height: 12),
                    Row(
                      children: [
                        InkWell(
                          onTap: () => s.setRememberLogin(!s.rememberLogin),
                          borderRadius: BorderRadius.circular(8),
                          child: Row(
                            mainAxisSize: MainAxisSize.min,
                            children: [
                              Container(
                                width: 18,
                                height: 18,
                                decoration: BoxDecoration(
                                  color: s.rememberLogin ? p.brand : p.bgPaper,
                                  borderRadius: BorderRadius.circular(6),
                                  boxShadow: p.cardShadow,
                                ),
                                child: s.rememberLogin
                                    ? Icon(
                                        Icons.check_rounded,
                                        size: 13,
                                        color: p.brandInk,
                                      )
                                    : null,
                              ),
                              const SizedBox(width: 8),
                              Text(
                                '记住服务器、密码与节点',
                                style: TextStyle(color: p.ink2, fontSize: 12.5),
                              ),
                            ],
                          ),
                        ),
                        const Spacer(),
                        Text(
                          _useQuickBox ? 'VLESS 加密直达' : '内网直连免代理',
                          style: TextStyle(
                            color: p.brandDeep,
                            fontSize: 11.5,
                            fontWeight: FontWeight.w500,
                          ),
                        ),
                      ],
                    ),
                    if (s.loginError != null) ...[
                      const SizedBox(height: 14),
                      ShadowPaperCard(
                        palette: p,
                        color: p.coralSoft,
                        radius: 14,
                        padding: const EdgeInsets.symmetric(
                          horizontal: 13,
                          vertical: 10,
                        ),
                        child: Text(
                          s.loginError!,
                          style: TextStyle(color: p.coral, fontSize: 12.5),
                        ),
                      ),
                    ],
                    const SizedBox(height: 22),
                    InkPillButton(
                      palette: p,
                      label: s.loginBusy ? '正在连接 Hub…' : '登录并连接',
                      fullWidth: true,
                      onTap: s.loginBusy ? null : _submit,
                    ),
                    const SizedBox(height: 12),
                    ShadowPaperCard(
                      palette: p,
                      color: p.bgPaper,
                      radius: 999,
                      padding: const EdgeInsets.symmetric(vertical: 11),
                      onTap: s.enterDemoMode,
                      child: Center(
                        child: Text(
                          '先看演示界面（离线体验全部页面）',
                          style: TextStyle(
                            color: p.ink2,
                            fontSize: 13,
                            fontWeight: FontWeight.w500,
                          ),
                        ),
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class _ShadowInputField extends StatelessWidget {
  final PaperPalette palette;
  final TextEditingController controller;
  final String hint;
  final Widget prefix;
  final Widget? suffix;
  final bool obscure;
  final bool mono;
  final ValueChanged<String>? onSubmitted;

  const _ShadowInputField({
    required this.palette,
    required this.controller,
    required this.hint,
    required this.prefix,
    this.suffix,
    this.obscure = false,
    this.mono = false,
    this.onSubmitted,
  });

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 4),
      decoration: BoxDecoration(
        color: palette.bgPaper,
        borderRadius: BorderRadius.circular(16),
        boxShadow: palette.cardShadow,
      ),
      child: Row(
        children: [
          prefix,
          const SizedBox(width: 11),
          Expanded(
            child: TextField(
              controller: controller,
              obscureText: obscure,
              onSubmitted: onSubmitted,
              style: TextStyle(
                color: palette.ink1,
                fontSize: 13.8,
                fontFamily: mono ? 'monospace' : null,
              ),
              decoration: InputDecoration(
                hintText: hint,
                hintStyle: TextStyle(color: palette.ink3, fontSize: 13),
                border: InputBorder.none,
              ),
            ),
          ),
          if (suffix != null) suffix!,
        ],
      ),
    );
  }
}
