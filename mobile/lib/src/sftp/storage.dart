import 'dart:convert';
import 'dart:io';

import 'package:file_selector/file_selector.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:path/path.dart' as p;
import 'package:path_provider/path_provider.dart';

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

  static const _store = FlutterSecureStorage();
  static const _lastProfile = 'sftp.lastEndpoint';
  static const _key = 'ssh.key';

  Future<Endpoint?> readLastEndpoint() async {
    final json = await _store.read(key: _lastProfile);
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
      _store.write(key: _lastProfile, value: jsonEncode(endpoint));

  /// The private key this phone logs in with, without a passphrase.
  Future<String?> readKey() => _store.read(key: _key);

  Future<void> saveKey(String privateText) =>
      _store.write(key: _key, value: privateText);

  Future<void> forgetKey() => _store.delete(key: _key);

  Future<String?> readFingerprint(Endpoint endpoint) =>
      _store.read(key: endpoint.pinKey);

  Future<void> saveFingerprint(Endpoint endpoint, String fingerprint) =>
      _store.write(key: endpoint.pinKey, value: fingerprint);

  Future<void> forgetFingerprint(Endpoint endpoint) =>
      _store.delete(key: endpoint.pinKey);

  Future<String?> readPassword(Endpoint endpoint) =>
      _store.read(key: endpoint.passwordKey);

  Future<void> savePassword(Endpoint endpoint, String password) =>
      _store.write(key: endpoint.passwordKey, value: password);

  Future<void> forgetPassword(Endpoint endpoint) =>
      _store.delete(key: endpoint.passwordKey);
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
