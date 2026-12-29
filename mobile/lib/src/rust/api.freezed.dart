// coverage:ignore-file
// GENERATED CODE - DO NOT MODIFY BY HAND
// ignore_for_file: type=lint
// ignore_for_file: unused_element, deprecated_member_use, deprecated_member_use_from_same_package, use_function_type_syntax_for_parameters, unnecessary_const, avoid_init_to_null, invalid_override_different_default_values_named, prefer_expression_function_bodies, annotate_overrides, invalid_annotation_target, unnecessary_question_mark

part of 'api.dart';

// **************************************************************************
// FreezedGenerator
// **************************************************************************

T _$identity<T>(T value) => value;

final _privateConstructorUsedError = UnsupportedError(
  'It seems like you constructed your class using `MyClass._()`. This constructor is only meant to be used by freezed and you are not supposed to need it nor use it.\nPlease check the documentation here for more information: https://github.com/rrousselGit/freezed#adding-getters-and-methods-to-our-models',
);

/// @nodoc
mixin _$SessionEvent {
  @optionalTypeArgs
  TResult when<TResult extends Object?>({
    required TResult Function(
      int width,
      int height,
      Uint8List rgba,
      int refreshed,
    )
    frame,
    required TResult Function(String text) clipboard,
    required TResult Function() heartbeat,
    required TResult Function(VncFfiError? error) closed,
  }) => throw _privateConstructorUsedError;
  @optionalTypeArgs
  TResult? whenOrNull<TResult extends Object?>({
    TResult? Function(int width, int height, Uint8List rgba, int refreshed)?
    frame,
    TResult? Function(String text)? clipboard,
    TResult? Function()? heartbeat,
    TResult? Function(VncFfiError? error)? closed,
  }) => throw _privateConstructorUsedError;
  @optionalTypeArgs
  TResult maybeWhen<TResult extends Object?>({
    TResult Function(int width, int height, Uint8List rgba, int refreshed)?
    frame,
    TResult Function(String text)? clipboard,
    TResult Function()? heartbeat,
    TResult Function(VncFfiError? error)? closed,
    required TResult orElse(),
  }) => throw _privateConstructorUsedError;
  @optionalTypeArgs
  TResult map<TResult extends Object?>({
    required TResult Function(SessionEvent_Frame value) frame,
    required TResult Function(SessionEvent_Clipboard value) clipboard,
    required TResult Function(SessionEvent_Heartbeat value) heartbeat,
    required TResult Function(SessionEvent_Closed value) closed,
  }) => throw _privateConstructorUsedError;
  @optionalTypeArgs
  TResult? mapOrNull<TResult extends Object?>({
    TResult? Function(SessionEvent_Frame value)? frame,
    TResult? Function(SessionEvent_Clipboard value)? clipboard,
    TResult? Function(SessionEvent_Heartbeat value)? heartbeat,
    TResult? Function(SessionEvent_Closed value)? closed,
  }) => throw _privateConstructorUsedError;
  @optionalTypeArgs
  TResult maybeMap<TResult extends Object?>({
    TResult Function(SessionEvent_Frame value)? frame,
    TResult Function(SessionEvent_Clipboard value)? clipboard,
    TResult Function(SessionEvent_Heartbeat value)? heartbeat,
    TResult Function(SessionEvent_Closed value)? closed,
    required TResult orElse(),
  }) => throw _privateConstructorUsedError;
}

/// @nodoc
abstract class $SessionEventCopyWith<$Res> {
  factory $SessionEventCopyWith(
    SessionEvent value,
    $Res Function(SessionEvent) then,
  ) = _$SessionEventCopyWithImpl<$Res, SessionEvent>;
}

/// @nodoc
class _$SessionEventCopyWithImpl<$Res, $Val extends SessionEvent>
    implements $SessionEventCopyWith<$Res> {
  _$SessionEventCopyWithImpl(this._value, this._then);

  // ignore: unused_field
  final $Val _value;
  // ignore: unused_field
  final $Res Function($Val) _then;

  /// Create a copy of SessionEvent
  /// with the given fields replaced by the non-null parameter values.
}

/// @nodoc
abstract class _$$SessionEvent_FrameImplCopyWith<$Res> {
  factory _$$SessionEvent_FrameImplCopyWith(
    _$SessionEvent_FrameImpl value,
    $Res Function(_$SessionEvent_FrameImpl) then,
  ) = __$$SessionEvent_FrameImplCopyWithImpl<$Res>;
  @useResult
  $Res call({int width, int height, Uint8List rgba, int refreshed});
}

/// @nodoc
class __$$SessionEvent_FrameImplCopyWithImpl<$Res>
    extends _$SessionEventCopyWithImpl<$Res, _$SessionEvent_FrameImpl>
    implements _$$SessionEvent_FrameImplCopyWith<$Res> {
  __$$SessionEvent_FrameImplCopyWithImpl(
    _$SessionEvent_FrameImpl _value,
    $Res Function(_$SessionEvent_FrameImpl) _then,
  ) : super(_value, _then);

  /// Create a copy of SessionEvent
  /// with the given fields replaced by the non-null parameter values.
  @pragma('vm:prefer-inline')
  @override
  $Res call({
    Object? width = null,
    Object? height = null,
    Object? rgba = null,
    Object? refreshed = null,
  }) {
    return _then(
      _$SessionEvent_FrameImpl(
        width: null == width
            ? _value.width
            : width // ignore: cast_nullable_to_non_nullable
                  as int,
        height: null == height
            ? _value.height
            : height // ignore: cast_nullable_to_non_nullable
                  as int,
        rgba: null == rgba
            ? _value.rgba
            : rgba // ignore: cast_nullable_to_non_nullable
                  as Uint8List,
        refreshed: null == refreshed
            ? _value.refreshed
            : refreshed // ignore: cast_nullable_to_non_nullable
                  as int,
      ),
    );
  }
}

/// @nodoc

class _$SessionEvent_FrameImpl extends SessionEvent_Frame {
  const _$SessionEvent_FrameImpl({
    required this.width,
    required this.height,
    required this.rgba,
    required this.refreshed,
  }) : super._();

  @override
  final int width;
  @override
  final int height;
  @override
  final Uint8List rgba;

  /// The last `request_full_refresh` this frame has the whole answer
  /// to, 0 before the first.
  @override
  final int refreshed;

  @override
  String toString() {
    return 'SessionEvent.frame(width: $width, height: $height, rgba: $rgba, refreshed: $refreshed)';
  }

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType &&
            other is _$SessionEvent_FrameImpl &&
            (identical(other.width, width) || other.width == width) &&
            (identical(other.height, height) || other.height == height) &&
            const DeepCollectionEquality().equals(other.rgba, rgba) &&
            (identical(other.refreshed, refreshed) ||
                other.refreshed == refreshed));
  }

  @override
  int get hashCode => Object.hash(
    runtimeType,
    width,
    height,
    const DeepCollectionEquality().hash(rgba),
    refreshed,
  );

  /// Create a copy of SessionEvent
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  @override
  @pragma('vm:prefer-inline')
  _$$SessionEvent_FrameImplCopyWith<_$SessionEvent_FrameImpl> get copyWith =>
      __$$SessionEvent_FrameImplCopyWithImpl<_$SessionEvent_FrameImpl>(
        this,
        _$identity,
      );

  @override
  @optionalTypeArgs
  TResult when<TResult extends Object?>({
    required TResult Function(
      int width,
      int height,
      Uint8List rgba,
      int refreshed,
    )
    frame,
    required TResult Function(String text) clipboard,
    required TResult Function() heartbeat,
    required TResult Function(VncFfiError? error) closed,
  }) {
    return frame(width, height, rgba, refreshed);
  }

  @override
  @optionalTypeArgs
  TResult? whenOrNull<TResult extends Object?>({
    TResult? Function(int width, int height, Uint8List rgba, int refreshed)?
    frame,
    TResult? Function(String text)? clipboard,
    TResult? Function()? heartbeat,
    TResult? Function(VncFfiError? error)? closed,
  }) {
    return frame?.call(width, height, rgba, refreshed);
  }

  @override
  @optionalTypeArgs
  TResult maybeWhen<TResult extends Object?>({
    TResult Function(int width, int height, Uint8List rgba, int refreshed)?
    frame,
    TResult Function(String text)? clipboard,
    TResult Function()? heartbeat,
    TResult Function(VncFfiError? error)? closed,
    required TResult orElse(),
  }) {
    if (frame != null) {
      return frame(width, height, rgba, refreshed);
    }
    return orElse();
  }

  @override
  @optionalTypeArgs
  TResult map<TResult extends Object?>({
    required TResult Function(SessionEvent_Frame value) frame,
    required TResult Function(SessionEvent_Clipboard value) clipboard,
    required TResult Function(SessionEvent_Heartbeat value) heartbeat,
    required TResult Function(SessionEvent_Closed value) closed,
  }) {
    return frame(this);
  }

  @override
  @optionalTypeArgs
  TResult? mapOrNull<TResult extends Object?>({
    TResult? Function(SessionEvent_Frame value)? frame,
    TResult? Function(SessionEvent_Clipboard value)? clipboard,
    TResult? Function(SessionEvent_Heartbeat value)? heartbeat,
    TResult? Function(SessionEvent_Closed value)? closed,
  }) {
    return frame?.call(this);
  }

  @override
  @optionalTypeArgs
  TResult maybeMap<TResult extends Object?>({
    TResult Function(SessionEvent_Frame value)? frame,
    TResult Function(SessionEvent_Clipboard value)? clipboard,
    TResult Function(SessionEvent_Heartbeat value)? heartbeat,
    TResult Function(SessionEvent_Closed value)? closed,
    required TResult orElse(),
  }) {
    if (frame != null) {
      return frame(this);
    }
    return orElse();
  }
}

abstract class SessionEvent_Frame extends SessionEvent {
  const factory SessionEvent_Frame({
    required int width,
    required int height,
    required Uint8List rgba,
    required int refreshed,
  }) = _$SessionEvent_FrameImpl;
  const SessionEvent_Frame._() : super._();

  int get width;
  int get height;
  Uint8List get rgba;

  /// The last `request_full_refresh` this frame has the whole answer
  /// to, 0 before the first.
  int get refreshed;

  /// Create a copy of SessionEvent
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  _$$SessionEvent_FrameImplCopyWith<_$SessionEvent_FrameImpl> get copyWith =>
      throw _privateConstructorUsedError;
}

/// @nodoc
abstract class _$$SessionEvent_ClipboardImplCopyWith<$Res> {
  factory _$$SessionEvent_ClipboardImplCopyWith(
    _$SessionEvent_ClipboardImpl value,
    $Res Function(_$SessionEvent_ClipboardImpl) then,
  ) = __$$SessionEvent_ClipboardImplCopyWithImpl<$Res>;
  @useResult
  $Res call({String text});
}

/// @nodoc
class __$$SessionEvent_ClipboardImplCopyWithImpl<$Res>
    extends _$SessionEventCopyWithImpl<$Res, _$SessionEvent_ClipboardImpl>
    implements _$$SessionEvent_ClipboardImplCopyWith<$Res> {
  __$$SessionEvent_ClipboardImplCopyWithImpl(
    _$SessionEvent_ClipboardImpl _value,
    $Res Function(_$SessionEvent_ClipboardImpl) _then,
  ) : super(_value, _then);

  /// Create a copy of SessionEvent
  /// with the given fields replaced by the non-null parameter values.
  @pragma('vm:prefer-inline')
  @override
  $Res call({Object? text = null}) {
    return _then(
      _$SessionEvent_ClipboardImpl(
        text: null == text
            ? _value.text
            : text // ignore: cast_nullable_to_non_nullable
                  as String,
      ),
    );
  }
}

/// @nodoc

class _$SessionEvent_ClipboardImpl extends SessionEvent_Clipboard {
  const _$SessionEvent_ClipboardImpl({required this.text}) : super._();

  @override
  final String text;

  @override
  String toString() {
    return 'SessionEvent.clipboard(text: $text)';
  }

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType &&
            other is _$SessionEvent_ClipboardImpl &&
            (identical(other.text, text) || other.text == text));
  }

  @override
  int get hashCode => Object.hash(runtimeType, text);

  /// Create a copy of SessionEvent
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  @override
  @pragma('vm:prefer-inline')
  _$$SessionEvent_ClipboardImplCopyWith<_$SessionEvent_ClipboardImpl>
  get copyWith =>
      __$$SessionEvent_ClipboardImplCopyWithImpl<_$SessionEvent_ClipboardImpl>(
        this,
        _$identity,
      );

  @override
  @optionalTypeArgs
  TResult when<TResult extends Object?>({
    required TResult Function(
      int width,
      int height,
      Uint8List rgba,
      int refreshed,
    )
    frame,
    required TResult Function(String text) clipboard,
    required TResult Function() heartbeat,
    required TResult Function(VncFfiError? error) closed,
  }) {
    return clipboard(text);
  }

  @override
  @optionalTypeArgs
  TResult? whenOrNull<TResult extends Object?>({
    TResult? Function(int width, int height, Uint8List rgba, int refreshed)?
    frame,
    TResult? Function(String text)? clipboard,
    TResult? Function()? heartbeat,
    TResult? Function(VncFfiError? error)? closed,
  }) {
    return clipboard?.call(text);
  }

  @override
  @optionalTypeArgs
  TResult maybeWhen<TResult extends Object?>({
    TResult Function(int width, int height, Uint8List rgba, int refreshed)?
    frame,
    TResult Function(String text)? clipboard,
    TResult Function()? heartbeat,
    TResult Function(VncFfiError? error)? closed,
    required TResult orElse(),
  }) {
    if (clipboard != null) {
      return clipboard(text);
    }
    return orElse();
  }

  @override
  @optionalTypeArgs
  TResult map<TResult extends Object?>({
    required TResult Function(SessionEvent_Frame value) frame,
    required TResult Function(SessionEvent_Clipboard value) clipboard,
    required TResult Function(SessionEvent_Heartbeat value) heartbeat,
    required TResult Function(SessionEvent_Closed value) closed,
  }) {
    return clipboard(this);
  }

  @override
  @optionalTypeArgs
  TResult? mapOrNull<TResult extends Object?>({
    TResult? Function(SessionEvent_Frame value)? frame,
    TResult? Function(SessionEvent_Clipboard value)? clipboard,
    TResult? Function(SessionEvent_Heartbeat value)? heartbeat,
    TResult? Function(SessionEvent_Closed value)? closed,
  }) {
    return clipboard?.call(this);
  }

  @override
  @optionalTypeArgs
  TResult maybeMap<TResult extends Object?>({
    TResult Function(SessionEvent_Frame value)? frame,
    TResult Function(SessionEvent_Clipboard value)? clipboard,
    TResult Function(SessionEvent_Heartbeat value)? heartbeat,
    TResult Function(SessionEvent_Closed value)? closed,
    required TResult orElse(),
  }) {
    if (clipboard != null) {
      return clipboard(this);
    }
    return orElse();
  }
}

