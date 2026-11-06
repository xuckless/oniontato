// GENERATED CODE - DO NOT MODIFY BY HAND
// coverage:ignore-file
// ignore_for_file: type=lint, type=warning, deprecated_member_use, deprecated_member_use_from_same_package
// ignore_for_file: unused_element, deprecated_member_use, deprecated_member_use_from_same_package, use_function_type_syntax_for_parameters, unnecessary_const, avoid_init_to_null, invalid_override_different_default_values_named, prefer_expression_function_bodies, annotate_overrides, invalid_annotation_target, unnecessary_question_mark

part of 'link.dart';

// **************************************************************************
// FreezedGenerator
// **************************************************************************

// GENERATED CODE - DO NOT MODIFY BY HAND
// dart format off
T _$identity<T>(T value) => value;
/// @nodoc
mixin _$LinkPeekInfo {

 String get deviceName; Platform get platform; String get server;/// The code names another server than ours: refuse.
 bool get serverMismatch;
/// Create a copy of LinkPeekInfo
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$LinkPeekInfoCopyWith<LinkPeekInfo> get copyWith => _$LinkPeekInfoCopyWithImpl<LinkPeekInfo>(this as LinkPeekInfo, _$identity);



@override
bool operator ==(Object other) {
  final _this = this as LinkPeekInfo;
  return identical(this, other) || (other.runtimeType == runtimeType&&other is LinkPeekInfo&&(identical(other.deviceName, _this.deviceName) || other.deviceName == _this.deviceName)&&(identical(other.platform, _this.platform) || other.platform == _this.platform)&&(identical(other.server, _this.server) || other.server == _this.server)&&(identical(other.serverMismatch, _this.serverMismatch) || other.serverMismatch == _this.serverMismatch));
}


@override
int get hashCode {
  final _this = this as LinkPeekInfo;
  return Object.hash(runtimeType,_this.deviceName,_this.platform,_this.server,_this.serverMismatch);
}

@override
String toString() {
  final _this = this as LinkPeekInfo;
  return 'LinkPeekInfo(deviceName: ${_this.deviceName}, platform: ${_this.platform}, server: ${_this.server}, serverMismatch: ${_this.serverMismatch})';
}


}

/// @nodoc
abstract mixin class $LinkPeekInfoCopyWith<$Res>  {
  factory $LinkPeekInfoCopyWith(LinkPeekInfo value, $Res Function(LinkPeekInfo) _then) = _$LinkPeekInfoCopyWithImpl;
@useResult
$Res call({
 String deviceName, Platform platform, String server, bool serverMismatch
});




}
/// @nodoc
class _$LinkPeekInfoCopyWithImpl<$Res>
    implements $LinkPeekInfoCopyWith<$Res> {
  _$LinkPeekInfoCopyWithImpl(this._self, this._then);

  final LinkPeekInfo _self;
  final $Res Function(LinkPeekInfo) _then;

/// Create a copy of LinkPeekInfo
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') @override $Res call({Object? deviceName = null,Object? platform = null,Object? server = null,Object? serverMismatch = null,}) {
  return _then(LinkPeekInfo(
deviceName: null == deviceName ? _self.deviceName : deviceName // ignore: cast_nullable_to_non_nullable
as String,platform: null == platform ? _self.platform : platform // ignore: cast_nullable_to_non_nullable
as Platform,server: null == server ? _self.server : server // ignore: cast_nullable_to_non_nullable
as String,serverMismatch: null == serverMismatch ? _self.serverMismatch : serverMismatch // ignore: cast_nullable_to_non_nullable
as bool,
  ));
}

}


