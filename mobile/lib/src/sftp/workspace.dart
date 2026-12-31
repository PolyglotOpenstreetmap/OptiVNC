import 'dart:async';
import 'dart:io';

import 'package:file_selector/file_selector.dart';
// Keep compatibility with Flutter releases before Material UI was split out.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:path/path.dart' as p;
import 'package:share_plus/share_plus.dart';

import '../rust/api/sftp.dart';
import '../secure_store.dart';
import '../vnc/storage.dart';
import 'key_card.dart';
import 'storage.dart';

/// Open the files of a VNC server on top of the current page.
Future<void> openSftp(BuildContext context, VncHost host) => Navigator.of(
  context,
).push<void>(MaterialPageRoute(builder: (_) => SftpWorkspace(host: host)));

/// The one key of this phone, shared by all open SFTP pages.
final _savedKey = ValueNotifier<SshKeyPair?>(null);

class SftpWorkspace extends StatefulWidget {
  const SftpWorkspace({super.key, this.host});

  /// Fill in the form for this VNC server instead of the last SFTP one.
  final VncHost? host;

  @override
  State<SftpWorkspace> createState() => _SftpWorkspaceState();
}

class _SftpWorkspaceState extends State<SftpWorkspace> {
  final _host = TextEditingController();
  final _port = TextEditingController(text: '22');
  final _user = TextEditingController();
  final _password = TextEditingController();
  final _storage = const SftpStorage();
  SftpSession? _session;
  Endpoint? _endpoint;
  Directory? _localRoot;
  Directory? _localDirectory;
  String _remoteDirectory = '.';
  List<_FileRow> _localFiles = [];
  List<_FileRow> _remoteFiles = [];
  _FileRow? _localSelected;
  _FileRow? _remoteSelected;

  /// The account the password in the form belongs to.
  Endpoint? _filled;
  bool _useKey = true;
  bool _rememberPassword = false;
  bool _showPassword = false;
  String? _activity;
  String? _error;
  String? _message;

  SshKeyPair? get _key => _savedKey.value;
  bool get _busy => _activity != null;

  @override
  void initState() {
    super.initState();
    _savedKey.addListener(_onKey);
    if (widget.host == null) lastVncConnection.addListener(_onVncConnection);
    unawaited(
      _run('Loading saved connection', () async {
        await _loadKey();
        final host = widget.host;
        if (host != null) return _fillFrom(host);
        final saved = await _storage.readLastEndpoint();
        if (saved == null || !mounted) return;
        _host.text = saved.host;
        _port.text = '${saved.port}';
        _user.text = saved.username;
        final password = await _storage.readPassword(saved);
        if (!mounted || password == null) return;
        _password.text = password;
        _rememberPassword = true;
        _filled = saved;
      }),
    );
  }

  @override
  void dispose() {
    _savedKey.removeListener(_onKey);
    lastVncConnection.removeListener(_onVncConnection);
    _host.dispose();
    _port.dispose();
    _user.dispose();
    _password.dispose();
    // An in-flight Dart call retains its own Rust reference.
    _session?.dispose();
    super.dispose();
  }

  void _onKey() => _update(() {});

  /// Propose the host of a new VNC connection, but leave an open session and
  /// an address the user typed alone.
  void _onVncConnection() {
    final host = lastVncConnection.value;
    final current = _host.text.trim().toLowerCase();
    final typed = _filled == null && current.isNotEmpty;
    if (host == null || _session != null || typed || current == host.host) {
      return;
    }
    unawaited(_run('Filling in the server', () => _fillFrom(host)));
  }

  Future<void> _loadKey() async {
    if (_key != null) return;
    final text = await _storage.readKey();
    if (text != null) _savedKey.value = await readSshKey(text: text);
  }

  void _update(VoidCallback update) {
    if (mounted) setState(update);
  }

  Future<void> _run(String activity, Future<void> Function() action) async {
    if (_busy || !mounted) return;
    setState(() {
      _activity = activity;
      _error = null;
      _message = null;
    });
    try {
      await action();
    } catch (error) {
      _update(
        () => _error = switch (error) {
          SftpFfiError_InvalidArgument(:final message) => message,
          SftpFfiError_OperationFailed(:final message) => message,
          SftpFfiError_SessionClosed() => 'This session is closed. Reconnect.',
          SshKeyFfiError_Unusable(:final message) => message,
          SshKeyFfiError_WrongPassphrase() => 'That passphrase is not right.',
          SshKeyFfiError_PassphraseNeeded() => 'This key has a passphrase.',
          FormatException(:final message) => message,
          _ => '$error',
        },
      );
    } finally {
      _update(() => _activity = null);
    }
  }

