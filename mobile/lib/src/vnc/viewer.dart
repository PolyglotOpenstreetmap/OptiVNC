import 'dart:async';
import 'dart:math' as math;
import 'dart:ui' as ui;

// Keep compatibility with Flutter releases before Material UI was split out.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../platform.dart';
import '../rust/api.dart';
import '../sftp/workspace.dart';
import 'connect_page.dart' show describeVncError;
import 'input.dart';
import 'storage.dart';

/// What the fingers on the screen are doing.
enum _Gesture {
  none,

  /// One finger down: may become a tap, a long press or a drag.
  one,

  /// The left button is held and follows the finger.
  drag,

  /// Two fingers down: may become a zoom, a pan or a scroll.
  two,
  view,
  wheel,

  /// Finished; waiting for the remaining fingers to lift.
  done,
}

/// Shows one connected session and closes it when removed. Pops with true
/// when the user wants to connect again after the connection was lost.
class VncViewer extends StatefulWidget {
  const VncViewer({
    super.key,
    required this.session,
    required this.host,
    this.onViewOnly,
  });

  final VncSession session;
  final VncHost host;

  /// Called when the user switches view only on or off.
  final ValueChanged<bool>? onViewOnly;

  @override
  State<VncViewer> createState() => _VncViewerState();
}

class _VncViewerState extends State<VncViewer> with WidgetsBindingObserver {
  static const _slop = 12.0;
  static const _wheelStep = 24.0;
  static const _maxZoom = 8.0;

  /// Text kept in the hidden field so that Backspace has something to erase.
  static const _seed = '________________';

  final _input = InputQueue();
  final _repaint = ValueNotifier<int>(0);
  final _text = TextEditingController(text: _seed);
  late final _textFocus = FocusNode(onKeyEvent: _onHardwareKey);
  final _screenFocus = FocusNode();
  late final StreamSubscription<SessionEvent> _events;
  String _typed = _seed;

  ui.Image? _image;
  Size _desktop = Size.zero;
  Size _view = Size.zero;
  double _fit = 1;
  double _zoom = 1;
  Offset _origin = Offset.zero;
  bool _paused = false;

  /// The picture is from before the app went to the background. Nothing is
  /// sent until a newer one is shown: a tap would hit what is there now.
  bool _stale = false;

  /// How often the app went to the background.
  int _pauses = 0;

  /// The full refresh asked for on return, once it has its number, and the
  /// last one the picture on screen has the whole answer to.
  int? _awaited;
  int _refreshed = 0;

  /// Ends the wait before a frame that arrived in the background is shown.
  Completer<void>? _wake;

  /// The viewer that keeps the screen on. After Reconnect the old one is
  /// disposed when the new one is already open.
  static _VncViewerState? _awake;

  /// Last pointer position on the remote desktop.
  Offset? _cursor;
  String? _remoteClipboard;
  String? _closed;
  final _modifiers = <int>{};
  bool _scrollMode = false;
  late bool _viewOnly = widget.host.viewOnly;

  final _fingers = <int, Offset>{};
  _Gesture _gesture = _Gesture.none;
  Offset _start = Offset.zero;
  Offset _lastFocal = Offset.zero;
  double _startSpan = 0;
  double _lastSpan = 0;
  double _wheel = 0;
  Timer? _longPress;
  Offset? _lastTap;
  final _sinceTap = Stopwatch();