abstract class SessionEvent_Clipboard extends SessionEvent {
  const factory SessionEvent_Clipboard({required String text}) =
      _$SessionEvent_ClipboardImpl;
  const SessionEvent_Clipboard._() : super._();

  String get text;

  /// Create a copy of SessionEvent
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  _$$SessionEvent_ClipboardImplCopyWith<_$SessionEvent_ClipboardImpl>
  get copyWith => throw _privateConstructorUsedError;
}

/// @nodoc
abstract class _$$SessionEvent_HeartbeatImplCopyWith<$Res> {
  factory _$$SessionEvent_HeartbeatImplCopyWith(
    _$SessionEvent_HeartbeatImpl value,
    $Res Function(_$SessionEvent_HeartbeatImpl) then,
  ) = __$$SessionEvent_HeartbeatImplCopyWithImpl<$Res>;
}

/// @nodoc
class __$$SessionEvent_HeartbeatImplCopyWithImpl<$Res>
    extends _$SessionEventCopyWithImpl<$Res, _$SessionEvent_HeartbeatImpl>
    implements _$$SessionEvent_HeartbeatImplCopyWith<$Res> {
  __$$SessionEvent_HeartbeatImplCopyWithImpl(
    _$SessionEvent_HeartbeatImpl _value,
    $Res Function(_$SessionEvent_HeartbeatImpl) _then,
  ) : super(_value, _then);

  /// Create a copy of SessionEvent
  /// with the given fields replaced by the non-null parameter values.
}

/// @nodoc

class _$SessionEvent_HeartbeatImpl extends SessionEvent_Heartbeat {
  const _$SessionEvent_HeartbeatImpl() : super._();

  @override
  String toString() {
    return 'SessionEvent.heartbeat()';
  }

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType &&
            other is _$SessionEvent_HeartbeatImpl);
  }

  @override
  int get hashCode => runtimeType.hashCode;

  @override
  @optionalTypeArgs
  TResult when<TResult extends Object?>({
    required TResult Function(
      int width,
      int height,
      Uint8List rgba,
      int refreshed,
    )
    frame,
    required TResult Function(String text) clipboard,
    required TResult Function() heartbeat,
    required TResult Function(VncFfiError? error) closed,
  }) {
    return heartbeat();
  }

  @override
  @optionalTypeArgs
  TResult? whenOrNull<TResult extends Object?>({
    TResult? Function(int width, int height, Uint8List rgba, int refreshed)?
    frame,
    TResult? Function(String text)? clipboard,
    TResult? Function()? heartbeat,
    TResult? Function(VncFfiError? error)? closed,
  }) {
    return heartbeat?.call();
  }

  @override
  @optionalTypeArgs
  TResult maybeWhen<TResult extends Object?>({
    TResult Function(int width, int height, Uint8List rgba, int refreshed)?
    frame,
    TResult Function(String text)? clipboard,
    TResult Function()? heartbeat,
    TResult Function(VncFfiError? error)? closed,
    required TResult orElse(),
  }) {
    if (heartbeat != null) {
      return heartbeat();
    }
    return orElse();
  }

  @override
  @optionalTypeArgs
  TResult map<TResult extends Object?>({
    required TResult Function(SessionEvent_Frame value) frame,
    required TResult Function(SessionEvent_Clipboard value) clipboard,
    required TResult Function(SessionEvent_Heartbeat value) heartbeat,
    required TResult Function(SessionEvent_Closed value) closed,
  }) {
    return heartbeat(this);
  }

  @override
  @optionalTypeArgs
  TResult? mapOrNull<TResult extends Object?>({
    TResult? Function(SessionEvent_Frame value)? frame,
    TResult? Function(SessionEvent_Clipboard value)? clipboard,
    TResult? Function(SessionEvent_Heartbeat value)? heartbeat,
    TResult? Function(SessionEvent_Closed value)? closed,
  }) {
    return heartbeat?.call(this);
  }

  @override
  @optionalTypeArgs
  TResult maybeMap<TResult extends Object?>({
    TResult Function(SessionEvent_Frame value)? frame,
    TResult Function(SessionEvent_Clipboard value)? clipboard,
    TResult Function(SessionEvent_Heartbeat value)? heartbeat,
    TResult Function(SessionEvent_Closed value)? closed,
    required TResult orElse(),
  }) {
    if (heartbeat != null) {
      return heartbeat(this);
    }
    return orElse();
  }
}

abstract class SessionEvent_Heartbeat extends SessionEvent {
  const factory SessionEvent_Heartbeat() = _$SessionEvent_HeartbeatImpl;
  const SessionEvent_Heartbeat._() : super._();
}

/// @nodoc
abstract class _$$SessionEvent_ClosedImplCopyWith<$Res> {
  factory _$$SessionEvent_ClosedImplCopyWith(
    _$SessionEvent_ClosedImpl value,
    $Res Function(_$SessionEvent_ClosedImpl) then,
  ) = __$$SessionEvent_ClosedImplCopyWithImpl<$Res>;
  @useResult
  $Res call({VncFfiError? error});

  $VncFfiErrorCopyWith<$Res>? get error;
}

/// @nodoc
class __$$SessionEvent_ClosedImplCopyWithImpl<$Res>
    extends _$SessionEventCopyWithImpl<$Res, _$SessionEvent_ClosedImpl>
    implements _$$SessionEvent_ClosedImplCopyWith<$Res> {
  __$$SessionEvent_ClosedImplCopyWithImpl(
    _$SessionEvent_ClosedImpl _value,
    $Res Function(_$SessionEvent_ClosedImpl) _then,
  ) : super(_value, _then);

  /// Create a copy of SessionEvent
  /// with the given fields replaced by the non-null parameter values.
  @pragma('vm:prefer-inline')
  @override
  $Res call({Object? error = freezed}) {
    return _then(
      _$SessionEvent_ClosedImpl(
        error: freezed == error
            ? _value.error
            : error // ignore: cast_nullable_to_non_nullable
                  as VncFfiError?,
      ),
    );
  }

  /// Create a copy of SessionEvent
  /// with the given fields replaced by the non-null parameter values.
  @override
  @pragma('vm:prefer-inline')
  $VncFfiErrorCopyWith<$Res>? get error {
    if (_value.error == null) {
      return null;
    }

    return $VncFfiErrorCopyWith<$Res>(_value.error!, (value) {
      return _then(_value.copyWith(error: value));
    });
  }
}

/// @nodoc

class _$SessionEvent_ClosedImpl extends SessionEvent_Closed {
  const _$SessionEvent_ClosedImpl({this.error}) : super._();

  @override
  final VncFfiError? error;

  @override
  String toString() {
    return 'SessionEvent.closed(error: $error)';
  }

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType &&
            other is _$SessionEvent_ClosedImpl &&
            (identical(other.error, error) || other.error == error));
  }

  @override
  int get hashCode => Object.hash(runtimeType, error);

  /// Create a copy of SessionEvent
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  @override
  @pragma('vm:prefer-inline')
  _$$SessionEvent_ClosedImplCopyWith<_$SessionEvent_ClosedImpl> get copyWith =>
      __$$SessionEvent_ClosedImplCopyWithImpl<_$SessionEvent_ClosedImpl>(
        this,
        _$identity,
      );

  @override
  @optionalTypeArgs
  TResult when<TResult extends Object?>({
    required TResult Function(
      int width,
      int height,
      Uint8List rgba,
      int refreshed,
    )
    frame,
    required TResult Function(String text) clipboard,
    required TResult Function() heartbeat,
    required TResult Function(VncFfiError? error) closed,
  }) {
    return closed(error);
  }

  @override
  @optionalTypeArgs
  TResult? whenOrNull<TResult extends Object?>({
    TResult? Function(int width, int height, Uint8List rgba, int refreshed)?
    frame,
    TResult? Function(String text)? clipboard,
    TResult? Function()? heartbeat,
    TResult? Function(VncFfiError? error)? closed,
  }) {
    return closed?.call(error);
  }

  @override
  @optionalTypeArgs
  TResult maybeWhen<TResult extends Object?>({
    TResult Function(int width, int height, Uint8List rgba, int refreshed)?
    frame,
    TResult Function(String text)? clipboard,
    TResult Function()? heartbeat,
    TResult Function(VncFfiError? error)? closed,
    required TResult orElse(),
  }) {
    if (closed != null) {
      return closed(error);
    }
    return orElse();
  }

  @override
  @optionalTypeArgs
  TResult map<TResult extends Object?>({
    required TResult Function(SessionEvent_Frame value) frame,
    required TResult Function(SessionEvent_Clipboard value) clipboard,
    required TResult Function(SessionEvent_Heartbeat value) heartbeat,
    required TResult Function(SessionEvent_Closed value) closed,
  }) {
    return closed(this);
  }

  @override
  @optionalTypeArgs
  TResult? mapOrNull<TResult extends Object?>({
    TResult? Function(SessionEvent_Frame value)? frame,
    TResult? Function(SessionEvent_Clipboard value)? clipboard,
    TResult? Function(SessionEvent_Heartbeat value)? heartbeat,
    TResult? Function(SessionEvent_Closed value)? closed,
  }) {
    return closed?.call(this);
  }

  @override
  @optionalTypeArgs
  TResult maybeMap<TResult extends Object?>({
    TResult Function(SessionEvent_Frame value)? frame,
    TResult Function(SessionEvent_Clipboard value)? clipboard,
    TResult Function(SessionEvent_Heartbeat value)? heartbeat,
    TResult Function(SessionEvent_Closed value)? closed,
    required TResult orElse(),
  }) {
    if (closed != null) {
      return closed(this);
    }
    return orElse();
  }
}

abstract class SessionEvent_Closed extends SessionEvent {
  const factory SessionEvent_Closed({VncFfiError? error}) =
      _$SessionEvent_ClosedImpl;
  const SessionEvent_Closed._() : super._();

  VncFfiError? get error;

  /// Create a copy of SessionEvent
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  _$$SessionEvent_ClosedImplCopyWith<_$SessionEvent_ClosedImpl> get copyWith =>
      throw _privateConstructorUsedError;
}

/// @nodoc
mixin _$VncFfiError {
  @optionalTypeArgs
  TResult when<TResult extends Object?>({
    required TResult Function(String message) io,
    required TResult Function(String message) protocol,
    required TResult Function(String message) authFailed,
    required TResult Function(String message) unsupported,
    required TResult Function(String message) tls,
    required TResult Function(String target, String pinned, String presented)
    certificateChanged,
    required TResult Function(String what) timeout,
    required TResult Function() connectionClosed,
    required TResult Function(String target) pinStoreUnavailable,
    required TResult Function() sessionClosed,
    required TResult Function(String message) invalidArgument,
  }) => throw _privateConstructorUsedError;
  @optionalTypeArgs
  TResult? whenOrNull<TResult extends Object?>({
    TResult? Function(String message)? io,
    TResult? Function(String message)? protocol,
    TResult? Function(String message)? authFailed,
    TResult? Function(String message)? unsupported,
    TResult? Function(String message)? tls,
    TResult? Function(String target, String pinned, String presented)?
    certificateChanged,
    TResult? Function(String what)? timeout,
    TResult? Function()? connectionClosed,
    TResult? Function(String target)? pinStoreUnavailable,
    TResult? Function()? sessionClosed,
    TResult? Function(String message)? invalidArgument,
  }) => throw _privateConstructorUsedError;
  @optionalTypeArgs
  TResult maybeWhen<TResult extends Object?>({
    TResult Function(String message)? io,
    TResult Function(String message)? protocol,
    TResult Function(String message)? authFailed,
    TResult Function(String message)? unsupported,
    TResult Function(String message)? tls,
    TResult Function(String target, String pinned, String presented)?
    certificateChanged,
    TResult Function(String what)? timeout,
    TResult Function()? connectionClosed,
    TResult Function(String target)? pinStoreUnavailable,
    TResult Function()? sessionClosed,
    TResult Function(String message)? invalidArgument,
    required TResult orElse(),
  }) => throw _privateConstructorUsedError;
  @optionalTypeArgs
  TResult map<TResult extends Object?>({
    required TResult Function(VncFfiError_Io value) io,
    required TResult Function(VncFfiError_Protocol value) protocol,
    required TResult Function(VncFfiError_AuthFailed value) authFailed,
    required TResult Function(VncFfiError_Unsupported value) unsupported,
    required TResult Function(VncFfiError_Tls value) tls,
    required TResult Function(VncFfiError_CertificateChanged value)
    certificateChanged,
    required TResult Function(VncFfiError_Timeout value) timeout,
    required TResult Function(VncFfiError_ConnectionClosed value)
    connectionClosed,
    required TResult Function(VncFfiError_PinStoreUnavailable value)
    pinStoreUnavailable,
    required TResult Function(VncFfiError_SessionClosed value) sessionClosed,
    required TResult Function(VncFfiError_InvalidArgument value)
    invalidArgument,
  }) => throw _privateConstructorUsedError;
  @optionalTypeArgs
  TResult? mapOrNull<TResult extends Object?>({
    TResult? Function(VncFfiError_Io value)? io,
    TResult? Function(VncFfiError_Protocol value)? protocol,
    TResult? Function(VncFfiError_AuthFailed value)? authFailed,
    TResult? Function(VncFfiError_Unsupported value)? unsupported,
    TResult? Function(VncFfiError_Tls value)? tls,
    TResult? Function(VncFfiError_CertificateChanged value)? certificateChanged,
    TResult? Function(VncFfiError_Timeout value)? timeout,
    TResult? Function(VncFfiError_ConnectionClosed value)? connectionClosed,
    TResult? Function(VncFfiError_PinStoreUnavailable value)?
    pinStoreUnavailable,
    TResult? Function(VncFfiError_SessionClosed value)? sessionClosed,
    TResult? Function(VncFfiError_InvalidArgument value)? invalidArgument,
  }) => throw _privateConstructorUsedError;
  @optionalTypeArgs
  TResult maybeMap<TResult extends Object?>({
    TResult Function(VncFfiError_Io value)? io,
    TResult Function(VncFfiError_Protocol value)? protocol,
    TResult Function(VncFfiError_AuthFailed value)? authFailed,
    TResult Function(VncFfiError_Unsupported value)? unsupported,
    TResult Function(VncFfiError_Tls value)? tls,
    TResult Function(VncFfiError_CertificateChanged value)? certificateChanged,
    TResult Function(VncFfiError_Timeout value)? timeout,
    TResult Function(VncFfiError_ConnectionClosed value)? connectionClosed,
    TResult Function(VncFfiError_PinStoreUnavailable value)?
    pinStoreUnavailable,
    TResult Function(VncFfiError_SessionClosed value)? sessionClosed,
    TResult Function(VncFfiError_InvalidArgument value)? invalidArgument,
    required TResult orElse(),
  }) => throw _privateConstructorUsedError;
}

