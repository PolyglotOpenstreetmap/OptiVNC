import 'dart:async';

// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:optivnc_mobile/src/rust/api.dart';
import 'package:optivnc_mobile/src/vnc/storage.dart';
import 'package:optivnc_mobile/src/vnc/viewer.dart';

/// Records what the viewer sends.
class FakeSession implements VncSession {
  final events = StreamController<SessionEvent>();
  final sent = <String>[];
  int acks = 0;
  bool disconnected = false;

  @override
  Stream<SessionEvent> listen() => events.stream;
  @override
  void ackFrame() => acks++;
  @override
  Future<void> disconnect() async => disconnected = true;
  @override
  void dispose() {}
  @override
  Future<void> pointerMove({required int x, required int y}) async =>
      sent.add('move $x,$y');
  @override
  Future<void> pointerButton({
    required int x,
    required int y,
    required PointerButton button,
    required bool down,
  }) async => sent.add('${button.name} ${down ? 'down' : 'up'} $x,$y');
  @override
  Future<void> pointerScroll({
    required int x,
    required int y,
    required int steps,
  }) async => sent.add('scroll $steps');
  @override
  Future<void> keyEvent({required int keysym, required bool down}) async =>
      sent.add('${down ? '+' : '-'}${keysym.toRadixString(16)}');
  @override
  Future<void> typeText({required String text}) async => sent.add('type $text');
  @override
  dynamic noSuchMethod(Invocation invocation) =>
      throw UnimplementedError('${invocation.memberName}');
}

