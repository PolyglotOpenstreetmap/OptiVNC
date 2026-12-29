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