/// @nodoc
abstract class $VncFfiErrorCopyWith<$Res> {
  factory $VncFfiErrorCopyWith(
    VncFfiError value,
    $Res Function(VncFfiError) then,
  ) = _$VncFfiErrorCopyWithImpl<$Res, VncFfiError>;
}

/// @nodoc
class _$VncFfiErrorCopyWithImpl<$Res, $Val extends VncFfiError>
    implements $VncFfiErrorCopyWith<$Res> {
  _$VncFfiErrorCopyWithImpl(this._value, this._then);

  // ignore: unused_field
  final $Val _value;
  // ignore: unused_field
  final $Res Function($Val) _then;

  /// Create a copy of VncFfiError
  /// with the given fields replaced by the non-null parameter values.
}

/// @nodoc
abstract class _$$VncFfiError_IoImplCopyWith<$Res> {
  factory _$$VncFfiError_IoImplCopyWith(
    _$VncFfiError_IoImpl value,
    $Res Function(_$VncFfiError_IoImpl) then,
  ) = __$$VncFfiError_IoImplCopyWithImpl<$Res>;
  @useResult
  $Res call({String message});
}

/// @nodoc
class __$$VncFfiError_IoImplCopyWithImpl<$Res>
    extends _$VncFfiErrorCopyWithImpl<$Res, _$VncFfiError_IoImpl>
    implements _$$VncFfiError_IoImplCopyWith<$Res> {
  __$$VncFfiError_IoImplCopyWithImpl(
    _$VncFfiError_IoImpl _value,
    $Res Function(_$VncFfiError_IoImpl) _then,
  ) : super(_value, _then);

  /// Create a copy of VncFfiError
  /// with the given fields replaced by the non-null parameter values.
  @pragma('vm:prefer-inline')
  @override
  $Res call({Object? message = null}) {
    return _then(
      _$VncFfiError_IoImpl(
        message: null == message
            ? _value.message
            : message // ignore: cast_nullable_to_non_nullable
                  as String,
      ),
    );
  }
}

/// @nodoc

class _$VncFfiError_IoImpl extends VncFfiError_Io {
  const _$VncFfiError_IoImpl({required this.message}) : super._();

  @override
  final String message;

  @override
  String toString() {
    return 'VncFfiError.io(message: $message)';
  }

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType &&
            other is _$VncFfiError_IoImpl &&
            (identical(other.message, message) || other.message == message));
  }

  @override
  int get hashCode => Object.hash(runtimeType, message);

  /// Create a copy of VncFfiError
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  @override
  @pragma('vm:prefer-inline')
  _$$VncFfiError_IoImplCopyWith<_$VncFfiError_IoImpl> get copyWith =>
      __$$VncFfiError_IoImplCopyWithImpl<_$VncFfiError_IoImpl>(
        this,
        _$identity,
      );

  @override
  @optionalTypeArgs
  TResult when<TResult extends Object?>({
    required TResult Function(String message) io,
    required TResult Function(String message) protocol,
    required TResult Function(String message) authFailed,
    required TResult Function(String message) unsupported,
    required TResult Function(String message) tls,
    required TResult Function(String target, String pinned, String presented)
    certificateChanged,
    required TResult Function(String what) timeout,
    required TResult Function() connectionClosed,
    required TResult Function(String target) pinStoreUnavailable,
    required TResult Function() sessionClosed,
    required TResult Function(String message) invalidArgument,
  }) {
    return io(message);
  }

  @override
  @optionalTypeArgs
  TResult? whenOrNull<TResult extends Object?>({
    TResult? Function(String message)? io,
    TResult? Function(String message)? protocol,
    TResult? Function(String message)? authFailed,
    TResult? Function(String message)? unsupported,
    TResult? Function(String message)? tls,
    TResult? Function(String target, String pinned, String presented)?
    certificateChanged,
    TResult? Function(String what)? timeout,
    TResult? Function()? connectionClosed,
    TResult? Function(String target)? pinStoreUnavailable,
    TResult? Function()? sessionClosed,
    TResult? Function(String message)? invalidArgument,
  }) {
    return io?.call(message);
  }

  @override
  @optionalTypeArgs
  TResult maybeWhen<TResult extends Object?>({
    TResult Function(String message)? io,
    TResult Function(String message)? protocol,
    TResult Function(String message)? authFailed,
    TResult Function(String message)? unsupported,
    TResult Function(String message)? tls,
    TResult Function(String target, String pinned, String presented)?
    certificateChanged,
    TResult Function(String what)? timeout,
    TResult Function()? connectionClosed,
    TResult Function(String target)? pinStoreUnavailable,
    TResult Function()? sessionClosed,
    TResult Function(String message)? invalidArgument,
    required TResult orElse(),
  }) {
    if (io != null) {
      return io(message);
    }
    return orElse();
  }

  @override
  @optionalTypeArgs
  TResult map<TResult extends Object?>({
    required TResult Function(VncFfiError_Io value) io,
    required TResult Function(VncFfiError_Protocol value) protocol,
    required TResult Function(VncFfiError_AuthFailed value) authFailed,
    required TResult Function(VncFfiError_Unsupported value) unsupported,
    required TResult Function(VncFfiError_Tls value) tls,
    required TResult Function(VncFfiError_CertificateChanged value)
    certificateChanged,
    required TResult Function(VncFfiError_Timeout value) timeout,
    required TResult Function(VncFfiError_ConnectionClosed value)
    connectionClosed,
    required TResult Function(VncFfiError_PinStoreUnavailable value)
    pinStoreUnavailable,
    required TResult Function(VncFfiError_SessionClosed value) sessionClosed,
    required TResult Function(VncFfiError_InvalidArgument value)
    invalidArgument,
  }) {
    return io(this);
  }

  @override
  @optionalTypeArgs
  TResult? mapOrNull<TResult extends Object?>({
    TResult? Function(VncFfiError_Io value)? io,
    TResult? Function(VncFfiError_Protocol value)? protocol,
    TResult? Function(VncFfiError_AuthFailed value)? authFailed,
    TResult? Function(VncFfiError_Unsupported value)? unsupported,
    TResult? Function(VncFfiError_Tls value)? tls,
    TResult? Function(VncFfiError_CertificateChanged value)? certificateChanged,
    TResult? Function(VncFfiError_Timeout value)? timeout,
    TResult? Function(VncFfiError_ConnectionClosed value)? connectionClosed,
    TResult? Function(VncFfiError_PinStoreUnavailable value)?
    pinStoreUnavailable,
    TResult? Function(VncFfiError_SessionClosed value)? sessionClosed,
    TResult? Function(VncFfiError_InvalidArgument value)? invalidArgument,
  }) {
    return io?.call(this);
  }

  @override
  @optionalTypeArgs
  TResult maybeMap<TResult extends Object?>({
    TResult Function(VncFfiError_Io value)? io,
    TResult Function(VncFfiError_Protocol value)? protocol,
    TResult Function(VncFfiError_AuthFailed value)? authFailed,
    TResult Function(VncFfiError_Unsupported value)? unsupported,
    TResult Function(VncFfiError_Tls value)? tls,
    TResult Function(VncFfiError_CertificateChanged value)? certificateChanged,
    TResult Function(VncFfiError_Timeout value)? timeout,
    TResult Function(VncFfiError_ConnectionClosed value)? connectionClosed,
    TResult Function(VncFfiError_PinStoreUnavailable value)?
    pinStoreUnavailable,
    TResult Function(VncFfiError_SessionClosed value)? sessionClosed,
    TResult Function(VncFfiError_InvalidArgument value)? invalidArgument,
    required TResult orElse(),
  }) {
    if (io != null) {
      return io(this);
    }
    return orElse();
  }
}

abstract class VncFfiError_Io extends VncFfiError {
  const factory VncFfiError_Io({required String message}) =
      _$VncFfiError_IoImpl;
  const VncFfiError_Io._() : super._();

  String get message;

  /// Create a copy of VncFfiError
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  _$$VncFfiError_IoImplCopyWith<_$VncFfiError_IoImpl> get copyWith =>
      throw _privateConstructorUsedError;
}

/// @nodoc
abstract class _$$VncFfiError_ProtocolImplCopyWith<$Res> {
  factory _$$VncFfiError_ProtocolImplCopyWith(
    _$VncFfiError_ProtocolImpl value,
    $Res Function(_$VncFfiError_ProtocolImpl) then,
  ) = __$$VncFfiError_ProtocolImplCopyWithImpl<$Res>;
  @useResult
  $Res call({String message});
}

/// @nodoc
class __$$VncFfiError_ProtocolImplCopyWithImpl<$Res>
    extends _$VncFfiErrorCopyWithImpl<$Res, _$VncFfiError_ProtocolImpl>
    implements _$$VncFfiError_ProtocolImplCopyWith<$Res> {
  __$$VncFfiError_ProtocolImplCopyWithImpl(
    _$VncFfiError_ProtocolImpl _value,
    $Res Function(_$VncFfiError_ProtocolImpl) _then,
  ) : super(_value, _then);

  /// Create a copy of VncFfiError
  /// with the given fields replaced by the non-null parameter values.
  @pragma('vm:prefer-inline')
  @override
  $Res call({Object? message = null}) {
    return _then(
      _$VncFfiError_ProtocolImpl(
        message: null == message
            ? _value.message
            : message // ignore: cast_nullable_to_non_nullable
                  as String,
      ),
    );
  }
}

/// @nodoc

class _$VncFfiError_ProtocolImpl extends VncFfiError_Protocol {
  const _$VncFfiError_ProtocolImpl({required this.message}) : super._();

  @override
  final String message;

  @override
  String toString() {
    return 'VncFfiError.protocol(message: $message)';
  }

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType &&
            other is _$VncFfiError_ProtocolImpl &&
            (identical(other.message, message) || other.message == message));
  }

  @override
  int get hashCode => Object.hash(runtimeType, message);

  /// Create a copy of VncFfiError
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  @override
  @pragma('vm:prefer-inline')
  _$$VncFfiError_ProtocolImplCopyWith<_$VncFfiError_ProtocolImpl>
  get copyWith =>
      __$$VncFfiError_ProtocolImplCopyWithImpl<_$VncFfiError_ProtocolImpl>(
        this,
        _$identity,
      );

  @override
  @optionalTypeArgs
  TResult when<TResult extends Object?>({
    required TResult Function(String message) io,
    required TResult Function(String message) protocol,
    required TResult Function(String message) authFailed,
    required TResult Function(String message) unsupported,
    required TResult Function(String message) tls,
    required TResult Function(String target, String pinned, String presented)
    certificateChanged,
    required TResult Function(String what) timeout,
    required TResult Function() connectionClosed,
    required TResult Function(String target) pinStoreUnavailable,
    required TResult Function() sessionClosed,
    required TResult Function(String message) invalidArgument,
  }) {
    return protocol(message);
  }

  @override
  @optionalTypeArgs
  TResult? whenOrNull<TResult extends Object?>({
    TResult? Function(String message)? io,
    TResult? Function(String message)? protocol,
    TResult? Function(String message)? authFailed,
    TResult? Function(String message)? unsupported,
    TResult? Function(String message)? tls,
    TResult? Function(String target, String pinned, String presented)?
    certificateChanged,
    TResult? Function(String what)? timeout,
    TResult? Function()? connectionClosed,
    TResult? Function(String target)? pinStoreUnavailable,
    TResult? Function()? sessionClosed,
    TResult? Function(String message)? invalidArgument,
  }) {
    return protocol?.call(message);
  }

  @override
  @optionalTypeArgs
  TResult maybeWhen<TResult extends Object?>({
    TResult Function(String message)? io,
    TResult Function(String message)? protocol,
    TResult Function(String message)? authFailed,
    TResult Function(String message)? unsupported,
    TResult Function(String message)? tls,
    TResult Function(String target, String pinned, String presented)?
    certificateChanged,
    TResult Function(String what)? timeout,
    TResult Function()? connectionClosed,
    TResult Function(String target)? pinStoreUnavailable,
    TResult Function()? sessionClosed,
    TResult Function(String message)? invalidArgument,
    required TResult orElse(),
  }) {
    if (protocol != null) {
      return protocol(message);
    }
    return orElse();
  }

  @override
  @optionalTypeArgs
  TResult map<TResult extends Object?>({
    required TResult Function(VncFfiError_Io value) io,
    required TResult Function(VncFfiError_Protocol value) protocol,
    required TResult Function(VncFfiError_AuthFailed value) authFailed,
    required TResult Function(VncFfiError_Unsupported value) unsupported,
    required TResult Function(VncFfiError_Tls value) tls,
    required TResult Function(VncFfiError_CertificateChanged value)
    certificateChanged,
    required TResult Function(VncFfiError_Timeout value) timeout,
    required TResult Function(VncFfiError_ConnectionClosed value)
    connectionClosed,
    required TResult Function(VncFfiError_PinStoreUnavailable value)
    pinStoreUnavailable,
    required TResult Function(VncFfiError_SessionClosed value) sessionClosed,
    required TResult Function(VncFfiError_InvalidArgument value)
    invalidArgument,
  }) {
    return protocol(this);
  }

  @override
  @optionalTypeArgs
  TResult? mapOrNull<TResult extends Object?>({
    TResult? Function(VncFfiError_Io value)? io,
    TResult? Function(VncFfiError_Protocol value)? protocol,
    TResult? Function(VncFfiError_AuthFailed value)? authFailed,
    TResult? Function(VncFfiError_Unsupported value)? unsupported,
    TResult? Function(VncFfiError_Tls value)? tls,
    TResult? Function(VncFfiError_CertificateChanged value)? certificateChanged,
    TResult? Function(VncFfiError_Timeout value)? timeout,
    TResult? Function(VncFfiError_ConnectionClosed value)? connectionClosed,
    TResult? Function(VncFfiError_PinStoreUnavailable value)?
    pinStoreUnavailable,
    TResult? Function(VncFfiError_SessionClosed value)? sessionClosed,
    TResult? Function(VncFfiError_InvalidArgument value)? invalidArgument,
  }) {
    return protocol?.call(this);
  }

  @override
  @optionalTypeArgs
  TResult maybeMap<TResult extends Object?>({
    TResult Function(VncFfiError_Io value)? io,
    TResult Function(VncFfiError_Protocol value)? protocol,
    TResult Function(VncFfiError_AuthFailed value)? authFailed,
    TResult Function(VncFfiError_Unsupported value)? unsupported,
    TResult Function(VncFfiError_Tls value)? tls,
    TResult Function(VncFfiError_CertificateChanged value)? certificateChanged,
    TResult Function(VncFfiError_Timeout value)? timeout,
    TResult Function(VncFfiError_ConnectionClosed value)? connectionClosed,
    TResult Function(VncFfiError_PinStoreUnavailable value)?
    pinStoreUnavailable,
    TResult Function(VncFfiError_SessionClosed value)? sessionClosed,
    TResult Function(VncFfiError_InvalidArgument value)? invalidArgument,
    required TResult orElse(),
  }) {
    if (protocol != null) {
      return protocol(this);
    }
    return orElse();
  }
}

