// Stand-ins for Rust, the secure storage and the phone.

import 'dart:async';
import 'dart:io';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:optivnc_mobile/src/rust/api.dart';
import 'package:optivnc_mobile/src/rust/api/sftp.dart';
import 'package:optivnc_mobile/src/rust/frb_generated.dart';

const never = Duration(milliseconds: 5);

/// Stand-in for the phone's secure storage, reached over its real channel.
class Store {
  Store(this.values) {
    _mock('plugins.it_nomads.com/flutter_secure_storage', (call) async {
      final arguments = call.arguments as Map;
      final key = arguments['key'] as String?;
      final reset = (arguments['options'] as Map)['resetOnError'] != 'false';
      if (reset) resetting.add('${call.method} $key');
      switch (call.method) {
        case 'read':
          if (failReads.remove(key) || unreadable.contains(key)) {
            if (!reset) throw PlatformException(code: 'keystore');
            // As the plugin does on Android: the value is gone.
            values.remove(key);
          }
          return values[key];
        case 'write':
          final slow = slowWrite;
          slowWrite = null;
          await slow;
          values[key!] = arguments['value'] as String;
          unreadable.remove(key);
        case 'delete':
          values.remove(key);
          unreadable.remove(key);
      }
      return null;
    });
  }
  final Map<String, String> values;

  /// Keys whose next read fails once.
  final failReads = <String?>{};

  /// Keys whose value cannot be read until it is replaced or deleted.
  final unreadable = <String?>{};

  /// The next write waits for this.
  Future<void>? slowWrite;

  /// Calls that let the plugin delete what it cannot read.
  final resetting = <String>[];
}

void _mock(String name, Future<Object?>? Function(MethodCall) handler) =>
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(MethodChannel(name), handler);

/// Records keepScreenOn; no initial link.
List<bool> mockApp() {
  final awake = <bool>[];
  _mock('optivnc/app', (call) async {
    if (call.method == 'keepScreenOn') awake.add(call.arguments as bool);
    return null;
  });
  return awake;
}

Future<void> sendLink(String link) => TestDefaultBinaryMessengerBinding
    .instance
    .defaultBinaryMessenger
    .handlePlatformMessage(
      'optivnc/app',
      const StandardMethodCodec().encodeMethodCall(MethodCall('link', link)),
      (_) {},
    );

void mockDocuments(Directory directory) =>
    _mock('plugins.flutter.io/path_provider', (call) async => directory.path);

/// Let real file access and fake timers both make progress.
Future<void> settle(WidgetTester tester) async {
  for (var i = 0; i < 30; i++) {
    await tester.runAsync(() => Future<void>.delayed(never));
    await tester.pump(const Duration(milliseconds: 50));
  }
}

class FakeApi implements OptiVncRustApi {
  Future<SftpSession> Function(String host, String password)? sftp;
  Future<VncSession> Function(String host, String? password)? vnc;

  /// The encryption each VNC connection asked for.
  final vncTls = <TlsMode>[];

  /// Servers whose certificate was forgotten, and whether that works.
  final forgotten = <String>[];
  bool canForget = true;

  /// The fingerprint each SFTP connection had to match.
  final sftpPins = <String?>[];

  @override
  Future<SftpSession> crateApiSftpSftpSessionConnect({
    required String host,
    required int port,
    required String username,
    required String password,
    String? privateKey,
    String? pinnedFingerprint,
  }) {
    sftpPins.add(pinnedFingerprint);
    return sftp!(host, password);
  }

  @override
  Future<VncSession> crateApiVncSessionConnect({
    required String host,
    required int port,
    String? username,
    String? password,
    required TlsMode tlsPolicy,
  }) {
    vncTls.add(tlsPolicy);
    return vnc!(host, password);
  }

  @override
  Future<SshKeyPair> crateApiSftpReadSshKey({
    required String text,
    String? passphrase,
  }) async =>
      SshKeyPair(privateText: text, publicLine: 'pub $text', fingerprint: text);

  /// What the app gave Rust to keep certificates with.
  late FutureOr<String?> Function(String) readPin;
  late FutureOr<bool> Function(String, String, int) writePin;
  late FutureOr<bool> Function(String, int) clearPin;

  @override
  Future<void> crateApiSetPinStoreCallbacks({
    required FutureOr<String?> Function(String) get_,
    required FutureOr<bool> Function(String, String, int) set_,
    required FutureOr<bool> Function(String, int) clear,
  }) async {
    readPin = get_;
    writePin = set_;
    clearPin = clear;
  }

  @override
  Future<bool> crateApiForgetCertificate({
    required String host,
    required int port,
  }) async {
    forgotten.add('$host:$port');
    return canForget;
  }

  @override
  dynamic noSuchMethod(Invocation i) =>
      throw UnimplementedError('${i.memberName}');
}

class FakeSftp implements SftpSession {
  FakeSftp(this.files);
  final Map<String, List<SftpFileEntry>> files;
  final listed = <String>[];
  Completer<void> closing = Completer()..complete();
  Completer<BigInt>? upload;

  @override
  Future<List<SftpFileEntry>> listDir({required String remotePath}) async {
    listed.add(remotePath);
    return files[remotePath] ?? [];
  }

  @override
  Future<BigInt> uploadFile({
    required String localPath,
    required String remotePath,
  }) => (upload = Completer<BigInt>()).future;

  @override
  Future<void> disconnect() async {
    if (upload case final u? when !u.isCompleted) {
      u.completeError(const SftpFfiError.sessionClosed());
    }
    await closing.future;
  }

  @override
  void dispose() {}
  @override
  dynamic noSuchMethod(Invocation i) =>
      throw UnimplementedError('${i.memberName}');
}

class FakeVnc implements VncSession {
  final events = StreamController<SessionEvent>();
  final sent = <String>[];
  int acks = 0;
  int refreshes = 0;

  /// The number of the last refresh this frame answers in full.
  void frame({int refreshed = 0}) => events.add(
    SessionEvent.frame(
      width: 400,
      height: 274,
      rgba: Uint8List(400 * 274 * 4),
      refreshed: refreshed,
    ),
  );

  @override
  Stream<SessionEvent> listen() => events.stream;
  @override
  String serverName() => 'desk';
  @override
  void ackFrame() => acks++;
  @override
  Future<void> disconnect() async => sent.add('disconnect');
  @override
  void dispose() {}
  @override
  Future<int> requestFullRefresh() async => ++refreshes;
  @override
  Future<void> pointerMove({required int x, required int y}) async {}
  @override
  Future<void> pointerButton({
    required int x,
    required int y,
    required PointerButton button,
    required bool down,
  }) async => sent.add('${button.name} ${down ? 'down' : 'up'}');
  @override
  Future<void> keyEvent({required int keysym, required bool down}) async {
    sent.add('${down ? '+' : '-'}${keysym.toRadixString(16)}');
  }

  @override
  Future<void> typeText({required String text}) async => sent.add('type $text');
  @override
  dynamic noSuchMethod(Invocation i) =>
      throw UnimplementedError('${i.memberName}');
}
