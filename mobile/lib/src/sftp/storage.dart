import 'dart:convert';
import 'dart:io';

import 'package:file_selector/file_selector.dart';
import 'package:path/path.dart' as p;
import 'package:path_provider/path_provider.dart';

import '../secure_store.dart';

class Endpoint {
  const Endpoint(this.host, this.port, this.username);

  final String host;
  final int port;
  final String username;

  String get address => host.contains(':') ? '[$host]:$port' : '$host:$port';

  String get pinKey => 'sftp.pin.${jsonEncode([host.toLowerCase(), port])}';
  String get passwordKey =>
      'sftp.password.${jsonEncode([host.toLowerCase(), port, username])}';

  Map<String, Object> toJson() => {
    'host': host,
    'port': port,
    'username': username,
  };
}

class SftpStorage {
  const SftpStorage();

  static const _lastProfile = 'sftp.lastEndpoint';
  static const _key = 'ssh.key';

  Future<Endpoint?> readLastEndpoint() async {
    final json = await readSecure(
      _lastProfile,
      'the last SFTP server',
      'fill in the form and connect to replace it.',
    );
    if (json == null) return null;
    final fields = jsonDecode(json);
    if (fields case {
      'host': final String host,
      'port': final int port,
      'username': final String username,
    }) {
      return Endpoint(host, port, username);
    }
    return null;
  }

  Future<void> saveLastEndpoint(Endpoint endpoint) =>
      secureStore.write(key: _lastProfile, value: jsonEncode(endpoint));

  /// The private key this phone logs in with, without a passphrase.
  Future<String?> readKey() =>
      readSecure(_key, 'the saved SSH key', 'tap Import key to replace it.');

  Future<void> saveKey(String privateText) =>
      secureStore.write(key: _key, value: privateText);

  Future<void> forgetKey() => secureStore.delete(key: _key);

  Future<String?> readFingerprint(Endpoint endpoint) => readSecure(
    endpoint.pinKey,
    'the saved fingerprint of this server',
    'tap Forget fingerprint and verify the server again.',
  );

  Future<void> saveFingerprint(Endpoint endpoint, String fingerprint) =>
      secureStore.write(key: endpoint.pinKey, value: fingerprint);

  Future<void> forgetFingerprint(Endpoint endpoint) =>
      secureStore.delete(key: endpoint.pinKey);

  Future<String?> readPassword(Endpoint endpoint) =>
      readSecure(endpoint.passwordKey, 'the saved password', 'type it again.');

  Future<void> savePassword(Endpoint endpoint, String password) =>
      secureStore.write(key: endpoint.passwordKey, value: password);

  Future<void> forgetPassword(Endpoint endpoint) =>
      secureStore.delete(key: endpoint.passwordKey);
}

Future<Directory> localWorkspace() async {
  final documents = await getApplicationDocumentsDirectory();
  return Directory(p.join(documents.path, 'OptiVNC')).create(recursive: true);
}

bool safeFileName(String name) =>
    name.isNotEmpty &&
    name != '.' &&
    name != '..' &&
    !name.contains('/') &&
    !name.contains('\\') &&
    !name.contains('\u0000');

/// Copy a picked document into app-owned storage through a streaming file handle.
Future<void> importFile(XFile source, Directory directory) async {
  if (!safeFileName(source.name)) {
    throw const FormatException('The picked file has an unsupported name.');
  }
  final stem = p.basenameWithoutExtension(source.name);
  final extension = p.extension(source.name);
  var destination = File(p.join(directory.path, source.name));
  var copy = 2;
  while (await FileSystemEntity.type(destination.path) !=
      FileSystemEntityType.notFound) {
    destination = File(p.join(directory.path, '$stem (${copy++})$extension'));
  }
  await destination.create(exclusive: true);
  try {
    final sink = destination.openWrite();
    try {
      await sink.addStream(source.openRead());
    } finally {
      await sink.close();
    }
  } catch (_) {
    await destination.delete();
    rethrow;
  }
}
