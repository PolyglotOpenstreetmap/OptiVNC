// coverage:ignore-file
// GENERATED CODE - DO NOT MODIFY BY HAND
// ignore_for_file: type=lint
// ignore_for_file: unused_element, deprecated_member_use, deprecated_member_use_from_same_package, use_function_type_syntax_for_parameters, unnecessary_const, avoid_init_to_null, invalid_override_different_default_values_named, prefer_expression_function_bodies, annotate_overrides, invalid_annotation_target, unnecessary_question_mark

part of 'sftp.dart';

// **************************************************************************
// FreezedGenerator
// **************************************************************************

T _$identity<T>(T value) => value;

final _privateConstructorUsedError = UnsupportedError(
  'It seems like you constructed your class using `MyClass._()`. This constructor is only meant to be used by freezed and you are not supposed to need it nor use it.\nPlease check the documentation here for more information: https://github.com/rrousselGit/freezed#adding-getters-and-methods-to-our-models',
);

/// @nodoc
mixin _$SftpFfiError {
  @optionalTypeArgs
  TResult when<TResult extends Object?>({
    required TResult Function(String message) invalidArgument,
    required TResult Function(String presented) hostKeyUnknown,
    required TResult Function(String pinned, String presented) hostKeyChanged,
    required TResult Function() sessionClosed,
    required TResult Function(String message) operationFailed,
  }) => throw _privateConstructorUsedError;
  @optionalTypeArgs
  TResult? whenOrNull<TResult extends Object?>({
    TResult? Function(String message)? invalidArgument,
    TResult? Function(String presented)? hostKeyUnknown,
    TResult? Function(String pinned, String presented)? hostKeyChanged,
    TResult? Function()? sessionClosed,
    TResult? Function(String message)? operationFailed,
  }) => throw _privateConstructorUsedError;
  @optionalTypeArgs
  TResult maybeWhen<TResult extends Object?>({
    TResult Function(String message)? invalidArgument,
    TResult Function(String presented)? hostKeyUnknown,
    TResult Function(String pinned, String presented)? hostKeyChanged,
    TResult Function()? sessionClosed,
    TResult Function(String message)? operationFailed,
    required TResult orElse(),
  }) => throw _privateConstructorUsedError;
  @optionalTypeArgs
  TResult map<TResult extends Object?>({
    required TResult Function(SftpFfiError_InvalidArgument value)
    invalidArgument,
    required TResult Function(SftpFfiError_HostKeyUnknown value) hostKeyUnknown,
    required TResult Function(SftpFfiError_HostKeyChanged value) hostKeyChanged,
    required TResult Function(SftpFfiError_SessionClosed value) sessionClosed,
    required TResult Function(SftpFfiError_OperationFailed value)
    operationFailed,
  }) => throw _privateConstructorUsedError;
  @optionalTypeArgs
  TResult? mapOrNull<TResult extends Object?>({
    TResult? Function(SftpFfiError_InvalidArgument value)? invalidArgument,
    TResult? Function(SftpFfiError_HostKeyUnknown value)? hostKeyUnknown,
    TResult? Function(SftpFfiError_HostKeyChanged value)? hostKeyChanged,
    TResult? Function(SftpFfiError_SessionClosed value)? sessionClosed,
    TResult? Function(SftpFfiError_OperationFailed value)? operationFailed,
  }) => throw _privateConstructorUsedError;
  @optionalTypeArgs
  TResult maybeMap<TResult extends Object?>({
    TResult Function(SftpFfiError_InvalidArgument value)? invalidArgument,
    TResult Function(SftpFfiError_HostKeyUnknown value)? hostKeyUnknown,
    TResult Function(SftpFfiError_HostKeyChanged value)? hostKeyChanged,
    TResult Function(SftpFfiError_SessionClosed value)? sessionClosed,
    TResult Function(SftpFfiError_OperationFailed value)? operationFailed,
    required TResult orElse(),
  }) => throw _privateConstructorUsedError;
}

/// @nodoc
abstract class $SftpFfiErrorCopyWith<$Res> {
  factory $SftpFfiErrorCopyWith(
    SftpFfiError value,
    $Res Function(SftpFfiError) then,
  ) = _$SftpFfiErrorCopyWithImpl<$Res, SftpFfiError>;
}

/// @nodoc
class _$SftpFfiErrorCopyWithImpl<$Res, $Val extends SftpFfiError>
    implements $SftpFfiErrorCopyWith<$Res> {
  _$SftpFfiErrorCopyWithImpl(this._value, this._then);

  // ignore: unused_field
  final $Val _value;
  // ignore: unused_field
  final $Res Function($Val) _then;

  /// Create a copy of SftpFfiError
  /// with the given fields replaced by the non-null parameter values.
}

/// @nodoc
abstract class _$$SftpFfiError_InvalidArgumentImplCopyWith<$Res> {
  factory _$$SftpFfiError_InvalidArgumentImplCopyWith(
    _$SftpFfiError_InvalidArgumentImpl value,
    $Res Function(_$SftpFfiError_InvalidArgumentImpl) then,
  ) = __$$SftpFfiError_InvalidArgumentImplCopyWithImpl<$Res>;
  @useResult
  $Res call({String message});
}

/// @nodoc
class __$$SftpFfiError_InvalidArgumentImplCopyWithImpl<$Res>
    extends _$SftpFfiErrorCopyWithImpl<$Res, _$SftpFfiError_InvalidArgumentImpl>
    implements _$$SftpFfiError_InvalidArgumentImplCopyWith<$Res> {
  __$$SftpFfiError_InvalidArgumentImplCopyWithImpl(
    _$SftpFfiError_InvalidArgumentImpl _value,
    $Res Function(_$SftpFfiError_InvalidArgumentImpl) _then,
  ) : super(_value, _then);

  /// Create a copy of SftpFfiError
  /// with the given fields replaced by the non-null parameter values.
  @pragma('vm:prefer-inline')
  @override
  $Res call({Object? message = null}) {
    return _then(
      _$SftpFfiError_InvalidArgumentImpl(
        message: null == message
            ? _value.message
            : message // ignore: cast_nullable_to_non_nullable
                  as String,
      ),
    );
  }
}

/// @nodoc

