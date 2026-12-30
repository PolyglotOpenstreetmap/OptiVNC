import 'package:flutter_secure_storage/flutter_secure_storage.dart';

/// The one store for passwords, keys and pins. By default the Android plugin
/// deletes a value it cannot read and reports that there is none: a server
/// with a lost pin would be trusted anew.
const secureStore = FlutterSecureStorage(
  aOptions: AndroidOptions(resetOnError: false),
);