abstract class VncFfiError_Protocol extends VncFfiError {
  const factory VncFfiError_Protocol({required String message}) =
      _$VncFfiError_ProtocolImpl;
  const VncFfiError_Protocol._() : super._();

  String get message;

  /// Create a copy of VncFfiError
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  _$$VncFfiError_ProtocolImplCopyWith<_$VncFfiError_ProtocolImpl>
  get copyWith => throw _privateConstructorUsedError;
}

/// @nodoc
abstract class _$$VncFfiError_AuthFailedImplCopyWith<$Res> {
  factory _$$VncFfiError_AuthFailedImplCopyWith(
    _$VncFfiError_AuthFailedImpl value,
    $Res Function(_$VncFfiError_AuthFailedImpl) then,
  ) = __$$VncFfiError_AuthFailedImplCopyWithImpl<$Res>;
  @useResult
  $Res call({String message});
}

/// @nodoc
class __$$VncFfiError_AuthFailedImplCopyWithImpl<$Res>
    extends _$VncFfiErrorCopyWithImpl<$Res, _$VncFfiError_AuthFailedImpl>
    implements _$$VncFfiError_AuthFailedImplCopyWith<$Res> {
  __$$VncFfiError_AuthFailedImplCopyWithImpl(
    _$VncFfiError_AuthFailedImpl _value,
    $Res Function(_$VncFfiError_AuthFailedImpl) _then,
  ) : super(_value, _then);

  /// Create a copy of VncFfiError
  /// with the given fields replaced by the non-null parameter values.
  @pragma('vm:prefer-inline')
  @override
  $Res call({Object? message = null}) {
    return _then(
      _$VncFfiError_AuthFailedImpl(
        message: null == message
            ? _value.message
            : message // ignore: cast_nullable_to_non_nullable
                  as String,
      ),
    );
  }
}

/// @nodoc

class _$VncFfiError_AuthFailedImpl extends VncFfiError_AuthFailed {
  const _$VncFfiError_AuthFailedImpl({required this.message}) : super._();

  @override
  final String message;

  @override
  String toString() {
    return 'VncFfiError.authFailed(message: $message)';
  }

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType &&
            other is _$VncFfiError_AuthFailedImpl &&
            (identical(other.message, message) || other.message == message));
  }

  @override
  int get hashCode => Object.hash(runtimeType, message);

  /// Create a copy of VncFfiError
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  @override
  @pragma('vm:prefer-inline')
  _$$VncFfiError_AuthFailedImplCopyWith<_$VncFfiError_AuthFailedImpl>
  get copyWith =>
      __$$VncFfiError_AuthFailedImplCopyWithImpl<_$VncFfiError_AuthFailedImpl>(
        this,
        _$identity,
      );

  @override
  @optionalTypeArgs
  TResult when<TResult extends Object?>({
    required TResult Function(String message) io,
    required TResult Function(String message) protocol,
    required TResult Function(String message) authFailed,
    required TResult Function(String message) unsupported,
    required TResult Function(String message) tls,
    required TResult Function(String target, String pinned, String presented)
    certificateChanged,
    required TResult Function(String what) timeout,
    required TResult Function() connectionClosed,
    required TResult Function(String target) pinStoreUnavailable,
    required TResult Function() sessionClosed,
    required TResult Function(String message) invalidArgument,
  }) {
    return authFailed(message);
  }

  @override
  @optionalTypeArgs
  TResult? whenOrNull<TResult extends Object?>({
    TResult? Function(String message)? io,
    TResult? Function(String message)? protocol,
    TResult? Function(String message)? authFailed,
    TResult? Function(String message)? unsupported,
    TResult? Function(String message)? tls,
    TResult? Function(String target, String pinned, String presented)?
    certificateChanged,
    TResult? Function(String what)? timeout,
    TResult? Function()? connectionClosed,
    TResult? Function(String target)? pinStoreUnavailable,
    TResult? Function()? sessionClosed,
    TResult? Function(String message)? invalidArgument,
  }) {
    return authFailed?.call(message);
  }

  @override
  @optionalTypeArgs
  TResult maybeWhen<TResult extends Object?>({
    TResult Function(String message)? io,
    TResult Function(String message)? protocol,
    TResult Function(String message)? authFailed,
    TResult Function(String message)? unsupported,
    TResult Function(String message)? tls,
    TResult Function(String target, String pinned, String presented)?
    certificateChanged,
    TResult Function(String what)? timeout,
    TResult Function()? connectionClosed,
    TResult Function(String target)? pinStoreUnavailable,
    TResult Function()? sessionClosed,
    TResult Function(String message)? invalidArgument,
    required TResult orElse(),
  }) {
    if (authFailed != null) {
      return authFailed(message);
    }
    return orElse();
  }

  @override
  @optionalTypeArgs
  TResult map<TResult extends Object?>({
    required TResult Function(VncFfiError_Io value) io,
    required TResult Function(VncFfiError_Protocol value) protocol,
    required TResult Function(VncFfiError_AuthFailed value) authFailed,
    required TResult Function(VncFfiError_Unsupported value) unsupported,
    required TResult Function(VncFfiError_Tls value) tls,
    required TResult Function(VncFfiError_CertificateChanged value)
    certificateChanged,
    required TResult Function(VncFfiError_Timeout value) timeout,
    required TResult Function(VncFfiError_ConnectionClosed value)
    connectionClosed,
    required TResult Function(VncFfiError_PinStoreUnavailable value)
    pinStoreUnavailable,
    required TResult Function(VncFfiError_SessionClosed value) sessionClosed,
    required TResult Function(VncFfiError_InvalidArgument value)
    invalidArgument,
  }) {
    return authFailed(this);
  }

  @override
  @optionalTypeArgs
  TResult? mapOrNull<TResult extends Object?>({
    TResult? Function(VncFfiError_Io value)? io,
    TResult? Function(VncFfiError_Protocol value)? protocol,
    TResult? Function(VncFfiError_AuthFailed value)? authFailed,
    TResult? Function(VncFfiError_Unsupported value)? unsupported,
    TResult? Function(VncFfiError_Tls value)? tls,
    TResult? Function(VncFfiError_CertificateChanged value)? certificateChanged,
    TResult? Function(VncFfiError_Timeout value)? timeout,
    TResult? Function(VncFfiError_ConnectionClosed value)? connectionClosed,
    TResult? Function(VncFfiError_PinStoreUnavailable value)?
    pinStoreUnavailable,
    TResult? Function(VncFfiError_SessionClosed value)? sessionClosed,
    TResult? Function(VncFfiError_InvalidArgument value)? invalidArgument,
  }) {
    return authFailed?.call(this);
  }

  @override
  @optionalTypeArgs
  TResult maybeMap<TResult extends Object?>({
    TResult Function(VncFfiError_Io value)? io,
    TResult Function(VncFfiError_Protocol value)? protocol,
    TResult Function(VncFfiError_AuthFailed value)? authFailed,
    TResult Function(VncFfiError_Unsupported value)? unsupported,
    TResult Function(VncFfiError_Tls value)? tls,
    TResult Function(VncFfiError_CertificateChanged value)? certificateChanged,
    TResult Function(VncFfiError_Timeout value)? timeout,
    TResult Function(VncFfiError_ConnectionClosed value)? connectionClosed,
    TResult Function(VncFfiError_PinStoreUnavailable value)?
    pinStoreUnavailable,
    TResult Function(VncFfiError_SessionClosed value)? sessionClosed,
    TResult Function(VncFfiError_InvalidArgument value)? invalidArgument,
    required TResult orElse(),
  }) {
    if (authFailed != null) {
      return authFailed(this);
    }
    return orElse();
  }
}

abstract class VncFfiError_AuthFailed extends VncFfiError {
  const factory VncFfiError_AuthFailed({required String message}) =
      _$VncFfiError_AuthFailedImpl;
  const VncFfiError_AuthFailed._() : super._();

  String get message;

  /// Create a copy of VncFfiError
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  _$$VncFfiError_AuthFailedImplCopyWith<_$VncFfiError_AuthFailedImpl>
  get copyWith => throw _privateConstructorUsedError;
}

/// @nodoc
abstract class _$$VncFfiError_UnsupportedImplCopyWith<$Res> {
  factory _$$VncFfiError_UnsupportedImplCopyWith(
    _$VncFfiError_UnsupportedImpl value,
    $Res Function(_$VncFfiError_UnsupportedImpl) then,
  ) = __$$VncFfiError_UnsupportedImplCopyWithImpl<$Res>;
  @useResult
  $Res call({String message});
}

/// @nodoc
class __$$VncFfiError_UnsupportedImplCopyWithImpl<$Res>
    extends _$VncFfiErrorCopyWithImpl<$Res, _$VncFfiError_UnsupportedImpl>
    implements _$$VncFfiError_UnsupportedImplCopyWith<$Res> {
  __$$VncFfiError_UnsupportedImplCopyWithImpl(
    _$VncFfiError_UnsupportedImpl _value,
    $Res Function(_$VncFfiError_UnsupportedImpl) _then,
  ) : super(_value, _then);

  /// Create a copy of VncFfiError
  /// with the given fields replaced by the non-null parameter values.
  @pragma('vm:prefer-inline')
  @override
  $Res call({Object? message = null}) {
    return _then(
      _$VncFfiError_UnsupportedImpl(
        message: null == message
            ? _value.message
            : message // ignore: cast_nullable_to_non_nullable
                  as String,
      ),
    );
  }
}

/// @nodoc

class _$VncFfiError_UnsupportedImpl extends VncFfiError_Unsupported {
  const _$VncFfiError_UnsupportedImpl({required this.message}) : super._();

  @override
  final String message;