class _$SftpFfiError_InvalidArgumentImpl extends SftpFfiError_InvalidArgument {
  const _$SftpFfiError_InvalidArgumentImpl({required this.message}) : super._();

  @override
  final String message;

  @override
  String toString() {
    return 'SftpFfiError.invalidArgument(message: $message)';
  }

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType &&
            other is _$SftpFfiError_InvalidArgumentImpl &&
            (identical(other.message, message) || other.message == message));
  }

  @override
  int get hashCode => Object.hash(runtimeType, message);

  /// Create a copy of SftpFfiError
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  @override
  @pragma('vm:prefer-inline')
  _$$SftpFfiError_InvalidArgumentImplCopyWith<
    _$SftpFfiError_InvalidArgumentImpl
  >
  get copyWith =>
      __$$SftpFfiError_InvalidArgumentImplCopyWithImpl<
        _$SftpFfiError_InvalidArgumentImpl
      >(this, _$identity);

  @override
  @optionalTypeArgs
  TResult when<TResult extends Object?>({
    required TResult Function(String message) invalidArgument,
    required TResult Function(String presented) hostKeyUnknown,
    required TResult Function(String pinned, String presented) hostKeyChanged,
    required TResult Function() sessionClosed,
    required TResult Function(String message) operationFailed,
  }) {
    return invalidArgument(message);
  }

  @override
  @optionalTypeArgs
  TResult? whenOrNull<TResult extends Object?>({
    TResult? Function(String message)? invalidArgument,
    TResult? Function(String presented)? hostKeyUnknown,
    TResult? Function(String pinned, String presented)? hostKeyChanged,
    TResult? Function()? sessionClosed,
    TResult? Function(String message)? operationFailed,
  }) {
    return invalidArgument?.call(message);
  }

  @override
  @optionalTypeArgs
  TResult maybeWhen<TResult extends Object?>({
    TResult Function(String message)? invalidArgument,
    TResult Function(String presented)? hostKeyUnknown,
    TResult Function(String pinned, String presented)? hostKeyChanged,
    TResult Function()? sessionClosed,
    TResult Function(String message)? operationFailed,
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
    required TResult Function(SftpFfiError_InvalidArgument value)
    invalidArgument,
    required TResult Function(SftpFfiError_HostKeyUnknown value) hostKeyUnknown,
    required TResult Function(SftpFfiError_HostKeyChanged value) hostKeyChanged,
    required TResult Function(SftpFfiError_SessionClosed value) sessionClosed,
    required TResult Function(SftpFfiError_OperationFailed value)
    operationFailed,
  }) {
    return invalidArgument(this);
  }

  @override
  @optionalTypeArgs
  TResult? mapOrNull<TResult extends Object?>({
    TResult? Function(SftpFfiError_InvalidArgument value)? invalidArgument,
    TResult? Function(SftpFfiError_HostKeyUnknown value)? hostKeyUnknown,
    TResult? Function(SftpFfiError_HostKeyChanged value)? hostKeyChanged,
    TResult? Function(SftpFfiError_SessionClosed value)? sessionClosed,
    TResult? Function(SftpFfiError_OperationFailed value)? operationFailed,
  }) {
    return invalidArgument?.call(this);
  }

  @override
  @optionalTypeArgs
  TResult maybeMap<TResult extends Object?>({
    TResult Function(SftpFfiError_InvalidArgument value)? invalidArgument,
    TResult Function(SftpFfiError_HostKeyUnknown value)? hostKeyUnknown,
    TResult Function(SftpFfiError_HostKeyChanged value)? hostKeyChanged,
    TResult Function(SftpFfiError_SessionClosed value)? sessionClosed,
    TResult Function(SftpFfiError_OperationFailed value)? operationFailed,
    required TResult orElse(),
  }) {
    if (invalidArgument != null) {
      return invalidArgument(this);
    }
    return orElse();
  }
}

abstract class SftpFfiError_InvalidArgument extends SftpFfiError {
  const factory SftpFfiError_InvalidArgument({required String message}) =
      _$SftpFfiError_InvalidArgumentImpl;
  const SftpFfiError_InvalidArgument._() : super._();

  String get message;

  /// Create a copy of SftpFfiError
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  _$$SftpFfiError_InvalidArgumentImplCopyWith<
    _$SftpFfiError_InvalidArgumentImpl
  >
  get copyWith => throw _privateConstructorUsedError;
}

/// @nodoc
abstract class _$$SftpFfiError_HostKeyUnknownImplCopyWith<$Res> {
  factory _$$SftpFfiError_HostKeyUnknownImplCopyWith(
    _$SftpFfiError_HostKeyUnknownImpl value,
    $Res Function(_$SftpFfiError_HostKeyUnknownImpl) then,
  ) = __$$SftpFfiError_HostKeyUnknownImplCopyWithImpl<$Res>;
  @useResult
  $Res call({String presented});
}

/// @nodoc
class __$$SftpFfiError_HostKeyUnknownImplCopyWithImpl<$Res>
    extends _$SftpFfiErrorCopyWithImpl<$Res, _$SftpFfiError_HostKeyUnknownImpl>
    implements _$$SftpFfiError_HostKeyUnknownImplCopyWith<$Res> {
  __$$SftpFfiError_HostKeyUnknownImplCopyWithImpl(
    _$SftpFfiError_HostKeyUnknownImpl _value,
    $Res Function(_$SftpFfiError_HostKeyUnknownImpl) _then,
  ) : super(_value, _then);

  /// Create a copy of SftpFfiError
  /// with the given fields replaced by the non-null parameter values.
  @pragma('vm:prefer-inline')
  @override
  $Res call({Object? presented = null}) {
    return _then(
      _$SftpFfiError_HostKeyUnknownImpl(
        presented: null == presented
            ? _value.presented
            : presented // ignore: cast_nullable_to_non_nullable
                  as String,
      ),
    );
  }
}

/// @nodoc

class _$SftpFfiError_HostKeyUnknownImpl extends SftpFfiError_HostKeyUnknown {
  const _$SftpFfiError_HostKeyUnknownImpl({required this.presented})
    : super._();

  @override
  final String presented;

