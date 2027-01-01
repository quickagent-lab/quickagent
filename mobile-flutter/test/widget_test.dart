import 'package:flutter_test/flutter_test.dart';
import 'package:quickagent_mobile/main.dart';

void main() {
  testWidgets('QuickAgent mobile app boots cleanly', (WidgetTester tester) async {
    await tester.pumpWidget(const QuickAgentMobileApp());
    await tester.pump();
    expect(find.byType(QuickAgentMobileApp), findsOneWidget);
  });
}
