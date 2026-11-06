// GENERATED CODE - DO NOT MODIFY BY HAND
// coverage:ignore-file
// ignore_for_file: type=lint, type=warning, deprecated_member_use, deprecated_member_use_from_same_package
// ignore_for_file: unused_element, deprecated_member_use, deprecated_member_use_from_same_package, use_function_type_syntax_for_parameters, unnecessary_const, avoid_init_to_null, invalid_override_different_default_values_named, prefer_expression_function_bodies, annotate_overrides, invalid_annotation_target, unnecessary_question_mark

part of 'session.dart';

// **************************************************************************
// FreezedGenerator
// **************************************************************************

// GENERATED CODE - DO NOT MODIFY BY HAND
// dart format off
T _$identity<T>(T value) => value;
/// @nodoc
mixin _$SessionState {

/// The server's origin once chosen, e.g. https://chat.example.com.
 String? get origin; ConnStatus get connection;/// While disconnected: when the next reconnect attempt happens.
 DateTime? get retryAt; SessionStatus get status; AccountInfo? get account; String? get deviceId; String? get error;/// Shown once on the setup screen after this device was revoked.
 String? get signedOutReason; int? get keyPackages;
/// Create a copy of SessionState
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$SessionStateCopyWith<SessionState> get copyWith => _$SessionStateCopyWithImpl<SessionState>(this as SessionState, _$identity);



@override
bool operator ==(Object other) {
  final _this = this as SessionState;
  return identical(this, other) || (other.runtimeType == runtimeType&&other is SessionState&&(identical(other.origin, _this.origin) || other.origin == _this.origin)&&(identical(other.connection, _this.connection) || other.connection == _this.connection)&&(identical(other.retryAt, _this.retryAt) || other.retryAt == _this.retryAt)&&(identical(other.status, _this.status) || other.status == _this.status)&&(identical(other.account, _this.account) || other.account == _this.account)&&(identical(other.deviceId, _this.deviceId) || other.deviceId == _this.deviceId)&&(identical(other.error, _this.error) || other.error == _this.error)&&(identical(other.signedOutReason, _this.signedOutReason) || other.signedOutReason == _this.signedOutReason)&&(identical(other.keyPackages, _this.keyPackages) || other.keyPackages == _this.keyPackages));
}


@override
int get hashCode {
  final _this = this as SessionState;
  return Object.hash(runtimeType,_this.origin,_this.connection,_this.retryAt,_this.status,_this.account,_this.deviceId,_this.error,_this.signedOutReason,_this.keyPackages);
}

@override
String toString() {
  final _this = this as SessionState;
  return 'SessionState(origin: ${_this.origin}, connection: ${_this.connection}, retryAt: ${_this.retryAt}, status: ${_this.status}, account: ${_this.account}, deviceId: ${_this.deviceId}, error: ${_this.error}, signedOutReason: ${_this.signedOutReason}, keyPackages: ${_this.keyPackages})';
}


}

/// @nodoc
abstract mixin class $SessionStateCopyWith<$Res>  {
  factory $SessionStateCopyWith(SessionState value, $Res Function(SessionState) _then) = _$SessionStateCopyWithImpl;
@useResult
$Res call({
 String? origin, ConnStatus connection, DateTime? retryAt, SessionStatus status, AccountInfo? account, String? deviceId, String? error, String? signedOutReason, int? keyPackages
});


$AccountInfoCopyWith<$Res>? get account;

}
/// @nodoc
class _$SessionStateCopyWithImpl<$Res>
    implements $SessionStateCopyWith<$Res> {
  _$SessionStateCopyWithImpl(this._self, this._then);

  final SessionState _self;
  final $Res Function(SessionState) _then;

/// Create a copy of SessionState
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') @override $Res call({Object? origin = freezed,Object? connection = null,Object? retryAt = freezed,Object? status = null,Object? account = freezed,Object? deviceId = freezed,Object? error = freezed,Object? signedOutReason = freezed,Object? keyPackages = freezed,}) {
  return _then(SessionState(
origin: freezed == origin ? _self.origin : origin // ignore: cast_nullable_to_non_nullable
as String?,connection: null == connection ? _self.connection : connection // ignore: cast_nullable_to_non_nullable
as ConnStatus,retryAt: freezed == retryAt ? _self.retryAt : retryAt // ignore: cast_nullable_to_non_nullable
as DateTime?,status: null == status ? _self.status : status // ignore: cast_nullable_to_non_nullable
as SessionStatus,account: freezed == account ? _self.account : account // ignore: cast_nullable_to_non_nullable
as AccountInfo?,deviceId: freezed == deviceId ? _self.deviceId : deviceId // ignore: cast_nullable_to_non_nullable
as String?,error: freezed == error ? _self.error : error // ignore: cast_nullable_to_non_nullable
as String?,signedOutReason: freezed == signedOutReason ? _self.signedOutReason : signedOutReason // ignore: cast_nullable_to_non_nullable
as String?,keyPackages: freezed == keyPackages ? _self.keyPackages : keyPackages // ignore: cast_nullable_to_non_nullable
as int?,
  ));
}
/// Create a copy of SessionState
/// with the given fields replaced by the non-null parameter values.
@override
@pragma('vm:prefer-inline')
$AccountInfoCopyWith<$Res>? get account {
    if (_self.account == null) {
    return null;
  }

  return $AccountInfoCopyWith<$Res>(_self.account!, (value) {
    return _then(_self.copyWith(account: value));
  });
}
}