  @override
  String toString() {
    return 'SftpFfiError.hostKeyUnknown(presented: $presented)';
  }

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType &&
            other is _$SftpFfiError_HostKeyUnknownImpl &&
            (identical(other.presented, presented) ||
                other.presented == presented));
  }

  @override
  int get hashCode => Object.hash(runtimeType, presented);

  /// Create a copy of SftpFfiError
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  @override
  @pragma('vm:prefer-inline')
  _$$SftpFfiError_HostKeyUnknownImplCopyWith<_$SftpFfiError_HostKeyUnknownImpl>
  get copyWith =>
      __$$SftpFfiError_HostKeyUnknownImplCopyWithImpl<
        _$SftpFfiError_HostKeyUnknownImpl
      >(this, _$identity);

  @override
  @optionalTypeArgs
  TResult when<TResult extends Object?>({
    required TResult Function(String message) invalidArgument,
    required TResult Function(String presented) hostKeyUnknown,
    required TResult Function(String pinned, String presented) hostKeyChanged,
    required TResult Function() sessionClosed,
    required TResult Function(String message) operationFailed,
  }) {
    return hostKeyUnknown(presented);
  }

  @override
  @optionalTypeArgs
  TResult? whenOrNull<TResult extends Object?>({
    TResult? Function(String message)? invalidArgument,
    TResult? Function(String presented)? hostKeyUnknown,
    TResult? Function(String pinned, String presented)? hostKeyChanged,
    TResult? Function()? sessionClosed,
    TResult? Function(String message)? operationFailed,
  }) {
    return hostKeyUnknown?.call(presented);
  }

  @override
  @optionalTypeArgs
  TResult maybeWhen<TResult extends Object?>({
    TResult Function(String message)? invalidArgument,
    TResult Function(String presented)? hostKeyUnknown,
    TResult Function(String pinned, String presented)? hostKeyChanged,
    TResult Function()? sessionClosed,
    TResult Function(String message)? operationFailed,
    required TResult orElse(),
  }) {
    if (hostKeyUnknown != null) {
      return hostKeyUnknown(presented);
    }
    return orElse();
  }

  @override
  @optionalTypeArgs
  TResult map<TResult extends Object?>({
    required TResult Function(SftpFfiError_InvalidArgument value)
    invalidArgument,
    required TResult Function(SftpFfiError_HostKeyUnknown value) hostKeyUnknown,
    required TResult Function(SftpFfiError_HostKeyChanged value) hostKeyChanged,
    required TResult Function(SftpFfiError_SessionClosed value) sessionClosed,
    required TResult Function(SftpFfiError_OperationFailed value)
    operationFailed,
  }) {
    return hostKeyUnknown(this);
  }

  @override
  @optionalTypeArgs
  TResult? mapOrNull<TResult extends Object?>({
    TResult? Function(SftpFfiError_InvalidArgument value)? invalidArgument,
    TResult? Function(SftpFfiError_HostKeyUnknown value)? hostKeyUnknown,
    TResult? Function(SftpFfiError_HostKeyChanged value)? hostKeyChanged,
    TResult? Function(SftpFfiError_SessionClosed value)? sessionClosed,
    TResult? Function(SftpFfiError_OperationFailed value)? operationFailed,
  }) {
    return hostKeyUnknown?.call(this);
  }

  @override
  @optionalTypeArgs
  TResult maybeMap<TResult extends Object?>({
    TResult Function(SftpFfiError_InvalidArgument value)? invalidArgument,
    TResult Function(SftpFfiError_HostKeyUnknown value)? hostKeyUnknown,
    TResult Function(SftpFfiError_HostKeyChanged value)? hostKeyChanged,
    TResult Function(SftpFfiError_SessionClosed value)? sessionClosed,
    TResult Function(SftpFfiError_OperationFailed value)? operationFailed,
    required TResult orElse(),
  }) {
    if (hostKeyUnknown != null) {
      return hostKeyUnknown(this);
    }
    return orElse();
  }
}

abstract class SftpFfiError_HostKeyUnknown extends SftpFfiError {
  const factory SftpFfiError_HostKeyUnknown({required String presented}) =
      _$SftpFfiError_HostKeyUnknownImpl;
  const SftpFfiError_HostKeyUnknown._() : super._();

  String get presented;

  /// Create a copy of SftpFfiError
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  _$$SftpFfiError_HostKeyUnknownImplCopyWith<_$SftpFfiError_HostKeyUnknownImpl>
  get copyWith => throw _privateConstructorUsedError;
}

/// @nodoc
abstract class _$$SftpFfiError_HostKeyChangedImplCopyWith<$Res> {
  factory _$$SftpFfiError_HostKeyChangedImplCopyWith(
    _$SftpFfiError_HostKeyChangedImpl value,
    $Res Function(_$SftpFfiError_HostKeyChangedImpl) then,
  ) = __$$SftpFfiError_HostKeyChangedImplCopyWithImpl<$Res>;
  @useResult
  $Res call({String pinned, String presented});
}

