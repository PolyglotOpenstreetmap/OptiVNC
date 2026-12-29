import 'dart:io';

// Keep compatibility with Flutter releases before Material UI was split out.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    show ExternalLibrary;

import 'src/home.dart';
import 'src/rust/frb_generated.dart';
import 'src/vnc/storage.dart';

void main() {
  WidgetsFlutterBinding.ensureInitialized();
  runApp(OptiVncMobile(initialization: _initializeRust()));
}

Future<void> _initializeRust() async {
  final library = switch (Platform.operatingSystem) {
    'android' => ExternalLibrary.open('liboptivnc_ffi.so'),
    // The iOS runner force-loads the Rust static archive into the executable.
    'ios' => ExternalLibrary.process(iKnowHowToUseIt: true),
    _ => throw UnsupportedError('OptiVNC mobile requires Android or iOS.'),
  };
  await OptiVncRust.init(externalLibrary: library);
  await installPinStore();
}

class OptiVncMobile extends StatelessWidget {
  const OptiVncMobile({super.key, required this.initialization});

  final Future<void> initialization;

  @override
  Widget build(BuildContext context) => MaterialApp(
    title: 'OptiVNC',
    theme: ThemeData(
      colorScheme: ColorScheme.fromSeed(
        seedColor: const Color(0xff8993ff),
        brightness: Brightness.dark,
      ),
      scaffoldBackgroundColor: const Color(0xff101320),
      inputDecorationTheme: const InputDecorationTheme(
        border: OutlineInputBorder(),
      ),
    ),
    home: FutureBuilder<void>(
      future: initialization,
      builder: (context, snapshot) {
        if (snapshot.hasError) {
          return Scaffold(
            appBar: AppBar(title: const Text('OptiVNC')),
            body: SafeArea(
              minimum: const EdgeInsets.all(24),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    'Could not start the native client',
                    style: Theme.of(context).textTheme.headlineSmall,
                  ),
                  const SizedBox(height: 12),
                  const Text(
                    'Check that the app includes the OptiVNC native library.',
                  ),
                  const SizedBox(height: 12),
                  SelectableText('${snapshot.error}'),
                ],
              ),
            ),
          );
        }
        if (snapshot.connectionState != ConnectionState.done) {
          return const Scaffold(
            body: Center(child: CircularProgressIndicator()),
          );
        }
        return const Home();
      },
    ),
  );
}