  @override
  String toString() {
    return 'VncFfiError.unsupported(message: $message)';
  }

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType &&
            other is _$VncFfiError_UnsupportedImpl &&
            (identical(other.message, message) || other.message == message));
  }

  @override
  int get hashCode => Object.hash(runtimeType, message);

  /// Create a copy of VncFfiError
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  @override
  @pragma('vm:prefer-inline')
  _$$VncFfiError_UnsupportedImplCopyWith<_$VncFfiError_UnsupportedImpl>
  get copyWith =>
      __$$VncFfiError_UnsupportedImplCopyWithImpl<
        _$VncFfiError_UnsupportedImpl
      >(this, _$identity);

  @override
  @optionalTypeArgs
  TResult when<TResult extends Object?>({
    required TResult Function(String message) io,
    required TResult Function(String message) protocol,
    required TResult Function(String message) authFailed,
    required TResult Function(String message) unsupported,
    required TResult Function(String message) tls,
    required TResult Function(String target, String pinned, String presented)
    certificateChanged,
    required TResult Function(String what) timeout,
    required TResult Function() connectionClosed,
    required TResult Function(String target) pinStoreUnavailable,
    required TResult Function() sessionClosed,
    required TResult Function(String message) invalidArgument,
  }) {
    return unsupported(message);
  }

  @override
  @optionalTypeArgs
  TResult? whenOrNull<TResult extends Object?>({
    TResult? Function(String message)? io,
    TResult? Function(String message)? protocol,
    TResult? Function(String message)? authFailed,
    TResult? Function(String message)? unsupported,
    TResult? Function(String message)? tls,
    TResult? Function(String target, String pinned, String presented)?
    certificateChanged,
    TResult? Function(String what)? timeout,
    TResult? Function()? connectionClosed,
    TResult? Function(String target)? pinStoreUnavailable,
    TResult? Function()? sessionClosed,
    TResult? Function(String message)? invalidArgument,
  }) {
    return unsupported?.call(message);
  }

  @override
  @optionalTypeArgs
  TResult maybeWhen<TResult extends Object?>({
    TResult Function(String message)? io,
    TResult Function(String message)? protocol,
    TResult Function(String message)? authFailed,
    TResult Function(String message)? unsupported,
    TResult Function(String message)? tls,
    TResult Function(String target, String pinned, String presented)?
    certificateChanged,
    TResult Function(String what)? timeout,
    TResult Function()? connectionClosed,
    TResult Function(String target)? pinStoreUnavailable,
    TResult Function()? sessionClosed,
    TResult Function(String message)? invalidArgument,
    required TResult orElse(),
  }) {
    if (unsupported != null) {
      return unsupported(message);
    }
    return orElse();
  }

  @override
  @optionalTypeArgs
  TResult map<TResult extends Object?>({
    required TResult Function(VncFfiError_Io value) io,
    required TResult Function(VncFfiError_Protocol value) protocol,
    required TResult Function(VncFfiError_AuthFailed value) authFailed,
    required TResult Function(VncFfiError_Unsupported value) unsupported,
    required TResult Function(VncFfiError_Tls value) tls,
    required TResult Function(VncFfiError_CertificateChanged value)
    certificateChanged,
    required TResult Function(VncFfiError_Timeout value) timeout,
    required TResult Function(VncFfiError_ConnectionClosed value)
    connectionClosed,
    required TResult Function(VncFfiError_PinStoreUnavailable value)
    pinStoreUnavailable,
    required TResult Function(VncFfiError_SessionClosed value) sessionClosed,
    required TResult Function(VncFfiError_InvalidArgument value)
    invalidArgument,
  }) {
    return unsupported(this);
  }

  @override
  @optionalTypeArgs
  TResult? mapOrNull<TResult extends Object?>({
    TResult? Function(VncFfiError_Io value)? io,
    TResult? Function(VncFfiError_Protocol value)? protocol,
    TResult? Function(VncFfiError_AuthFailed value)? authFailed,
    TResult? Function(VncFfiError_Unsupported value)? unsupported,
    TResult? Function(VncFfiError_Tls value)? tls,
    TResult? Function(VncFfiError_CertificateChanged value)? certificateChanged,
    TResult? Function(VncFfiError_Timeout value)? timeout,
    TResult? Function(VncFfiError_ConnectionClosed value)? connectionClosed,
    TResult? Function(VncFfiError_PinStoreUnavailable value)?
    pinStoreUnavailable,
    TResult? Function(VncFfiError_SessionClosed value)? sessionClosed,
    TResult? Function(VncFfiError_InvalidArgument value)? invalidArgument,
  }) {
    return unsupported?.call(this);
  }

  @override
  @optionalTypeArgs
  TResult maybeMap<TResult extends Object?>({
    TResult Function(VncFfiError_Io value)? io,
    TResult Function(VncFfiError_Protocol value)? protocol,
    TResult Function(VncFfiError_AuthFailed value)? authFailed,
    TResult Function(VncFfiError_Unsupported value)? unsupported,
    TResult Function(VncFfiError_Tls value)? tls,
    TResult Function(VncFfiError_CertificateChanged value)? certificateChanged,
    TResult Function(VncFfiError_Timeout value)? timeout,
    TResult Function(VncFfiError_ConnectionClosed value)? connectionClosed,
    TResult Function(VncFfiError_PinStoreUnavailable value)?
    pinStoreUnavailable,
    TResult Function(VncFfiError_SessionClosed value)? sessionClosed,
    TResult Function(VncFfiError_InvalidArgument value)? invalidArgument,
    required TResult orElse(),
  }) {
    if (unsupported != null) {
      return unsupported(this);
    }
    return orElse();
  }
}

abstract class VncFfiError_Unsupported extends VncFfiError {
  const factory VncFfiError_Unsupported({required String message}) =
      _$VncFfiError_UnsupportedImpl;
  const VncFfiError_Unsupported._() : super._();

  String get message;

  /// Create a copy of VncFfiError
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  _$$VncFfiError_UnsupportedImplCopyWith<_$VncFfiError_UnsupportedImpl>
  get copyWith => throw _privateConstructorUsedError;
}

/// @nodoc
abstract class _$$VncFfiError_TlsImplCopyWith<$Res> {
  factory _$$VncFfiError_TlsImplCopyWith(
    _$VncFfiError_TlsImpl value,
    $Res Function(_$VncFfiError_TlsImpl) then,
  ) = __$$VncFfiError_TlsImplCopyWithImpl<$Res>;
  @useResult
  $Res call({String message});
}

/// @nodoc
class __$$VncFfiError_TlsImplCopyWithImpl<$Res>
    extends _$VncFfiErrorCopyWithImpl<$Res, _$VncFfiError_TlsImpl>
    implements _$$VncFfiError_TlsImplCopyWith<$Res> {
  __$$VncFfiError_TlsImplCopyWithImpl(
    _$VncFfiError_TlsImpl _value,
    $Res Function(_$VncFfiError_TlsImpl) _then,
  ) : super(_value, _then);

  /// Create a copy of VncFfiError
  /// with the given fields replaced by the non-null parameter values.
  @pragma('vm:prefer-inline')
  @override
  $Res call({Object? message = null}) {
    return _then(
      _$VncFfiError_TlsImpl(
        message: null == message
            ? _value.message
            : message // ignore: cast_nullable_to_non_nullable
                  as String,
      ),
    );
  }
}

/// @nodoc

class _$VncFfiError_TlsImpl extends VncFfiError_Tls {
  const _$VncFfiError_TlsImpl({required this.message}) : super._();

  @override
  final String message;

  @override
  String toString() {
    return 'VncFfiError.tls(message: $message)';
  }

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType &&
            other is _$VncFfiError_TlsImpl &&
            (identical(other.message, message) || other.message == message));
  }

  @override
  int get hashCode => Object.hash(runtimeType, message);

  /// Create a copy of VncFfiError
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  @override
  @pragma('vm:prefer-inline')
  _$$VncFfiError_TlsImplCopyWith<_$VncFfiError_TlsImpl> get copyWith =>
      __$$VncFfiError_TlsImplCopyWithImpl<_$VncFfiError_TlsImpl>(
        this,
        _$identity,
      );

  @override
  @optionalTypeArgs
  TResult when<TResult extends Object?>({
    required TResult Function(String message) io,
    required TResult Function(String message) protocol,
    required TResult Function(String message) authFailed,
    required TResult Function(String message) unsupported,
    required TResult Function(String message) tls,
    required TResult Function(String target, String pinned, String presented)
    certificateChanged,
    required TResult Function(String what) timeout,
    required TResult Function() connectionClosed,
    required TResult Function(String target) pinStoreUnavailable,
    required TResult Function() sessionClosed,
    required TResult Function(String message) invalidArgument,
  }) {
    return tls(message);
  }

  @override
  @optionalTypeArgs
  TResult? whenOrNull<TResult extends Object?>({
    TResult? Function(String message)? io,
    TResult? Function(String message)? protocol,
    TResult? Function(String message)? authFailed,
    TResult? Function(String message)? unsupported,
    TResult? Function(String message)? tls,
    TResult? Function(String target, String pinned, String presented)?
    certificateChanged,
    TResult? Function(String what)? timeout,
    TResult? Function()? connectionClosed,
    TResult? Function(String target)? pinStoreUnavailable,
    TResult? Function()? sessionClosed,
    TResult? Function(String message)? invalidArgument,
  }) {
    return tls?.call(message);
  }

  @override
  @optionalTypeArgs
  TResult maybeWhen<TResult extends Object?>({
    TResult Function(String message)? io,
    TResult Function(String message)? protocol,
    TResult Function(String message)? authFailed,
    TResult Function(String message)? unsupported,
    TResult Function(String message)? tls,
    TResult Function(String target, String pinned, String presented)?
    certificateChanged,
    TResult Function(String what)? timeout,
    TResult Function()? connectionClosed,
    TResult Function(String target)? pinStoreUnavailable,
    TResult Function()? sessionClosed,
    TResult Function(String message)? invalidArgument,
    required TResult orElse(),
  }) {
    if (tls != null) {
      return tls(message);
    }
    return orElse();
  }

  @override
  @optionalTypeArgs
  TResult map<TResult extends Object?>({
    required TResult Function(VncFfiError_Io value) io,
    required TResult Function(VncFfiError_Protocol value) protocol,
    required TResult Function(VncFfiError_AuthFailed value) authFailed,
    required TResult Function(VncFfiError_Unsupported value) unsupported,
    required TResult Function(VncFfiError_Tls value) tls,
    required TResult Function(VncFfiError_CertificateChanged value)
    certificateChanged,
    required TResult Function(VncFfiError_Timeout value) timeout,
    required TResult Function(VncFfiError_ConnectionClosed value)
    connectionClosed,
    required TResult Function(VncFfiError_PinStoreUnavailable value)
    pinStoreUnavailable,
    required TResult Function(VncFfiError_SessionClosed value) sessionClosed,
    required TResult Function(VncFfiError_InvalidArgument value)
    invalidArgument,
  }) {
    return tls(this);
  }

  @override
  @optionalTypeArgs
  TResult? mapOrNull<TResult extends Object?>({
    TResult? Function(VncFfiError_Io value)? io,
    TResult? Function(VncFfiError_Protocol value)? protocol,
    TResult? Function(VncFfiError_AuthFailed value)? authFailed,
    TResult? Function(VncFfiError_Unsupported value)? unsupported,
    TResult? Function(VncFfiError_Tls value)? tls,
    TResult? Function(VncFfiError_CertificateChanged value)? certificateChanged,
    TResult? Function(VncFfiError_Timeout value)? timeout,
    TResult? Function(VncFfiError_ConnectionClosed value)? connectionClosed,
    TResult? Function(VncFfiError_PinStoreUnavailable value)?
    pinStoreUnavailable,
    TResult? Function(VncFfiError_SessionClosed value)? sessionClosed,
    TResult? Function(VncFfiError_InvalidArgument value)? invalidArgument,
  }) {
    return tls?.call(this);
  }

  @override
  @optionalTypeArgs
  TResult maybeMap<TResult extends Object?>({
    TResult Function(VncFfiError_Io value)? io,
    TResult Function(VncFfiError_Protocol value)? protocol,
    TResult Function(VncFfiError_AuthFailed value)? authFailed,
    TResult Function(VncFfiError_Unsupported value)? unsupported,
    TResult Function(VncFfiError_Tls value)? tls,
    TResult Function(VncFfiError_CertificateChanged value)? certificateChanged,
    TResult Function(VncFfiError_Timeout value)? timeout,
    TResult Function(VncFfiError_ConnectionClosed value)? connectionClosed,
    TResult Function(VncFfiError_PinStoreUnavailable value)?
    pinStoreUnavailable,
    TResult Function(VncFfiError_SessionClosed value)? sessionClosed,
    TResult Function(VncFfiError_InvalidArgument value)? invalidArgument,
    required TResult orElse(),
  }) {
    if (tls != null) {
      return tls(this);
    }
    return orElse();
  }
}

abstract class VncFfiError_Tls extends VncFfiError {
  const factory VncFfiError_Tls({required String message}) =
      _$VncFfiError_TlsImpl;
  const VncFfiError_Tls._() : super._();

  String get message;

  /// Create a copy of VncFfiError
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  _$$VncFfiError_TlsImplCopyWith<_$VncFfiError_TlsImpl> get copyWith =>
      throw _privateConstructorUsedError;
}

/// @nodoc
abstract class _$$VncFfiError_CertificateChangedImplCopyWith<$Res> {
  factory _$$VncFfiError_CertificateChangedImplCopyWith(
    _$VncFfiError_CertificateChangedImpl value,
    $Res Function(_$VncFfiError_CertificateChangedImpl) then,
  ) = __$$VncFfiError_CertificateChangedImplCopyWithImpl<$Res>;
  @useResult
  $Res call({String target, String pinned, String presented});
}

/// @nodoc
class __$$VncFfiError_CertificateChangedImplCopyWithImpl<$Res>
    extends
        _$VncFfiErrorCopyWithImpl<$Res, _$VncFfiError_CertificateChangedImpl>
    implements _$$VncFfiError_CertificateChangedImplCopyWith<$Res> {
  __$$VncFfiError_CertificateChangedImplCopyWithImpl(
    _$VncFfiError_CertificateChangedImpl _value,
    $Res Function(_$VncFfiError_CertificateChangedImpl) _then,
  ) : super(_value, _then);

  /// Create a copy of VncFfiError
  /// with the given fields replaced by the non-null parameter values.
  @pragma('vm:prefer-inline')
  @override
  $Res call({
    Object? target = null,
    Object? pinned = null,
    Object? presented = null,
  }) {
    return _then(
      _$VncFfiError_CertificateChangedImpl(
        target: null == target
            ? _value.target
            : target // ignore: cast_nullable_to_non_nullable
                  as String,
        pinned: null == pinned
            ? _value.pinned
            : pinned // ignore: cast_nullable_to_non_nullable
                  as String,
        presented: null == presented
            ? _value.presented
            : presented // ignore: cast_nullable_to_non_nullable
                  as String,
      ),
    );
  }
}

/// @nodoc