/// @nodoc
class __$$SftpFfiError_HostKeyChangedImplCopyWithImpl<$Res>
    extends _$SftpFfiErrorCopyWithImpl<$Res, _$SftpFfiError_HostKeyChangedImpl>
    implements _$$SftpFfiError_HostKeyChangedImplCopyWith<$Res> {
  __$$SftpFfiError_HostKeyChangedImplCopyWithImpl(
    _$SftpFfiError_HostKeyChangedImpl _value,
    $Res Function(_$SftpFfiError_HostKeyChangedImpl) _then,
  ) : super(_value, _then);

  /// Create a copy of SftpFfiError
  /// with the given fields replaced by the non-null parameter values.
  @pragma('vm:prefer-inline')
  @override
  $Res call({Object? pinned = null, Object? presented = null}) {
    return _then(
      _$SftpFfiError_HostKeyChangedImpl(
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

class _$SftpFfiError_HostKeyChangedImpl extends SftpFfiError_HostKeyChanged {
  const _$SftpFfiError_HostKeyChangedImpl({
    required this.pinned,
    required this.presented,
  }) : super._();

  @override
  final String pinned;
  @override
  final String presented;

  @override
  String toString() {
    return 'SftpFfiError.hostKeyChanged(pinned: $pinned, presented: $presented)';
  }

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType &&
            other is _$SftpFfiError_HostKeyChangedImpl &&
            (identical(other.pinned, pinned) || other.pinned == pinned) &&
            (identical(other.presented, presented) ||
                other.presented == presented));
  }

  @override
  int get hashCode => Object.hash(runtimeType, pinned, presented);

  /// Create a copy of SftpFfiError
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  @override
  @pragma('vm:prefer-inline')
  _$$SftpFfiError_HostKeyChangedImplCopyWith<_$SftpFfiError_HostKeyChangedImpl>
  get copyWith =>
      __$$SftpFfiError_HostKeyChangedImplCopyWithImpl<
        _$SftpFfiError_HostKeyChangedImpl
      >(this, _$identity);

  @override
  @optionalTypeArgs
  TResult when<TResult extends Object?>({
    required TResult Function(String message) invalidArgument,
    required TResult Function(String presented) hostKeyUnknown,
    required TResult Function(String pinned, String presented) hostKeyChanged,
    required TResult Function() sessionClosed,
    required TResult Function(String message) operationFailed,
  }) {
    return hostKeyChanged(pinned, presented);
  }

  @override
  @optionalTypeArgs
  TResult? whenOrNull<TResult extends Object?>({
    TResult? Function(String message)? invalidArgument,
    TResult? Function(String presented)? hostKeyUnknown,
    TResult? Function(String pinned, String presented)? hostKeyChanged,
    TResult? Function()? sessionClosed,
    TResult? Function(String message)? operationFailed,
  }) {
    return hostKeyChanged?.call(pinned, presented);
  }

  @override
  @optionalTypeArgs
  TResult maybeWhen<TResult extends Object?>({
    TResult Function(String message)? invalidArgument,
    TResult Function(String presented)? hostKeyUnknown,
    TResult Function(String pinned, String presented)? hostKeyChanged,
    TResult Function()? sessionClosed,
    TResult Function(String message)? operationFailed,
    required TResult orElse(),
  }) {
    if (hostKeyChanged != null) {
      return hostKeyChanged(pinned, presented);
    }
    return orElse();
  }

  @override
  @optionalTypeArgs
  TResult map<TResult extends Object?>({
    required TResult Function(SftpFfiError_InvalidArgument value)
    invalidArgument,
    required TResult Function(SftpFfiError_HostKeyUnknown value) hostKeyUnknown,
    required TResult Function(SftpFfiError_HostKeyChanged value) hostKeyChanged,
    required TResult Function(SftpFfiError_SessionClosed value) sessionClosed,
    required TResult Function(SftpFfiError_OperationFailed value)
    operationFailed,
  }) {
    return hostKeyChanged(this);
  }

  @override
  @optionalTypeArgs
  TResult? mapOrNull<TResult extends Object?>({
    TResult? Function(SftpFfiError_InvalidArgument value)? invalidArgument,
    TResult? Function(SftpFfiError_HostKeyUnknown value)? hostKeyUnknown,
    TResult? Function(SftpFfiError_HostKeyChanged value)? hostKeyChanged,
    TResult? Function(SftpFfiError_SessionClosed value)? sessionClosed,
    TResult? Function(SftpFfiError_OperationFailed value)? operationFailed,
  }) {
    return hostKeyChanged?.call(this);
  }

  @override
  @optionalTypeArgs
  TResult maybeMap<TResult extends Object?>({
    TResult Function(SftpFfiError_InvalidArgument value)? invalidArgument,
    TResult Function(SftpFfiError_HostKeyUnknown value)? hostKeyUnknown,
    TResult Function(SftpFfiError_HostKeyChanged value)? hostKeyChanged,
    TResult Function(SftpFfiError_SessionClosed value)? sessionClosed,
    TResult Function(SftpFfiError_OperationFailed value)? operationFailed,
    required TResult orElse(),
  }) {
    if (hostKeyChanged != null) {
      return hostKeyChanged(this);
    }
    return orElse();
  }
}

abstract class SftpFfiError_HostKeyChanged extends SftpFfiError {
  const factory SftpFfiError_HostKeyChanged({
    required String pinned,
    required String presented,
  }) = _$SftpFfiError_HostKeyChangedImpl;
  const SftpFfiError_HostKeyChanged._() : super._();

  String get pinned;
  String get presented;

  /// Create a copy of SftpFfiError
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  _$$SftpFfiError_HostKeyChangedImplCopyWith<_$SftpFfiError_HostKeyChangedImpl>
  get copyWith => throw _privateConstructorUsedError;
}

/// @nodoc
abstract class _$$SftpFfiError_SessionClosedImplCopyWith<$Res> {
  factory _$$SftpFfiError_SessionClosedImplCopyWith(
    _$SftpFfiError_SessionClosedImpl value,
    $Res Function(_$SftpFfiError_SessionClosedImpl) then,
  ) = __$$SftpFfiError_SessionClosedImplCopyWithImpl<$Res>;
}

/// @nodoc
class __$$SftpFfiError_SessionClosedImplCopyWithImpl<$Res>
    extends _$SftpFfiErrorCopyWithImpl<$Res, _$SftpFfiError_SessionClosedImpl>
    implements _$$SftpFfiError_SessionClosedImplCopyWith<$Res> {
  __$$SftpFfiError_SessionClosedImplCopyWithImpl(
    _$SftpFfiError_SessionClosedImpl _value,
    $Res Function(_$SftpFfiError_SessionClosedImpl) _then,
  ) : super(_value, _then);

  /// Create a copy of SftpFfiError
  /// with the given fields replaced by the non-null parameter values.
}

/// @nodoc

class _$SftpFfiError_SessionClosedImpl extends SftpFfiError_SessionClosed {
  const _$SftpFfiError_SessionClosedImpl() : super._();

  @override
  String toString() {
    return 'SftpFfiError.sessionClosed()';
  }

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType &&
            other is _$SftpFfiError_SessionClosedImpl);
  }

  @override
  int get hashCode => runtimeType.hashCode;

  @override
  @optionalTypeArgs
  TResult when<TResult extends Object?>({
    required TResult Function(String message) invalidArgument,
    required TResult Function(String presented) hostKeyUnknown,
    required TResult Function(String pinned, String presented) hostKeyChanged,
    required TResult Function() sessionClosed,
    required TResult Function(String message) operationFailed,
  }) {
    return sessionClosed();
  }

  @override
  @optionalTypeArgs
  TResult? whenOrNull<TResult extends Object?>({
    TResult? Function(String message)? invalidArgument,
    TResult? Function(String presented)? hostKeyUnknown,
    TResult? Function(String pinned, String presented)? hostKeyChanged,
    TResult? Function()? sessionClosed,
    TResult? Function(String message)? operationFailed,
  }) {
    return sessionClosed?.call();
  }

  @override
  @optionalTypeArgs
  TResult maybeWhen<TResult extends Object?>({
    TResult Function(String message)? invalidArgument,
    TResult Function(String presented)? hostKeyUnknown,
    TResult Function(String pinned, String presented)? hostKeyChanged,
    TResult Function()? sessionClosed,
    TResult Function(String message)? operationFailed,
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
    required TResult Function(SftpFfiError_InvalidArgument value)
    invalidArgument,
    required TResult Function(SftpFfiError_HostKeyUnknown value) hostKeyUnknown,
    required TResult Function(SftpFfiError_HostKeyChanged value) hostKeyChanged,
    required TResult Function(SftpFfiError_SessionClosed value) sessionClosed,
    required TResult Function(SftpFfiError_OperationFailed value)
    operationFailed,
  }) {
    return sessionClosed(this);
  }

  @override
  @optionalTypeArgs
  TResult? mapOrNull<TResult extends Object?>({
    TResult? Function(SftpFfiError_InvalidArgument value)? invalidArgument,
    TResult? Function(SftpFfiError_HostKeyUnknown value)? hostKeyUnknown,
    TResult? Function(SftpFfiError_HostKeyChanged value)? hostKeyChanged,
    TResult? Function(SftpFfiError_SessionClosed value)? sessionClosed,
    TResult? Function(SftpFfiError_OperationFailed value)? operationFailed,
  }) {
    return sessionClosed?.call(this);
  }

  @override
  @optionalTypeArgs
  TResult maybeMap<TResult extends Object?>({
    TResult Function(SftpFfiError_InvalidArgument value)? invalidArgument,
    TResult Function(SftpFfiError_HostKeyUnknown value)? hostKeyUnknown,
    TResult Function(SftpFfiError_HostKeyChanged value)? hostKeyChanged,
    TResult Function(SftpFfiError_SessionClosed value)? sessionClosed,
    TResult Function(SftpFfiError_OperationFailed value)? operationFailed,
    required TResult orElse(),
  }) {
    if (sessionClosed != null) {
      return sessionClosed(this);
    }
    return orElse();
  }
}

