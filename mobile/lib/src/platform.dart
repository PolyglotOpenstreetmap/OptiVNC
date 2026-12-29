import 'dart:async';

import 'package:flutter/services.dart';

/// Links and the screen lock, handled by `MainActivity` on Android. Other
/// platforms have no handler, which reads as "no link" and does nothing.
abstract final class AppPlatform {
  static const _channel = MethodChannel('optivnc/app');

  /// Call [onLink] for the link the app was started with and for later ones.
  static Future<void> listenForLinks(void Function(String link) onLink) async {
    var newer = false;
    _channel.setMethodCallHandler((call) async {
      if (call.method != 'link') return;
      newer = true;
      onLink(call.arguments as String);
    });
    try {
      final link = await _channel.invokeMethod<String>('takeInitialLink');
      if (link != null && !newer) onLink(link);
    } on MissingPluginException {
      // Links are Android only.
    }
  }

  static Future<void> keepScreenOn(bool on) async {
    try {
      await _channel.invokeMethod<void>('keepScreenOn', on);
    } on MissingPluginException {
      // Android only.
    }
  }
}