  VncSession get _session => widget.session;
  double get _scale => _fit * _zoom;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _awake = this;
    unawaited(AppPlatform.keepScreenOn(true));
    _events = _session.listen().listen(
      _onEvent,
      onError: (Object error) => _end(describeVncError(error)),
      onDone: () => _end(describeVncError(null)),
    );
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _allowSleep();
    _wakeUp();
    _longPress?.cancel();
    _input.close();
    unawaited(_events.cancel());
    final session = _session;
    unawaited(session.disconnect().whenComplete(session.dispose));
    _image?.dispose();
    _image = null;
    _repaint.dispose();
    _text.dispose();
    _textFocus.dispose();
    _screenFocus.dispose();
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    final wasPaused = _paused;
    _paused =
        state == AppLifecycleState.paused || state == AppLifecycleState.hidden;
    if (_paused && !wasPaused) {
      // Let go of a held button while that can still be sent.
      _cancelGesture();
      _pauses++;
      _awaited = null;
      setState(() => _stale = true);
    }
    if (state == AppLifecycleState.resumed) _wakeUp();
    if (state == AppLifecycleState.resumed && _closed == null) {
      final pauses = _pauses;
      _input.add(() async {
        final number = await _session.requestFullRefresh();
        if (!mounted || pauses != _pauses) return;
        _awaited = number;
        _checkFresh();
      });
    }
  }

  void _checkFresh() {
    final awaited = _awaited;
    if (_stale && awaited != null && _refreshed >= awaited) {
      setState(() => _stale = false);
    }
  }

  void _allowSleep() {
    if (_awake != this) return;
    _awake = null;
    unawaited(AppPlatform.keepScreenOn(false));
  }

  void _wakeUp() {
    _wake?.complete();
    _wake = null;
  }

  // Session events

  void _onEvent(SessionEvent event) {
    switch (event) {
      case SessionEvent_Frame():
        unawaited(_showFrame(event));
      case SessionEvent_Clipboard(:final text):
        setState(() => _remoteClipboard = text);
      case SessionEvent_Heartbeat():
        break;
      case SessionEvent_Closed(:final error):
        _end(describeVncError(error));
    }
  }

  void _end(String reason) {
    if (!mounted || _closed != null) return;
    _cancelGesture();
    _input.close();
    _textFocus.unfocus();
    _allowSleep();
    setState(() => _closed = reason);
  }

  Future<void> _showFrame(SessionEvent_Frame frame) async {
    try {
      if (_paused) {
        // Nobody is looking: slow the server down, but answer often enough
        // that the session is not taken for dead.
        final wake = _wake = Completer<void>();
        final timer = Timer(const Duration(seconds: 5), _wakeUp);
        await wake.future;
        timer.cancel();
      }
      final buffer = await ui.ImmutableBuffer.fromUint8List(frame.rgba);
      final descriptor = ui.ImageDescriptor.raw(
        buffer,
        width: frame.width,
        height: frame.height,
        pixelFormat: ui.PixelFormat.rgba8888,
      );
      final codec = await descriptor.instantiateCodec();
      final image = (await codec.getNextFrame()).image;
      codec.dispose();
      descriptor.dispose();
      buffer.dispose();
      if (!mounted) {
        image.dispose();
        return;
      }
      _image?.dispose();
      _image = image;
      _refreshed = frame.refreshed;
      _checkFresh();
      final size = Size(frame.width.toDouble(), frame.height.toDouble());
      if (size == _desktop) {
        _repaint.value++;
      } else {
        setState(() {
          _desktop = size;
          _zoom = 1;
        });
      }
    } catch (_) {
      // A frame that cannot be shown is skipped; the next one replaces it.
    } finally {
      if (mounted) _session.ackFrame();
    }
  }

  // View

  /// Fit the desktop to the space there is without the soft keyboard, so
  /// opening the keyboard does not shrink the picture.
  void _layout(Size view, double keyboard) {
    if (_desktop.isEmpty || view.isEmpty) return;
    _fit = math.min(
      view.width / _desktop.width,
      (view.height + keyboard) / _desktop.height,
    );
    final cursor = _cursor;
    if (view != _view && cursor != null) {
      // Keep what the user is typing into above the keyboard.
      final below = _origin.dy + cursor.dy * _scale - (view.height - 40);
      if (below > 0) _origin -= Offset(0, below);
    }
    _view = view;
    _clampOrigin();
  }

  void _clampOrigin() {
    double clamp(double origin, double view, double content) => content <= view
        ? (view - content) / 2
        : origin.clamp(view - content, 0).toDouble();
    _origin = Offset(
      clamp(_origin.dx, _view.width, _desktop.width * _scale),
      clamp(_origin.dy, _view.height, _desktop.height * _scale),
    );
  }

  bool get _allVisible =>
      _desktop.width * _scale <= _view.width + 1 &&
      _desktop.height * _scale <= _view.height + 1;

  void _transform(Offset focal, Offset pan, double factor) {
    final before = _scale;
    _zoom = (_zoom * factor).clamp(1, _maxZoom).toDouble();
    _origin = focal + pan - (focal - _origin) * (_scale / before);
    _clampOrigin();
    _repaint.value++;
  }

  Offset _toDesktop(Offset point) {
    final p = (point - _origin) / _scale;
    return Offset(
      p.dx.clamp(0, math.max(0, _desktop.width - 1)).toDouble(),
      p.dy.clamp(0, math.max(0, _desktop.height - 1)).toDouble(),
    );
  }

  // Input

  /// The only way input reaches the server, so that view only and an old
  /// picture stop it all.
  /// Completes with whether the event was sent.
  Future<bool> _send(Future<void> Function() event, {bool move = false}) =>
      _viewOnly || _stale ? Future.value(false) : _input.add(event, move: move);

  void _setViewOnly(bool on) {
    // Let go of a held button while that can still be sent, and do not turn a
    // finger that came down before the switch into a click after it.
    _cancelGesture();
    if (on) {
      _screenFocus.requestFocus();
      _resetText();
    }
    setState(() {
      _viewOnly = on;
      _modifiers.clear();
    });
    widget.onViewOnly?.call(on);
  }

  // Pointer

  void _move(Offset at) {
    _cursor = at;
    _repaint.value++;
    final (x, y) = (at.dx.round(), at.dy.round());
    _send(() => _session.pointerMove(x: x, y: y), move: true);
  }

  void _button(PointerButton button, bool down) {
    final at = _cursor;
    if (at == null) return;
    final (x, y) = (at.dx.round(), at.dy.round());
    _send(() => _session.pointerButton(x: x, y: y, button: button, down: down));
  }

  void _click(Offset at, PointerButton button) {
    _move(at);
    _button(button, true);
    _button(button, false);
  }

  void _tap(Offset point) {
    final last = _lastTap;
    // The second tap of a double click lands where the first one did.
    final again =
        last != null &&
        _sinceTap.elapsedMilliseconds < 400 &&
        (point - last).distance < 32;
    final at = again ? last : point;
    _lastTap = again ? null : point;
    _sinceTap
      ..reset()
      ..start();
    _click(_toDesktop(at), PointerButton.left);
  }

  void _cancelGesture() {
    _longPress?.cancel();
    if (_gesture == _Gesture.drag) _button(PointerButton.left, false);
    _gesture = _fingers.isEmpty ? _Gesture.none : _Gesture.done;
  }

  Offset get _focal =>
      _fingers.values.reduce((a, b) => a + b) / _fingers.length.toDouble();

  double get _span {
    if (_fingers.length < 2) return 0;
    final points = _fingers.values.toList();
    return (points[0] - points[1]).distance;
  }

  void _onDown(PointerDownEvent event) {
    if (_desktop.isEmpty || _stale || _closed != null) return;
    _fingers[event.pointer] = event.localPosition;
    if (_fingers.length == 1) {
      _gesture = _Gesture.one;
      _start = event.localPosition;
      _longPress?.cancel();
      if (_viewOnly) return;
      _longPress = Timer(const Duration(milliseconds: 500), () {
        if (_gesture != _Gesture.one) return;
        _gesture = _Gesture.done;
        unawaited(HapticFeedback.mediumImpact());
        _click(_toDesktop(_start), PointerButton.right);
      });
    } else if (_fingers.length == 2 && _gesture != _Gesture.done) {
      _cancelGesture();
      _gesture = _Gesture.two;
      _start = _lastFocal = _focal;
      _startSpan = _lastSpan = _span;
    } else {
      _cancelGesture();
    }
  }

  void _onMove(PointerMoveEvent event) {
    if (!_fingers.containsKey(event.pointer)) return;
    _fingers[event.pointer] = event.localPosition;
    if (_gesture == _Gesture.one &&
        (event.localPosition - _start).distance > _slop) {
      _longPress?.cancel();
      if (_viewOnly) {
        // With nothing to drag over there, one finger moves the view.
        _gesture = _Gesture.view;
        _lastFocal = _start;
        _lastSpan = 0;
      } else if (_scrollMode) {
        _startWheel(_start);
      } else {
        _gesture = _Gesture.drag;
        _move(_toDesktop(_start));
        _button(PointerButton.left, true);
      }
    }
    if (_gesture == _Gesture.two) {
      if ((_span - _startSpan).abs() > 2 * _slop) {
        _gesture = _Gesture.view;
      } else if ((_focal - _start).distance > _slop) {
        if (_allVisible && !_viewOnly) {
          _startWheel(_start);
        } else {
          _gesture = _Gesture.view;
        }
      }
    }
    switch (_gesture) {
      case _Gesture.drag:
        _move(_toDesktop(event.localPosition));
      case _Gesture.view:
        final (focal, span) = (_focal, _span);
        _transform(
          _lastFocal,
          focal - _lastFocal,
          _lastSpan > 0 ? span / _lastSpan : 1,
        );
        _lastFocal = focal;
        _lastSpan = span;
      case _Gesture.wheel:
        final focal = _focal;
        // Like a page under the finger: up shows what is further down.
        _wheel += _lastFocal.dy - focal.dy;
        _lastFocal = focal;
        final steps = (_wheel / _wheelStep).truncate();
        if (steps == 0) break;
        _wheel -= steps * _wheelStep;
        final at = _cursor!;
        final (x, y) = (at.dx.round(), at.dy.round());
        _send(() => _session.pointerScroll(x: x, y: y, steps: steps));
      case _Gesture.none || _Gesture.one || _Gesture.two || _Gesture.done:
        break;
    }
  }

  void _startWheel(Offset point) {
    _gesture = _Gesture.wheel;
    _wheel = 0;
    _lastFocal = point;
    _move(_toDesktop(point));
  }

  void _onUp(PointerEvent event) {
    if (_fingers.remove(event.pointer) == null) return;
    _longPress?.cancel();
    if (_gesture == _Gesture.one && event is PointerUpEvent && !_viewOnly) {
      _tap(_start);
    }
    if (_gesture == _Gesture.drag && event is PointerUpEvent) {
      _move(_toDesktop(event.localPosition));
    }
    _cancelGesture();
  }

  // Keyboard

  /// Press and release [keysym] with the modifiers chosen in the key bar,
  /// which then let go.
  void _key(int keysym, {Iterable<int>? modifiers}) {
    final held = (modifiers ?? _modifiers).toList();
    if (modifiers == null && _modifiers.isNotEmpty) {
      setState(_modifiers.clear);
    }
    _send(() async {
      final down = <int>[];
      try {
        for (final key in [...held, keysym]) {
          down.add(key);
          await _session.keyEvent(keysym: key, down: true);
        }
      } finally {
        for (final key in down.reversed) {
          await _session.keyEvent(keysym: key, down: false);
        }
      }
    });
  }

  void _type(String text) {
    if (text.isEmpty) return;
    if (_modifiers.isEmpty) {
      _send(() => _session.typeText(text: text));
      return;
    }
    // Shortcuts are named by the unshifted key; Shift is its own button.
    for (final rune in text.toLowerCase().runes) {
      _key(Keysym.ofRune(rune));
    }
  }

  void _onTextChanged(String text) {
    final change = diffText(_typed, text);
    _typed = text;
    for (var i = 0; i < change.erase; i++) {
      _key(Keysym.backspace);
    }
    _type(change.insert);
    // Start over when the seed is used up or the text gets long, but not
    // while the keyboard is still working on a word.
    final composing = _text.value.isComposingRangeValid;
    if (text.length < 4 || (text.length > 200 && !composing)) _resetText();
  }

  void _resetText() {
    _typed = _seed;
    _text.value = const TextEditingValue(
      text: _seed,
      selection: TextSelection.collapsed(offset: _seed.length),
    );
  }

  KeyEventResult _onHardwareKey(FocusNode node, KeyEvent event) {
    // The field sees keys first; what it leaves is text it takes itself.
    if (node == _screenFocus && _textFocus.hasFocus) {
      return KeyEventResult.ignored;
    }
    if (_closed != null || event is KeyUpEvent) return KeyEventResult.ignored;
    if (_viewOnly) {
      // Not for the server, and not for the buttons of the app either. Leave
      // the phone its own keys, such as Back and volume.
      final typed = event.character?.isNotEmpty ?? false;
      return typed ||
              specialKeysym(event.logicalKey) != null ||
              event.logicalKey == LogicalKeyboardKey.select
          ? KeyEventResult.handled
          : KeyEventResult.ignored;
    }
    final keyboard = HardwareKeyboard.instance;
    final typed = event.character ?? '';
    // AltGr types a character of its own, such as @ on a German keyboard.
    final special = specialKeysym(event.logicalKey);
    final altGr =
        special == null &&
        keyboard.logicalKeysPressed.contains(LogicalKeyboardKey.altRight) &&
        !keyboard.isControlPressed &&
        typed.isNotEmpty &&
        typed.toLowerCase() != event.logicalKey.keyLabel.toLowerCase();
    final held = {
      ..._modifiers,
      if (keyboard.isControlPressed) Keysym.control,
      if (keyboard.isAltPressed && !altGr) Keysym.alt,
      if (keyboard.isMetaPressed) Keysym.meta,
    };
    if (special != null) {
      if (_modifiers.isNotEmpty) setState(_modifiers.clear);
      _key(
        special,
        modifiers: {...held, if (keyboard.isShiftPressed) Keysym.shift},
      );
      return KeyEventResult.handled;
    }
    final id = event.logicalKey.keyId;
    if (held.isNotEmpty && id >= 0x20 && id <= 0xff) {
      if (_modifiers.isNotEmpty) setState(_modifiers.clear);
      _key(id, modifiers: {...held, if (keyboard.isShiftPressed) Keysym.shift});
      return KeyEventResult.handled;
    }
    final character = event.character;
    if (node == _screenFocus && character != null && character.isNotEmpty) {
      _type(character);
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }

  void _toggleKeyboard(bool shown) {
    if (shown) {
      _screenFocus.requestFocus();
    } else if (_textFocus.hasFocus) {
      // Back closed the keyboard but left the field focused.
      unawaited(SystemChannels.textInput.invokeMethod<void>('TextInput.show'));
    } else {
      _resetText();
      _textFocus.requestFocus();
    }
  }

  // Menu

  Future<void> _sendClipboard() async {
    final text = (await Clipboard.getData(Clipboard.kTextPlain))?.text;
    if (!mounted || _viewOnly) return;
    if (text == null || text.isEmpty) {
      _notify('The phone clipboard has no text.');
      return;
    }
    final sent = await _send(() => _session.setClipboard(text: text));
    if (!mounted) return;
    _notify(
      sent
          ? 'Clipboard sent. Paste it on the remote desktop.'
          : 'Could not send the clipboard.',
    );
  }

  Future<void> _copyRemoteClipboard() async {
    await Clipboard.setData(ClipboardData(text: _remoteClipboard!));
    if (mounted) _notify('Remote clipboard copied to the phone.');
  }

  void _notify(String message) => ScaffoldMessenger.of(context)
    ..hideCurrentSnackBar()
    ..showSnackBar(
      SnackBar(
        content: Text(message),
        duration: const Duration(seconds: 2),
        behavior: SnackBarBehavior.floating,
      ),
    );

  Future<void> _leave() async {
    if (_closed == null) {
      final leave = await showDialog<bool>(
        context: context,
        builder: (context) => AlertDialog(
          title: const Text('Disconnect?'),
          content: Text('This closes the session on ${widget.host.address}.'),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(context, false),
              child: const Text('Stay'),
            ),
            FilledButton(
              onPressed: () => Navigator.pop(context, true),
              child: const Text('Disconnect'),
            ),
          ],
        ),
      );
      if (leave != true) return;
    }
    if (mounted) Navigator.pop(context, false);
  }

  @override
  Widget build(BuildContext context) {
    final keyboard = MediaQuery.viewInsetsOf(context).bottom;
    return PopScope(
      canPop: false,
      onPopInvokedWithResult: (popped, _) {
        if (!popped) unawaited(_leave());
      },
      child: Focus(
        focusNode: _screenFocus,
        autofocus: true,
        onKeyEvent: _onHardwareKey,
        child: Scaffold(
          backgroundColor: Colors.black,
          body: SafeArea(
            child: Column(
              children: [
                Expanded(
                  child: Stack(
                    fit: StackFit.expand,
                    children: [
                      _hiddenField(),
                      LayoutBuilder(
                        builder: (context, constraints) {
                          _layout(constraints.biggest, keyboard);
                          return Listener(
                            behavior: HitTestBehavior.opaque,
                            onPointerDown: _onDown,
                            onPointerMove: _onMove,
                            onPointerUp: _onUp,
                            onPointerCancel: _onUp,
                            child: Semantics(
                              label: 'Remote desktop',
                              child: ClipRect(
                                child: CustomPaint(
                                  painter: _DesktopPainter(this),
                                  size: Size.infinite,
                                ),
                              ),
                            ),
                          );
                        },
                      ),
                      if (_stale && _closed == null) _updatingCard(),
                      if (_closed case final reason?) _closedCard(reason),
                    ],
                  ),
                ),
                if (_closed == null)
                  _viewOnly ? _viewOnlyBar() : _keyBar(keyboard > 0),
              ],
            ),
          ),
        ),
      ),
    );
  }

  /// Takes the soft keyboard's text. It lies under the desktop, unseen.
  Widget _hiddenField() => Align(
    alignment: Alignment.topLeft,
    child: ExcludeSemantics(
      child: IgnorePointer(
        child: Opacity(
          opacity: 0,
          child: SizedBox(
            width: 1,
            height: 1,
            child: TextField(
              controller: _text,
              focusNode: _textFocus,
              decoration: null,
              autocorrect: false,
              enableSuggestions: false,
              enableInteractiveSelection: false,
              // Plain key presses: no suggestions and no learned words.
              keyboardType: TextInputType.visiblePassword,
              textInputAction: TextInputAction.send,
              onChanged: _onTextChanged,
              // Replaces the default, which would close the keyboard.
              onEditingComplete: () => _key(Keysym.enter),
            ),
          ),
        ),
      ),
    ),
  );

  Widget _updatingCard() => const Align(
    alignment: Alignment.topCenter,
    child: Card(
      margin: EdgeInsets.all(12),
      child: Padding(
        padding: EdgeInsets.symmetric(horizontal: 16, vertical: 10),
        child: Text('Updating the picture…'),
      ),
    ),
  );

  Widget _closedCard(String reason) => ColoredBox(
    color: Colors.black54,
    child: Center(
      child: Card(
        margin: const EdgeInsets.all(24),
        child: Padding(
          padding: const EdgeInsets.all(20),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Text(
                'Disconnected',
                style: Theme.of(context).textTheme.titleLarge,
              ),
              const SizedBox(height: 12),
              Text(reason, textAlign: TextAlign.center),
              const SizedBox(height: 20),
              Wrap(
                spacing: 12,
                children: [
                  TextButton(
                    onPressed: () => Navigator.pop(context, false),
                    child: const Text('Close'),
                  ),
                  FilledButton(
                    onPressed: () => Navigator.pop(context, true),
                    child: const Text('Reconnect'),
                  ),
                ],
              ),
            ],
          ),
        ),
      ),
    ),
  );

  Widget _bar(List<Widget> children) => Material(
    color: Theme.of(context).colorScheme.surfaceContainer,
    child: SizedBox(height: 52, child: Row(children: children)),
  );

  Widget _viewOnlyBar() => _bar([
    const SizedBox(width: 16),
    const Icon(Icons.visibility_outlined),
    const SizedBox(width: 8),
    const Expanded(child: Text('View only', overflow: TextOverflow.ellipsis)),
    // A tap is too easy to make by accident.
    TextButton.icon(
      onPressed: () => _notify('Hold the button to send input again.'),
      onLongPress: () => _setViewOnly(false),
      icon: const Icon(Icons.lock_outline),
      label: const Text('Hold to unlock'),
    ),
    _menu(),
  ]);

  Widget _keyBar(bool keyboardShown) {
    Widget key(String label, int keysym, {IconData? icon}) => icon == null
        ? TextButton(onPressed: () => _key(keysym), child: Text(label))
        : IconButton(
            tooltip: label,
            onPressed: () => _key(keysym),
            icon: Icon(icon),
          );
    Widget modifier(String label, int keysym) => Padding(
      padding: const EdgeInsets.symmetric(horizontal: 3),
      child: FilterChip(
        label: Text(label),
        showCheckmark: false,
        selected: _modifiers.contains(keysym),
        onSelected: (on) => setState(
          () => on ? _modifiers.add(keysym) : _modifiers.remove(keysym),
        ),
      ),
    );
    return _bar([
      IconButton(
        tooltip: keyboardShown ? 'Hide keyboard' : 'Show keyboard',
        onPressed: () => _toggleKeyboard(keyboardShown),
        icon: Icon(
          keyboardShown ? Icons.keyboard_hide : Icons.keyboard_outlined,
        ),
      ),
      IconButton(
        tooltip: 'Scroll with one finger',
        isSelected: _scrollMode,
        onPressed: () => setState(() => _scrollMode = !_scrollMode),
        icon: const Icon(Icons.swipe_vertical_outlined),
        selectedIcon: const Icon(Icons.swipe_vertical),
      ),
      IconButton(
        tooltip: 'View only',
        onPressed: () => _setViewOnly(true),
        icon: const Icon(Icons.lock_open_outlined),
      ),
      Expanded(
        child: ListView(
          scrollDirection: Axis.horizontal,
          children: [
            modifier('Ctrl', Keysym.control),
            modifier('Alt', Keysym.alt),
            modifier('Shift', Keysym.shift),
            modifier('Win', Keysym.meta),
            key('Esc', Keysym.escape),
            key('Tab', Keysym.tab),
            key('Left', Keysym.left, icon: Icons.arrow_back),
            key('Up', Keysym.up, icon: Icons.arrow_upward),
            key('Down', Keysym.down, icon: Icons.arrow_downward),
            key('Right', Keysym.right, icon: Icons.arrow_forward),
            key('Del', Keysym.delete),
            key('Home', Keysym.home),
            key('End', Keysym.end),
            key('PgUp', Keysym.pageUp),
            key('PgDn', Keysym.pageDown),
            for (var n = 0; n < 12; n++) key('F${n + 1}', Keysym.f1 + n),
          ],
        ),
      ),
      _menu(),
    ]);
  }

  Widget _menu() => PopupMenuButton<VoidCallback>(
    tooltip: 'More',
    onSelected: (action) => action(),
    itemBuilder: (_) => [
      PopupMenuItem(
        // The desktop stays connected underneath.
        value: () => unawaited(openSftp(context, widget.host)),
        child: const Text('Files on this server (SFTP)'),
      ),
      PopupMenuItem(
        enabled: !_viewOnly,
        value: () => unawaited(_sendClipboard()),
        child: const Text('Send phone clipboard'),
      ),
      PopupMenuItem(
        enabled: _remoteClipboard != null,
        value: () => unawaited(_copyRemoteClipboard()),
        child: const Text('Copy remote clipboard'),
      ),
      PopupMenuItem(
        enabled: !_viewOnly,
        value: () =>
            _key(Keysym.delete, modifiers: const [Keysym.control, Keysym.alt]),
        child: const Text('Send Ctrl+Alt+Del'),
      ),
      PopupMenuItem(
        value: () => setState(() => _zoom = 1),
        child: const Text('Fit to screen'),
      ),
      PopupMenuItem(
        value: () => _input.add(_session.requestFullRefresh),
        child: const Text('Refresh'),
      ),
      PopupMenuItem(
        value: () => unawaited(_leave()),
        child: const Text('Disconnect'),
      ),
    ],
  );
}

class _DesktopPainter extends CustomPainter {
  _DesktopPainter(this.state) : super(repaint: state._repaint);

  final _VncViewerState state;

  @override
  void paint(Canvas canvas, Size size) {
    final image = state._image;
    if (image == null) return;
    final scale = state._scale;
    canvas.drawImageRect(
      image,
      Offset.zero & state._desktop,
      state._origin & state._desktop * scale,
      Paint()
        ..filterQuality = scale < 1 ? FilterQuality.medium : FilterQuality.low,
    );
    // Servers send the pointer's shape apart from the picture, so mark it.
    final cursor = state._cursor;
    if (cursor == null) return;
    final at = state._origin + cursor * scale;
    canvas
      ..drawCircle(at, 5, Paint()..color = Colors.black54)
      ..drawCircle(at, 3.5, Paint()..color = Colors.white);
  }

  @override
  bool shouldRepaint(_DesktopPainter oldDelegate) => true;
}
