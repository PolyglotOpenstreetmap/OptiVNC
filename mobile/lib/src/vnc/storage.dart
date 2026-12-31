import 'dart:convert';

import 'package:flutter/foundation.dart';

import '../rust/api.dart';
import '../secure_store.dart';

class VncHost {
  VncHost(
    String host,
    this.port, {
    this.username = '',
    this.requireTls = true,
    this.viewOnly = false,
    this.name = '',
  })
    // Host names ignore case; one spelling keeps one password and one pin.
    : host = host.toLowerCase();

  final String host;
  final int port;

  /// Empty for servers that only ask for a password.
  final String username;

  /// Refuse a connection the server does not encrypt.
  final bool requireTls;

  /// Watch without sending touches, keys or the clipboard.
  final bool viewOnly;

  /// The desktop name the server gave last time.
  final String name;

  String get address => host.contains(':') ? '[$host]:$port' : '$host:$port';

  bool sameServer(VncHost other) => host == other.host && port == other.port;

  String get passwordKey => 'vnc.password.${jsonEncode([host, port])}';

  VncHost named(String name) => _with(name: name);
  VncHost withViewOnly(bool viewOnly) => _with(viewOnly: viewOnly);

  VncHost _with({String? name, bool? viewOnly}) => VncHost(
    host,
    port,
    username: username,
    requireTls: requireTls,
    viewOnly: viewOnly ?? this.viewOnly,
    name: name ?? this.name,
  );

  Map<String, Object> toJson() => {
    'host': host,
    'port': port,
    'username': username,
    'requireTls': requireTls,
    'viewOnly': viewOnly,
    'name': name,
  };

  static VncHost? fromJson(Object? json) => switch (json) {
    {'host': final String host, 'port': final int port} => VncHost(
      host,
      port,
      username: json['username'] is String ? json['username'] as String : '',
      // Anything but an explicit opt-out keeps encryption required.
      requireTls: json['requireTls'] != false,
      viewOnly: json['viewOnly'] == true,
      name: json['name'] is String ? json['name'] as String : '',
    ),
    _ => null,
  };
}

/// The saved VNC servers, last used first, as the SFTP form offers them.
final savedVncHosts = ValueNotifier<List<VncHost>>(const []);

/// The latest VNC connection since the app started; the SFTP tab proposes its
/// host.
final lastVncConnection = ValueNotifier<VncHost?>(null);

class VncStorage {
  const VncStorage();

  static const _hosts = 'vnc.hosts';

  /// Saved servers, last used first.
  Future<List<VncHost>> readHosts() async {
    final json = await readSecure(
      _hosts,
      'the saved servers',
      "clear this app's data in the settings of the phone. That also deletes "
          'the saved passwords, server identities and SSH key.',
    );
    if (json == null) return [];
    final Object? list;
    try {
      list = jsonDecode(json);
    } on FormatException {
      return []; // Damaged for good, unlike a read that fails.
    }
    if (list is! List) return [];
    return [for (final item in list) ?VncHost.fromJson(item)];
  }

  Future<void> writeHosts(List<VncHost> hosts) =>
      secureStore.write(key: _hosts, value: jsonEncode(hosts));

  Future<String?> readPassword(VncHost host) =>
      readSecure(host.passwordKey, 'the saved password', 'type it again.');

  Future<void> savePassword(VncHost host, String password) =>
      secureStore.write(key: host.passwordKey, value: password);

  Future<void> forgetPassword(VncHost host) =>
      secureStore.delete(key: host.passwordKey);
}

/// Keep the certificates of TLS servers in secure storage: the first one a
/// server presents is remembered, and a different one stops the connection.
Future<void> installPinStore() {
  // Highest write generation seen per server, so a write that finishes after
  // Rust gave up on it cannot replace a newer one.
  final latest = <String, int>{};
  // One write at a time, so the generation check and the write stay together.
  Future<void> tail = Future.value();
  String key(String target) => 'vnc.pin.$target';

  Future<bool> write(
    String target,
    int generation,
    Future<void> Function() action,
  ) {
    final result = tail.then((_) async {
      if (generation < (latest[target] ?? 0)) return false;
      latest[target] = generation;
      try {
        await action();
        return true;
      } catch (_) {
        return false;
      }
    });
    tail = result;
    return result;
  }

  return setPinStoreCallbacks(
    // A failed read must reach Rust as a failure: it then refuses to connect.
    get_: (target) => secureStore.read(key: key(target)),
    set_: (target, fingerprint, generation) => write(
      target,
      generation,
      () => secureStore.write(key: key(target), value: fingerprint),
    ),
    clear: (target, generation) =>
        write(target, generation, () => secureStore.delete(key: key(target))),
  );
}