abstract class SftpFfiError_SessionClosed extends SftpFfiError {
  const factory SftpFfiError_SessionClosed() = _$SftpFfiError_SessionClosedImpl;
  const SftpFfiError_SessionClosed._() : super._();
}

/// @nodoc
abstract class _$$SftpFfiError_OperationFailedImplCopyWith<$Res> {
  factory _$$SftpFfiError_OperationFailedImplCopyWith(
    _$SftpFfiError_OperationFailedImpl value,
    $Res Function(_$SftpFfiError_OperationFailedImpl) then,
  ) = __$$SftpFfiError_OperationFailedImplCopyWithImpl<$Res>;
  @useResult
  $Res call({String message});
}

/// @nodoc
class __$$SftpFfiError_OperationFailedImplCopyWithImpl<$Res>
    extends _$SftpFfiErrorCopyWithImpl<$Res, _$SftpFfiError_OperationFailedImpl>
    implements _$$SftpFfiError_OperationFailedImplCopyWith<$Res> {
  __$$SftpFfiError_OperationFailedImplCopyWithImpl(
    _$SftpFfiError_OperationFailedImpl _value,
    $Res Function(_$SftpFfiError_OperationFailedImpl) _then,
  ) : super(_value, _then);

  /// Create a copy of SftpFfiError
  /// with the given fields replaced by the non-null parameter values.
  @pragma('vm:prefer-inline')
  @override
  $Res call({Object? message = null}) {
    return _then(
      _$SftpFfiError_OperationFailedImpl(
        message: null == message
            ? _value.message
            : message // ignore: cast_nullable_to_non_nullable
                  as String,
      ),
    );
  }
}

/// @nodoc

class _$SftpFfiError_OperationFailedImpl extends SftpFfiError_OperationFailed {
  const _$SftpFfiError_OperationFailedImpl({required this.message}) : super._();

  @override
  final String message;

  @override
  String toString() {
    return 'SftpFfiError.operationFailed(message: $message)';
  }

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType &&
            other is _$SftpFfiError_OperationFailedImpl &&
            (identical(other.message, message) || other.message == message));
  }

  @override
  int get hashCode => Object.hash(runtimeType, message);

  /// Create a copy of SftpFfiError
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  @override
  @pragma('vm:prefer-inline')
  _$$SftpFfiError_OperationFailedImplCopyWith<
    _$SftpFfiError_OperationFailedImpl
  >
  get copyWith =>
      __$$SftpFfiError_OperationFailedImplCopyWithImpl<
        _$SftpFfiError_OperationFailedImpl
      >(this, _$identity);

  @override
  @optionalTypeArgs
  TResult when<TResult extends Object?>({
    required TResult Function(String message) invalidArgument,
    required TResult Function(String presented) hostKeyUnknown,
    required TResult Function(String pinned, String presented) hostKeyChanged,
    required TResult Function() sessionClosed,
    required TResult Function(String message) operationFailed,
  }) {
    return operationFailed(message);
  }

  @override
  @optionalTypeArgs
  TResult? whenOrNull<TResult extends Object?>({
    TResult? Function(String message)? invalidArgument,
    TResult? Function(String presented)? hostKeyUnknown,
    TResult? Function(String pinned, String presented)? hostKeyChanged,
    TResult? Function()? sessionClosed,
    TResult? Function(String message)? operationFailed,
  }) {
    return operationFailed?.call(message);
  }

  @override
  @optionalTypeArgs
  TResult maybeWhen<TResult extends Object?>({
    TResult Function(String message)? invalidArgument,
    TResult Function(String presented)? hostKeyUnknown,
    TResult Function(String pinned, String presented)? hostKeyChanged,
    TResult Function()? sessionClosed,
    TResult Function(String message)? operationFailed,
    required TResult orElse(),
  }) {
    if (operationFailed != null) {
      return operationFailed(message);
    }
    return orElse();
  }

  @override
  @optionalTypeArgs
  TResult map<TResult extends Object?>({
    required TResult Function(SftpFfiError_InvalidArgument value)
    invalidArgument,
    required TResult Function(SftpFfiError_HostKeyUnknown value) hostKeyUnknown,
    required TResult Function(SftpFfiError_HostKeyChanged value) hostKeyChanged,
    required TResult Function(SftpFfiError_SessionClosed value) sessionClosed,
    required TResult Function(SftpFfiError_OperationFailed value)
    operationFailed,
  }) {
    return operationFailed(this);
  }

  @override
  @optionalTypeArgs
  TResult? mapOrNull<TResult extends Object?>({
    TResult? Function(SftpFfiError_InvalidArgument value)? invalidArgument,
    TResult? Function(SftpFfiError_HostKeyUnknown value)? hostKeyUnknown,
    TResult? Function(SftpFfiError_HostKeyChanged value)? hostKeyChanged,
    TResult? Function(SftpFfiError_SessionClosed value)? sessionClosed,
    TResult? Function(SftpFfiError_OperationFailed value)? operationFailed,
  }) {
    return operationFailed?.call(this);
  }

  @override
  @optionalTypeArgs
  TResult maybeMap<TResult extends Object?>({
    TResult Function(SftpFfiError_InvalidArgument value)? invalidArgument,
    TResult Function(SftpFfiError_HostKeyUnknown value)? hostKeyUnknown,
    TResult Function(SftpFfiError_HostKeyChanged value)? hostKeyChanged,
    TResult Function(SftpFfiError_SessionClosed value)? sessionClosed,
    TResult Function(SftpFfiError_OperationFailed value)? operationFailed,
    required TResult orElse(),
  }) {
    if (operationFailed != null) {
      return operationFailed(this);
    }
    return orElse();
  }
}

