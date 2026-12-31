// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:optivnc_mobile/src/home.dart';

import 'support.dart';

void main() {
  for (final scale in [1.0, 2.0]) {
    testWidgets('a port of 5 digits fits, text scale $scale', (t) async {
      Store({});
      mockApp();
      t.platformDispatcher.textScaleFactorTestValue = scale;
      addTearDown(t.platformDispatcher.clearAllTestValues);
      await t.pumpWidget(const MaterialApp(home: Home()));
      await t.pumpAndSettle();
      for (final tab in ['VNC', 'SFTP']) {
        await t.tap(find.text(tab).last);
        await t.pumpAndSettle();
        final port = find.widgetWithText(TextField, 'Port');
        await t.enterText(port, '15902');
        await t.pumpAndSettle();
        final text = t.state<ScrollableState>(
          find.descendant(of: port, matching: find.byType(Scrollable)),
        );
        expect(text.position.maxScrollExtent, 0, reason: tab);
      }
    });
  }
}
