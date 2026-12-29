import 'dart:async';
import 'dart:convert';

// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:optivnc_mobile/src/platform.dart';
import 'package:optivnc_mobile/src/vnc/address.dart';
import 'package:optivnc_mobile/src/vnc/connect_page.dart';
import 'package:optivnc_mobile/src/vnc/input.dart';
import 'package:optivnc_mobile/src/vnc/storage.dart';

void main() {
  test('links', () {
    expect(parseVncLink('vnc://relay.example.com:51234'), (
      host: 'relay.example.com',
      port: 51234,
    ));
    expect(parseVncLink('VNC://user:secret@box.example.com/x?y#z'), (
      host: 'box.example.com',
      port: null,
    ));
    expect(parseVncLink('vnc://[fe80::1%2512]:5901'), (
      host: 'fe80::1%12',
      port: 5901,
    ));
    for (final bad in [
      'vnc://',
      'vnc:/x',
      'http://x',
      'vnc://a:0',
      'vnc://%',
    ]) {
      expect(parseVncLink(bad), null, reason: bad);
    }
  });

  test('typed addresses', () {
    expect(parseAddress(' box:5901 '), (host: 'box', port: 5901));
    expect(parseAddress('::1'), (host: '::1', port: null));
    expect(parseAddress('[::1]:5902'), (host: '::1', port: 5902));
    for (final bad in ['', ':5900', 'box:70000', 'box:+5', '[::1', '[::1]x']) {
      expect(parseAddress(bad), null, reason: bad);
    }
  });

  test('soft keyboard changes', () {
    expect(diffText('ab', 'abc'), (erase: 0, insert: 'c'));
    expect(diffText('abc', 'ab'), (erase: 1, insert: ''));
    expect(diffText('teh', 'the '), (erase: 2, insert: 'he '));
    expect(diffText('a😀', 'a'), (erase: 1, insert: ''));
  });

  test('stored servers require encryption unless told otherwise', () {
    expect(VncHost.fromJson({'host': 'A', 'port': 1})!.requireTls, true);
    final plain = VncHost('A', 1, username: 'pi', requireTls: false).toJson();
    expect(VncHost.fromJson(plain)!.username, 'pi');
    expect(VncHost.fromJson(plain)!.requireTls, false);
    expect(VncHost.fromJson(plain)!.host, 'a');
  });

  test('view only is remembered with a server', () {
    expect(VncHost.fromJson({'host': 'a', 'port': 1})!.viewOnly, false);
    final host = VncHost('a', 1, username: 'pi').withViewOnly(true);
    expect(host.username, 'pi');
    expect(VncHost.fromJson(host.named('Pi').toJson())!.viewOnly, true);
  });

  test('input stays in order and waiting moves collapse', () async {
    final sent = <String>[];
    final gate = Completer<void>();
    final queue = InputQueue();
    Future<void> send(String name) async => sent.add(name);
    queue.add(() => gate.future);
    queue.add(() => send('m1'), move: true);
    queue.add(() => send('m2'), move: true);
    queue.add(() => throw StateError('lost'));
    queue.add(() => send('up'));
    queue.add(() => send('m3'), move: true);
    gate.complete();
    await pumpEventQueue();
    expect(sent, ['m2', 'up', 'm3']);
  });

  test('input tells whether it was sent', () async {
    final queue = InputQueue();
    final gate = Completer<void>();
    final first = queue.add(() => gate.future);
    final failed = queue.add(() async => throw StateError('broken'));
    final replaced = queue.add(() async {}, move: true);
    final kept = queue.add(() async {}, move: true);
    gate.complete();
    expect(await Future.wait([first, failed, replaced, kept]), [
      true,
      false,
      false,
      true,
    ]);
    final held = Completer<void>();
    unawaited(queue.add(() => held.future));
    final left = queue.add(() async {});
    queue.close();
    expect(await left, false);
    expect(await queue.add(() async {}), false);
  });

  test('a link that arrives later wins over the first one', () async {
    TestWidgetsFlutterBinding.ensureInitialized();
    const channel = MethodChannel('optivnc/app');
    final messenger =
        TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
    messenger.setMockMethodCallHandler(channel, (call) async {
      await messenger.handlePlatformMessage(
        channel.name,
        channel.codec.encodeMethodCall(const MethodCall('link', 'vnc://new')),
        (_) {},
      );
      return 'vnc://old';
    });
    addTearDown(() => messenger.setMockMethodCallHandler(channel, null));
    final links = <String>[];
    await AppPlatform.listenForLinks(links.add);
    expect(links, ['vnc://new']);
  });

  testWidgets('a password does not move to another server', (tester) async {
    final saved = VncHost('box', 5901, requireTls: false);
    FlutterSecureStorage.setMockInitialValues({
      'vnc.hosts': jsonEncode([saved]),
      saved.passwordKey: 'secret',
    });
    await tester.pumpWidget(MaterialApp(home: VncConnectPage(onLink: () {})));
    await tester.pumpAndSettle();
    String field(String label) => tester
        .widget<TextField>(find.widgetWithText(TextField, label))
        .controller!
        .text;
    bool encryption() => tester
        .widget<SwitchListTile>(
          find.widgetWithText(SwitchListTile, 'Require encryption'),
        )
        .value;
    expect((field('Host'), field('Password')), ('box', 'secret'));
    expect(encryption(), false);
    // The same server in another spelling keeps them.
    await tester.enterText(find.widgetWithText(TextField, 'Host'), 'BOX');
    expect(field('Password'), 'secret');
    await tester.enterText(find.widgetWithText(TextField, 'Host'), 'other');
    await tester.pump();
    expect(field('Password'), '');
    expect(encryption(), true);
  });
}
