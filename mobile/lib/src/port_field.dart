// Keep compatibility with Flutter releases before Material UI was split out.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

/// The port next to the host, wide enough for 5 digits at any text size.
class PortField extends StatelessWidget {
  const PortField({
    super.key,
    required this.controller,
    required this.enabled,
    required this.onChanged,
  });

  final TextEditingController controller;
  final bool enabled;
  final ValueChanged<String> onChanged;

  @override
  Widget build(BuildContext context) => SizedBox(
    // The space beside the text, and the text with its cursor.
    width: 32 + MediaQuery.textScalerOf(context).scale(86),
    child: TextField(
      controller: controller,
      enabled: enabled,
      onChanged: onChanged,
      keyboardType: TextInputType.number,
      textInputAction: TextInputAction.next,
      decoration: const InputDecoration(labelText: 'Port'),
    ),
  );
}