class _$VncFfiError_CertificateChangedImpl
    extends VncFfiError_CertificateChanged {
  const _$VncFfiError_CertificateChangedImpl({
    required this.target,
    required this.pinned,
    required this.presented,
  }) : super._();

  @override
  final String target;
  @override
  final String pinned;
  @override
  final String presented;

  @override
  String toString() {
    return 'VncFfiError.certificateChanged(target: $target, pinned: $pinned, presented: $presented)';
  }

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType &&
            other is _$VncFfiError_CertificateChangedImpl &&
            (identical(other.target, target) || other.target == target) &&
            (identical(other.pinned, pinned) || other.pinned == pinned) &&
            (identical(other.presented, presented) ||
                other.presented == presented));
  }

  @override
  int get hashCode => Object.hash(runtimeType, target, pinned, presented);

  /// Create a copy of VncFfiError
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  @override
  @pragma('vm:prefer-inline')
  _$$VncFfiError_CertificateChangedImplCopyWith<
    _$VncFfiError_CertificateChangedImpl
  >
  get copyWith =>
      __$$VncFfiError_CertificateChangedImplCopyWithImpl<
        _$VncFfiError_CertificateChangedImpl
      >(this, _$identity);

  @override
  @optionalTypeArgs
  TResult when<TResult extends Object?>({
    required TResult Function(String message) io,
    required TResult Function(String message) protocol,
    required TResult Function(String message) authFailed,
    required TResult Function(String message) unsupported,
    required TResult Function(String message) tls,
    required TResult Function(String target, String pinned, String presented)
    certificateChanged,
    required TResult Function(String what) timeout,
    required TResult Function() connectionClosed,
    required TResult Function(String target) pinStoreUnavailable,
    required TResult Function() sessionClosed,
    required TResult Function(String message) invalidArgument,
  }) {
    return certificateChanged(target, pinned, presented);
  }

  @override
  @optionalTypeArgs
  TResult? whenOrNull<TResult extends Object?>({
    TResult? Function(String message)? io,
    TResult? Function(String message)? protocol,
    TResult? Function(String message)? authFailed,
    TResult? Function(String message)? unsupported,
    TResult? Function(String message)? tls,
    TResult? Function(String target, String pinned, String presented)?
    certificateChanged,
    TResult? Function(String what)? timeout,
    TResult? Function()? connectionClosed,
    TResult? Function(String target)? pinStoreUnavailable,
    TResult? Function()? sessionClosed,
    TResult? Function(String message)? invalidArgument,
  }) {
    return certificateChanged?.call(target, pinned, presented);
  }

  @override
  @optionalTypeArgs
  TResult maybeWhen<TResult extends Object?>({
    TResult Function(String message)? io,
    TResult Function(String message)? protocol,
    TResult Function(String message)? authFailed,
    TResult Function(String message)? unsupported,
    TResult Function(String message)? tls,
    TResult Function(String target, String pinned, String presented)?
    certificateChanged,
    TResult Function(String what)? timeout,
    TResult Function()? connectionClosed,
    TResult Function(String target)? pinStoreUnavailable,
    TResult Function()? sessionClosed,
    TResult Function(String message)? invalidArgument,
    required TResult orElse(),
  }) {
    if (certificateChanged != null) {
      return certificateChanged(target, pinned, presented);
    }
    return orElse();
  }

  @override
  @optionalTypeArgs
  TResult map<TResult extends Object?>({
    required TResult Function(VncFfiError_Io value) io,
    required TResult Function(VncFfiError_Protocol value) protocol,
    required TResult Function(VncFfiError_AuthFailed value) authFailed,
    required TResult Function(VncFfiError_Unsupported value) unsupported,
    required TResult Function(VncFfiError_Tls value) tls,
    required TResult Function(VncFfiError_CertificateChanged value)
    certificateChanged,
    required TResult Function(VncFfiError_Timeout value) timeout,
    required TResult Function(VncFfiError_ConnectionClosed value)
    connectionClosed,
    required TResult Function(VncFfiError_PinStoreUnavailable value)
    pinStoreUnavailable,
    required TResult Function(VncFfiError_SessionClosed value) sessionClosed,
    required TResult Function(VncFfiError_InvalidArgument value)
    invalidArgument,
  }) {
    return certificateChanged(this);
  }

  @override
  @optionalTypeArgs
  TResult? mapOrNull<TResult extends Object?>({
    TResult? Function(VncFfiError_Io value)? io,
    TResult? Function(VncFfiError_Protocol value)? protocol,
    TResult? Function(VncFfiError_AuthFailed value)? authFailed,
    TResult? Function(VncFfiError_Unsupported value)? unsupported,
    TResult? Function(VncFfiError_Tls value)? tls,
    TResult? Function(VncFfiError_CertificateChanged value)? certificateChanged,
    TResult? Function(VncFfiError_Timeout value)? timeout,
    TResult? Function(VncFfiError_ConnectionClosed value)? connectionClosed,
    TResult? Function(VncFfiError_PinStoreUnavailable value)?
    pinStoreUnavailable,
    TResult? Function(VncFfiError_SessionClosed value)? sessionClosed,
    TResult? Function(VncFfiError_InvalidArgument value)? invalidArgument,
  }) {
    return certificateChanged?.call(this);
  }

  @override
  @optionalTypeArgs
  TResult maybeMap<TResult extends Object?>({
    TResult Function(VncFfiError_Io value)? io,
    TResult Function(VncFfiError_Protocol value)? protocol,
    TResult Function(VncFfiError_AuthFailed value)? authFailed,
    TResult Function(VncFfiError_Unsupported value)? unsupported,
    TResult Function(VncFfiError_Tls value)? tls,
    TResult Function(VncFfiError_CertificateChanged value)? certificateChanged,
    TResult Function(VncFfiError_Timeout value)? timeout,
    TResult Function(VncFfiError_ConnectionClosed value)? connectionClosed,
    TResult Function(VncFfiError_PinStoreUnavailable value)?
    pinStoreUnavailable,
    TResult Function(VncFfiError_SessionClosed value)? sessionClosed,
    TResult Function(VncFfiError_InvalidArgument value)? invalidArgument,
    required TResult orElse(),
  }) {
    if (certificateChanged != null) {
      return certificateChanged(this);
    }
    return orElse();
  }
}

abstract class VncFfiError_CertificateChanged extends VncFfiError {
  const factory VncFfiError_CertificateChanged({
    required String target,
    required String pinned,
    required String presented,
  }) = _$VncFfiError_CertificateChangedImpl;
  const VncFfiError_CertificateChanged._() : super._();

  String get target;
  String get pinned;
  String get presented;

  /// Create a copy of VncFfiError
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  _$$VncFfiError_CertificateChangedImplCopyWith<
    _$VncFfiError_CertificateChangedImpl
  >
  get copyWith => throw _privateConstructorUsedError;
}

/// @nodoc
abstract class _$$VncFfiError_TimeoutImplCopyWith<$Res> {
  factory _$$VncFfiError_TimeoutImplCopyWith(
    _$VncFfiError_TimeoutImpl value,
    $Res Function(_$VncFfiError_TimeoutImpl) then,
  ) = __$$VncFfiError_TimeoutImplCopyWithImpl<$Res>;
  @useResult
  $Res call({String what});
}

/// @nodoc
class __$$VncFfiError_TimeoutImplCopyWithImpl<$Res>
    extends _$VncFfiErrorCopyWithImpl<$Res, _$VncFfiError_TimeoutImpl>
    implements _$$VncFfiError_TimeoutImplCopyWith<$Res> {
  __$$VncFfiError_TimeoutImplCopyWithImpl(
    _$VncFfiError_TimeoutImpl _value,
    $Res Function(_$VncFfiError_TimeoutImpl) _then,
  ) : super(_value, _then);

  /// Create a copy of VncFfiError
  /// with the given fields replaced by the non-null parameter values.
  @pragma('vm:prefer-inline')
  @override
  $Res call({Object? what = null}) {
    return _then(
      _$VncFfiError_TimeoutImpl(
        what: null == what
            ? _value.what
            : what // ignore: cast_nullable_to_non_nullable
                  as String,
      ),
    );
  }
}

/// @nodoc

class _$VncFfiError_TimeoutImpl extends VncFfiError_Timeout {
  const _$VncFfiError_TimeoutImpl({required this.what}) : super._();

  @override
  final String what;

  @override
  String toString() {
    return 'VncFfiError.timeout(what: $what)';
  }

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType &&
            other is _$VncFfiError_TimeoutImpl &&
            (identical(other.what, what) || other.what == what));
  }

  @override
  int get hashCode => Object.hash(runtimeType, what);

  /// Create a copy of VncFfiError
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  @override
  @pragma('vm:prefer-inline')
  _$$VncFfiError_TimeoutImplCopyWith<_$VncFfiError_TimeoutImpl> get copyWith =>
      __$$VncFfiError_TimeoutImplCopyWithImpl<_$VncFfiError_TimeoutImpl>(
        this,
        _$identity,
      );

  @override
  @optionalTypeArgs
  TResult when<TResult extends Object?>({
    required TResult Function(String message) io,
    required TResult Function(String message) protocol,
    required TResult Function(String message) authFailed,
    required TResult Function(String message) unsupported,
    required TResult Function(String message) tls,
    required TResult Function(String target, String pinned, String presented)
    certificateChanged,
    required TResult Function(String what) timeout,
    required TResult Function() connectionClosed,
    required TResult Function(String target) pinStoreUnavailable,
    required TResult Function() sessionClosed,
    required TResult Function(String message) invalidArgument,
  }) {
    return timeout(what);
  }

  @override
  @optionalTypeArgs
  TResult? whenOrNull<TResult extends Object?>({
    TResult? Function(String message)? io,
    TResult? Function(String message)? protocol,
    TResult? Function(String message)? authFailed,
    TResult? Function(String message)? unsupported,
    TResult? Function(String message)? tls,
    TResult? Function(String target, String pinned, String presented)?
    certificateChanged,
    TResult? Function(String what)? timeout,
    TResult? Function()? connectionClosed,
    TResult? Function(String target)? pinStoreUnavailable,
    TResult? Function()? sessionClosed,
    TResult? Function(String message)? invalidArgument,
  }) {
    return timeout?.call(what);
  }

  @override
  @optionalTypeArgs
  TResult maybeWhen<TResult extends Object?>({
    TResult Function(String message)? io,
    TResult Function(String message)? protocol,
    TResult Function(String message)? authFailed,
    TResult Function(String message)? unsupported,
    TResult Function(String message)? tls,
    TResult Function(String target, String pinned, String presented)?
    certificateChanged,
    TResult Function(String what)? timeout,
    TResult Function()? connectionClosed,
    TResult Function(String target)? pinStoreUnavailable,
    TResult Function()? sessionClosed,
    TResult Function(String message)? invalidArgument,
    required TResult orElse(),
  }) {
    if (timeout != null) {
      return timeout(what);
    }
    return orElse();
  }

  @override
  @optionalTypeArgs
  TResult map<TResult extends Object?>({
    required TResult Function(VncFfiError_Io value) io,
    required TResult Function(VncFfiError_Protocol value) protocol,
    required TResult Function(VncFfiError_AuthFailed value) authFailed,
    required TResult Function(VncFfiError_Unsupported value) unsupported,
    required TResult Function(VncFfiError_Tls value) tls,
    required TResult Function(VncFfiError_CertificateChanged value)
    certificateChanged,
    required TResult Function(VncFfiError_Timeout value) timeout,
    required TResult Function(VncFfiError_ConnectionClosed value)
    connectionClosed,
    required TResult Function(VncFfiError_PinStoreUnavailable value)
    pinStoreUnavailable,
    required TResult Function(VncFfiError_SessionClosed value) sessionClosed,
    required TResult Function(VncFfiError_InvalidArgument value)
    invalidArgument,
  }) {
    return timeout(this);
  }

  @override
  @optionalTypeArgs
  TResult? mapOrNull<TResult extends Object?>({
    TResult? Function(VncFfiError_Io value)? io,
    TResult? Function(VncFfiError_Protocol value)? protocol,
    TResult? Function(VncFfiError_AuthFailed value)? authFailed,
    TResult? Function(VncFfiError_Unsupported value)? unsupported,
    TResult? Function(VncFfiError_Tls value)? tls,
    TResult? Function(VncFfiError_CertificateChanged value)? certificateChanged,
    TResult? Function(VncFfiError_Timeout value)? timeout,
    TResult? Function(VncFfiError_ConnectionClosed value)? connectionClosed,
    TResult? Function(VncFfiError_PinStoreUnavailable value)?
    pinStoreUnavailable,
    TResult? Function(VncFfiError_SessionClosed value)? sessionClosed,
    TResult? Function(VncFfiError_InvalidArgument value)? invalidArgument,
  }) {
    return timeout?.call(this);
  }

  @override
  @optionalTypeArgs
  TResult maybeMap<TResult extends Object?>({
    TResult Function(VncFfiError_Io value)? io,
    TResult Function(VncFfiError_Protocol value)? protocol,
    TResult Function(VncFfiError_AuthFailed value)? authFailed,
    TResult Function(VncFfiError_Unsupported value)? unsupported,
    TResult Function(VncFfiError_Tls value)? tls,
    TResult Function(VncFfiError_CertificateChanged value)? certificateChanged,
    TResult Function(VncFfiError_Timeout value)? timeout,
    TResult Function(VncFfiError_ConnectionClosed value)? connectionClosed,
    TResult Function(VncFfiError_PinStoreUnavailable value)?
    pinStoreUnavailable,
    TResult Function(VncFfiError_SessionClosed value)? sessionClosed,
    TResult Function(VncFfiError_InvalidArgument value)? invalidArgument,
    required TResult orElse(),
  }) {
    if (timeout != null) {
      return timeout(this);
    }
    return orElse();
  }
}

abstract class VncFfiError_Timeout extends VncFfiError {
  const factory VncFfiError_Timeout({required String what}) =
      _$VncFfiError_TimeoutImpl;
  const VncFfiError_Timeout._() : super._();

  String get what;

  /// Create a copy of VncFfiError
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  _$$VncFfiError_TimeoutImplCopyWith<_$VncFfiError_TimeoutImpl> get copyWith =>
      throw _privateConstructorUsedError;
}

/// @nodoc
abstract class _$$VncFfiError_ConnectionClosedImplCopyWith<$Res> {
  factory _$$VncFfiError_ConnectionClosedImplCopyWith(
    _$VncFfiError_ConnectionClosedImpl value,
    $Res Function(_$VncFfiError_ConnectionClosedImpl) then,
  ) = __$$VncFfiError_ConnectionClosedImplCopyWithImpl<$Res>;
}

/// @nodoc
class __$$VncFfiError_ConnectionClosedImplCopyWithImpl<$Res>
    extends _$VncFfiErrorCopyWithImpl<$Res, _$VncFfiError_ConnectionClosedImpl>
    implements _$$VncFfiError_ConnectionClosedImplCopyWith<$Res> {
  __$$VncFfiError_ConnectionClosedImplCopyWithImpl(
    _$VncFfiError_ConnectionClosedImpl _value,
    $Res Function(_$VncFfiError_ConnectionClosedImpl) _then,
  ) : super(_value, _then);

  /// Create a copy of VncFfiError
  /// with the given fields replaced by the non-null parameter values.
}