  /// Fill in the form for the machine a VNC server runs on. A VNC login with
  /// a user name is an account there, which normally works for SFTP as well.
  Future<void> _fillFrom(VncHost host) async {
    final last = await _storage.readLastEndpoint();
    final endpoint = last != null && last.host.toLowerCase() == host.host
        ? last
        : Endpoint(host.host, 22, host.username);
    final own = await _storage.readPassword(endpoint);
    final shared = own == null && endpoint.username == host.username
        ? await const VncStorage().readPassword(host)
        : null;
    if (!mounted) return;
    _host.text = endpoint.host;
    _port.text = '${endpoint.port}';
    _user.text = endpoint.username;
    _password.text = own ?? (host.username.isEmpty ? '' : shared ?? '');
    _filled = endpoint;
    setState(() => _rememberPassword = own != null);
  }

  /// Do not take a password along to another account or server.
  void _addressEdited() {
    final filled = _filled;
    if (filled == null) return;
    try {
      if (_readEndpoint(requireUser: false).passwordKey == filled.passwordKey) {
        return;
      }
    } on FormatException {
      // Incomplete, so another address.
    }
    _filled = null;
    _password.clear();
    setState(() => _rememberPassword = false);
  }

  Endpoint _readEndpoint({bool requireUser = true}) {
    var host = _host.text.trim();
    if (host.startsWith('[') && host.endsWith(']')) {
      host = host.substring(1, host.length - 1);
    }
    final port = int.tryParse(_port.text.trim());
    final user = _user.text.trim();
    if (host.isEmpty || port == null || port < 1 || port > 65535) {
      throw const FormatException('Enter a host and a port from 1 to 65535.');
    }
    if (requireUser && user.isEmpty) {
      throw const FormatException('Enter an SSH username.');
    }
    return Endpoint(host, port, user);
  }

  Future<void> _connect() async {
    final endpoint = _readEndpoint();
    final password = _password.text;
    final key = _useKey ? _key?.privateText : null;
    final root = await localWorkspace();
    await _readLocal(root);
    final pinned = await _storage.readFingerprint(endpoint);
    Future<SftpSession> open(String? fingerprint) => SftpSession.connect(
      host: endpoint.host,
      port: endpoint.port,
      username: endpoint.username,
      password: password,
      privateKey: key,
      pinnedFingerprint: fingerprint,
    );

    final SftpSession session;
    try {
      session = await open(pinned);
    } on SftpFfiError_HostKeyUnknown catch (challenge) {
      final approved = await _confirm(
        'Verify the server',
        'Compare this SHA-256 fingerprint with one obtained from a trusted '
            'source for ${endpoint.address}. Trust it only if they match.',
        'Trust and connect',
        detail: challenge.presented,
      );
      if (!approved || !mounted) return;
      await _storage.saveFingerprint(endpoint, challenge.presented);
      await _connectPinned(endpoint, root, password, key, challenge.presented);
      return;
    } on SftpFfiError_HostKeyChanged catch (mismatch) {
      await _showMismatch(endpoint, mismatch);
      return;
    }
    await _connected(endpoint, root, password, session);
  }

  Future<void> _connectPinned(
    Endpoint endpoint,
    Directory root,
    String password,
    String? key,
    String fingerprint,
  ) async {
    try {
      final session = await SftpSession.connect(
        host: endpoint.host,
        port: endpoint.port,
        username: endpoint.username,
        password: password,
        privateKey: key,
        pinnedFingerprint: fingerprint,
      );
      await _connected(endpoint, root, password, session);
    } on SftpFfiError_HostKeyChanged catch (mismatch) {
      await _showMismatch(endpoint, mismatch);
    }
  }