abstract class SftpFfiError_OperationFailed extends SftpFfiError {
  const factory SftpFfiError_OperationFailed({required String message}) =
      _$SftpFfiError_OperationFailedImpl;
  const SftpFfiError_OperationFailed._() : super._();

  String get message;

  /// Create a copy of SftpFfiError
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  _$$SftpFfiError_OperationFailedImplCopyWith<
    _$SftpFfiError_OperationFailedImpl
  >
  get copyWith => throw _privateConstructorUsedError;
}

/// @nodoc
mixin _$SshKeyFfiError {
  @optionalTypeArgs
  TResult when<TResult extends Object?>({
    required TResult Function() passphraseNeeded,
    required TResult Function() wrongPassphrase,
    required TResult Function(String message) unusable,
  }) => throw _privateConstructorUsedError;
  @optionalTypeArgs
  TResult? whenOrNull<TResult extends Object?>({
    TResult? Function()? passphraseNeeded,
    TResult? Function()? wrongPassphrase,
    TResult? Function(String message)? unusable,
  }) => throw _privateConstructorUsedError;
  @optionalTypeArgs
  TResult maybeWhen<TResult extends Object?>({
    TResult Function()? passphraseNeeded,
    TResult Function()? wrongPassphrase,
    TResult Function(String message)? unusable,
    required TResult orElse(),
  }) => throw _privateConstructorUsedError;
  @optionalTypeArgs
  TResult map<TResult extends Object?>({
    required TResult Function(SshKeyFfiError_PassphraseNeeded value)
    passphraseNeeded,
    required TResult Function(SshKeyFfiError_WrongPassphrase value)
    wrongPassphrase,
    required TResult Function(SshKeyFfiError_Unusable value) unusable,
  }) => throw _privateConstructorUsedError;
  @optionalTypeArgs
  TResult? mapOrNull<TResult extends Object?>({
    TResult? Function(SshKeyFfiError_PassphraseNeeded value)? passphraseNeeded,
    TResult? Function(SshKeyFfiError_WrongPassphrase value)? wrongPassphrase,
    TResult? Function(SshKeyFfiError_Unusable value)? unusable,
  }) => throw _privateConstructorUsedError;
  @optionalTypeArgs
  TResult maybeMap<TResult extends Object?>({
    TResult Function(SshKeyFfiError_PassphraseNeeded value)? passphraseNeeded,
    TResult Function(SshKeyFfiError_WrongPassphrase value)? wrongPassphrase,
    TResult Function(SshKeyFfiError_Unusable value)? unusable,
    required TResult orElse(),
  }) => throw _privateConstructorUsedError;
}

/// @nodoc
abstract class $SshKeyFfiErrorCopyWith<$Res> {
  factory $SshKeyFfiErrorCopyWith(
    SshKeyFfiError value,
    $Res Function(SshKeyFfiError) then,
  ) = _$SshKeyFfiErrorCopyWithImpl<$Res, SshKeyFfiError>;
}

/// @nodoc
class _$SshKeyFfiErrorCopyWithImpl<$Res, $Val extends SshKeyFfiError>
    implements $SshKeyFfiErrorCopyWith<$Res> {
  _$SshKeyFfiErrorCopyWithImpl(this._value, this._then);

  // ignore: unused_field
  final $Val _value;
  // ignore: unused_field
  final $Res Function($Val) _then;

  /// Create a copy of SshKeyFfiError
  /// with the given fields replaced by the non-null parameter values.
}

/// @nodoc
abstract class _$$SshKeyFfiError_PassphraseNeededImplCopyWith<$Res> {
  factory _$$SshKeyFfiError_PassphraseNeededImplCopyWith(
    _$SshKeyFfiError_PassphraseNeededImpl value,
    $Res Function(_$SshKeyFfiError_PassphraseNeededImpl) then,
  ) = __$$SshKeyFfiError_PassphraseNeededImplCopyWithImpl<$Res>;
}

/// @nodoc
class __$$SshKeyFfiError_PassphraseNeededImplCopyWithImpl<$Res>
    extends
        _$SshKeyFfiErrorCopyWithImpl<
          $Res,
          _$SshKeyFfiError_PassphraseNeededImpl
        >
    implements _$$SshKeyFfiError_PassphraseNeededImplCopyWith<$Res> {
  __$$SshKeyFfiError_PassphraseNeededImplCopyWithImpl(
    _$SshKeyFfiError_PassphraseNeededImpl _value,
    $Res Function(_$SshKeyFfiError_PassphraseNeededImpl) _then,
  ) : super(_value, _then);

  /// Create a copy of SshKeyFfiError
  /// with the given fields replaced by the non-null parameter values.
}