/// @nodoc

class _$VncFfiError_ConnectionClosedImpl extends VncFfiError_ConnectionClosed {
  const _$VncFfiError_ConnectionClosedImpl() : super._();

  @override
  String toString() {
    return 'VncFfiError.connectionClosed()';
  }

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType &&
            other is _$VncFfiError_ConnectionClosedImpl);
  }

  @override
  int get hashCode => runtimeType.hashCode;

  @override
  @optionalTypeArgs
  TResult when<TResult extends Object?>({
    required TResult Function(String message) io,
    required TResult Function(String message) protocol,
    required TResult Function(String message) authFailed,
    required TResult Function(String message) unsupported,
    required TResult Function(String message) tls,
    required TResult Function(String target, String pinned, String presented)
    certificateChanged,
    required TResult Function(String what) timeout,
    required TResult Function() connectionClosed,
    required TResult Function(String target) pinStoreUnavailable,
    required TResult Function() sessionClosed,
    required TResult Function(String message) invalidArgument,
  }) {
    return connectionClosed();
  }

  @override
  @optionalTypeArgs
  TResult? whenOrNull<TResult extends Object?>({
    TResult? Function(String message)? io,
    TResult? Function(String message)? protocol,
    TResult? Function(String message)? authFailed,
    TResult? Function(String message)? unsupported,
    TResult? Function(String message)? tls,
    TResult? Function(String target, String pinned, String presented)?
    certificateChanged,
    TResult? Function(String what)? timeout,
    TResult? Function()? connectionClosed,
    TResult? Function(String target)? pinStoreUnavailable,
    TResult? Function()? sessionClosed,
    TResult? Function(String message)? invalidArgument,
  }) {
    return connectionClosed?.call();
  }

  @override
  @optionalTypeArgs
  TResult maybeWhen<TResult extends Object?>({
    TResult Function(String message)? io,
    TResult Function(String message)? protocol,
    TResult Function(String message)? authFailed,
    TResult Function(String message)? unsupported,
    TResult Function(String message)? tls,
    TResult Function(String target, String pinned, String presented)?
    certificateChanged,
    TResult Function(String what)? timeout,
    TResult Function()? connectionClosed,
    TResult Function(String target)? pinStoreUnavailable,
    TResult Function()? sessionClosed,
    TResult Function(String message)? invalidArgument,
    required TResult orElse(),
  }) {
    if (connectionClosed != null) {
      return connectionClosed();
    }
    return orElse();
  }

  @override
  @optionalTypeArgs
  TResult map<TResult extends Object?>({
    required TResult Function(VncFfiError_Io value) io,
    required TResult Function(VncFfiError_Protocol value) protocol,
    required TResult Function(VncFfiError_AuthFailed value) authFailed,
    required TResult Function(VncFfiError_Unsupported value) unsupported,
    required TResult Function(VncFfiError_Tls value) tls,
    required TResult Function(VncFfiError_CertificateChanged value)
    certificateChanged,
    required TResult Function(VncFfiError_Timeout value) timeout,
    required TResult Function(VncFfiError_ConnectionClosed value)
    connectionClosed,
    required TResult Function(VncFfiError_PinStoreUnavailable value)
    pinStoreUnavailable,
    required TResult Function(VncFfiError_SessionClosed value) sessionClosed,
    required TResult Function(VncFfiError_InvalidArgument value)
    invalidArgument,
  }) {
    return connectionClosed(this);
  }

  @override
  @optionalTypeArgs
  TResult? mapOrNull<TResult extends Object?>({
    TResult? Function(VncFfiError_Io value)? io,
    TResult? Function(VncFfiError_Protocol value)? protocol,
    TResult? Function(VncFfiError_AuthFailed value)? authFailed,
    TResult? Function(VncFfiError_Unsupported value)? unsupported,
    TResult? Function(VncFfiError_Tls value)? tls,
    TResult? Function(VncFfiError_CertificateChanged value)? certificateChanged,
    TResult? Function(VncFfiError_Timeout value)? timeout,
    TResult? Function(VncFfiError_ConnectionClosed value)? connectionClosed,
    TResult? Function(VncFfiError_PinStoreUnavailable value)?
    pinStoreUnavailable,
    TResult? Function(VncFfiError_SessionClosed value)? sessionClosed,
    TResult? Function(VncFfiError_InvalidArgument value)? invalidArgument,
  }) {
    return connectionClosed?.call(this);
  }

  @override
  @optionalTypeArgs
  TResult maybeMap<TResult extends Object?>({
    TResult Function(VncFfiError_Io value)? io,
    TResult Function(VncFfiError_Protocol value)? protocol,
    TResult Function(VncFfiError_AuthFailed value)? authFailed,
    TResult Function(VncFfiError_Unsupported value)? unsupported,
    TResult Function(VncFfiError_Tls value)? tls,
    TResult Function(VncFfiError_CertificateChanged value)? certificateChanged,
    TResult Function(VncFfiError_Timeout value)? timeout,
    TResult Function(VncFfiError_ConnectionClosed value)? connectionClosed,
    TResult Function(VncFfiError_PinStoreUnavailable value)?
    pinStoreUnavailable,
    TResult Function(VncFfiError_SessionClosed value)? sessionClosed,
    TResult Function(VncFfiError_InvalidArgument value)? invalidArgument,
    required TResult orElse(),
  }) {
    if (connectionClosed != null) {
      return connectionClosed(this);
    }
    return orElse();
  }
}

abstract class VncFfiError_ConnectionClosed extends VncFfiError {
  const factory VncFfiError_ConnectionClosed() =
      _$VncFfiError_ConnectionClosedImpl;
  const VncFfiError_ConnectionClosed._() : super._();
}

/// @nodoc
abstract class _$$VncFfiError_PinStoreUnavailableImplCopyWith<$Res> {
  factory _$$VncFfiError_PinStoreUnavailableImplCopyWith(
    _$VncFfiError_PinStoreUnavailableImpl value,
    $Res Function(_$VncFfiError_PinStoreUnavailableImpl) then,
  ) = __$$VncFfiError_PinStoreUnavailableImplCopyWithImpl<$Res>;
  @useResult
  $Res call({String target});
}

/// @nodoc
class __$$VncFfiError_PinStoreUnavailableImplCopyWithImpl<$Res>
    extends
        _$VncFfiErrorCopyWithImpl<$Res, _$VncFfiError_PinStoreUnavailableImpl>
    implements _$$VncFfiError_PinStoreUnavailableImplCopyWith<$Res> {
  __$$VncFfiError_PinStoreUnavailableImplCopyWithImpl(
    _$VncFfiError_PinStoreUnavailableImpl _value,
    $Res Function(_$VncFfiError_PinStoreUnavailableImpl) _then,
  ) : super(_value, _then);

  /// Create a copy of VncFfiError
  /// with the given fields replaced by the non-null parameter values.
  @pragma('vm:prefer-inline')
  @override
  $Res call({Object? target = null}) {
    return _then(
      _$VncFfiError_PinStoreUnavailableImpl(
        target: null == target
            ? _value.target
            : target // ignore: cast_nullable_to_non_nullable
                  as String,
      ),
    );
  }
}

/// @nodoc

class _$VncFfiError_PinStoreUnavailableImpl
    extends VncFfiError_PinStoreUnavailable {
  const _$VncFfiError_PinStoreUnavailableImpl({required this.target})
    : super._();

  @override
  final String target;

  @override
  String toString() {
    return 'VncFfiError.pinStoreUnavailable(target: $target)';
  }

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType &&
            other is _$VncFfiError_PinStoreUnavailableImpl &&
            (identical(other.target, target) || other.target == target));
  }

  @override
  int get hashCode => Object.hash(runtimeType, target);

  /// Create a copy of VncFfiError
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  @override
  @pragma('vm:prefer-inline')
  _$$VncFfiError_PinStoreUnavailableImplCopyWith<
    _$VncFfiError_PinStoreUnavailableImpl
  >
  get copyWith =>
      __$$VncFfiError_PinStoreUnavailableImplCopyWithImpl<
        _$VncFfiError_PinStoreUnavailableImpl
      >(this, _$identity);

  @override
  @optionalTypeArgs
  TResult when<TResult extends Object?>({
    required TResult Function(String message) io,
    required TResult Function(String message) protocol,
    required TResult Function(String message) authFailed,
    required TResult Function(String message) unsupported,
    required TResult Function(String message) tls,
    required TResult Function(String target, String pinned, String presented)
    certificateChanged,
    required TResult Function(String what) timeout,
    required TResult Function() connectionClosed,
    required TResult Function(String target) pinStoreUnavailable,
    required TResult Function() sessionClosed,
    required TResult Function(String message) invalidArgument,
  }) {
    return pinStoreUnavailable(target);
  }

  @override
  @optionalTypeArgs
  TResult? whenOrNull<TResult extends Object?>({
    TResult? Function(String message)? io,
    TResult? Function(String message)? protocol,
    TResult? Function(String message)? authFailed,
    TResult? Function(String message)? unsupported,
    TResult? Function(String message)? tls,
    TResult? Function(String target, String pinned, String presented)?
    certificateChanged,
    TResult? Function(String what)? timeout,
    TResult? Function()? connectionClosed,
    TResult? Function(String target)? pinStoreUnavailable,
    TResult? Function()? sessionClosed,
    TResult? Function(String message)? invalidArgument,
  }) {
    return pinStoreUnavailable?.call(target);
  }

  @override
  @optionalTypeArgs
  TResult maybeWhen<TResult extends Object?>({
    TResult Function(String message)? io,
    TResult Function(String message)? protocol,
    TResult Function(String message)? authFailed,
    TResult Function(String message)? unsupported,
    TResult Function(String message)? tls,
    TResult Function(String target, String pinned, String presented)?
    certificateChanged,
    TResult Function(String what)? timeout,
    TResult Function()? connectionClosed,
    TResult Function(String target)? pinStoreUnavailable,
    TResult Function()? sessionClosed,
    TResult Function(String message)? invalidArgument,
    required TResult orElse(),
  }) {
    if (pinStoreUnavailable != null) {
      return pinStoreUnavailable(target);
    }
    return orElse();
  }

  @override
  @optionalTypeArgs
  TResult map<TResult extends Object?>({
    required TResult Function(VncFfiError_Io value) io,
    required TResult Function(VncFfiError_Protocol value) protocol,
    required TResult Function(VncFfiError_AuthFailed value) authFailed,
    required TResult Function(VncFfiError_Unsupported value) unsupported,
    required TResult Function(VncFfiError_Tls value) tls,
    required TResult Function(VncFfiError_CertificateChanged value)
    certificateChanged,
    required TResult Function(VncFfiError_Timeout value) timeout,
    required TResult Function(VncFfiError_ConnectionClosed value)
    connectionClosed,
    required TResult Function(VncFfiError_PinStoreUnavailable value)
    pinStoreUnavailable,
    required TResult Function(VncFfiError_SessionClosed value) sessionClosed,
    required TResult Function(VncFfiError_InvalidArgument value)
    invalidArgument,
  }) {
    return pinStoreUnavailable(this);
  }

  @override
  @optionalTypeArgs
  TResult? mapOrNull<TResult extends Object?>({
    TResult? Function(VncFfiError_Io value)? io,
    TResult? Function(VncFfiError_Protocol value)? protocol,
    TResult? Function(VncFfiError_AuthFailed value)? authFailed,
    TResult? Function(VncFfiError_Unsupported value)? unsupported,
    TResult? Function(VncFfiError_Tls value)? tls,
    TResult? Function(VncFfiError_CertificateChanged value)? certificateChanged,
    TResult? Function(VncFfiError_Timeout value)? timeout,
    TResult? Function(VncFfiError_ConnectionClosed value)? connectionClosed,
    TResult? Function(VncFfiError_PinStoreUnavailable value)?
    pinStoreUnavailable,
    TResult? Function(VncFfiError_SessionClosed value)? sessionClosed,
    TResult? Function(VncFfiError_InvalidArgument value)? invalidArgument,
  }) {
    return pinStoreUnavailable?.call(this);
  }

  @override
  @optionalTypeArgs
  TResult maybeMap<TResult extends Object?>({
    TResult Function(VncFfiError_Io value)? io,
    TResult Function(VncFfiError_Protocol value)? protocol,
    TResult Function(VncFfiError_AuthFailed value)? authFailed,
    TResult Function(VncFfiError_Unsupported value)? unsupported,
    TResult Function(VncFfiError_Tls value)? tls,
    TResult Function(VncFfiError_CertificateChanged value)? certificateChanged,
    TResult Function(VncFfiError_Timeout value)? timeout,
    TResult Function(VncFfiError_ConnectionClosed value)? connectionClosed,
    TResult Function(VncFfiError_PinStoreUnavailable value)?
    pinStoreUnavailable,
    TResult Function(VncFfiError_SessionClosed value)? sessionClosed,
    TResult Function(VncFfiError_InvalidArgument value)? invalidArgument,
    required TResult orElse(),
  }) {
    if (pinStoreUnavailable != null) {
      return pinStoreUnavailable(this);
    }
    return orElse();
  }
}

abstract class VncFfiError_PinStoreUnavailable extends VncFfiError {
  const factory VncFfiError_PinStoreUnavailable({required String target}) =
      _$VncFfiError_PinStoreUnavailableImpl;
  const VncFfiError_PinStoreUnavailable._() : super._();

  String get target;

  /// Create a copy of VncFfiError
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  _$$VncFfiError_PinStoreUnavailableImplCopyWith<
    _$VncFfiError_PinStoreUnavailableImpl
  >
  get copyWith => throw _privateConstructorUsedError;
}

/// @nodoc
abstract class _$$VncFfiError_SessionClosedImplCopyWith<$Res> {
  factory _$$VncFfiError_SessionClosedImplCopyWith(
    _$VncFfiError_SessionClosedImpl value,
    $Res Function(_$VncFfiError_SessionClosedImpl) then,
  ) = __$$VncFfiError_SessionClosedImplCopyWithImpl<$Res>;
}