  Future<void> _showMismatch(
    Endpoint endpoint,
    SftpFfiError_HostKeyChanged mismatch,
  ) async {
    if (!mounted) return;
    setState(() => _error = 'The saved server fingerprint no longer matches.');
    await showDialog<void>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Server fingerprint changed'),
        content: SingleChildScrollView(
          child: SelectableText(
            'Connection to ${endpoint.address} stopped. Verify the change '
            'with your server administrator before forgetting the saved key.'
            '\n\nSaved\n${mismatch.pinned}\n\nReceived\n${mismatch.presented}',
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context),
            child: const Text('Close'),
          ),
        ],
      ),
    );
  }

  Future<void> _connected(
    Endpoint endpoint,
    Directory root,
    String password,
    SftpSession session,
  ) async {
    if (!mounted) {
      session.dispose();
      return;
    }
    setState(() {
      _session = session;
      _endpoint = endpoint;
      _localRoot = root;
      _remoteDirectory = '.';
    });
    _password.clear();
    // The choice to remember stays in the form for this account only.
    _filled = endpoint;
    try {
      await _storage.saveLastEndpoint(endpoint);
      if (_rememberPassword) {
        if (password.isNotEmpty) {
          await _storage.savePassword(endpoint, password);
        }
      } else {
        await _storage.forgetPassword(endpoint);
      }
    } catch (_) {
      _update(() => _error = 'Connected. Could not update saved credentials.');
    }
    await _readRemote('.');
  }

  Future<void> _disconnect() async {
    final session = _session;
    if (session == null) return;
    // All at once: a new connection may be open before this one has closed.
    setState(() {
      _session = null;
      _endpoint = null;
      _remoteFiles = [];
      _remoteSelected = null;
    });
    try {
      await session.disconnect();
    } on SftpFfiError_SessionClosed {
      // Already closed: nothing left to do.
    } finally {
      session.dispose();
    }
  }

  Future<SshKeyPair> _createKey() async {
    // Never replace a key that servers may already know.
    await _loadKey();
    final existing = _key;
    if (existing != null) return existing;
    final pair = await createSshKey(comment: 'OptiVNC on Android');
    await _storage.saveKey(pair.privateText);
    _savedKey.value = pair;
    _update(() => _useKey = true);
    return pair;
  }

  Future<void> _importKey() async {
    // The form also offers this when a stored key could not be read.
    bool stored;
    try {
      stored = await _storage.readKey() != null;
    } on UnreadableValue {
      stored = true;
    }
    if (stored &&
        !await _confirm(
          'Replace the SSH key?',
          'This phone already has a key that could not be read. Importing '
              'another one deletes it.',
          'Replace key',
        )) {
      return;
    }
    if (!mounted) return;
    final text = await askForPrivateKey(context);
    if (text == null) return;
    SshKeyPair? pair;
    var title = 'Passphrase of this key';
    String? passphrase;
    while (pair == null) {
      try {
        pair = await readSshKey(text: text, passphrase: passphrase);
        continue;
      } on SshKeyFfiError_PassphraseNeeded {
        // Ask below.
      } on SshKeyFfiError_WrongPassphrase {
        title = 'Not right. Passphrase of this key';
      }
      passphrase = await _prompt(title, '', secret: true);
      if (passphrase == null) return;
    }
    await _storage.saveKey(pair.privateText);
    _savedKey.value = pair;
    _update(() {
      _useKey = true;
      _message = 'SSH key imported.';
    });
  }

  Future<void> _removeKey() async {
    if (!await _confirm(
      'Remove the SSH key?',
      'This deletes the private key from this phone. Servers that know it '
          'will ask for a password again. It cannot be recovered from here.',
      'Remove key',
    )) {
      return;
    }
    await _storage.forgetKey();
    _savedKey.value = null;
    _update(() => _message = 'SSH key removed.');
  }

  Future<void> _shareKey(SshKeyPair key) async {
    await SharePlus.instance.share(ShareParams(text: key.publicLine));
  }

  /// Let this phone's key log in to the connected account, then try it.
  Future<void> _installKey() async {
    final endpoint = _endpoint!;
    if (!await _confirm(
      'Log in here without a password?',
      '${_key == null ? 'OptiVNC creates an SSH key and adds' : 'OptiVNC adds'} '
          'its public part to .ssh/authorized_keys of ${endpoint.username} on '
          '${endpoint.host}. Keys already there are kept, and the password '
          'keeps working.',
      'Install key',
    )) {
      return;
    }
    final key = _key ?? await _createKey();
    final session = _session;
    if (session == null) return;
    final added = await session.installKey(privateKey: key.privateText);
    _update(() => _activity = 'Trying the key');
    try {
      final trial = await SftpSession.connect(
        host: endpoint.host,
        port: endpoint.port,
        username: endpoint.username,
        password: '',
        privateKey: key.privateText,
        pinnedFingerprint: await _storage.readFingerprint(endpoint),
      );
      try {
        await trial.disconnect();
      } catch (_) {
        // The login worked; how it ends does not matter.
      } finally {
        trial.dispose();
      }
    } on SftpFfiError_OperationFailed catch (failure) {
      throw FormatException(
        'The key is in .ssh/authorized_keys, but logging in with it failed: '
        '${failure.message}. The server may read keys from another place or '
        'not allow them; its administrator can tell.',
      );
    }
    _update(
      () => _message =
          '${added ? 'Key installed' : 'The key was already installed'}. '
          'You can log in here without a password.',
    );
  }

  Future<void> _forgetPin() async {
    final endpoint = _readEndpoint(requireUser: false);
    if (await _confirm(
      'Forget saved fingerprint?',
      'The next connection to ${endpoint.address} will require you to verify '
          'its fingerprint again.',
      'Forget fingerprint',
    )) {
      await _storage.forgetFingerprint(endpoint);
      _update(() => _message = 'Saved fingerprint removed.');
    }
  }

  Future<void> _useSavedPassword() async {
    final endpoint = _readEndpoint();
    final password = await _storage.readPassword(endpoint);
    if (!mounted) return;
    if (password == null) {
      setState(() => _message = 'No password is saved for this account.');
    } else {
      _password.text = password;
      _filled = endpoint;
      setState(() => _rememberPassword = true);
    }
  }

  Future<void> _readLocal(Directory directory) async {
    final rows = <_FileRow>[];
    await for (final entity in directory.list(followLinks: false)) {
      if (entity is! File && entity is! Directory) continue;
      final info = await entity.stat();
      rows.add(
        _FileRow(
          name: p.basename(entity.path),
          path: entity.path,
          directory: entity is Directory,
          bytes: BigInt.from(info.size),
        ),
      );
    }
    rows.sort((a, b) {
      if (a.directory != b.directory) return a.directory ? -1 : 1;
      return a.name.toLowerCase().compareTo(b.name.toLowerCase());
    });
    _update(() {
      _localDirectory = directory;
      _localFiles = rows;
      _localSelected = null;
    });
  }

  Future<void> _readRemote(String path) async {
    final session = _session;
    if (session == null) return; // disconnected meanwhile
    final entries = await session.listDir(remotePath: path);
    _update(() {
      _remoteDirectory = path;
      _remoteFiles = [
        for (final entry in entries.where((entry) => safeFileName(entry.name)))
          _FileRow(
            name: entry.name,
            path: p.posix.join(path, entry.name),
            directory: entry.isDirectory,
            bytes: entry.size,
          ),
      ];
      _remoteSelected = null;
    });
  }

  Future<void> _import() async {
    final directory = _localDirectory!;
    final picks = await openFiles();
    if (picks.isEmpty) return;
    try {
      for (var index = 0; index < picks.length; index++) {
        _update(() => _activity = 'Importing ${index + 1} of ${picks.length}');
        await importFile(picks[index], directory);
      }
    } finally {
      await _readLocal(directory);
    }
    _update(() => _message = 'Imported ${picks.length} file(s).');
  }

  Future<void> _makeFolder(bool remote) async {
    final name = await _prompt('New ${remote ? 'remote' : 'local'} folder', '');
    if (name == null) return;
    if (!safeFileName(name)) {
      throw const FormatException('Enter a single folder name.');
    }
    if (remote) {
      await _session!.createDir(
        remotePath: p.posix.join(_remoteDirectory, name),
      );
      await _readRemote(_remoteDirectory);
    } else {
      await Directory(p.join(_localDirectory!.path, name)).create();
      await _readLocal(_localDirectory!);
    }
    _update(() => _message = 'Created $name.');
  }

  Future<void> _remove(_FileRow row, {required bool remote}) async {
    if (!await _confirm(
      'Delete ${remote ? 'remote' : 'local'} item?',
      row.directory
          ? 'Delete “${row.name}”? Only empty folders can be deleted.'
          : 'Permanently delete “${row.name}”?',
      'Delete',
    )) {
      return;
    }
    if (remote) {
      if (row.directory) {
        await _session!.removeDir(remotePath: row.path);
      } else {
        await _session!.removeFile(remotePath: row.path);
      }
      await _readRemote(_remoteDirectory);
    } else {
      final entity = row.directory ? Directory(row.path) : File(row.path);
      await entity.delete();
      await _readLocal(_localDirectory!);
    }
    _update(() => _message = 'Deleted ${row.name}.');
  }

  Future<void> _upload(_FileRow row) async {
    if (!safeFileName(row.name)) {
      throw const FormatException('This file name cannot be used remotely.');
    }
    final remotePath = p.posix.join(_remoteDirectory, row.name);
    if (!await _confirm(
      'Upload file?',
      'Send “${row.name}” to the remote folder? This replaces any file '
          'with the same name.',
      'Upload',
      detail: remotePath,
    )) {
      return;
    }
    _update(() => _activity = 'Uploading ${row.name}');
    final bytes = await _session!.uploadFile(
      localPath: row.path,
      remotePath: remotePath,
    );
    await _readRemote(_remoteDirectory);
    _update(() => _message = 'Uploaded ${row.name} · ${_size(bytes)}');
  }

  Future<void> _download(_FileRow row) async {
    final dir = _localDirectory!;
    Future<bool> taken(String name) async =>
        await FileSystemEntity.type(p.join(dir.path, name)) !=
        FileSystemEntityType.notFound;

    var name = row.name;
    while (await taken(name)) {
      var copy = 1;
      late String suggestion;
      do {
        suggestion =
            '${p.basenameWithoutExtension(name)} (${copy++})${p.extension(name)}';
      } while (await taken(suggestion));
      final chosen = await _prompt('Name taken, save as', suggestion);
      if (chosen == null) return;
      if (!safeFileName(chosen)) {
        throw const FormatException('Enter a single file name.');
      }
      name = chosen;
    }
    final session = _session;
    if (session == null) return;
    final bytes = await session.downloadFile(
      remotePath: row.path,
      localPath: p.join(dir.path, name),
    );
    await _readLocal(dir);
    _update(() => _message = 'Downloaded $name · ${_size(bytes)}');
  }

  Future<void> _share(_FileRow row) async {
    final box = context.findRenderObject();
    await SharePlus.instance.share(
      ShareParams(
        files: [XFile(row.path)],
        sharePositionOrigin: box is RenderBox
            ? box.localToGlobal(Offset.zero) & box.size
            : null,
      ),
    );
  }

  Future<void> _goToRemote() async {
    final path = await _prompt('Remote folder', _remoteDirectory);
    if (path == null) return;
    if (path.contains('\u0000')) {
      throw const FormatException('Enter a valid path.');
    }
    await _readRemote(path);
  }

  Future<String?> _prompt(
    String title,
    String initial, {
    bool secret = false,
  }) async {
    if (!mounted) return null;
    var value = initial;
    return showDialog<String>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text(title),
        content: TextFormField(
          initialValue: initial,
          autofocus: true,
          obscureText: secret,
          enableSuggestions: !secret,
          autocorrect: !secret,
          decoration: InputDecoration(labelText: title),
          onChanged: (text) => value = text,
          onFieldSubmitted: (text) =>
              Navigator.pop(context, secret ? text : text.trim()),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () =>
                Navigator.pop(context, secret ? value : value.trim()),
            child: const Text('Continue'),
          ),
        ],
      ),
    ).then((value) => value == null || value.isEmpty ? null : value);
  }

  Future<bool> _confirm(
    String title,
    String message,
    String action, {
    String? detail,
  }) async {
    if (!mounted) return false;
    return await showDialog<bool>(
          context: context,
          builder: (context) => AlertDialog(
            title: Text(title),
            content: SingleChildScrollView(
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(message),
                  if (detail != null) ...[
                    const SizedBox(height: 12),
                    SelectableText(detail),
                  ],
                ],
              ),
            ),
            actions: [
              TextButton(
                onPressed: () => Navigator.pop(context, false),
                child: const Text('Cancel'),
              ),
              FilledButton(
                onPressed: () => Navigator.pop(context, true),
                child: Text(action),
              ),
            ],
          ),
        ) ??
        false;
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final endpoint = _endpoint;
    final status = _error ?? _activity ?? _message;
    return Scaffold(
      appBar: AppBar(
        title: Text(endpoint == null ? 'OptiVNC' : endpoint.address),
        actions: [
          if (_session != null)
            IconButton(
              tooltip: 'Install key on this server',
              onPressed: _busy
                  ? null
                  : () => _run('Installing the key', _installKey),
              icon: const Icon(Icons.key_outlined),
            ),
          if (_session != null)
            IconButton(
              tooltip: 'Disconnect',
              // Stays enabled during a transfer: disconnecting abandons it.
              onPressed: () => _busy
                  // The abandoned operation reports the closed session.
                  ? unawaited(_disconnect().catchError((Object _) {}))
                  : _run('Disconnecting', _disconnect),
              icon: const Icon(Icons.logout),
            ),
        ],
        bottom: _busy
            ? const PreferredSize(
                preferredSize: Size.fromHeight(3),
                child: LinearProgressIndicator(),
              )
            : null,
      ),
      body: SafeArea(
        child: Column(
          children: [
            if (status != null)
              Padding(
                padding: const EdgeInsets.fromLTRB(16, 8, 16, 0),
                child: Semantics(
                  liveRegion: true,
                  child: Card(
                    color: _error == null
                        ? theme.colorScheme.surfaceContainerHigh
                        : theme.colorScheme.errorContainer,
                    child: Padding(
                      padding: const EdgeInsets.all(12),
                      child: SelectableText(status),
                    ),
                  ),
                ),
              ),
            Expanded(
              child: _session == null ? _connectionForm() : _fileBrowser(),
            ),
          ],
        ),
      ),
    );
  }

  Widget _connectionForm() => ListView(
    padding: const EdgeInsets.all(20),
    children: [
      Align(
        alignment: Alignment.topCenter,
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 480),
          child: Card(
            child: Padding(
              padding: const EdgeInsets.all(20),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Align(
                    alignment: Alignment.centerLeft,
                    child: Icon(
                      Icons.lan_outlined,
                      size: 32,
                      color: Theme.of(context).colorScheme.primary,
                    ),
                  ),
                  const SizedBox(height: 12),
                  Text(
                    'Connect to an SFTP server',
                    style: Theme.of(context).textTheme.headlineSmall,
                  ),
                  const SizedBox(height: 16),
                  if (widget.host == null) _vncServers(),
                  const SizedBox(height: 8),
                  Row(
                    children: [
                      Expanded(
                        child: TextField(
                          controller: _host,
                          enabled: !_busy,
                          onChanged: (_) => _addressEdited(),
                          autocorrect: false,
                          textInputAction: TextInputAction.next,
                          decoration: const InputDecoration(labelText: 'Host'),
                        ),
                      ),
                      const SizedBox(width: 12),
                      SizedBox(
                        width: 90,
                        child: TextField(
                          controller: _port,
                          enabled: !_busy,
                          onChanged: (_) => _addressEdited(),
                          keyboardType: TextInputType.number,
                          textInputAction: TextInputAction.next,
                          decoration: const InputDecoration(labelText: 'Port'),
                        ),
                      ),
                    ],
                  ),
                  const SizedBox(height: 12),
                  TextField(
                    controller: _user,
                    enabled: !_busy,
                    onChanged: (_) => _addressEdited(),
                    autocorrect: false,
                    textInputAction: TextInputAction.next,
                    decoration: const InputDecoration(labelText: 'Username'),
                  ),
                  const SizedBox(height: 12),
                  TextField(
                    controller: _password,
                    enabled: !_busy,
                    obscureText: !_showPassword,
                    enableSuggestions: false,
                    autocorrect: false,
                    onSubmitted: (_) => _run('Connecting', _connect),
                    decoration: InputDecoration(
                      labelText: _useKey && _key != null
                          ? 'Password (if the key is not enough)'
                          : 'Password',
                      suffixIcon: IconButton(
                        tooltip: _showPassword
                            ? 'Hide password'
                            : 'Show password',
                        onPressed: _busy
                            ? null
                            : () => setState(
                                () => _showPassword = !_showPassword,
                              ),
                        icon: Icon(
                          _showPassword
                              ? Icons.visibility_off_outlined
                              : Icons.visibility_outlined,
                        ),
                      ),
                    ),
                  ),
                  CheckboxListTile(
                    contentPadding: EdgeInsets.zero,
                    title: const Text('Remember password'),
                    value: _rememberPassword,
                    onChanged: _busy
                        ? null
                        : (value) => setState(() => _rememberPassword = value!),
                  ),
                  SshKeyCard(
                    publicLine: _key?.publicLine,
                    fingerprint: _key?.fingerprint,
                    use: _useKey,
                    enabled: !_busy,
                    onUse: (use) => setState(() => _useKey = use),
                    onCreate: () => _run('Creating an SSH key', _createKey),
                    onImport: () => _run('Importing an SSH key', _importKey),
                    onShare: () =>
                        _run('Sharing the public key', () => _shareKey(_key!)),
                    onRemove: () => _run('Removing the SSH key', _removeKey),
                  ),
                  const SizedBox(height: 12),
                  FilledButton.icon(
                    onPressed: _busy
                        ? null
                        : () => _run('Connecting', _connect),
                    icon: const Icon(Icons.login),
                    label: const Text('Connect'),
                  ),
                  Wrap(
                    children: [
                      TextButton(
                        onPressed: _busy
                            ? null
                            : () => _run(
                                'Reading saved password',
                                _useSavedPassword,
                              ),
                        child: const Text('Use saved password'),
                      ),
                      TextButton(
                        onPressed: _busy
                            ? null
                            : () => _run(
                                'Managing saved fingerprint',
                                _forgetPin,
                              ),
                        child: const Text('Forget fingerprint'),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    ],
  );

  /// Machines already known from VNC; a tap fills in the form.
  Widget _vncServers() => ValueListenableBuilder(
    valueListenable: savedVncHosts,
    builder: (context, hosts, _) {
      // One machine may run several VNC servers.
      final machines = {for (final host in hosts.reversed) host.host: host};
      return Wrap(
        spacing: 8,
        children: [
          for (final host in machines.values.toList().reversed)
            ActionChip(
              avatar: const Icon(Icons.desktop_windows_outlined),
              label: Text(host.name.isEmpty ? host.host : host.name),
              tooltip: 'Use ${host.host}',
              onPressed: _busy
                  ? null
                  : () => _run('Filling in the server', () => _fillFrom(host)),
            ),
        ],
      );
    },
  );

  Widget _fileBrowser() {
    final local = _localDirectory!;
    final root = _localRoot!;
    final localRow = _localSelected;
    final remoteRow = _remoteSelected;
    final localPane = _FilePane(
      title: 'Local',
      icon: Icons.phone_android,
      path: p.relative(local.path, from: root.path) == '.'
          ? 'OptiVNC'
          : 'OptiVNC/${p.relative(local.path, from: root.path)}',
      files: _localFiles,
      selected: localRow,
      enabled: !_busy,
      up: local.path == root.path
          ? null
          : () => _run('Opening local folder', () => _readLocal(local.parent)),
      refresh: () => _run('Reading local folder', () => _readLocal(local)),
      select: (row) => setState(() => _localSelected = row),
      open: (row) =>
          _run('Opening local folder', () => _readLocal(Directory(row.path))),
      actions: [
        _action(
          'Import',
          Icons.add_to_drive_outlined,
          () => _run('Choosing files', _import),
        ),
        _action(
          'Folder',
          Icons.create_new_folder_outlined,
          () => _run('Creating local folder', () => _makeFolder(false)),
        ),
        _action(
          'Upload',
          Icons.upload,
          localRow == null || localRow.directory
              ? null
              : () => _run('Preparing upload', () => _upload(localRow)),
        ),
        _action(
          'Share',
          Icons.ios_share,
          localRow == null || localRow.directory
              ? null
              : () => _run('Sharing file', () => _share(localRow)),
        ),
        _action(
          'Delete',
          Icons.delete_outline,
          localRow == null
              ? null
              : () => _run(
                  'Deleting local item',
                  () => _remove(localRow, remote: false),
                ),
        ),
      ],
    );
    final remotePane = _FilePane(
      title: 'Remote',
      icon: Icons.dns_outlined,
      path: _remoteDirectory,
      files: _remoteFiles,
      selected: remoteRow,
      enabled: !_busy,
      up: _remoteDirectory == '.' || _remoteDirectory == '/'
          ? null
          : () => _run(
              'Opening remote folder',
              () => _readRemote(
                p.posix.basename(_remoteDirectory) == '..'
                    ? p.posix.join(_remoteDirectory, '..')
                    : p.posix.dirname(_remoteDirectory),
              ),
            ),
      refresh: () =>
          _run('Reading remote folder', () => _readRemote(_remoteDirectory)),
      select: (row) => setState(() => _remoteSelected = row),
      open: (row) => _run('Opening remote folder', () => _readRemote(row.path)),
      goTo: () => _run('Choosing remote folder', _goToRemote),
      actions: [
        _action(
          'Folder',
          Icons.create_new_folder_outlined,
          () => _run('Creating remote folder', () => _makeFolder(true)),
        ),
        _action(
          'Download',
          Icons.download,
          remoteRow == null || remoteRow.directory
              ? null
              : () => _run(
                  'Downloading ${remoteRow.name}',
                  () => _download(remoteRow),
                ),
        ),
        _action(
          'Delete',
          Icons.delete_outline,
          remoteRow == null
              ? null
              : () => _run(
                  'Deleting remote item',
                  () => _remove(remoteRow, remote: true),
                ),
        ),
      ],
    );
    return LayoutBuilder(
      builder: (context, constraints) {
        if (constraints.maxWidth >= 820) {
          return Row(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Expanded(child: localPane),
              Expanded(child: remotePane),
            ],
          );
        }
        return ListView(
          children: [
            SizedBox(height: 310, child: localPane),
            SizedBox(height: 310, child: remotePane),
          ],
        );
      },
    );
  }

  Widget _action(String title, IconData icon, VoidCallback? callback) =>
      TextButton.icon(
        onPressed: _busy ? null : callback,
        icon: Icon(icon, size: 18),
        label: Text(title),
      );
}

class _FileRow {
  const _FileRow({
    required this.name,
    required this.path,
    required this.directory,
    required this.bytes,
  });

  final String name;
  final String path;
  final bool directory;
  final BigInt bytes;
}

String _size(BigInt bytes) {
  const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB'];
  var amount = bytes.toDouble();
  var unit = 0;
  while (amount >= 1024 && unit < units.length - 1) {
    amount /= 1024;
    unit++;
  }
  return '${amount.toStringAsFixed(unit == 0 ? 0 : 1)} ${units[unit]}';
}

class _FilePane extends StatelessWidget {
  const _FilePane({
    required this.title,
    required this.icon,
    required this.path,
    required this.files,
    required this.selected,
    required this.enabled,
    required this.up,
    required this.refresh,
    required this.select,
    required this.open,
    required this.actions,
    this.goTo,
  });

  final String title;
  final IconData icon;
  final String path;
  final List<_FileRow> files;
  final _FileRow? selected;
  final bool enabled;
  final VoidCallback? up;
  final VoidCallback refresh;
  final ValueChanged<_FileRow?> select;
  final ValueChanged<_FileRow> open;
  final List<Widget> actions;
  final VoidCallback? goTo;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Card(
      clipBehavior: Clip.antiAlias,
      margin: const EdgeInsets.fromLTRB(12, 8, 12, 8),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          ListTile(
            leading: Icon(icon, color: theme.colorScheme.primary),
            title: Text(title, style: theme.textTheme.titleMedium),
            subtitle: Text(path, maxLines: 1, overflow: TextOverflow.ellipsis),
            trailing: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                if (goTo != null)
                  IconButton(
                    tooltip: 'Go to remote folder',
                    onPressed: enabled ? goTo : null,
                    icon: const Icon(Icons.route_outlined),
                  ),
                IconButton(
                  tooltip: 'Parent folder',
                  onPressed: enabled ? up : null,
                  icon: const Icon(Icons.arrow_upward),
                ),
                IconButton(
                  tooltip: 'Refresh $title files',
                  onPressed: enabled ? refresh : null,
                  icon: const Icon(Icons.refresh),
                ),
              ],
            ),
          ),
          const Divider(height: 1),
          Expanded(
            child: files.isEmpty
                ? const Center(child: Text('No files in this folder'))
                : ListView.builder(
                    primary: false,
                    itemCount: files.length,
                    itemBuilder: (context, index) {
                      final row = files[index];
                      final chosen = row == selected;
                      return ListTile(
                        enabled: enabled,
                        leading: Icon(
                          row.directory
                              ? Icons.folder_outlined
                              : Icons.insert_drive_file_outlined,
                        ),
                        title: Text(
                          row.name,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                        ),
                        subtitle: row.directory ? null : Text(_size(row.bytes)),
                        selected: chosen,
                        selectedTileColor: theme.colorScheme.secondaryContainer,
                        onTap: !enabled
                            ? null
                            : row.directory
                            ? () => open(row)
                            : () => select(chosen ? null : row),
                        trailing: row.directory
                            ? Checkbox(
                                value: chosen,
                                semanticLabel: 'Select ${row.name}',
                                onChanged: !enabled
                                    ? null
                                    : (checked) =>
                                          select(checked! ? row : null),
                              )
                            : chosen
                            ? const Icon(Icons.check_circle_outline)
                            : null,
                      );
                    },
                  ),
          ),
          const Divider(height: 1),
          SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            padding: const EdgeInsets.symmetric(horizontal: 6),
            child: Row(children: actions),
          ),
        ],
      ),
    );
  }
}