/// @nodoc

class _$SshKeyFfiError_PassphraseNeededImpl
    extends SshKeyFfiError_PassphraseNeeded {
  const _$SshKeyFfiError_PassphraseNeededImpl() : super._();

  @override
  String toString() {
    return 'SshKeyFfiError.passphraseNeeded()';
  }

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType &&
            other is _$SshKeyFfiError_PassphraseNeededImpl);
  }

  @override
  int get hashCode => runtimeType.hashCode;

  @override
  @optionalTypeArgs
  TResult when<TResult extends Object?>({
    required TResult Function() passphraseNeeded,
    required TResult Function() wrongPassphrase,
    required TResult Function(String message) unusable,
  }) {
    return passphraseNeeded();
  }

  @override
  @optionalTypeArgs
  TResult? whenOrNull<TResult extends Object?>({
    TResult? Function()? passphraseNeeded,
    TResult? Function()? wrongPassphrase,
    TResult? Function(String message)? unusable,
  }) {
    return passphraseNeeded?.call();
  }

  @override
  @optionalTypeArgs
  TResult maybeWhen<TResult extends Object?>({
    TResult Function()? passphraseNeeded,
    TResult Function()? wrongPassphrase,
    TResult Function(String message)? unusable,
    required TResult orElse(),
  }) {
    if (passphraseNeeded != null) {
      return passphraseNeeded();
    }
    return orElse();
  }

  @override
  @optionalTypeArgs
  TResult map<TResult extends Object?>({
    required TResult Function(SshKeyFfiError_PassphraseNeeded value)
    passphraseNeeded,
    required TResult Function(SshKeyFfiError_WrongPassphrase value)
    wrongPassphrase,
    required TResult Function(SshKeyFfiError_Unusable value) unusable,
  }) {
    return passphraseNeeded(this);
  }

  @override
  @optionalTypeArgs
  TResult? mapOrNull<TResult extends Object?>({
    TResult? Function(SshKeyFfiError_PassphraseNeeded value)? passphraseNeeded,
    TResult? Function(SshKeyFfiError_WrongPassphrase value)? wrongPassphrase,
    TResult? Function(SshKeyFfiError_Unusable value)? unusable,
  }) {
    return passphraseNeeded?.call(this);
  }

  @override
  @optionalTypeArgs
  TResult maybeMap<TResult extends Object?>({
    TResult Function(SshKeyFfiError_PassphraseNeeded value)? passphraseNeeded,
    TResult Function(SshKeyFfiError_WrongPassphrase value)? wrongPassphrase,
    TResult Function(SshKeyFfiError_Unusable value)? unusable,
    required TResult orElse(),
  }) {
    if (passphraseNeeded != null) {
      return passphraseNeeded(this);
    }
    return orElse();
  }
}

abstract class SshKeyFfiError_PassphraseNeeded extends SshKeyFfiError {
  const factory SshKeyFfiError_PassphraseNeeded() =
      _$SshKeyFfiError_PassphraseNeededImpl;
  const SshKeyFfiError_PassphraseNeeded._() : super._();
}

/// @nodoc
abstract class _$$SshKeyFfiError_WrongPassphraseImplCopyWith<$Res> {
  factory _$$SshKeyFfiError_WrongPassphraseImplCopyWith(
    _$SshKeyFfiError_WrongPassphraseImpl value,
    $Res Function(_$SshKeyFfiError_WrongPassphraseImpl) then,
  ) = __$$SshKeyFfiError_WrongPassphraseImplCopyWithImpl<$Res>;
}

/// @nodoc
class __$$SshKeyFfiError_WrongPassphraseImplCopyWithImpl<$Res>
    extends
        _$SshKeyFfiErrorCopyWithImpl<$Res, _$SshKeyFfiError_WrongPassphraseImpl>
    implements _$$SshKeyFfiError_WrongPassphraseImplCopyWith<$Res> {
  __$$SshKeyFfiError_WrongPassphraseImplCopyWithImpl(
    _$SshKeyFfiError_WrongPassphraseImpl _value,
    $Res Function(_$SshKeyFfiError_WrongPassphraseImpl) _then,
  ) : super(_value, _then);

  /// Create a copy of SshKeyFfiError
  /// with the given fields replaced by the non-null parameter values.
}

/// @nodoc

class _$SshKeyFfiError_WrongPassphraseImpl
    extends SshKeyFfiError_WrongPassphrase {
  const _$SshKeyFfiError_WrongPassphraseImpl() : super._();

  @override
  String toString() {
    return 'SshKeyFfiError.wrongPassphrase()';
  }

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType &&
            other is _$SshKeyFfiError_WrongPassphraseImpl);
  }

  @override
  int get hashCode => runtimeType.hashCode;

  @override
  @optionalTypeArgs
  TResult when<TResult extends Object?>({
    required TResult Function() passphraseNeeded,
    required TResult Function() wrongPassphrase,
    required TResult Function(String message) unusable,
  }) {
    return wrongPassphrase();
  }

  @override
  @optionalTypeArgs
  TResult? whenOrNull<TResult extends Object?>({
    TResult? Function()? passphraseNeeded,
    TResult? Function()? wrongPassphrase,
    TResult? Function(String message)? unusable,
  }) {
    return wrongPassphrase?.call();
  }

  @override
  @optionalTypeArgs
  TResult maybeWhen<TResult extends Object?>({
    TResult Function()? passphraseNeeded,
    TResult Function()? wrongPassphrase,
    TResult Function(String message)? unusable,
    required TResult orElse(),
  }) {
    if (wrongPassphrase != null) {
      return wrongPassphrase();
    }
    return orElse();
  }

  @override
  @optionalTypeArgs
  TResult map<TResult extends Object?>({
    required TResult Function(SshKeyFfiError_PassphraseNeeded value)
    passphraseNeeded,
    required TResult Function(SshKeyFfiError_WrongPassphrase value)
    wrongPassphrase,
    required TResult Function(SshKeyFfiError_Unusable value) unusable,
  }) {
    return wrongPassphrase(this);
  }

  @override
  @optionalTypeArgs
  TResult? mapOrNull<TResult extends Object?>({
    TResult? Function(SshKeyFfiError_PassphraseNeeded value)? passphraseNeeded,
    TResult? Function(SshKeyFfiError_WrongPassphrase value)? wrongPassphrase,
    TResult? Function(SshKeyFfiError_Unusable value)? unusable,
  }) {
    return wrongPassphrase?.call(this);
  }

  @override
  @optionalTypeArgs
  TResult maybeMap<TResult extends Object?>({
    TResult Function(SshKeyFfiError_PassphraseNeeded value)? passphraseNeeded,
    TResult Function(SshKeyFfiError_WrongPassphrase value)? wrongPassphrase,
    TResult Function(SshKeyFfiError_Unusable value)? unusable,
    required TResult orElse(),
  }) {
    if (wrongPassphrase != null) {
      return wrongPassphrase(this);
    }
    return orElse();
  }
}