/// @nodoc
class __$$VncFfiError_SessionClosedImplCopyWithImpl<$Res>
    extends _$VncFfiErrorCopyWithImpl<$Res, _$VncFfiError_SessionClosedImpl>
    implements _$$VncFfiError_SessionClosedImplCopyWith<$Res> {
  __$$VncFfiError_SessionClosedImplCopyWithImpl(
    _$VncFfiError_SessionClosedImpl _value,
    $Res Function(_$VncFfiError_SessionClosedImpl) _then,
  ) : super(_value, _then);

  /// Create a copy of VncFfiError
  /// with the given fields replaced by the non-null parameter values.
}

/// @nodoc

class _$VncFfiError_SessionClosedImpl extends VncFfiError_SessionClosed {
  const _$VncFfiError_SessionClosedImpl() : super._();

  @override
  String toString() {
    return 'VncFfiError.sessionClosed()';
  }

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType &&
            other is _$VncFfiError_SessionClosedImpl);
  }

  @override
  int get hashCode => runtimeType.hashCode;

  @override
  @optionalTypeArgs
  TResult when<TResult extends Object?>({
    required TResult Function(String message) io,
    required TResult Function(String message) protocol,
    required TResult Function(String message) authFailed,
    required TResult Function(String message) unsupported,
    required TResult Function(String message) tls,
    required TResult Function(String target, String pinned, String presented)
    certificateChanged,
    required TResult Function(String what) timeout,
    required TResult Function() connectionClosed,
    required TResult Function(String target) pinStoreUnavailable,
    required TResult Function() sessionClosed,
    required TResult Function(String message) invalidArgument,
  }) {
    return sessionClosed();
  }

  @override
  @optionalTypeArgs
  TResult? whenOrNull<TResult extends Object?>({
    TResult? Function(String message)? io,
    TResult? Function(String message)? protocol,
    TResult? Function(String message)? authFailed,
    TResult? Function(String message)? unsupported,
    TResult? Function(String message)? tls,
    TResult? Function(String target, String pinned, String presented)?
    certificateChanged,
    TResult? Function(String what)? timeout,
    TResult? Function()? connectionClosed,
    TResult? Function(String target)? pinStoreUnavailable,
    TResult? Function()? sessionClosed,
    TResult? Function(String message)? invalidArgument,
  }) {
    return sessionClosed?.call();
  }

  @override
  @optionalTypeArgs
  TResult maybeWhen<TResult extends Object?>({
    TResult Function(String message)? io,
    TResult Function(String message)? protocol,
    TResult Function(String message)? authFailed,
    TResult Function(String message)? unsupported,
    TResult Function(String message)? tls,
    TResult Function(String target, String pinned, String presented)?
    certificateChanged,
    TResult Function(String what)? timeout,
    TResult Function()? connectionClosed,
    TResult Function(String target)? pinStoreUnavailable,
    TResult Function()? sessionClosed,
    TResult Function(String message)? invalidArgument,
    required TResult orElse(),
  }) {
    if (sessionClosed != null) {
      return sessionClosed();
    }
    return orElse();
  }

  @override
  @optionalTypeArgs
  TResult map<TResult extends Object?>({
    required TResult Function(VncFfiError_Io value) io,
    required TResult Function(VncFfiError_Protocol value) protocol,
    required TResult Function(VncFfiError_AuthFailed value) authFailed,
    required TResult Function(VncFfiError_Unsupported value) unsupported,
    required TResult Function(VncFfiError_Tls value) tls,
    required TResult Function(VncFfiError_CertificateChanged value)
    certificateChanged,
    required TResult Function(VncFfiError_Timeout value) timeout,
    required TResult Function(VncFfiError_ConnectionClosed value)
    connectionClosed,
    required TResult Function(VncFfiError_PinStoreUnavailable value)
    pinStoreUnavailable,
    required TResult Function(VncFfiError_SessionClosed value) sessionClosed,
    required TResult Function(VncFfiError_InvalidArgument value)
    invalidArgument,
  }) {
    return sessionClosed(this);
  }

  @override
  @optionalTypeArgs
  TResult? mapOrNull<TResult extends Object?>({
    TResult? Function(VncFfiError_Io value)? io,
    TResult? Function(VncFfiError_Protocol value)? protocol,
    TResult? Function(VncFfiError_AuthFailed value)? authFailed,
    TResult? Function(VncFfiError_Unsupported value)? unsupported,
    TResult? Function(VncFfiError_Tls value)? tls,
    TResult? Function(VncFfiError_CertificateChanged value)? certificateChanged,
    TResult? Function(VncFfiError_Timeout value)? timeout,
    TResult? Function(VncFfiError_ConnectionClosed value)? connectionClosed,
    TResult? Function(VncFfiError_PinStoreUnavailable value)?
    pinStoreUnavailable,
    TResult? Function(VncFfiError_SessionClosed value)? sessionClosed,
    TResult? Function(VncFfiError_InvalidArgument value)? invalidArgument,
  }) {
    return sessionClosed?.call(this);
  }

  @override
  @optionalTypeArgs
  TResult maybeMap<TResult extends Object?>({
    TResult Function(VncFfiError_Io value)? io,
    TResult Function(VncFfiError_Protocol value)? protocol,
    TResult Function(VncFfiError_AuthFailed value)? authFailed,
    TResult Function(VncFfiError_Unsupported value)? unsupported,
    TResult Function(VncFfiError_Tls value)? tls,
    TResult Function(VncFfiError_CertificateChanged value)? certificateChanged,
    TResult Function(VncFfiError_Timeout value)? timeout,
    TResult Function(VncFfiError_ConnectionClosed value)? connectionClosed,
    TResult Function(VncFfiError_PinStoreUnavailable value)?
    pinStoreUnavailable,
    TResult Function(VncFfiError_SessionClosed value)? sessionClosed,
    TResult Function(VncFfiError_InvalidArgument value)? invalidArgument,
    required TResult orElse(),
  }) {
    if (sessionClosed != null) {
      return sessionClosed(this);
    }
    return orElse();
  }
}

abstract class VncFfiError_SessionClosed extends VncFfiError {
  const factory VncFfiError_SessionClosed() = _$VncFfiError_SessionClosedImpl;
  const VncFfiError_SessionClosed._() : super._();
}

/// @nodoc
abstract class _$$VncFfiError_InvalidArgumentImplCopyWith<$Res> {
  factory _$$VncFfiError_InvalidArgumentImplCopyWith(
    _$VncFfiError_InvalidArgumentImpl value,
    $Res Function(_$VncFfiError_InvalidArgumentImpl) then,
  ) = __$$VncFfiError_InvalidArgumentImplCopyWithImpl<$Res>;
  @useResult
  $Res call({String message});
}

/// @nodoc
class __$$VncFfiError_InvalidArgumentImplCopyWithImpl<$Res>
    extends _$VncFfiErrorCopyWithImpl<$Res, _$VncFfiError_InvalidArgumentImpl>
    implements _$$VncFfiError_InvalidArgumentImplCopyWith<$Res> {
  __$$VncFfiError_InvalidArgumentImplCopyWithImpl(
    _$VncFfiError_InvalidArgumentImpl _value,
    $Res Function(_$VncFfiError_InvalidArgumentImpl) _then,
  ) : super(_value, _then);

  /// Create a copy of VncFfiError
  /// with the given fields replaced by the non-null parameter values.
  @pragma('vm:prefer-inline')
  @override
  $Res call({Object? message = null}) {
    return _then(
      _$VncFfiError_InvalidArgumentImpl(
        message: null == message
            ? _value.message
            : message // ignore: cast_nullable_to_non_nullable
                  as String,
      ),
    );
  }
}

/// @nodoc

class _$VncFfiError_InvalidArgumentImpl extends VncFfiError_InvalidArgument {
  const _$VncFfiError_InvalidArgumentImpl({required this.message}) : super._();

  @override
  final String message;

  @override
  String toString() {
    return 'VncFfiError.invalidArgument(message: $message)';
  }

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType &&
            other is _$VncFfiError_InvalidArgumentImpl &&
            (identical(other.message, message) || other.message == message));
  }

  @override
  int get hashCode => Object.hash(runtimeType, message);

  /// Create a copy of VncFfiError
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  @override
  @pragma('vm:prefer-inline')
  _$$VncFfiError_InvalidArgumentImplCopyWith<_$VncFfiError_InvalidArgumentImpl>
  get copyWith =>
      __$$VncFfiError_InvalidArgumentImplCopyWithImpl<
        _$VncFfiError_InvalidArgumentImpl
      >(this, _$identity);

  @override
  @optionalTypeArgs
  TResult when<TResult extends Object?>({
    required TResult Function(String message) io,
    required TResult Function(String message) protocol,
    required TResult Function(String message) authFailed,
    required TResult Function(String message) unsupported,
    required TResult Function(String message) tls,
    required TResult Function(String target, String pinned, String presented)
    certificateChanged,
    required TResult Function(String what) timeout,
    required TResult Function() connectionClosed,
    required TResult Function(String target) pinStoreUnavailable,
    required TResult Function() sessionClosed,
    required TResult Function(String message) invalidArgument,
  }) {
    return invalidArgument(message);
  }

  @override
  @optionalTypeArgs
  TResult? whenOrNull<TResult extends Object?>({
    TResult? Function(String message)? io,
    TResult? Function(String message)? protocol,
    TResult? Function(String message)? authFailed,
    TResult? Function(String message)? unsupported,
    TResult? Function(String message)? tls,
    TResult? Function(String target, String pinned, String presented)?
    certificateChanged,
    TResult? Function(String what)? timeout,
    TResult? Function()? connectionClosed,
    TResult? Function(String target)? pinStoreUnavailable,
    TResult? Function()? sessionClosed,
    TResult? Function(String message)? invalidArgument,
  }) {
    return invalidArgument?.call(message);
  }

  @override
  @optionalTypeArgs
  TResult maybeWhen<TResult extends Object?>({
    TResult Function(String message)? io,
    TResult Function(String message)? protocol,
    TResult Function(String message)? authFailed,
    TResult Function(String message)? unsupported,
    TResult Function(String message)? tls,
    TResult Function(String target, String pinned, String presented)?
    certificateChanged,
    TResult Function(String what)? timeout,
    TResult Function()? connectionClosed,
    TResult Function(String target)? pinStoreUnavailable,
    TResult Function()? sessionClosed,
    TResult Function(String message)? invalidArgument,
    required TResult orElse(),
  }) {
    if (invalidArgument != null) {
      return invalidArgument(message);
    }
    return orElse();
  }

  @override
  @optionalTypeArgs
  TResult map<TResult extends Object?>({
    required TResult Function(VncFfiError_Io value) io,
    required TResult Function(VncFfiError_Protocol value) protocol,
    required TResult Function(VncFfiError_AuthFailed value) authFailed,
    required TResult Function(VncFfiError_Unsupported value) unsupported,
    required TResult Function(VncFfiError_Tls value) tls,
    required TResult Function(VncFfiError_CertificateChanged value)
    certificateChanged,
    required TResult Function(VncFfiError_Timeout value) timeout,
    required TResult Function(VncFfiError_ConnectionClosed value)
    connectionClosed,
    required TResult Function(VncFfiError_PinStoreUnavailable value)
    pinStoreUnavailable,
    required TResult Function(VncFfiError_SessionClosed value) sessionClosed,
    required TResult Function(VncFfiError_InvalidArgument value)
    invalidArgument,
  }) {
    return invalidArgument(this);
  }

  @override
  @optionalTypeArgs
  TResult? mapOrNull<TResult extends Object?>({
    TResult? Function(VncFfiError_Io value)? io,
    TResult? Function(VncFfiError_Protocol value)? protocol,
    TResult? Function(VncFfiError_AuthFailed value)? authFailed,
    TResult? Function(VncFfiError_Unsupported value)? unsupported,
    TResult? Function(VncFfiError_Tls value)? tls,
    TResult? Function(VncFfiError_CertificateChanged value)? certificateChanged,
    TResult? Function(VncFfiError_Timeout value)? timeout,
    TResult? Function(VncFfiError_ConnectionClosed value)? connectionClosed,
    TResult? Function(VncFfiError_PinStoreUnavailable value)?
    pinStoreUnavailable,
    TResult? Function(VncFfiError_SessionClosed value)? sessionClosed,
    TResult? Function(VncFfiError_InvalidArgument value)? invalidArgument,
  }) {
    return invalidArgument?.call(this);
  }

  @override
  @optionalTypeArgs
  TResult maybeMap<TResult extends Object?>({
    TResult Function(VncFfiError_Io value)? io,
    TResult Function(VncFfiError_Protocol value)? protocol,
    TResult Function(VncFfiError_AuthFailed value)? authFailed,
    TResult Function(VncFfiError_Unsupported value)? unsupported,
    TResult Function(VncFfiError_Tls value)? tls,
    TResult Function(VncFfiError_CertificateChanged value)? certificateChanged,
    TResult Function(VncFfiError_Timeout value)? timeout,
    TResult Function(VncFfiError_ConnectionClosed value)? connectionClosed,
    TResult Function(VncFfiError_PinStoreUnavailable value)?
    pinStoreUnavailable,
    TResult Function(VncFfiError_SessionClosed value)? sessionClosed,
    TResult Function(VncFfiError_InvalidArgument value)? invalidArgument,
    required TResult orElse(),
  }) {
    if (invalidArgument != null) {
      return invalidArgument(this);
    }
    return orElse();
  }
}

abstract class VncFfiError_InvalidArgument extends VncFfiError {
  const factory VncFfiError_InvalidArgument({required String message}) =
      _$VncFfiError_InvalidArgumentImpl;
  const VncFfiError_InvalidArgument._() : super._();

  String get message;

  /// Create a copy of VncFfiError
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  _$$VncFfiError_InvalidArgumentImplCopyWith<_$VncFfiError_InvalidArgumentImpl>
  get copyWith => throw _privateConstructorUsedError;
}