/// Adds pattern-matching-related methods to [SessionState].
extension SessionStatePatterns on SessionState {
/// A variant of `map` that fallback to returning `orElse`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeMap<TResult extends Object?>(TResult Function( _SessionState value)?  $default,{required TResult orElse(),}){
final _that = this;
switch (_that) {
case _SessionState() when $default != null:
return $default(_that);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// Callbacks receives the raw object, upcasted.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case final Subclass2 value:
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult map<TResult extends Object?>(TResult Function( _SessionState value)  $default,){
final _that = this;
switch (_that) {
case _SessionState():
return $default(_that);case _:
  throw StateError('Unexpected subclass');

}
}
/// A variant of `map` that fallback to returning `null`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>(TResult? Function( _SessionState value)?  $default,){
final _that = this;
switch (_that) {
case _SessionState() when $default != null:
return $default(_that);case _:
  return null;

}
}
/// A variant of `when` that fallback to an `orElse` callback.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>(TResult Function( String? origin,  ConnStatus connection,  DateTime? retryAt,  SessionStatus status,  AccountInfo? account,  String? deviceId,  String? error,  String? signedOutReason,  int? keyPackages)?  $default,{required TResult orElse(),}) {final _that = this;
switch (_that) {
case _SessionState() when $default != null:
return $default(_that.origin,_that.connection,_that.retryAt,_that.status,_that.account,_that.deviceId,_that.error,_that.signedOutReason,_that.keyPackages);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// As opposed to `map`, this offers destructuring.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case Subclass2(:final field2):
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult when<TResult extends Object?>(TResult Function( String? origin,  ConnStatus connection,  DateTime? retryAt,  SessionStatus status,  AccountInfo? account,  String? deviceId,  String? error,  String? signedOutReason,  int? keyPackages)  $default,) {final _that = this;
switch (_that) {
case _SessionState():
return $default(_that.origin,_that.connection,_that.retryAt,_that.status,_that.account,_that.deviceId,_that.error,_that.signedOutReason,_that.keyPackages);case _:
  throw StateError('Unexpected subclass');

}
}
/// A variant of `when` that fallback to returning `null`
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>(TResult? Function( String? origin,  ConnStatus connection,  DateTime? retryAt,  SessionStatus status,  AccountInfo? account,  String? deviceId,  String? error,  String? signedOutReason,  int? keyPackages)?  $default,) {final _that = this;
switch (_that) {
case _SessionState() when $default != null:
return $default(_that.origin,_that.connection,_that.retryAt,_that.status,_that.account,_that.deviceId,_that.error,_that.signedOutReason,_that.keyPackages);case _:
  return null;

}
}

}

/// @nodoc


class _SessionState implements SessionState {
  const _SessionState({this.origin, this.connection = ConnStatus.disconnected, this.retryAt, this.status = SessionStatus.signedOut, this.account, this.deviceId, this.error, this.signedOutReason, this.keyPackages});
  

/// The server's origin once chosen, e.g. https://chat.example.com.
@override final  String? origin;
@override@JsonKey() final  ConnStatus connection;
/// While disconnected: when the next reconnect attempt happens.
@override final  DateTime? retryAt;
@override@JsonKey() final  SessionStatus status;
@override final  AccountInfo? account;
@override final  String? deviceId;
@override final  String? error;
/// Shown once on the setup screen after this device was revoked.
@override final  String? signedOutReason;
@override final  int? keyPackages;

/// Create a copy of SessionState
/// with the given fields replaced by the non-null parameter values.
@override @JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
_$SessionStateCopyWith<_SessionState> get copyWith => __$SessionStateCopyWithImpl<_SessionState>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is _SessionState&&(identical(other.origin, origin) || other.origin == origin)&&(identical(other.connection, connection) || other.connection == connection)&&(identical(other.retryAt, retryAt) || other.retryAt == retryAt)&&(identical(other.status, status) || other.status == status)&&(identical(other.account, account) || other.account == account)&&(identical(other.deviceId, deviceId) || other.deviceId == deviceId)&&(identical(other.error, error) || other.error == error)&&(identical(other.signedOutReason, signedOutReason) || other.signedOutReason == signedOutReason)&&(identical(other.keyPackages, keyPackages) || other.keyPackages == keyPackages));
}


