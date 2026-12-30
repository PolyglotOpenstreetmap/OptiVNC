import 'package:flutter/services.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';

/// The one store for passwords, keys and pins. By default the Android plugin
/// deletes a value it cannot read and reports that there is none: a server
/// with a lost pin would be trusted anew.
const secureStore = FlutterSecureStorage(
  aOptions: AndroidOptions(resetOnError: false),
);

/// A stored value that is there but cannot be read.
class UnreadableValue implements Exception {
  const UnreadableValue(this.what, this.wayOut);
  final String what;
  final String wayOut;

  @override
  String toString() =>
      'The phone could not read $what. Try again. If it keeps failing, '
      '$wayOut';
}

/// Null if there is no such value. [what] and [wayOut] tell the user which
/// value could not be read, and how to go on without it.
Future<String?> readSecure(String key, String what, String wayOut) async {
  try {
    return await secureStore.read(key: key);
  } on PlatformException {
    throw UnreadableValue(what, wayOut);
  }
}
