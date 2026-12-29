import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/services.dart';

/// X11 keysyms sent for keys that are not characters.
abstract final class Keysym {
  static const backspace = 0xff08;
  static const tab = 0xff09;
  static const enter = 0xff0d;
  static const escape = 0xff1b;
  static const home = 0xff50;
  static const left = 0xff51;
  static const up = 0xff52;
  static const right = 0xff53;
  static const down = 0xff54;
  static const pageUp = 0xff55;
  static const pageDown = 0xff56;
  static const end = 0xff57;
  static const insert = 0xff63;
  static const f1 = 0xffbe;
  static const shift = 0xffe1;
  static const control = 0xffe3;
  static const alt = 0xffe9;
  static const meta = 0xffeb;
  static const delete = 0xffff;

  /// Latin-1 keysyms equal the code point; others use the Unicode form.
  static int ofRune(int rune) => rune <= 0xff ? rune : 0x01000000 + rune;
}

final _special = <LogicalKeyboardKey, int>{
  LogicalKeyboardKey.backspace: Keysym.backspace,
  LogicalKeyboardKey.tab: Keysym.tab,
  LogicalKeyboardKey.enter: Keysym.enter,
  LogicalKeyboardKey.numpadEnter: Keysym.enter,
  LogicalKeyboardKey.escape: Keysym.escape,
  LogicalKeyboardKey.home: Keysym.home,
  LogicalKeyboardKey.arrowLeft: Keysym.left,
  LogicalKeyboardKey.arrowUp: Keysym.up,
  LogicalKeyboardKey.arrowRight: Keysym.right,
  LogicalKeyboardKey.arrowDown: Keysym.down,
  LogicalKeyboardKey.pageUp: Keysym.pageUp,
  LogicalKeyboardKey.pageDown: Keysym.pageDown,
  LogicalKeyboardKey.end: Keysym.end,
  LogicalKeyboardKey.insert: Keysym.insert,
  LogicalKeyboardKey.delete: Keysym.delete,
  for (final (index, key) in [
    LogicalKeyboardKey.f1,
    LogicalKeyboardKey.f2,
    LogicalKeyboardKey.f3,
    LogicalKeyboardKey.f4,
    LogicalKeyboardKey.f5,
    LogicalKeyboardKey.f6,
    LogicalKeyboardKey.f7,
    LogicalKeyboardKey.f8,
    LogicalKeyboardKey.f9,
    LogicalKeyboardKey.f10,
    LogicalKeyboardKey.f11,
    LogicalKeyboardKey.f12,
  ].indexed)
    key: Keysym.f1 + index,
};

/// The keysym of a hardware key that does not type a character, else null.
int? specialKeysym(LogicalKeyboardKey key) => _special[key];

/// What the soft keyboard did between two states of the hidden text field:
/// characters to erase at the end, then text to type.
({int erase, String insert}) diffText(String before, String after) {
  final a = before.runes.toList();
  final b = after.runes.toList();
  var same = 0;
  while (same < math.min(a.length, b.length) && a[same] == b[same]) {
    same++;
  }
  return (
    erase: a.length - same,
    insert: String.fromCharCodes(b.sublist(same)),
  );
}

/// Sends input one event at a time, in order. Calls into Rust run on several
/// threads, so without this a button release could overtake a move. Moves
/// still waiting are replaced by newer ones.
class InputQueue {
  final _waiting = <_Input>[];
  bool _running = false;
  bool _closed = false;

  /// Completes with whether [send] ran without an error. A move replaced by a
  /// newer one, and input left when the queue closes, count as not sent.
  Future<bool> add(Future<void> Function() send, {bool move = false}) {
    if (_closed) return Future.value(false);
    if (move && _waiting.isNotEmpty && _waiting.last.move) {
      _waiting.removeLast().done.complete(false);
    }
    final input = _Input(send, move: move);
    _waiting.add(input);
    if (!_running) unawaited(_run());
    return input.done.future;
  }

  void close() {
    _closed = true;
    for (final input in _waiting) {
      input.done.complete(false);
    }
    _waiting.clear();
  }

  Future<void> _run() async {
    _running = true;
    while (_waiting.isNotEmpty) {
      final input = _waiting.removeAt(0);
      try {
        await input.send();
        input.done.complete(true);
      } catch (_) {
        // A dead connection is reported by the session's event stream.
        input.done.complete(false);
      }
    }
    _running = false;
  }
}

class _Input {
  _Input(this.send, {required this.move});

  final Future<void> Function() send;
  final bool move;
  final done = Completer<bool>();
}