@override
int get hashCode {
    return Object.hash(runtimeType,origin,connection,retryAt,status,account,deviceId,error,signedOutReason,keyPackages);
}

@override
String toString() {
    return 'SessionState(origin: $origin, connection: $connection, retryAt: $retryAt, status: $status, account: $account, deviceId: $deviceId, error: $error, signedOutReason: $signedOutReason, keyPackages: $keyPackages)';
}


}

/// @nodoc
abstract mixin class _$SessionStateCopyWith<$Res> implements $SessionStateCopyWith<$Res> {
  factory _$SessionStateCopyWith(_SessionState value, $Res Function(_SessionState) _then) = __$SessionStateCopyWithImpl;
@override @useResult
$Res call({
 String? origin, ConnStatus connection, DateTime? retryAt, SessionStatus status, AccountInfo? account, String? deviceId, String? error, String? signedOutReason, int? keyPackages
});


@override $AccountInfoCopyWith<$Res>? get account;

}
/// @nodoc
class __$SessionStateCopyWithImpl<$Res>
    implements _$SessionStateCopyWith<$Res> {
  __$SessionStateCopyWithImpl(this._self, this._then);

  final _SessionState _self;
  final $Res Function(_SessionState) _then;

/// Create a copy of SessionState
/// with the given fields replaced by the non-null parameter values.
@override @pragma('vm:prefer-inline') $Res call({Object? origin = freezed,Object? connection = null,Object? retryAt = freezed,Object? status = null,Object? account = freezed,Object? deviceId = freezed,Object? error = freezed,Object? signedOutReason = freezed,Object? keyPackages = freezed,}) {
  return _then(_SessionState(
origin: freezed == origin ? _self.origin : origin // ignore: cast_nullable_to_non_nullable
as String?,connection: null == connection ? _self.connection : connection // ignore: cast_nullable_to_non_nullable
as ConnStatus,retryAt: freezed == retryAt ? _self.retryAt : retryAt // ignore: cast_nullable_to_non_nullable
as DateTime?,status: null == status ? _self.status : status // ignore: cast_nullable_to_non_nullable
as SessionStatus,account: freezed == account ? _self.account : account // ignore: cast_nullable_to_non_nullable
as AccountInfo?,deviceId: freezed == deviceId ? _self.deviceId : deviceId // ignore: cast_nullable_to_non_nullable
as String?,error: freezed == error ? _self.error : error // ignore: cast_nullable_to_non_nullable
as String?,signedOutReason: freezed == signedOutReason ? _self.signedOutReason : signedOutReason // ignore: cast_nullable_to_non_nullable
as String?,keyPackages: freezed == keyPackages ? _self.keyPackages : keyPackages // ignore: cast_nullable_to_non_nullable
as int?,
  ));
}

/// Create a copy of SessionState
/// with the given fields replaced by the non-null parameter values.
@override
@pragma('vm:prefer-inline')
$AccountInfoCopyWith<$Res>? get account {
    if (_self.account == null) {
    return null;
  }

  return $AccountInfoCopyWith<$Res>(_self.account!, (value) {
    return _then(_self.copyWith(account: value));
  });
}
}

// dart format on
