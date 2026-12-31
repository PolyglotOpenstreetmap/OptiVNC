// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:optivnc_mobile/src/sftp/key_card.dart';
import 'package:optivnc_mobile/src/sftp/workspace.dart';
import 'package:optivnc_mobile/src/vnc/storage.dart';

void main() {
  final pi = VncHost('192.0.2.1', 5900, username: 'pi', name: 'raspberrypi');
  final plain = VncHost('box', 5901);

  Future<List<String>> form(WidgetTester tester) async {
    await tester.pumpAndSettle();
    return [
      for (final field in tester.widgetList<TextField>(find.byType(TextField)))
        field.controller!.text,
    ];
  }

  setUp(() {
    FlutterSecureStorage.setMockInitialValues({
      pi.passwordKey: 'account',
      plain.passwordKey: 'vnc-only',
    });
    savedVncHosts.value = [pi, plain];
    lastVncConnection.value = null;
  });

  testWidgets('opens filled in for a VNC server', (tester) async {
    await tester.pumpWidget(MaterialApp(home: SftpWorkspace(host: pi)));
    expect(await form(tester), ['192.0.2.1', '22', 'pi', 'account']);
  });

  testWidgets('the SFTP tab offers the saved VNC servers', (tester) async {
    await tester.pumpWidget(const MaterialApp(home: SftpWorkspace()));
    expect(await form(tester), ['', '22', '', '']);
    await tester.tap(find.text('raspberrypi'));
    expect(await form(tester), ['192.0.2.1', '22', 'pi', 'account']);
    // A password without a user name only opens the VNC server.
    await tester.tap(find.text('box'));
    expect(await form(tester), ['box', '22', '', '']);
  });

  testWidgets('the SFTP tab proposes the host of a VNC connection', (
    tester,
  ) async {
    await tester.pumpWidget(const MaterialApp(home: SftpWorkspace()));
    await tester.pumpAndSettle();
    lastVncConnection.value = pi;
    expect(await form(tester), ['192.0.2.1', '22', 'pi', 'account']);
    lastVncConnection.value = plain;
    expect(await form(tester), ['box', '22', '', '']);
  });

  testWidgets('a VNC connection does not replace a typed address', (
    tester,
  ) async {
    await tester.pumpWidget(const MaterialApp(home: SftpWorkspace()));
    await tester.pumpAndSettle();
    await tester.enterText(find.widgetWithText(TextField, 'Host'), 'mine');
    lastVncConnection.value = pi;
    expect(await form(tester), ['mine', '22', '', '']);
  });

  testWidgets('offers to create or import a key', (tester) async {
    await tester.pumpWidget(const MaterialApp(home: SftpWorkspace()));
    await tester.pumpAndSettle();
    expect(find.text('Create key'), findsOneWidget);
    expect(find.text('Import key'), findsOneWidget);
    expect(find.byType(Switch), findsNothing);
  });

  testWidgets('a key can be switched off and removed', (tester) async {
    final calls = <String>[];
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: SshKeyCard(
            publicLine: 'ssh-ed25519 AAAA phone',
            fingerprint: 'SHA256:abc',
            use: true,
            enabled: true,
            onUse: (use) => calls.add('use $use'),
            onCreate: () => calls.add('create'),
            onImport: () => calls.add('import'),
            onShare: () => calls.add('share'),
            onRemove: () => calls.add('remove'),
          ),
        ),
      ),
    );
    expect(find.text('SHA256:abc'), findsOneWidget);
    expect(find.text('Create key'), findsNothing);
    await tester.tap(find.byType(Switch));
    await tester.tap(find.text('Share public key'));
    await tester.tap(find.text('Remove key'));
    expect(calls, ['use false', 'share', 'remove']);
  });

  testWidgets('a private key can be pasted', (tester) async {
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      SystemChannels.platform,
      (call) async =>
          call.method == 'Clipboard.getData' ? {'text': 'the key'} : null,
    );
    String? imported;
    await tester.pumpWidget(
      MaterialApp(
        home: Builder(
          builder: (context) => TextButton(
            onPressed: () async => imported = await askForPrivateKey(context),
            child: const Text('open'),
          ),
        ),
      ),
    );
    await tester.tap(find.text('open'));
    await tester.pumpAndSettle();
    expect(find.text('Choose file'), findsOneWidget);
    await tester.tap(find.text('Import'));
    await tester.pumpAndSettle();
    expect(imported, isNull, reason: 'nothing to import yet');
    await tester.tap(find.text('Paste'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Import'));
    await tester.pumpAndSettle();
    expect(imported, 'the key');
  });

  testWidgets('a password does not move to another account', (tester) async {
    await tester.pumpWidget(MaterialApp(home: SftpWorkspace(host: pi)));
    expect(await form(tester), ['192.0.2.1', '22', 'pi', 'account']);
    await tester.enterText(find.widgetWithText(TextField, 'Host'), 'other');
    expect(await form(tester), ['other', '22', 'pi', '']);
  });
}
