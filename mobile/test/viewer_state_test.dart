// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:optivnc_mobile/src/vnc/storage.dart';
import 'package:optivnc_mobile/src/vnc/viewer.dart';

import 'support.dart';

void main() {
  late FakeVnc session;
  final nav = GlobalKey<NavigatorState>();

  Future<void> acked(WidgetTester tester, int count) async {
    for (var i = 0; i < 100 && session.acks < count; i++) {
      await tester.runAsync(() => Future<void>.delayed(never));
      await tester.pump();
    }
  }

  Future<void> open(WidgetTester tester, {bool viewOnly = false}) async {
    mockApp();
    session = FakeVnc();
    await tester.pumpWidget(
      MaterialApp(navigatorKey: nav, home: const Text('home')),
    );
    nav.currentState!.push<void>(
      MaterialPageRoute(
        builder: (_) => VncViewer(
          session: session,
          host: VncHost('box', 5900, viewOnly: viewOnly),
        ),
      ),
    );
    await tester.pumpAndSettle();
    session.frame();
    await acked(tester, 1);
    await tester.pumpAndSettle();
  }

  testWidgets('a finger down before the unlock does not click', (t) async {
    await open(t, viewOnly: true);
    final resting = await t.startGesture(const Offset(200, 100), pointer: 21);
    await t.longPress(find.text('Hold to unlock'), pointer: 22);
    await t.pump();
    expect(find.text('View only'), findsNothing);
    await resting.up();
    await t.pump();
    expect(session.sent, isEmpty);
  });

  testWidgets('AltGr characters are typed, not sent as Alt+key', (t) async {
    await open(t);
    await t.sendKeyDownEvent(LogicalKeyboardKey.altRight);
    await t.sendKeyEvent(LogicalKeyboardKey.keyQ, character: '@');
    await t.sendKeyUpEvent(LogicalKeyboardKey.altRight);
    await t.pump();
    expect(session.sent, ['type @']);
  });

  void lifecycle(WidgetTester t, List<AppLifecycleState> states) =>
      states.forEach(t.binding.handleAppLifecycleStateChanged);

  void leaveApp(WidgetTester t) => lifecycle(t, [
    AppLifecycleState.inactive,
    AppLifecycleState.hidden,
    AppLifecycleState.paused,
  ]);

  void returnToApp(WidgetTester t) => lifecycle(t, [
    AppLifecycleState.hidden,
    AppLifecycleState.inactive,
    AppLifecycleState.resumed,
  ]);

  testWidgets('Alt+Enter with the right Alt key stays a shortcut', (t) async {
    await open(t);
    await t.sendKeyDownEvent(LogicalKeyboardKey.altRight);
    await t.sendKeyEvent(LogicalKeyboardKey.enter, character: '\n');
    await t.sendKeyUpEvent(LogicalKeyboardKey.altRight);
    await t.pump();
    expect(session.sent, ['+ffe9', '+ff0d', '-ff0d', '-ffe9']);
  });

  testWidgets('back in the app nothing is sent until the picture is new', (
    t,
  ) async {
    await open(t);
    leaveApp(t);
    // Arrives in the background, so it may be old by the time it is seen.
    session.frame();
    await t.pump();
    returnToApp(t);
    await acked(t, 2);
    expect(session.acks, 2, reason: 'shown at once, not after 5 seconds');
    expect(session.refreshes, 1);
    expect(find.text('Updating the picture…'), findsOneWidget);
    await t.tapAt(const Offset(200, 100));
    await t.sendKeyEvent(LogicalKeyboardKey.enter);
    await t.tap(find.text('Esc'));
    await t.pump(const Duration(seconds: 1));
    expect(session.sent, isEmpty);

    // Only a new size, or an update from before the request.
    session.frame();
    await acked(t, 3);
    await t.tapAt(const Offset(200, 100));
    await t.pump(const Duration(seconds: 1));
    expect(session.sent, isEmpty);

    session.frame(refreshed: 1);
    await acked(t, 4);
    await t.pump();
    expect(find.text('Updating the picture…'), findsNothing);
    await t.tapAt(const Offset(200, 100));
    await t.pump();
    expect(session.sent, ['left down', 'left up']);
  });

  testWidgets('a finger down before the picture is new does not click', (
    t,
  ) async {
    await open(t);
    leaveApp(t);
    returnToApp(t);
    await t.pump();
    final early = await t.startGesture(const Offset(200, 100));
    session.frame(refreshed: 1);
    await acked(t, 2);
    await early.up();
    await t.pump(const Duration(seconds: 1));
    expect(session.sent, isEmpty);
  });

  testWidgets('each return to the app waits for its own picture', (t) async {
    await open(t);
    leaveApp(t);
    returnToApp(t);
    leaveApp(t);
    returnToApp(t);
    await t.pump();
    expect(session.refreshes, 2);
    session.frame(refreshed: 1);
    await acked(t, 2);
    await t.pump();
    expect(find.text('Updating the picture…'), findsOneWidget);
    session.frame(refreshed: 2);
    await acked(t, 3);
    await t.pump();
    expect(find.text('Updating the picture…'), findsNothing);
  });

  testWidgets('leaving the app lets go of a held button', (t) async {
    await open(t);
    final finger = await t.startGesture(const Offset(200, 100));
    await finger.moveTo(const Offset(300, 200));
    await t.pump();
    expect(session.sent, ['left down']);
    leaveApp(t);
    await t.pump();
    expect(session.sent, ['left down', 'left up']);
    returnToApp(t);
    await finger.up();
  });
}