void main() {
  late FakeSession session;
  bool? result;

  /// An 800x600 test view shows the 400x274 desktop at twice its size: the
  /// key bar takes 52 of the height.
  Future<void> open(WidgetTester tester) async {
    session = FakeSession();
    result = null;
    await tester.pumpWidget(
      MaterialApp(
        home: Builder(
          builder: (context) => TextButton(
            onPressed: () async => result = await Navigator.push<bool>(
              context,
              MaterialPageRoute(
                builder: (_) =>
                    VncViewer(session: session, host: VncHost('box', 5900)),
              ),
            ),
            child: const Text('open'),
          ),
        ),
      ),
    );
    await tester.tap(find.text('open'));
    await tester.pumpAndSettle();
    session.events.add(
      SessionEvent.frame(
        width: 400,
        height: 274,
        rgba: Uint8List(400 * 274 * 4),
      ),
    );
    // Decoding needs real time; what follows it runs on the test's clock.
    for (var i = 0; i < 100 && session.acks == 0; i++) {
      await tester.runAsync(
        () => Future<void>.delayed(const Duration(milliseconds: 5)),
      );
      await tester.pump();
    }
    expect(session.acks, 1);
    await tester.pumpAndSettle();
  }

  testWidgets('tap clicks and a long press right-clicks', (tester) async {
    await open(tester);
    await tester.tapAt(const Offset(200, 100));
    await tester.pump();
    expect(session.sent, ['move 100,50', 'left down 100,50', 'left up 100,50']);
    session.sent.clear();
    await tester.longPressAt(const Offset(200, 100));
    await tester.pump();
    expect(session.sent, [
      'move 100,50',
      'right down 100,50',
      'right up 100,50',
    ]);
  });

  testWidgets('one finger drags; a second finger lets go', (tester) async {
    await open(tester);
    final finger = await tester.startGesture(const Offset(200, 100));
    await finger.moveTo(const Offset(300, 200));
    await tester.pump();
    expect(session.sent.first, 'move 100,50');
    expect(session.sent[1], 'left down 100,50');
    expect(session.sent.last, 'move 150,100');
    final second = await tester.startGesture(
      const Offset(400, 200),
      pointer: 9,
    );
    await tester.pump();
    expect(session.sent.last, 'left up 150,100');
    await second.up();
    await finger.up();
    await tester.pump();
    expect(session.sent.last, 'left up 150,100');
  });

  testWidgets('two fingers scroll at full view and pan when zoomed', (
    tester,
  ) async {
    await open(tester);
    Future<void> two(Offset a, Offset b, Offset moveA, Offset moveB) async {
      final one = await tester.startGesture(a, pointer: 7);
      final two = await tester.startGesture(b, pointer: 8);
      for (var i = 1; i <= 10; i++) {
        await one.moveTo(a + moveA * (i / 10));
        await two.moveTo(b + moveB * (i / 10));
      }
      await one.up();
      await two.up();
      await tester.pump();
    }

    const a = Offset(300, 300);
    const b = Offset(400, 300);
    const up = Offset(0, -100);
    await two(a, b, up, up);
    final steps = session.sent
        .where((s) => s.startsWith('scroll'))
        .map((s) => int.parse(s.split(' ')[1]));
    expect(steps.fold(0, (x, y) => x + y), inInclusiveRange(3, 4));
    expect(session.sent.any((s) => s.contains('down')), false);

    session.sent.clear();
    await two(a, b, const Offset(-100, 0), const Offset(100, 0));
    await two(a, b, up, up);
    expect(session.sent, isEmpty);
    // Zoomed in, the same place on the glass is another place there.
    await tester.tapAt(const Offset(200, 100));
    await tester.pump();
    expect(session.sent.first, isNot('move 100,50'));
  });

  testWidgets('soft keyboard and key bar', (tester) async {
    await open(tester);
    await tester.tap(find.byTooltip('Show keyboard'));
    await tester.pump();
    const seed = '________________';
    tester.testTextInput.enterText('${seed}Hi');
    await tester.pump();
    expect(session.sent, ['type Hi']);
    session.sent.clear();
    tester.testTextInput.enterText('${seed}H');
    await tester.pump();
    expect(session.sent, ['+ff08', '-ff08']);
    session.sent.clear();
    await tester.testTextInput.receiveAction(TextInputAction.send);
    await tester.pump();
    expect(session.sent, ['+ff0d', '-ff0d']);
    session.sent.clear();
    await tester.tap(find.text('Ctrl'));
    await tester.pump();
    tester.testTextInput.enterText('${seed}HC');
    await tester.pump();
    expect(session.sent, ['+ffe3', '+63', '-63', '-ffe3']);
    session.sent.clear();
    // The modifier was for one key only.
    tester.testTextInput.enterText('${seed}HCx');
    await tester.pump();
    expect(session.sent, ['type x']);
  });

  testWidgets('hardware keyboard', (tester) async {
    await open(tester);
    await tester.sendKeyEvent(LogicalKeyboardKey.arrowUp);
    await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
    await tester.sendKeyEvent(LogicalKeyboardKey.keyC);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
    await tester.sendKeyEvent(LogicalKeyboardKey.keyA);
    await tester.pump();
    expect(session.sent, [
      '+ff52',
      '-ff52',
      '+ffe3',
      '+63',
      '-63',
      '-ffe3',
      'type a',
    ]);
  });

  testWidgets('a lost connection offers to reconnect', (tester) async {
    await open(tester);
    session.events.add(
      const SessionEvent.closed(error: VncFfiError.connectionClosed()),
    );
    await tester.pumpAndSettle();
    expect(find.text('Disconnected'), findsOneWidget);
    await tester.tap(find.text('Reconnect'));
    await tester.pumpAndSettle();
    expect(result, true);
    expect(session.disconnected, true);
  });

  testWidgets('Back asks before it disconnects', (tester) async {
    await open(tester);
    await tester.binding.handlePopRoute();
    await tester.pumpAndSettle();
    await tester.tap(find.text('Stay'));
    await tester.pumpAndSettle();
    expect(session.disconnected, false);
    await tester.binding.handlePopRoute();
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Disconnect'));
    await tester.pumpAndSettle();
    expect(result, false);
    expect(session.disconnected, true);
  });
}
