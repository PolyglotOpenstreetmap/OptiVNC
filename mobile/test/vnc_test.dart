import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:optivnc_mobile/src/vnc/address.dart';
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
}
