import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:optivnc_mobile/src/rust/frb_generated.dart';
import 'package:optivnc_mobile/src/sftp/storage.dart';
import 'package:optivnc_mobile/src/vnc/storage.dart';

import 'support.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  const box = Endpoint('box', 22, 'pi');
  const pin = 'vnc.pin.box:5900';
  const sftp = SftpStorage();
  const vnc = VncStorage();
  final host = VncHost('box', 5900);
  final api = FakeApi();
  setUpAll(() => OptiVncRust.initMock(api: api));
  setUp(installPinStore);

  test('a failed read is an error and deletes nothing', () async {
    final reads = <String, Future<Object?> Function()>{
      pin: () async => api.readPin('box:5900'),
      'ssh.key': sftp.readKey,
      box.pinKey: () => sftp.readFingerprint(box),
      box.passwordKey: () => sftp.readPassword(box),
      'vnc.hosts': vnc.readHosts,
      host.passwordKey: () => vnc.readPassword(host),
    };
    for (final MapEntry(:key, value: read) in reads.entries) {
      final store = Store({key: 'kept'})..failReads.add(key);
      Object? result;
      try {
        result = await read();
      } catch (error) {
        result = error;
      }
      expect(result, isA<Exception>(), reason: key);
      expect(store.values, {key: 'kept'});
    }
  });

  test('no call lets the plugin delete what it cannot read', () async {
    final store = Store({});
    await sftp.saveLastEndpoint(box);
    await sftp.readLastEndpoint();
    await sftp.saveKey('key');
    await sftp.readKey();
    await sftp.forgetKey();
    await sftp.saveFingerprint(box, 'x');
    await sftp.readFingerprint(box);
    await sftp.forgetFingerprint(box);
    await sftp.savePassword(box, 'x');
    await sftp.readPassword(box);
    await sftp.forgetPassword(box);
    await vnc.writeHosts([host]);
    await vnc.readHosts();
    await vnc.savePassword(host, 'x');
    await vnc.readPassword(host);
    await vnc.forgetPassword(host);
    await api.writePin('box:5900', 'x', 1);
    await api.readPin('box:5900');
    await api.clearPin('box:5900', 2);
    expect(store.resetting, isEmpty);
  });

  test('an old write does not replace a newer pin', () async {
    final slow = Completer<void>();
    final store = Store({})..slowWrite = slow.future;
    // Rust gave up on the first one, and both are under way.
    final late = api.writePin('box:5900', 'old', 1);
    final newer = api.writePin('box:5900', 'new', 3);
    await pumpEventQueue();
    slow.complete();
    expect((await late, await newer), (true, true));
    expect(store.values[pin], 'new');
    expect(await api.writePin('box:5900', 'old', 2), false);
    expect(await api.clearPin('box:5900', 2), false);
    expect(store.values[pin], 'new');
    // Another server has its own count.
    expect(await api.writePin('other:5900', 'x', 2), true);
  });
}
