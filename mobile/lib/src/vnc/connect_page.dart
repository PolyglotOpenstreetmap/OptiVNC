import 'dart:async';

// Keep compatibility with Flutter releases before Material UI was split out.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../platform.dart';
import '../rust/api.dart';
import '../sftp/workspace.dart';
import 'address.dart';
import 'storage.dart';
import 'viewer.dart';

class VncConnectPage extends StatefulWidget {
  const VncConnectPage({super.key, required this.onLink});

  /// A `vnc://` link arrived: bring this page to the front.
  final VoidCallback onLink;

  @override
  State<VncConnectPage> createState() => _VncConnectPageState();
}

class _VncConnectPageState extends State<VncConnectPage> {
  final _host = TextEditingController();
  final _port = TextEditingController(text: '5900');
  final _user = TextEditingController();
  final _password = TextEditingController();
  final _storage = const VncStorage();
  List<VncHost> get _hosts => savedVncHosts.value;
  bool _requireTls = true;
  bool _viewOnly = false;

  /// The server whose password and settings are in the form.
  VncHost? _filled;
  bool _rememberPassword = false;
  bool _showPassword = false;
  bool _busy = true;
  bool _viewing = false;
  bool _hostsRead = false;
  String? _pendingLink;
  String? _error;

  /// The server that [_error] says has an unreadable identity.
  VncHost? _unreadable;
  String? _message;

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  @override
  void dispose() {
    _host.dispose();
    _port.dispose();
    _user.dispose();
    _password.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    try {
      final hosts = await _storage.readHosts();
      _hostsRead = true;
      if (!mounted) return;
      savedVncHosts.value = hosts;
      if (hosts.isNotEmpty) await _fill(hosts.first);
    } catch (error) {
      _error = '$error';
    }
    if (!mounted) return;
    setState(() => _busy = false);
    // Links wait until the saved servers are known.
    await AppPlatform.listenForLinks(_onLink);
  }

  Future<void> _fill(VncHost host) async {
    _host.text = host.host;
    _port.text = '${host.port}';
    _user.text = host.username;
    _password.clear();
    _requireTls = host.requireTls;
    _viewOnly = host.viewOnly;
    // Before the read, which can fail: _addressEdited relies on it.
    _filled = host;
    _rememberPassword = false;
    final password = await _storage.readPassword(host);
    if (!mounted) return;
    _password.text = password ?? '';
    _rememberPassword = password != null;
    setState(() {});
  }

  /// A password and the choice to go without encryption belong to one server:
  /// do not take them along to another address.
  void _addressEdited() {
    final filled = _filled;
    if (filled == null || (_readForm()?.sameServer(filled) ?? false)) return;
    _filled = null;
    _password.clear();
    setState(() {
      _rememberPassword = false;
      _requireTls = true;
    });
  }

  void _onLink(String link) {
    if (!mounted) return;
    if (parseVncLink(link) == null) {
      // Not worth closing a session or leaving a page for.
      _notify('This VNC link has no usable address.');
      return;
    }
    widget.onLink();
    if (_busy) {
      // Taken up when the connection attempt or the open session ends.
      _pendingLink = link;
      if (_viewing) Navigator.of(context).popUntil((route) => route.isFirst);
      return;
    }
    unawaited(_openLink(link));
  }

  Future<void> _openLink(String link) async {
    final address = parseVncLink(link);
    if (address == null) return; // _onLink reported it.
    final target = VncHost(address.host, address.port ?? 5900);
    final saved = _hosts.where(target.sameServer).firstOrNull;
    if (saved != null) {
      await _connectSaved(saved);
      return;
    }
    // Any web page can hold a link, so an unknown server waits for a tap.
    _host.text = target.host;
    _port.text = '${target.port}';
    _user.clear();
    _password.clear();
    _filled = null;
    setState(() {
      _requireTls = true;
      _viewOnly = false;
      _rememberPassword = false;
      _error = null;
      _unreadable = null;
      _message = 'Check the server from the link, then tap Connect.';
    });
    if (!(ModalRoute.of(context)?.isCurrent ?? true)) {
      // The page on top is not closed: it may be at work.
      _notify('Go back to check the server from the link.');
    }
  }

  /// Show [message] on whatever page is on top.
  void _notify(String message) =>
      ScaffoldMessenger.of(context)
          .showSnackBar(SnackBar(content: Text(message)));

  Future<void> _connectSaved(VncHost host) async {
    if (_busy) return;
    // Nothing else may use the form until the connection has started.
    setState(() {
      _busy = true;
      _unreadable = null;
    });
    try {
      await _fill(host);
    } catch (error) {
      _error = '$error';
      await _finish();
      return;
    }
    if (!mounted) return;
    _busy = false;
    await _connect();
  }

