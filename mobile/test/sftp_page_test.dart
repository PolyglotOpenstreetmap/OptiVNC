import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:file_selector_platform_interface/file_selector_platform_interface.dart';
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:optivnc_mobile/src/rust/api/sftp.dart';
import 'package:optivnc_mobile/src/rust/frb_generated.dart';
import 'package:optivnc_mobile/src/sftp/storage.dart';
import 'package:optivnc_mobile/src/sftp/workspace.dart';
import 'package:optivnc_mobile/src/vnc/storage.dart';

import 'support.dart';

class Picker extends FileSelectorPlatform {
  Picker(this.files);
  final List<XFile> files;
  @override
  Future<List<XFile>> openFiles({
    List<XTypeGroup>? acceptedTypeGroups,
    String? initialDirectory,
    String? confirmButtonText,
  }) async => files;
}

void main() {
  const box = Endpoint('box', 22, 'pi');
  final api = FakeApi();
  late Directory documents;
  setUpAll(() => OptiVncRust.initMock(api: api));
  setUp(() {
    documents = Directory.systemTemp.createTempSync('found');
    Directory('${documents.path}/OptiVNC').createSync();
    mockDocuments(documents);
    api.sftpPins.clear();
    lastVncConnection.value = null;
  });
  tearDown(() => documents.deleteSync(recursive: true));

  Store saved({bool password = true}) => Store({
    'sftp.lastEndpoint': jsonEncode(box),
    box.pinKey: 'SHA256:x',
    if (password) box.passwordKey: 'secret',
  });

  Future<void> open(WidgetTester t) async {
    t.view.physicalSize = const Size(1400, 1200);
    t.view.devicePixelRatio = 1;
    addTearDown(t.view.reset);
    await t.pumpWidget(const MaterialApp(home: SftpWorkspace()));
    await settle(t);
  }

  Future<void> tap(WidgetTester t, Finder finder) async {
    await t.tap(finder);
    await settle(t);
  }

  final connect = find.widgetWithText(FilledButton, 'Connect');
  SftpFileEntry file(String name, {bool dir = false}) =>
      SftpFileEntry(name: name, size: BigInt.one, isDirectory: dir);

  testWidgets('a slow disconnect leaves the next connection alone', (t) async {
    final store = saved(password: false);
    File('${documents.path}/OptiVNC/up.bin').writeAsStringSync('x');
    final first = FakeSftp({
      '.': [file('old.txt')],
    })..closing = Completer();
    final second = FakeSftp({
      '.': [file('new.txt')],
    });
    final sessions = [first, second];
    api.sftp = (_, _) async => sessions.removeAt(0);
    await open(t);
    await tap(t, connect);
    await tap(t, find.text('up.bin'));
    await tap(t, find.text('Upload'));
    await tap(t, find.widgetWithText(FilledButton, 'Upload'));
    await tap(t, find.byTooltip('Disconnect'));
    // The abandoned upload has ended, so the form is free again.
    await t.enterText(find.widgetWithText(TextField, 'Password'), 'secret');
    await tap(t, find.text('Remember password'));
    await tap(t, connect);
    expect(find.text('new.txt'), findsOneWidget);
    expect(store.values[box.passwordKey], 'secret');
    first.closing.complete();
    await settle(t);
    expect(find.text('new.txt'), findsOneWidget);
    expect(find.text('box:22'), findsOneWidget);
  });

  testWidgets('a VNC connection leaves an open session alone', (t) async {
    saved();
    api.sftp = (_, _) async => FakeSftp({});
    await open(t);
    await tap(t, connect);
    lastVncConnection.value = VncHost('desk', 5900);
    await settle(t);
    await tap(t, find.byTooltip('Disconnect'));
    final host = find.widgetWithText(TextField, 'Host');
    expect(t.widget<TextField>(host).controller!.text, 'box');
  });

  testWidgets('connecting again keeps the remembered password', (t) async {
    final store = saved();
    api.sftp = (_, _) async => FakeSftp({});
    await open(t);
    await tap(t, connect);
    expect(store.values[box.passwordKey], 'secret');
    await tap(t, find.byTooltip('Disconnect'));
    // As with an SSH key, or with the password typed again.
    await t.enterText(find.widgetWithText(TextField, 'Password'), 'secret');
    await tap(t, connect);
    expect(store.values[box.passwordKey], 'secret');
  });

  testWidgets('Up from .. goes up', (t) async {
    saved();
    final session = FakeSftp({});
    api.sftp = (_, _) async => session;
    await open(t);
    await tap(t, connect);
    await tap(t, find.byTooltip('Go to remote folder'));
    await t.enterText(find.byType(TextFormField), '..');
    await tap(t, find.text('Continue'));
    await tap(t, find.byTooltip('Parent folder').last);
    expect(session.listed, ['.', '..', '../..']);
  });

  testWidgets('files imported before a failure are shown', (t) async {
    saved();
    File('${documents.path}/good.txt').writeAsStringSync('x');
    FileSelectorPlatform.instance = Picker([
      XFile('${documents.path}/good.txt'),
      XFile('${documents.path}/gone.txt'),
    ]);
    api.sftp = (_, _) async => FakeSftp({});
    await open(t);
    await tap(t, connect);
    await tap(t, find.text('Import'));
    expect(File('${documents.path}/OptiVNC/good.txt').existsSync(), true);
    expect(find.text('good.txt'), findsOneWidget);
  });

  testWidgets('an unreadable fingerprint blocks until it is forgotten', (
    t,
  ) async {
    final store = saved()..unreadable.add(box.pinKey);
    api.sftp = (_, _) async => FakeSftp({});
    await open(t);
    await tap(t, connect);
    expect(api.sftpPins, isEmpty);
    expect(find.textContaining('tap Forget fingerprint'), findsOneWidget);
    await tap(t, find.text('Forget fingerprint'));
    await tap(t, find.widgetWithText(FilledButton, 'Forget fingerprint'));
    expect(store.values.containsKey(box.pinKey), false);
    await tap(t, connect);
    expect(api.sftpPins, [null]);
  });

  testWidgets('an unknown server is trusted only after approval', (t) async {
    final store = saved()..values.remove(box.pinKey);
    api.sftp = (_, _) async => api.sftpPins.last == 'SHA256:new'
        ? FakeSftp({})
        : throw const SftpFfiError.hostKeyUnknown(presented: 'SHA256:new');
    await open(t);
    await tap(t, connect);
    expect(find.text('SHA256:new'), findsOneWidget);
    expect(store.values.containsKey(box.pinKey), false);
    await tap(t, find.text('Cancel'));
    expect(store.values.containsKey(box.pinKey), false);
    expect(api.sftpPins, [null]);
    await tap(t, connect);
    await tap(t, find.text('Trust and connect'));
    expect(store.values[box.pinKey], 'SHA256:new');
    expect(api.sftpPins, [null, null, 'SHA256:new']);
    expect(find.byTooltip('Disconnect'), findsOneWidget);
  });

  const changed = SftpFfiError.hostKeyChanged(
    pinned: 'SHA256:x',
    presented: 'SHA256:other',
  );

  testWidgets('a changed fingerprint stops and saves nothing', (t) async {
    final store = saved();
    api.sftp = (_, _) async => throw changed;
    await open(t);
    final before = {...store.values};
    await tap(t, connect);
    expect(find.text('Server fingerprint changed'), findsOneWidget);
    expect(find.textContaining('SHA256:other'), findsOneWidget);
    await tap(t, find.text('Close'));
    expect(store.values, before);
    expect(api.sftpPins, ['SHA256:x']);
    expect(find.byTooltip('Disconnect'), findsNothing);
  });

  testWidgets('a server that changes right after approval is refused', (
    t,
  ) async {
    final store = saved()..values.remove(box.pinKey);
    api.sftp = (_, _) async => throw api.sftpPins.last == null
        ? const SftpFfiError.hostKeyUnknown(presented: 'SHA256:x')
        : changed;
    await open(t);
    await tap(t, connect);
    await tap(t, find.text('Trust and connect'));
    expect(find.text('Server fingerprint changed'), findsOneWidget);
    await tap(t, find.text('Close'));
    expect(store.values[box.pinKey], 'SHA256:x');
    expect(api.sftpPins, [null, 'SHA256:x']);
  });

  // Last: the key is shared by all pages of the process.
  testWidgets('importing does not silently replace an unread key', (t) async {
    final store = saved()
      ..values['ssh.key'] = 'old key'
      ..failReads.add('ssh.key');
    await open(t);
    await t.ensureVisible(find.text('Import key'));
    await tap(t, find.text('Import key'));
    expect(find.text('Replace the SSH key?'), findsOneWidget);
    await tap(t, find.text('Cancel'));
    expect(find.widgetWithText(TextField, 'Private key'), findsNothing);
    expect(store.values['ssh.key'], 'old key');
  });

  testWidgets('a key that stays unreadable can be replaced', (t) async {
    final store = saved()
      ..values['ssh.key'] = 'old key'
      ..unreadable.add('ssh.key');
    await open(t);
    expect(find.textContaining('tap Import key'), findsOneWidget);
    await t.ensureVisible(find.text('Import key'));
    await tap(t, find.text('Import key'));
    await tap(t, find.text('Replace key'));
    await t.enterText(find.widgetWithText(TextField, 'Private key'), 'new key');
    await settle(t);
    await tap(t, find.text('Import'));
    expect(store.values['ssh.key'], 'new key');
  });
}
