import 'dart:convert';

// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:optivnc_mobile/src/home.dart';
import 'package:optivnc_mobile/src/rust/api.dart';
import 'package:optivnc_mobile/src/rust/frb_generated.dart';
import 'package:optivnc_mobile/src/sftp/workspace.dart';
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
    api.vncTls.clear();
    api.forgotten.clear();
    api.canForget = true;
    savedVncHosts.value = const [];
    lastVncConnection.value = null;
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
    // The server is not in the list, so removing it there is no way out.
    expect(find.textContaining('remove the server'), findsNothing);
    expect(find.text('Forget identity'), findsOneWidget);
  });

  testWidgets('an unreadable password does not take the encryption opt-out '
      'to another server', (t) async {
    final open = VncHost('open', 5900, requireTls: false);
    Store({
      'vnc.hosts': jsonEncode([open]),
    }).unreadable.add(open.passwordKey);
    api.vnc = (_, _) async => FakeVnc();
    await t.pumpWidget(MaterialApp(home: VncConnectPage(onLink: () {})));
    await t.pumpAndSettle();
    expect(find.textContaining('the saved password'), findsOneWidget);
    await t.enterText(find.widgetWithText(TextField, 'Password'), 'typed');
    await t.enterText(find.widgetWithText(TextField, 'Host'), 'other');
    final left = password(t);
    await connect(t);
    expect((left, api.vncTls.single), ('', TlsMode.require));
  });

  testWidgets('an unreadable password does not leave the form with the '
      'server before it', (t) async {
    final first = VncHost('first', 5900);
    final open = VncHost('open', 5900, requireTls: false);
    Store({
      'vnc.hosts': jsonEncode([first, open]),
      first.passwordKey: 'secret',
    }).unreadable.add(open.passwordKey);
    api.vnc = (_, _) async => FakeVnc();
    await t.pumpWidget(MaterialApp(home: VncConnectPage(onLink: () {})));
    await t.pumpAndSettle();
    expect(password(t), 'secret');
    final row = find.text('open:5900');
    await t.ensureVisible(row);
    await t.tap(row);
    await t.pumpAndSettle();
    final remember = t.widget<CheckboxListTile>(find.byType(CheckboxListTile));
    expect(
      (password(t), remember.value),
      ('', false),
      reason: 'password and Remember password of the first server',
    );
    await t.enterText(find.widgetWithText(TextField, 'Password'), 'typed');
    await t.enterText(find.widgetWithText(TextField, 'Host'), 'first');
    final left = password(t);
    await connect(t);
    expect((left, api.vncTls.single), ('', TlsMode.require));
  });

  for (final listed in [false, true]) {
    testWidgets('an unreadable identity can be forgotten, '
        '${listed ? 'saved' : 'unlisted'} server', (t) async {
      final box = VncHost('box', 5900);
      final before = {
        'vnc.hosts': jsonEncode([if (listed) box]),
        if (listed) box.passwordKey: 'secret',
      };
      final store = Store({...before});
      api.vnc = (_, _) async =>
          throw const VncFfiError.pinStoreUnavailable(target: 'box:5900');
      await t.pumpWidget(MaterialApp(home: VncConnectPage(onLink: () {})));
      await t.pumpAndSettle();
      await t.enterText(find.widgetWithText(TextField, 'Host'), 'box');
      await connect(t);
      final forget = find.text('Forget identity');
      expect(forget, findsOneWidget);

      // Only after the user has agreed.
      await t.tap(forget);
      // Not pumpAndSettle: the progress bar behind the dialog keeps moving.
      await t.pump();
      await t.pump(const Duration(seconds: 1));
      expect(find.textContaining('box:5900'), findsWidgets);
      expect(find.textContaining('whatever identity'), findsOneWidget);
      await t.tap(find.text('Cancel'));
      await t.pumpAndSettle();
      expect(api.forgotten, isEmpty);
      expect(forget, findsOneWidget);

      api.canForget = false;
      await t.tap(forget);
      await t.pump();
      await t.pump(const Duration(seconds: 1));
      await t.tap(find.widgetWithText(FilledButton, 'Forget identity'));
      await t.pumpAndSettle();
      expect(find.textContaining('Could not forget'), findsOneWidget);

      api.canForget = true;
      await t.tap(forget);
      await t.pump();
      await t.pump(const Duration(seconds: 1));
      await t.tap(find.widgetWithText(FilledButton, 'Forget identity'));
      await t.pumpAndSettle();
      expect(api.forgotten, ['box:5900', 'box:5900']);
      expect(find.textContaining('Could not forget'), findsNothing);
      expect(forget, findsNothing);
      expect(store.values, before);
    });
  }

  testWidgets('removing a server takes its identity error away', (t) async {
    Store({
      'vnc.hosts': jsonEncode([VncHost('box', 5900), VncHost('two', 5900)]),
    });
    api.vnc = (_, _) async =>
        throw const VncFfiError.pinStoreUnavailable(target: 'box:5900');
    await t.pumpWidget(MaterialApp(home: VncConnectPage(onLink: () {})));
    await t.pumpAndSettle();
    await connect(t);
    final forget = find.text('Forget identity');
    for (final (server, buttons) in [('two', 1), ('box', 0)]) {
      final remove = find.byTooltip('Remove $server:5900');
      await t.ensureVisible(remove);
      await t.tap(remove);
      await t.pumpAndSettle();
      await t.tap(find.text('Remove'));
      await t.pumpAndSettle();
      expect(forget, findsNWidgets(buttons), reason: 'after removing $server');
    }
    expect(find.textContaining('could not be read'), findsNothing);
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

  testWidgets('after a VNC connection the SFTP tab has its host', (t) async {
    Store({});
    api.vnc = (_, _) async => FakeVnc();
    await t.pumpWidget(const MaterialApp(home: Home()));
    await t.pumpAndSettle();
    await t.enterText(find.widgetWithText(TextField, 'Host'), 'box');
    await connect(t);
    final host = find.descendant(
      of: find.byType(SftpWorkspace, skipOffstage: false),
      matching: find.widgetWithText(TextField, 'Host', skipOffstage: false),
      skipOffstage: false,
    );
    expect(t.widget<TextField>(host).controller!.text, 'box');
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