  VncHost? _readForm() {
    final text = _host.text.trim();
    final address = text.contains('://')
        ? parseVncLink(text)
        : parseAddress(text);
    final port = address?.port ?? int.tryParse(_port.text.trim());
    if (address == null || port == null || port < 1 || port > 65535) {
      return null;
    }
    return VncHost(
      address.host,
      port,
      username: _user.text.trim(),
      requireTls: _requireTls,
      viewOnly: _viewOnly,
    );
  }

  Future<void> _connect() async {
    if (_busy) return;
    _unreadable = null;
    final form = _readForm();
    if (form == null) {
      setState(() => _error = 'Enter a host and a port from 1 to 65535.');
      return;
    }
    var host = form;
    _host.text = host.host;
    _port.text = '${host.port}';
    FocusScope.of(context).unfocus();
    setState(() {
      _busy = true;
      _error = null;
      _message = null;
    });
    final password = _password.text;
    final remember = _rememberPassword;
    var again = true;
    while (again && mounted) {
      again = false;
      try {
        final session = await _open(host, password);
        if (session == null) break;
        if (!mounted) {
          await session.disconnect();
          session.dispose();
          return;
        }
        await _remember(host.named(session.serverName()), password, remember);
        // A link that arrived meanwhile replaces this session.
        if (!mounted || _pendingLink != null) {
          await session.disconnect();
          session.dispose();
          break;
        }
        _viewing = true;
        again =
            await Navigator.of(context).push<bool>(
              MaterialPageRoute(
                builder: (_) => VncViewer(
                  session: session,
                  host: host,
                  onViewOnly: (on) {
                    // Also for connecting again.
                    host = host.withViewOnly(on);
                    _viewOnly = on;
                    unawaited(_rememberViewOnly(host));
                  },
                ),
              ),
            ) ??
            false;
        _viewing = false;
        if (_pendingLink != null) again = false;
      } catch (error) {
        _error = describeVncError(error, requireTls: host.requireTls);
        if (error is VncFfiError_PinStoreUnavailable) _unreadable = host;
      }
    }
    await _finish();
  }

  /// Free the form, or go on with a link that arrived meanwhile.
  Future<void> _finish() async {
    if (!mounted) return;
    setState(() => _busy = false);
    final link = _pendingLink;
    _pendingLink = null;
    if (link != null) await _openLink(link);
  }

  /// Connect, asking the user when the server's certificate has changed. Null
  /// when they decline.
  Future<VncSession?> _open(VncHost host, String password) async {
    Future<VncSession> open() => VncSession.connect(
      host: host.host,
      port: host.port,
      username: host.username.isEmpty ? null : host.username,
      password: password.isEmpty ? null : password,
      tlsPolicy: host.requireTls ? TlsMode.require : TlsMode.prefer,
    );
    try {
      return await open();
    } on VncFfiError_CertificateChanged catch (change) {
      if (!mounted) return null;
      // What Rust reports for TLS without a certificate.
      final anonymous = change.presented == 'no certificate';
      final trusted = await _confirm(
        'Server identity changed',
        '${host.address} no longer presents the key or certificate it had '
            'before${anonymous ? ', and now shows none at all' : ''}. '
            'Someone may be intercepting the connection. Continue only if '
            'you know why it changed.',
        'Trust new identity',
        detail: 'Saved\n${change.pinned}\n\nReceived\n${change.presented}',
      );
      if (!trusted) {
        _error = 'Not connected: the server identity changed.';
        return null;
      }
      final saved = await trustCertificate(
        host: host.host,
        port: host.port,
        fingerprint: change.presented,
      );
      if (!saved) {
        _error = 'Not connected: the new identity could not be saved.';
        return null;
      }
      return open();
    }
  }

  Future<void> _remember(VncHost host, String password, bool remember) async {
    _filled = host;
    lastVncConnection.value = host;
    try {
      // Never replace a list that could not be read.
      final known = _hostsRead ? _hosts : await _storage.readHosts();
      _hostsRead = true;
      final hosts = [host, ...known.where((other) => !host.sameServer(other))];
      if (mounted) setState(() => savedVncHosts.value = hosts);
      await _storage.writeHosts(hosts);
      if (remember) {
        await _storage.savePassword(host, password);
      } else {
        await _storage.forgetPassword(host);
      }
    } catch (_) {
      _error = 'Could not save this server or its password.';
    }
  }

