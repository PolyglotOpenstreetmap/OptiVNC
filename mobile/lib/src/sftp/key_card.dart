import 'package:file_selector/file_selector.dart';
// Keep compatibility with Flutter releases before Material UI was split out.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

/// Create, import and choose the SSH key this phone logs in with.
class SshKeyCard extends StatelessWidget {
  const SshKeyCard({
    super.key,
    required this.publicLine,
    required this.fingerprint,
    required this.use,
    required this.enabled,
    required this.onUse,
    required this.onCreate,
    required this.onImport,
    required this.onShare,
    required this.onRemove,
  });

  /// Null when there is no key yet.
  final String? publicLine;
  final String? fingerprint;
  final bool use;
  final bool enabled;
  final ValueChanged<bool> onUse;
  final VoidCallback onCreate;
  final VoidCallback onImport;
  final VoidCallback onShare;
  final VoidCallback onRemove;

  @override
  Widget build(BuildContext context) {
    final line = publicLine;
    Widget button(String text, VoidCallback action) =>
        TextButton(onPressed: enabled ? action : null, child: Text(text));
    if (line == null) {
      return Wrap(
        crossAxisAlignment: WrapCrossAlignment.center,
        children: [
          const Text('Log in with an SSH key:'),
          button('Create key', onCreate),
          button('Import key', onImport),
        ],
      );
    }
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        SwitchListTile(
          contentPadding: EdgeInsets.zero,
          title: const Text('Log in with SSH key'),
          subtitle: Text(
            fingerprint ?? '',
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
          value: use,
          onChanged: enabled ? onUse : null,
        ),
        if (use)
          Text(
            'New server? Connect with the password once, then tap the key '
            'button at the top to install the key there.',
            style: Theme.of(context).textTheme.bodySmall,
          ),
        Wrap(
          children: [
            button(
              'Copy public key',
              () => Clipboard.setData(ClipboardData(text: line)),
            ),
            button('Share public key', onShare),
            button('Remove key', onRemove),
          ],
        ),
      ],
    );
  }
}

/// Let the user paste a private key or choose its file. Null if they cancel.
Future<String?> askForPrivateKey(BuildContext context) => showDialog<String>(
  context: context,
  builder: (_) => const _PrivateKeyDialog(),
);

class _PrivateKeyDialog extends StatefulWidget {
  const _PrivateKeyDialog();

  @override
  State<_PrivateKeyDialog> createState() => _PrivateKeyDialogState();
}

class _PrivateKeyDialogState extends State<_PrivateKeyDialog> {
  final _text = TextEditingController();
  String? _error;

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  Future<void> _paste() async {
    final data = await Clipboard.getData(Clipboard.kTextPlain);
    if (!mounted) return;
    final text = data?.text ?? '';
    setState(() {
      _text.text = text;
      _error = text.trim().isEmpty ? 'The clipboard has no text.' : null;
    });
  }

  Future<void> _chooseFile() async {
    try {
      final file = await openFile();
      if (file == null) return;
      final text = await file.length() > 64 * 1024
          ? null
          : await file.readAsString();
      if (!mounted) return;
      if (text == null) {
        setState(() => _error = 'This file is too large for a private key.');
      } else {
        Navigator.pop(context, text);
      }
    } catch (_) {
      if (mounted) setState(() => _error = 'This file is not a private key.');
    }
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
    title: const Text('Import a private key'),
    content: SingleChildScrollView(
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          const Text(
            'For a key you already use elsewhere, such as ~/.ssh/id_ed25519 '
            'on a computer. No key yet? Cancel and tap Create key.',
          ),
          const SizedBox(height: 12),
          TextField(
            controller: _text,
            minLines: 3,
            maxLines: 6,
            autocorrect: false,
            enableSuggestions: false,
            onChanged: (_) => setState(() => _error = null),
            decoration: InputDecoration(
              labelText: 'Private key',
              hintText: '-----BEGIN OPENSSH PRIVATE KEY-----',
              errorText: _error,
            ),
          ),
          Wrap(
            children: [
              TextButton.icon(
                onPressed: _paste,
                icon: const Icon(Icons.content_paste, size: 18),
                label: const Text('Paste'),
              ),
              TextButton.icon(
                onPressed: _chooseFile,
                icon: const Icon(Icons.folder_open, size: 18),
                label: const Text('Choose file'),
              ),
            ],
          ),
        ],
      ),
    ),
    actions: [
      TextButton(
        onPressed: () => Navigator.pop(context),
        child: const Text('Cancel'),
      ),
      FilledButton(
        onPressed: _text.text.trim().isEmpty
            ? null
            : () => Navigator.pop(context, _text.text),
        child: const Text('Import'),
      ),
    ],
  );
}