abstract class SshKeyFfiError_WrongPassphrase extends SshKeyFfiError {
  const factory SshKeyFfiError_WrongPassphrase() =
      _$SshKeyFfiError_WrongPassphraseImpl;
  const SshKeyFfiError_WrongPassphrase._() : super._();
}

/// @nodoc
abstract class _$$SshKeyFfiError_UnusableImplCopyWith<$Res> {
  factory _$$SshKeyFfiError_UnusableImplCopyWith(
    _$SshKeyFfiError_UnusableImpl value,
    $Res Function(_$SshKeyFfiError_UnusableImpl) then,
  ) = __$$SshKeyFfiError_UnusableImplCopyWithImpl<$Res>;
  @useResult
  $Res call({String message});
}

/// @nodoc
class __$$SshKeyFfiError_UnusableImplCopyWithImpl<$Res>
    extends _$SshKeyFfiErrorCopyWithImpl<$Res, _$SshKeyFfiError_UnusableImpl>
    implements _$$SshKeyFfiError_UnusableImplCopyWith<$Res> {
  __$$SshKeyFfiError_UnusableImplCopyWithImpl(
    _$SshKeyFfiError_UnusableImpl _value,
    $Res Function(_$SshKeyFfiError_UnusableImpl) _then,
  ) : super(_value, _then);

  /// Create a copy of SshKeyFfiError
  /// with the given fields replaced by the non-null parameter values.
  @pragma('vm:prefer-inline')
  @override
  $Res call({Object? message = null}) {
    return _then(
      _$SshKeyFfiError_UnusableImpl(
        message: null == message
            ? _value.message
            : message // ignore: cast_nullable_to_non_nullable
                  as String,
      ),
    );
  }
}

/// @nodoc

class _$SshKeyFfiError_UnusableImpl extends SshKeyFfiError_Unusable {
  const _$SshKeyFfiError_UnusableImpl({required this.message}) : super._();

  @override
  final String message;

  @override
  String toString() {
    return 'SshKeyFfiError.unusable(message: $message)';
  }

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other.runtimeType == runtimeType &&
            other is _$SshKeyFfiError_UnusableImpl &&
            (identical(other.message, message) || other.message == message));
  }

  @override
  int get hashCode => Object.hash(runtimeType, message);

  /// Create a copy of SshKeyFfiError
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  @override
  @pragma('vm:prefer-inline')
  _$$SshKeyFfiError_UnusableImplCopyWith<_$SshKeyFfiError_UnusableImpl>
  get copyWith =>
      __$$SshKeyFfiError_UnusableImplCopyWithImpl<
        _$SshKeyFfiError_UnusableImpl
      >(this, _$identity);

  @override
  @optionalTypeArgs
  TResult when<TResult extends Object?>({
    required TResult Function() passphraseNeeded,
    required TResult Function() wrongPassphrase,
    required TResult Function(String message) unusable,
  }) {
    return unusable(message);
  }

  @override
  @optionalTypeArgs
  TResult? whenOrNull<TResult extends Object?>({
    TResult? Function()? passphraseNeeded,
    TResult? Function()? wrongPassphrase,
    TResult? Function(String message)? unusable,
  }) {
    return unusable?.call(message);
  }

  @override
  @optionalTypeArgs
  TResult maybeWhen<TResult extends Object?>({
    TResult Function()? passphraseNeeded,
    TResult Function()? wrongPassphrase,
    TResult Function(String message)? unusable,
    required TResult orElse(),
  }) {
    if (unusable != null) {
      return unusable(message);
    }
    return orElse();
  }

  @override
  @optionalTypeArgs
  TResult map<TResult extends Object?>({
    required TResult Function(SshKeyFfiError_PassphraseNeeded value)
    passphraseNeeded,
    required TResult Function(SshKeyFfiError_WrongPassphrase value)
    wrongPassphrase,
    required TResult Function(SshKeyFfiError_Unusable value) unusable,
  }) {
    return unusable(this);
  }

  @override
  @optionalTypeArgs
  TResult? mapOrNull<TResult extends Object?>({
    TResult? Function(SshKeyFfiError_PassphraseNeeded value)? passphraseNeeded,
    TResult? Function(SshKeyFfiError_WrongPassphrase value)? wrongPassphrase,
    TResult? Function(SshKeyFfiError_Unusable value)? unusable,
  }) {
    return unusable?.call(this);
  }

  @override
  @optionalTypeArgs
  TResult maybeMap<TResult extends Object?>({
    TResult Function(SshKeyFfiError_PassphraseNeeded value)? passphraseNeeded,
    TResult Function(SshKeyFfiError_WrongPassphrase value)? wrongPassphrase,
    TResult Function(SshKeyFfiError_Unusable value)? unusable,
    required TResult orElse(),
  }) {
    if (unusable != null) {
      return unusable(this);
    }
    return orElse();
  }
}

abstract class SshKeyFfiError_Unusable extends SshKeyFfiError {
  const factory SshKeyFfiError_Unusable({required String message}) =
      _$SshKeyFfiError_UnusableImpl;
  const SshKeyFfiError_Unusable._() : super._();

  String get message;

  /// Create a copy of SshKeyFfiError
  /// with the given fields replaced by the non-null parameter values.
  @JsonKey(includeFromJson: false, includeToJson: false)
  _$$SshKeyFfiError_UnusableImplCopyWith<_$SshKeyFfiError_UnusableImpl>
  get copyWith => throw _privateConstructorUsedError;
}
