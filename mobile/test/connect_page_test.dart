import 'dart:convert';

// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:optivnc_mobile/src/home.dart';
import 'package:optivnc_mobile/src/rust/api.dart';
import 'package:optivnc_mobile/src/rust/frb_generated.dart';
import 'package:optivnc_mobile/src/vnc/address.dart';
import 'package:optivnc_mobile/src/vnc/connect_page.dart';
import 'package:optivnc_mobile/src/vnc/storage.dart';
import 'package:optivnc_mobile/src/vnc/viewer.dart';

import 'support.dart';

void main() {
  final api = FakeApi();
  late List<bool> awake;
  setUpAll(() => OptiVncRust.initMock(api: api));
  setUp(() {
    savedVncHosts.value = const [];
    awake = mockApp();
    final view =
        TestWidgetsFlutterBinding.instance.platformDispatcher.views.first;
    view
      ..physicalSize = const Size(1000, 1400)
      ..devicePixelRatio = 1;
  });

  String password(WidgetTester t) => t
      .widget<TextField>(find.widgetWithText(TextField, 'Password'))
      .controller!
      .text;

  Future<void> connect(WidgetTester t) async {
    final button = find.widgetWithText(FilledButton, 'Connect');
    await t.ensureVisible(button);
    await t.tap(button);
    await t.pumpAndSettle();
  }

  testWidgets('removing a server also forgets the filled-in password', (
    t,
  ) async {
    final box = VncHost('box', 5900);
    final store = Store({
      'vnc.hosts': jsonEncode([box]),
      box.passwordKey: 'secret',
    });
    api.vnc = (_, _) async => FakeVnc();
    await t.pumpWidget(MaterialApp(home: VncConnectPage(onLink: () {})));
    await t.pumpAndSettle();
    final remove = find.byTooltip('Remove box:5900');
    await t.ensureVisible(remove);
    await t.tap(remove);
    await t.pumpAndSettle();
    await t.tap(find.text('Remove'));
    await t.pumpAndSettle();
    expect(store.values.containsKey(box.passwordKey), false);
    final left = password(t);
    await connect(t);
    expect(
      (left, store.values[box.passwordKey]),
      ('', null),
      reason: 'form after Remove, storage after the next Connect',
    );
  });

  testWidgets('a failed read does not wipe the saved servers', (t) async {
    final store = Store({
      'vnc.hosts': jsonEncode([VncHost('one', 5900), VncHost('two', 5900)]),
    })..failReads.add('vnc.hosts');
    api.vnc = (_, _) async => FakeVnc();
    await t.pumpWidget(MaterialApp(home: VncConnectPage(onLink: () {})));
    await t.pumpAndSettle();
    await t.enterText(find.widgetWithText(TextField, 'Host'), 'three');
    await connect(t);
    final hosts = [
      for (final h in jsonDecode(store.values['vnc.hosts']!) as List) h['host'],
    ];
    expect(hosts, ['three', 'one', 'two']);
  });

  testWidgets('storage that stays unreadable is explained', (t) async {
    Store({'vnc.hosts': '[]'}).unreadable.add('vnc.hosts');
    api.vnc = (_, _) async =>
        throw const VncFfiError.pinStoreUnavailable(target: 'box:5900');
    await t.pumpWidget(MaterialApp(home: VncConnectPage(onLink: () {})));
    await t.pumpAndSettle();
    expect(find.textContaining("clear this app's data"), findsOneWidget);
    expect(find.textContaining('PlatformException'), findsNothing);
    await t.enterText(find.widgetWithText(TextField, 'Host'), 'box');
    await connect(t);
    expect(find.textContaining('remove the server'), findsOneWidget);
  });

  testWidgets('the screen stays on after Reconnect', (t) async {
    Store({});
    final sessions = <FakeVnc>[];
    api.vnc = (_, _) async => (sessions..add(FakeVnc())).last;
    await t.pumpWidget(MaterialApp(home: VncConnectPage(onLink: () {})));
    await t.pumpAndSettle();
    await t.enterText(find.widgetWithText(TextField, 'Host'), 'box');
    await connect(t);
    expect(awake.last, true);
    sessions.last.events.add(const SessionEvent.closed());
    await t.pumpAndSettle();
    await t.tap(find.text('Reconnect'));
    await t.pumpAndSettle();
    expect(sessions.length, 2);
    expect(awake.last, true, reason: '$awake');
  });

  testWidgets('a link is not swallowed behind the SFTP page', (t) async {
    final box = VncHost('box', 5900);
    Store({
      'vnc.hosts': jsonEncode([box]),
    });
    await t.pumpWidget(MaterialApp(home: VncConnectPage(onLink: () {})));
    await t.pumpAndSettle();
    final files = find.byTooltip('Files on box (SFTP)');
    await t.ensureVisible(files);
    await t.tap(files);
    await t.pumpAndSettle();
    await sendLink('vnc://other');
    await t.pumpAndSettle();
    expect(
      find.textContaining('server from the link').hitTestable(),
      findsOneWidget,
    );
  });

  testWidgets('an unusable link leaves the open session alone', (t) async {
    Store({});
    final session = FakeVnc();
    api.vnc = (_, _) async => session;
    await t.pumpWidget(MaterialApp(home: VncConnectPage(onLink: () {})));
    await t.pumpAndSettle();
    await t.enterText(find.widgetWithText(TextField, 'Host'), 'box');
    await connect(t);
    expect(find.byType(VncViewer), findsOneWidget);
    await sendLink('vnc://%ff');
    await t.pumpAndSettle();
    expect(find.byType(VncViewer), findsOneWidget);
    expect(session.sent, isEmpty);
    expect(find.textContaining('no usable address'), findsOneWidget);
    // A usable one still replaces it.
    await sendLink('vnc://other');
    await t.pumpAndSettle();
    expect(find.byType(VncViewer), findsNothing);
    expect(session.sent, ['disconnect']);
  });

  testWidgets('an unusable link is reported on the SFTP tab too', (t) async {
    Store({});
    await t.pumpWidget(const MaterialApp(home: Home()));
    await t.pumpAndSettle();
    await t.tap(find.text('SFTP'));
    await t.pumpAndSettle();
    await sendLink('vnc://');
    await t.pumpAndSettle();
    expect(
      find.textContaining('no usable address').hitTestable(),
      findsOneWidget,
    );
  });

  testWidgets('a damaged list of servers does not stop saving', (t) async {
    final store = Store({'vnc.hosts': '[{'});
    api.vnc = (_, _) async => FakeVnc();
    await t.pumpWidget(MaterialApp(home: VncConnectPage(onLink: () {})));
    await t.pumpAndSettle();
    await t.enterText(find.widgetWithText(TextField, 'Host'), 'box');
    await connect(t);
    expect(store.values['vnc.hosts'], contains('"box"'));
  });

  test('a link with bytes that are not UTF-8 is refused', () {
    expect(parseVncLink('vnc://%ff'), null);
  });
}