  Future<void> _rememberViewOnly(VncHost host) async {
    final hosts = [
      for (final other in _hosts)
        host.sameServer(other) ? other.withViewOnly(host.viewOnly) : other,
    ];
    savedVncHosts.value = hosts;
    if (!_hostsRead) return;
    try {
      await _storage.writeHosts(hosts);
    } catch (_) {
      // It still applies to this session.
    }
  }

  Future<void> _remove(VncHost host) async {
    final confirmed = await _confirm(
      'Remove ${host.address}?',
      'This also forgets its saved password and identity.',
      'Remove',
    );
    if (!confirmed || !mounted) return;
    if (_filled?.sameServer(host) ?? false) {
      _filled = null;
      _password.clear();
      setState(() => _rememberPassword = false);
    }
    final hosts = _hosts.where((other) => !host.sameServer(other)).toList();
    try {
      await _storage.forgetPassword(host);
      if (!await forgetCertificate(host: host.host, port: host.port)) {
        throw StateError('The identity is still stored.');
      }
      await _storage.writeHosts(hosts);
      if (!mounted) return;
      setState(() {
        savedVncHosts.value = hosts;
        if (_unreadable?.sameServer(host) ?? false) {
          _unreadable = null;
          _error = null;
        }
      });
    } catch (_) {
      if (!mounted) return;
      setState(() {
        _unreadable = null;
        _error = 'Could not remove this server completely. Try again.';
      });
    }
  }

  /// The way out when the identity of [host], which need not be in the list,
  /// stays unreadable.
  Future<void> _forgetIdentity(VncHost host) async {
    // A link has to wait until the user has decided.
    setState(() => _busy = true);
    final confirmed = await _confirm(
      'Forget the identity of ${host.address}?',
      'The next connection then trusts whatever identity the server presents, '
          'so OptiVNC cannot tell you if it has changed or if someone is '
          'intercepting the connection. Do this only on a network you trust. '
          'Saved servers and passwords are kept.',
      'Forget identity',
    );
    if (confirmed) {
      var forgotten = false;
      try {
        forgotten = await forgetCertificate(host: host.host, port: host.port);
      } catch (_) {
        // Reported below.
      }
      if (forgotten) {
        _unreadable = null;
        _error = null;
        _message =
            'The identity of ${host.address} is forgotten. The next '
            'connection trusts it anew.';
      } else {
        _error =
            'Could not forget the identity of ${host.address}. It may still '
            'be stored. Try again.';
      }
    }
    await _finish();
  }