/// Adds pattern-matching-related methods to [LinkPeekInfo].
extension LinkPeekInfoPatterns on LinkPeekInfo {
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

@optionalTypeArgs TResult maybeMap<TResult extends Object?>(TResult Function( _LinkPeekInfo value)?  $default,{required TResult orElse(),}){
final _that = this;
switch (_that) {
case _LinkPeekInfo() when $default != null:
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

@optionalTypeArgs TResult map<TResult extends Object?>(TResult Function( _LinkPeekInfo value)  $default,){
final _that = this;
switch (_that) {
case _LinkPeekInfo():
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

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>(TResult? Function( _LinkPeekInfo value)?  $default,){
final _that = this;
switch (_that) {
case _LinkPeekInfo() when $default != null:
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

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>(TResult Function( String deviceName,  Platform platform,  String server,  bool serverMismatch)?  $default,{required TResult orElse(),}) {final _that = this;
switch (_that) {
case _LinkPeekInfo() when $default != null:
return $default(_that.deviceName,_that.platform,_that.server,_that.serverMismatch);case _:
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

@optionalTypeArgs TResult when<TResult extends Object?>(TResult Function( String deviceName,  Platform platform,  String server,  bool serverMismatch)  $default,) {final _that = this;
switch (_that) {
case _LinkPeekInfo():
return $default(_that.deviceName,_that.platform,_that.server,_that.serverMismatch);case _:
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

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>(TResult? Function( String deviceName,  Platform platform,  String server,  bool serverMismatch)?  $default,) {final _that = this;
switch (_that) {
case _LinkPeekInfo() when $default != null:
return $default(_that.deviceName,_that.platform,_that.server,_that.serverMismatch);case _:
  return null;

}
}

}

/// @nodoc


class _LinkPeekInfo implements LinkPeekInfo {
  const _LinkPeekInfo({required this.deviceName, required this.platform, required this.server, required this.serverMismatch});
  

@override final  String deviceName;
@override final  Platform platform;
@override final  String server;
/// The code names another server than ours: refuse.
@override final  bool serverMismatch;

/// Create a copy of LinkPeekInfo
/// with the given fields replaced by the non-null parameter values.
@override @JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
_$LinkPeekInfoCopyWith<_LinkPeekInfo> get copyWith => __$LinkPeekInfoCopyWithImpl<_LinkPeekInfo>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is _LinkPeekInfo&&(identical(other.deviceName, deviceName) || other.deviceName == deviceName)&&(identical(other.platform, platform) || other.platform == platform)&&(identical(other.server, server) || other.server == server)&&(identical(other.serverMismatch, serverMismatch) || other.serverMismatch == serverMismatch));
}


@override
int get hashCode {
    return Object.hash(runtimeType,deviceName,platform,server,serverMismatch);
}

@override
String toString() {
    return 'LinkPeekInfo(deviceName: $deviceName, platform: $platform, server: $server, serverMismatch: $serverMismatch)';
}


}

/// @nodoc
abstract mixin class _$LinkPeekInfoCopyWith<$Res> implements $LinkPeekInfoCopyWith<$Res> {
  factory _$LinkPeekInfoCopyWith(_LinkPeekInfo value, $Res Function(_LinkPeekInfo) _then) = __$LinkPeekInfoCopyWithImpl;
@override @useResult
$Res call({
 String deviceName, Platform platform, String server, bool serverMismatch
});




}
/// @nodoc
class __$LinkPeekInfoCopyWithImpl<$Res>
    implements _$LinkPeekInfoCopyWith<$Res> {
  __$LinkPeekInfoCopyWithImpl(this._self, this._then);

  final _LinkPeekInfo _self;
  final $Res Function(_LinkPeekInfo) _then;

/// Create a copy of LinkPeekInfo
/// with the given fields replaced by the non-null parameter values.
@override @pragma('vm:prefer-inline') $Res call({Object? deviceName = null,Object? platform = null,Object? server = null,Object? serverMismatch = null,}) {
  return _then(_LinkPeekInfo(
deviceName: null == deviceName ? _self.deviceName : deviceName // ignore: cast_nullable_to_non_nullable
as String,platform: null == platform ? _self.platform : platform // ignore: cast_nullable_to_non_nullable
as Platform,server: null == server ? _self.server : server // ignore: cast_nullable_to_non_nullable
as String,serverMismatch: null == serverMismatch ? _self.serverMismatch : serverMismatch // ignore: cast_nullable_to_non_nullable
as bool,
  ));
}


}

/// @nodoc
mixin _$LinkState {

 bool get starting; String? get code; DateTime? get expiresAt; bool get finishing; String? get error; String? get pendingCode; LinkPeekInfo? get peek; bool get approving; String? get approvedDeviceName; String? get approveError;
/// Create a copy of LinkState
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$LinkStateCopyWith<LinkState> get copyWith => _$LinkStateCopyWithImpl<LinkState>(this as LinkState, _$identity);



@override
bool operator ==(Object other) {
  final _this = this as LinkState;
  return identical(this, other) || (other.runtimeType == runtimeType&&other is LinkState&&(identical(other.starting, _this.starting) || other.starting == _this.starting)&&(identical(other.code, _this.code) || other.code == _this.code)&&(identical(other.expiresAt, _this.expiresAt) || other.expiresAt == _this.expiresAt)&&(identical(other.finishing, _this.finishing) || other.finishing == _this.finishing)&&(identical(other.error, _this.error) || other.error == _this.error)&&(identical(other.pendingCode, _this.pendingCode) || other.pendingCode == _this.pendingCode)&&(identical(other.peek, _this.peek) || other.peek == _this.peek)&&(identical(other.approving, _this.approving) || other.approving == _this.approving)&&(identical(other.approvedDeviceName, _this.approvedDeviceName) || other.approvedDeviceName == _this.approvedDeviceName)&&(identical(other.approveError, _this.approveError) || other.approveError == _this.approveError));
}


@override
int get hashCode {
  final _this = this as LinkState;
  return Object.hash(runtimeType,_this.starting,_this.code,_this.expiresAt,_this.finishing,_this.error,_this.pendingCode,_this.peek,_this.approving,_this.approvedDeviceName,_this.approveError);
}

@override
String toString() {
  final _this = this as LinkState;
  return 'LinkState(starting: ${_this.starting}, code: ${_this.code}, expiresAt: ${_this.expiresAt}, finishing: ${_this.finishing}, error: ${_this.error}, pendingCode: ${_this.pendingCode}, peek: ${_this.peek}, approving: ${_this.approving}, approvedDeviceName: ${_this.approvedDeviceName}, approveError: ${_this.approveError})';
}


}

/// @nodoc
abstract mixin class $LinkStateCopyWith<$Res>  {
  factory $LinkStateCopyWith(LinkState value, $Res Function(LinkState) _then) = _$LinkStateCopyWithImpl;
@useResult
$Res call({
 bool starting, String? code, DateTime? expiresAt, bool finishing, String? error, String? pendingCode, LinkPeekInfo? peek, bool approving, String? approvedDeviceName, String? approveError
});


$LinkPeekInfoCopyWith<$Res>? get peek;

}
/// @nodoc
class _$LinkStateCopyWithImpl<$Res>
    implements $LinkStateCopyWith<$Res> {
  _$LinkStateCopyWithImpl(this._self, this._then);

  final LinkState _self;
  final $Res Function(LinkState) _then;

/// Create a copy of LinkState
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') @override $Res call({Object? starting = null,Object? code = freezed,Object? expiresAt = freezed,Object? finishing = null,Object? error = freezed,Object? pendingCode = freezed,Object? peek = freezed,Object? approving = null,Object? approvedDeviceName = freezed,Object? approveError = freezed,}) {
  return _then(LinkState(
starting: null == starting ? _self.starting : starting // ignore: cast_nullable_to_non_nullable
as bool,code: freezed == code ? _self.code : code // ignore: cast_nullable_to_non_nullable
as String?,expiresAt: freezed == expiresAt ? _self.expiresAt : expiresAt // ignore: cast_nullable_to_non_nullable
as DateTime?,finishing: null == finishing ? _self.finishing : finishing // ignore: cast_nullable_to_non_nullable
as bool,error: freezed == error ? _self.error : error // ignore: cast_nullable_to_non_nullable
as String?,pendingCode: freezed == pendingCode ? _self.pendingCode : pendingCode // ignore: cast_nullable_to_non_nullable
as String?,peek: freezed == peek ? _self.peek : peek // ignore: cast_nullable_to_non_nullable
as LinkPeekInfo?,approving: null == approving ? _self.approving : approving // ignore: cast_nullable_to_non_nullable
as bool,approvedDeviceName: freezed == approvedDeviceName ? _self.approvedDeviceName : approvedDeviceName // ignore: cast_nullable_to_non_nullable
as String?,approveError: freezed == approveError ? _self.approveError : approveError // ignore: cast_nullable_to_non_nullable
as String?,
  ));
}
/// Create a copy of LinkState
/// with the given fields replaced by the non-null parameter values.
@override
@pragma('vm:prefer-inline')
$LinkPeekInfoCopyWith<$Res>? get peek {
    if (_self.peek == null) {
    return null;
  }

  return $LinkPeekInfoCopyWith<$Res>(_self.peek!, (value) {
    return _then(_self.copyWith(peek: value));
  });
}
}


/// Adds pattern-matching-related methods to [LinkState].
extension LinkStatePatterns on LinkState {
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

@optionalTypeArgs TResult maybeMap<TResult extends Object?>(TResult Function( _LinkState value)?  $default,{required TResult orElse(),}){
final _that = this;
switch (_that) {
case _LinkState() when $default != null:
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

@optionalTypeArgs TResult map<TResult extends Object?>(TResult Function( _LinkState value)  $default,){
final _that = this;
switch (_that) {
case _LinkState():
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

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>(TResult? Function( _LinkState value)?  $default,){
final _that = this;
switch (_that) {
case _LinkState() when $default != null:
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

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>(TResult Function( bool starting,  String? code,  DateTime? expiresAt,  bool finishing,  String? error,  String? pendingCode,  LinkPeekInfo? peek,  bool approving,  String? approvedDeviceName,  String? approveError)?  $default,{required TResult orElse(),}) {final _that = this;
switch (_that) {
case _LinkState() when $default != null:
return $default(_that.starting,_that.code,_that.expiresAt,_that.finishing,_that.error,_that.pendingCode,_that.peek,_that.approving,_that.approvedDeviceName,_that.approveError);case _:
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

@optionalTypeArgs TResult when<TResult extends Object?>(TResult Function( bool starting,  String? code,  DateTime? expiresAt,  bool finishing,  String? error,  String? pendingCode,  LinkPeekInfo? peek,  bool approving,  String? approvedDeviceName,  String? approveError)  $default,) {final _that = this;
switch (_that) {
case _LinkState():
return $default(_that.starting,_that.code,_that.expiresAt,_that.finishing,_that.error,_that.pendingCode,_that.peek,_that.approving,_that.approvedDeviceName,_that.approveError);case _:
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

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>(TResult? Function( bool starting,  String? code,  DateTime? expiresAt,  bool finishing,  String? error,  String? pendingCode,  LinkPeekInfo? peek,  bool approving,  String? approvedDeviceName,  String? approveError)?  $default,) {final _that = this;
switch (_that) {
case _LinkState() when $default != null:
return $default(_that.starting,_that.code,_that.expiresAt,_that.finishing,_that.error,_that.pendingCode,_that.peek,_that.approving,_that.approvedDeviceName,_that.approveError);case _:
  return null;

}
}

}

/// @nodoc


class _LinkState implements LinkState {
  const _LinkState({this.starting = false, this.code, this.expiresAt, this.finishing = false, this.error, this.pendingCode, this.peek, this.approving = false, this.approvedDeviceName, this.approveError});
  

@override@JsonKey() final  bool starting;
@override final  String? code;
@override final  DateTime? expiresAt;
@override@JsonKey() final  bool finishing;
@override final  String? error;
@override final  String? pendingCode;
@override final  LinkPeekInfo? peek;
@override@JsonKey() final  bool approving;
@override final  String? approvedDeviceName;
@override final  String? approveError;

/// Create a copy of LinkState
/// with the given fields replaced by the non-null parameter values.
@override @JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
_$LinkStateCopyWith<_LinkState> get copyWith => __$LinkStateCopyWithImpl<_LinkState>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is _LinkState&&(identical(other.starting, starting) || other.starting == starting)&&(identical(other.code, code) || other.code == code)&&(identical(other.expiresAt, expiresAt) || other.expiresAt == expiresAt)&&(identical(other.finishing, finishing) || other.finishing == finishing)&&(identical(other.error, error) || other.error == error)&&(identical(other.pendingCode, pendingCode) || other.pendingCode == pendingCode)&&(identical(other.peek, peek) || other.peek == peek)&&(identical(other.approving, approving) || other.approving == approving)&&(identical(other.approvedDeviceName, approvedDeviceName) || other.approvedDeviceName == approvedDeviceName)&&(identical(other.approveError, approveError) || other.approveError == approveError));
}


@override
int get hashCode {
    return Object.hash(runtimeType,starting,code,expiresAt,finishing,error,pendingCode,peek,approving,approvedDeviceName,approveError);
}

@override
String toString() {
    return 'LinkState(starting: $starting, code: $code, expiresAt: $expiresAt, finishing: $finishing, error: $error, pendingCode: $pendingCode, peek: $peek, approving: $approving, approvedDeviceName: $approvedDeviceName, approveError: $approveError)';
}


}

/// @nodoc
abstract mixin class _$LinkStateCopyWith<$Res> implements $LinkStateCopyWith<$Res> {
  factory _$LinkStateCopyWith(_LinkState value, $Res Function(_LinkState) _then) = __$LinkStateCopyWithImpl;
@override @useResult
$Res call({
 bool starting, String? code, DateTime? expiresAt, bool finishing, String? error, String? pendingCode, LinkPeekInfo? peek, bool approving, String? approvedDeviceName, String? approveError
});


@override $LinkPeekInfoCopyWith<$Res>? get peek;

}
/// @nodoc
class __$LinkStateCopyWithImpl<$Res>
    implements _$LinkStateCopyWith<$Res> {
  __$LinkStateCopyWithImpl(this._self, this._then);

  final _LinkState _self;
  final $Res Function(_LinkState) _then;

/// Create a copy of LinkState
/// with the given fields replaced by the non-null parameter values.
@override @pragma('vm:prefer-inline') $Res call({Object? starting = null,Object? code = freezed,Object? expiresAt = freezed,Object? finishing = null,Object? error = freezed,Object? pendingCode = freezed,Object? peek = freezed,Object? approving = null,Object? approvedDeviceName = freezed,Object? approveError = freezed,}) {
  return _then(_LinkState(
starting: null == starting ? _self.starting : starting // ignore: cast_nullable_to_non_nullable
as bool,code: freezed == code ? _self.code : code // ignore: cast_nullable_to_non_nullable
as String?,expiresAt: freezed == expiresAt ? _self.expiresAt : expiresAt // ignore: cast_nullable_to_non_nullable
as DateTime?,finishing: null == finishing ? _self.finishing : finishing // ignore: cast_nullable_to_non_nullable
as bool,error: freezed == error ? _self.error : error // ignore: cast_nullable_to_non_nullable
as String?,pendingCode: freezed == pendingCode ? _self.pendingCode : pendingCode // ignore: cast_nullable_to_non_nullable
as String?,peek: freezed == peek ? _self.peek : peek // ignore: cast_nullable_to_non_nullable
as LinkPeekInfo?,approving: null == approving ? _self.approving : approving // ignore: cast_nullable_to_non_nullable
as bool,approvedDeviceName: freezed == approvedDeviceName ? _self.approvedDeviceName : approvedDeviceName // ignore: cast_nullable_to_non_nullable
as String?,approveError: freezed == approveError ? _self.approveError : approveError // ignore: cast_nullable_to_non_nullable
as String?,
  ));
}

/// Create a copy of LinkState
/// with the given fields replaced by the non-null parameter values.
@override
@pragma('vm:prefer-inline')
$LinkPeekInfoCopyWith<$Res>? get peek {
    if (_self.peek == null) {
    return null;
  }

  return $LinkPeekInfoCopyWith<$Res>(_self.peek!, (value) {
    return _then(_self.copyWith(peek: value));
  });
}
}

// dart format on
