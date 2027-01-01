import 'package:flutter/material.dart';

import 'screens/home_shell.dart';
import 'screens/login_screen.dart';
import 'state/app_state.dart';

void main() {
  WidgetsFlutterBinding.ensureInitialized();
  runApp(const QuickAgentMobileApp());
}

class QuickAgentMobileApp extends StatefulWidget {
  const QuickAgentMobileApp({super.key});

  @override
  State<QuickAgentMobileApp> createState() => _QuickAgentMobileAppState();
}

class _QuickAgentMobileAppState extends State<QuickAgentMobileApp> {
  final AppState _state = AppState();

  @override
  void initState() {
    super.initState();
    _state.init();
  }

  @override
  void dispose() {
    _state.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AnimatedBuilder(
      animation: _state,
      builder: (context, _) {
        final p = _state.palette;
        final Widget rootScreen = !_state.initialized
            ? Scaffold(
                backgroundColor: p.bgPaper,
                body: Center(child: CircularProgressIndicator(color: p.brand)),
              )
            : (_state.isLoggedIn
                ? HomeShell(state: _state)
                : LoginScreen(state: _state));

        return MaterialApp(
          title: 'QuickAgent',
          debugShowCheckedModeBanner: false,
          theme: _state.tone.toThemeData(),
          builder: (context, child) {
            if (child == null) return const SizedBox.shrink();
            // On desktop/browser wide windows, render inside a crisp 412px mobile viewport
            // so the user immediately sees true mobile proportions without installing Android Studio.
            return LayoutBuilder(
              builder: (context, constraints) {
                if (constraints.maxWidth <= 520) return child;
                return Container(
                  color: _state.tone.isDark
                      ? const Color(0xFF0A0D0C)
                      : const Color(0xFFECEFED),
                  alignment: Alignment.center,
                  padding: const EdgeInsets.symmetric(vertical: 18),
                  child: Container(
                    width: 412,
                    height: constraints.maxHeight.clamp(680, 860),
                    decoration: BoxDecoration(
                      borderRadius: BorderRadius.circular(34),
                      border: Border.all(
                        color: const Color(0xFF202624),
                        width: 6,
                      ),
                      boxShadow: const [
                        BoxShadow(
                          color: Color(0x33000000),
                          blurRadius: 36,
                          offset: Offset(0, 14),
                        ),
                      ],
                    ),
                    clipBehavior: Clip.antiAlias,
                    child: child,
                  ),
                );
              },
            );
          },
          home: rootScreen,
        );
      },
    );
  }
}