  Future<bool> _confirm(
    String title,
    String body,
    String action, {
    String? detail,
  }) async =>
      await showDialog<bool>(
        context: context,
        builder: (context) => AlertDialog(
          title: Text(title),
          content: SingleChildScrollView(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(body),
                if (detail != null) ...[
                  const SizedBox(height: 16),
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

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final status = _error ?? _message;
    final unreadable = _unreadable;
    return Scaffold(
      appBar: AppBar(
        title: const Text('OptiVNC'),
        bottom: _busy
            ? const PreferredSize(
                preferredSize: Size.fromHeight(3),
                child: LinearProgressIndicator(),
              )
            : null,
      ),
      body: SafeArea(
        child: ListView(
          padding: const EdgeInsets.all(20),
          children: [
            Align(
              alignment: Alignment.topCenter,
              child: ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 480),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    if (status != null)
                      Semantics(
                        liveRegion: true,
                        child: Card(
                          color: _error == null
                              ? theme.colorScheme.surfaceContainerHigh
                              : theme.colorScheme.errorContainer,
                          child: Padding(
                            padding: const EdgeInsets.all(12),
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: [
                                SelectableText(status),
                                if (unreadable != null)
                                  TextButton(
                                    onPressed: _busy
                                        ? null
                                        : () => unawaited(
                                            _forgetIdentity(unreadable),
                                          ),
                                    child: const Text('Forget identity'),
                                  ),
                              ],
                            ),
                          ),
                        ),
                      ),
                    _form(theme),
                    if (_hosts.isNotEmpty) ...[
                      const SizedBox(height: 20),
                      Text('Saved servers', style: theme.textTheme.titleMedium),
                      for (final host in _hosts)
                        ListTile(
                          contentPadding: EdgeInsets.zero,
                          leading: Icon(
                            host.requireTls
                                ? Icons.lock_outline
                                : Icons.lock_open,
                            semanticLabel: host.requireTls
                                ? 'Encryption required'
                                : 'Encryption not required',
                          ),
                          title: Text(
                            host.name.isEmpty ? host.address : host.name,
                          ),
                          subtitle: host.name.isEmpty
                              ? null
                              : Text(host.address),
                          onTap: _busy
                              ? null
                              : () => unawaited(_connectSaved(host)),
                          trailing: Row(
                            mainAxisSize: MainAxisSize.min,
                            children: [
                              IconButton(
                                tooltip: 'Files on ${host.host} (SFTP)',
                                onPressed: _busy
                                    ? null
                                    : () => unawaited(openSftp(context, host)),
                                icon: const Icon(Icons.folder_outlined),
                              ),
                              IconButton(
                                tooltip: 'Remove ${host.address}',
                                onPressed: _busy
                                    ? null
                                    : () => unawaited(_remove(host)),
                                icon: const Icon(Icons.delete_outline),
                              ),
                            ],
                          ),
                        ),
                    ],
                  ],
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _form(ThemeData theme) => Card(
    child: Padding(
      padding: const EdgeInsets.all(20),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text('Connect to a desktop', style: theme.textTheme.headlineSmall),
          const SizedBox(height: 20),
          Row(
            children: [
              Expanded(
                child: TextField(
                  controller: _host,
                  enabled: !_busy,
                  onChanged: (_) => _addressEdited(),
                  autocorrect: false,
                  keyboardType: TextInputType.url,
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
            autocorrect: false,
            enableSuggestions: false,
            textInputAction: TextInputAction.next,
            decoration: const InputDecoration(
              labelText: 'Username (if the server asks)',
            ),
          ),
          const SizedBox(height: 12),
          TextField(
            controller: _password,
            enabled: !_busy,
            obscureText: !_showPassword,
            enableSuggestions: false,
            autocorrect: false,
            onSubmitted: (_) => unawaited(_connect()),
            decoration: InputDecoration(
              labelText: 'Password',
              suffixIcon: IconButton(
                tooltip: _showPassword ? 'Hide password' : 'Show password',
                onPressed: () => setState(() => _showPassword = !_showPassword),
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
          SwitchListTile(
            contentPadding: EdgeInsets.zero,
            title: const Text('Require encryption'),
            subtitle: _requireTls
                ? null
                : const Text(
                    'Others on the network may see your screen and typing.',
                  ),
            value: _requireTls,
            onChanged: _busy
                ? null
                : (value) => setState(() => _requireTls = value),
          ),
          SwitchListTile(
            contentPadding: EdgeInsets.zero,
            title: const Text('View only'),
            subtitle: _viewOnly
                ? const Text('Touches and keys are not sent to the server.')
                : null,
            value: _viewOnly,
            onChanged: _busy
                ? null
                : (value) => setState(() => _viewOnly = value),
          ),
          const SizedBox(height: 8),
          FilledButton.icon(
            onPressed: _busy ? null : () => unawaited(_connect()),
            icon: const Icon(Icons.login),
            label: const Text('Connect'),
          ),
        ],
      ),
    ),
  );
}

String describeVncError(Object? error, {bool requireTls = false}) {
  const allowPlain =
      ' If the server has no encryption and you trust the network, turn off '
      'Require encryption.';
  final hint = requireTls ? allowPlain : '';
  return switch (error) {
    VncFfiError_AuthFailed(:final message) when message.contains('user name') =>
      'This server needs a username. On a Raspberry Pi, use the name and '
          'password you log in to it with.',
    VncFfiError_AuthFailed(:final message)
        when message.toLowerCase().contains('too many') =>
      'The server is blocking this phone for a while after failed attempts '
          '($message). Wait a few minutes before you try again.',
    VncFfiError_AuthFailed(:final message) =>
      'The server refused the login: $message',
    VncFfiError_Tls(:final message) =>
      'No encrypted connection: $message.$hint',
    VncFfiError_Unsupported(:final message) => '$message.',
    VncFfiError_Io(:final message) => 'Could not connect: $message',
    VncFfiError_Protocol(:final message) => 'Unexpected reply: $message',
    VncFfiError_Timeout(:final what) => 'No answer in time: $what',
    VncFfiError_InvalidArgument(:final message) => message,
    VncFfiError_CertificateChanged() => 'The server identity changed.',
    VncFfiError_PinStoreUnavailable() =>
      'The saved identity of this server could not be read, so the server was '
          'not trusted. Try again. If it keeps failing, use Forget identity '
          'and connect again; its identity is then trusted anew.',
    VncFfiError_ConnectionClosed() ||
    VncFfiError_SessionClosed() ||
    null => 'The connection was closed.',
    _ => '$error',
  };
}
