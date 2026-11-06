// GENERATED CODE - DO NOT MODIFY BY HAND
// coverage:ignore-file
// ignore_for_file: type=lint, type=warning, deprecated_member_use, deprecated_member_use_from_same_package
// ignore_for_file: unused_element, deprecated_member_use, deprecated_member_use_from_same_package, use_function_type_syntax_for_parameters, unnecessary_const, avoid_init_to_null, invalid_override_different_default_values_named, prefer_expression_function_bodies, annotate_overrides, invalid_annotation_target, unnecessary_question_mark

part of 'models.dart';

// **************************************************************************
// FreezedGenerator
// **************************************************************************

// GENERATED CODE - DO NOT MODIFY BY HAND
// dart format off
T _$identity<T>(T value) => value;
/// @nodoc
mixin _$AccountInfo {

 String get userId; String get username; String get accountKey; bool get isAdmin;
/// Create a copy of AccountInfo
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AccountInfoCopyWith<AccountInfo> get copyWith => _$AccountInfoCopyWithImpl<AccountInfo>(this as AccountInfo, _$identity);



@override
bool operator ==(Object other) {
  final _this = this as AccountInfo;
  return identical(this, other) || (other.runtimeType == runtimeType&&other is AccountInfo&&(identical(other.userId, _this.userId) || other.userId == _this.userId)&&(identical(other.username, _this.username) || other.username == _this.username)&&(identical(other.accountKey, _this.accountKey) || other.accountKey == _this.accountKey)&&(identical(other.isAdmin, _this.isAdmin) || other.isAdmin == _this.isAdmin));
}


@override
int get hashCode {
  final _this = this as AccountInfo;
  return Object.hash(runtimeType,_this.userId,_this.username,_this.accountKey,_this.isAdmin);
}

@override
String toString() {
  final _this = this as AccountInfo;
  return 'AccountInfo(userId: ${_this.userId}, username: ${_this.username}, accountKey: ${_this.accountKey}, isAdmin: ${_this.isAdmin})';
}


}

/// @nodoc
abstract mixin class $AccountInfoCopyWith<$Res>  {
  factory $AccountInfoCopyWith(AccountInfo value, $Res Function(AccountInfo) _then) = _$AccountInfoCopyWithImpl;
@useResult
$Res call({
 String userId, String username, String accountKey, bool isAdmin
});




}
/// @nodoc
class _$AccountInfoCopyWithImpl<$Res>
    implements $AccountInfoCopyWith<$Res> {
  _$AccountInfoCopyWithImpl(this._self, this._then);

  final AccountInfo _self;
  final $Res Function(AccountInfo) _then;

/// Create a copy of AccountInfo
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') @override $Res call({Object? userId = null,Object? username = null,Object? accountKey = null,Object? isAdmin = null,}) {
  return _then(AccountInfo(
userId: null == userId ? _self.userId : userId // ignore: cast_nullable_to_non_nullable
as String,username: null == username ? _self.username : username // ignore: cast_nullable_to_non_nullable
as String,accountKey: null == accountKey ? _self.accountKey : accountKey // ignore: cast_nullable_to_non_nullable
as String,isAdmin: null == isAdmin ? _self.isAdmin : isAdmin // ignore: cast_nullable_to_non_nullable
as bool,
  ));
}

}


/// Adds pattern-matching-related methods to [AccountInfo].
extension AccountInfoPatterns on AccountInfo {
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

@optionalTypeArgs TResult maybeMap<TResult extends Object?>(TResult Function( _AccountInfo value)?  $default,{required TResult orElse(),}){
final _that = this;
switch (_that) {
case _AccountInfo() when $default != null:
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

@optionalTypeArgs TResult map<TResult extends Object?>(TResult Function( _AccountInfo value)  $default,){
final _that = this;
switch (_that) {
case _AccountInfo():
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

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>(TResult? Function( _AccountInfo value)?  $default,){
final _that = this;
switch (_that) {
case _AccountInfo() when $default != null:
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

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>(TResult Function( String userId,  String username,  String accountKey,  bool isAdmin)?  $default,{required TResult orElse(),}) {final _that = this;
switch (_that) {
case _AccountInfo() when $default != null:
return $default(_that.userId,_that.username,_that.accountKey,_that.isAdmin);case _:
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

@optionalTypeArgs TResult when<TResult extends Object?>(TResult Function( String userId,  String username,  String accountKey,  bool isAdmin)  $default,) {final _that = this;
switch (_that) {
case _AccountInfo():
return $default(_that.userId,_that.username,_that.accountKey,_that.isAdmin);case _:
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

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>(TResult? Function( String userId,  String username,  String accountKey,  bool isAdmin)?  $default,) {final _that = this;
switch (_that) {
case _AccountInfo() when $default != null:
return $default(_that.userId,_that.username,_that.accountKey,_that.isAdmin);case _:
  return null;

}
}

}

/// @nodoc


class _AccountInfo implements AccountInfo {
  const _AccountInfo({required this.userId, required this.username, required this.accountKey, required this.isAdmin});
  

@override final  String userId;
@override final  String username;
@override final  String accountKey;
@override final  bool isAdmin;

/// Create a copy of AccountInfo
/// with the given fields replaced by the non-null parameter values.
@override @JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
_$AccountInfoCopyWith<_AccountInfo> get copyWith => __$AccountInfoCopyWithImpl<_AccountInfo>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is _AccountInfo&&(identical(other.userId, userId) || other.userId == userId)&&(identical(other.username, username) || other.username == username)&&(identical(other.accountKey, accountKey) || other.accountKey == accountKey)&&(identical(other.isAdmin, isAdmin) || other.isAdmin == isAdmin));
}


@override
int get hashCode {
    return Object.hash(runtimeType,userId,username,accountKey,isAdmin);
}

@override
String toString() {
    return 'AccountInfo(userId: $userId, username: $username, accountKey: $accountKey, isAdmin: $isAdmin)';
}


}

/// @nodoc
abstract mixin class _$AccountInfoCopyWith<$Res> implements $AccountInfoCopyWith<$Res> {
  factory _$AccountInfoCopyWith(_AccountInfo value, $Res Function(_AccountInfo) _then) = __$AccountInfoCopyWithImpl;
@override @useResult
$Res call({
 String userId, String username, String accountKey, bool isAdmin
});




}
/// @nodoc
class __$AccountInfoCopyWithImpl<$Res>
    implements _$AccountInfoCopyWith<$Res> {
  __$AccountInfoCopyWithImpl(this._self, this._then);

  final _AccountInfo _self;
  final $Res Function(_AccountInfo) _then;

/// Create a copy of AccountInfo
/// with the given fields replaced by the non-null parameter values.
@override @pragma('vm:prefer-inline') $Res call({Object? userId = null,Object? username = null,Object? accountKey = null,Object? isAdmin = null,}) {
  return _then(_AccountInfo(
userId: null == userId ? _self.userId : userId // ignore: cast_nullable_to_non_nullable
as String,username: null == username ? _self.username : username // ignore: cast_nullable_to_non_nullable
as String,accountKey: null == accountKey ? _self.accountKey : accountKey // ignore: cast_nullable_to_non_nullable
as String,isAdmin: null == isAdmin ? _self.isAdmin : isAdmin // ignore: cast_nullable_to_non_nullable
as bool,
  ));
}


}

/// @nodoc
mixin _$DeviceInfo {

 String get id; String get name; pb.Platform get platform; DateTime? get createdAt; DateTime? get lastSeenAt; bool get current;
/// Create a copy of DeviceInfo
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$DeviceInfoCopyWith<DeviceInfo> get copyWith => _$DeviceInfoCopyWithImpl<DeviceInfo>(this as DeviceInfo, _$identity);



@override
bool operator ==(Object other) {
  final _this = this as DeviceInfo;
  return identical(this, other) || (other.runtimeType == runtimeType&&other is DeviceInfo&&(identical(other.id, _this.id) || other.id == _this.id)&&(identical(other.name, _this.name) || other.name == _this.name)&&(identical(other.platform, _this.platform) || other.platform == _this.platform)&&(identical(other.createdAt, _this.createdAt) || other.createdAt == _this.createdAt)&&(identical(other.lastSeenAt, _this.lastSeenAt) || other.lastSeenAt == _this.lastSeenAt)&&(identical(other.current, _this.current) || other.current == _this.current));
}


@override
int get hashCode {
  final _this = this as DeviceInfo;
  return Object.hash(runtimeType,_this.id,_this.name,_this.platform,_this.createdAt,_this.lastSeenAt,_this.current);
}

@override
String toString() {
  final _this = this as DeviceInfo;
  return 'DeviceInfo(id: ${_this.id}, name: ${_this.name}, platform: ${_this.platform}, createdAt: ${_this.createdAt}, lastSeenAt: ${_this.lastSeenAt}, current: ${_this.current})';
}


}

/// @nodoc
abstract mixin class $DeviceInfoCopyWith<$Res>  {
  factory $DeviceInfoCopyWith(DeviceInfo value, $Res Function(DeviceInfo) _then) = _$DeviceInfoCopyWithImpl;
@useResult
$Res call({
 String id, String name, pb.Platform platform, DateTime? createdAt, DateTime? lastSeenAt, bool current
});




}
/// @nodoc
class _$DeviceInfoCopyWithImpl<$Res>
    implements $DeviceInfoCopyWith<$Res> {
  _$DeviceInfoCopyWithImpl(this._self, this._then);

  final DeviceInfo _self;
  final $Res Function(DeviceInfo) _then;

/// Create a copy of DeviceInfo
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') @override $Res call({Object? id = null,Object? name = null,Object? platform = null,Object? createdAt = freezed,Object? lastSeenAt = freezed,Object? current = null,}) {
  return _then(DeviceInfo(
id: null == id ? _self.id : id // ignore: cast_nullable_to_non_nullable
as String,name: null == name ? _self.name : name // ignore: cast_nullable_to_non_nullable
as String,platform: null == platform ? _self.platform : platform // ignore: cast_nullable_to_non_nullable
as pb.Platform,createdAt: freezed == createdAt ? _self.createdAt : createdAt // ignore: cast_nullable_to_non_nullable
as DateTime?,lastSeenAt: freezed == lastSeenAt ? _self.lastSeenAt : lastSeenAt // ignore: cast_nullable_to_non_nullable
as DateTime?,current: null == current ? _self.current : current // ignore: cast_nullable_to_non_nullable
as bool,
  ));
}

}


/// Adds pattern-matching-related methods to [DeviceInfo].
extension DeviceInfoPatterns on DeviceInfo {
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

@optionalTypeArgs TResult maybeMap<TResult extends Object?>(TResult Function( _DeviceInfo value)?  $default,{required TResult orElse(),}){
final _that = this;
switch (_that) {
case _DeviceInfo() when $default != null:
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

@optionalTypeArgs TResult map<TResult extends Object?>(TResult Function( _DeviceInfo value)  $default,){
final _that = this;
switch (_that) {
case _DeviceInfo():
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

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>(TResult? Function( _DeviceInfo value)?  $default,){
final _that = this;
switch (_that) {
case _DeviceInfo() when $default != null:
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

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>(TResult Function( String id,  String name,  pb.Platform platform,  DateTime? createdAt,  DateTime? lastSeenAt,  bool current)?  $default,{required TResult orElse(),}) {final _that = this;
switch (_that) {
case _DeviceInfo() when $default != null:
return $default(_that.id,_that.name,_that.platform,_that.createdAt,_that.lastSeenAt,_that.current);case _:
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

@optionalTypeArgs TResult when<TResult extends Object?>(TResult Function( String id,  String name,  pb.Platform platform,  DateTime? createdAt,  DateTime? lastSeenAt,  bool current)  $default,) {final _that = this;
switch (_that) {
case _DeviceInfo():
return $default(_that.id,_that.name,_that.platform,_that.createdAt,_that.lastSeenAt,_that.current);case _:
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

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>(TResult? Function( String id,  String name,  pb.Platform platform,  DateTime? createdAt,  DateTime? lastSeenAt,  bool current)?  $default,) {final _that = this;
switch (_that) {
case _DeviceInfo() when $default != null:
return $default(_that.id,_that.name,_that.platform,_that.createdAt,_that.lastSeenAt,_that.current);case _:
  return null;

}
}

}

/// @nodoc


class _DeviceInfo implements DeviceInfo {
  const _DeviceInfo({required this.id, required this.name, required this.platform, this.createdAt, this.lastSeenAt, required this.current});
  

@override final  String id;
@override final  String name;
@override final  pb.Platform platform;
@override final  DateTime? createdAt;
@override final  DateTime? lastSeenAt;
@override final  bool current;

/// Create a copy of DeviceInfo
/// with the given fields replaced by the non-null parameter values.
@override @JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
_$DeviceInfoCopyWith<_DeviceInfo> get copyWith => __$DeviceInfoCopyWithImpl<_DeviceInfo>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is _DeviceInfo&&(identical(other.id, id) || other.id == id)&&(identical(other.name, name) || other.name == name)&&(identical(other.platform, platform) || other.platform == platform)&&(identical(other.createdAt, createdAt) || other.createdAt == createdAt)&&(identical(other.lastSeenAt, lastSeenAt) || other.lastSeenAt == lastSeenAt)&&(identical(other.current, current) || other.current == current));
}


@override
int get hashCode {
    return Object.hash(runtimeType,id,name,platform,createdAt,lastSeenAt,current);
}

@override
String toString() {
    return 'DeviceInfo(id: $id, name: $name, platform: $platform, createdAt: $createdAt, lastSeenAt: $lastSeenAt, current: $current)';
}


}

/// @nodoc
abstract mixin class _$DeviceInfoCopyWith<$Res> implements $DeviceInfoCopyWith<$Res> {
  factory _$DeviceInfoCopyWith(_DeviceInfo value, $Res Function(_DeviceInfo) _then) = __$DeviceInfoCopyWithImpl;
@override @useResult
$Res call({
 String id, String name, pb.Platform platform, DateTime? createdAt, DateTime? lastSeenAt, bool current
});




}
/// @nodoc
class __$DeviceInfoCopyWithImpl<$Res>
    implements _$DeviceInfoCopyWith<$Res> {
  __$DeviceInfoCopyWithImpl(this._self, this._then);

  final _DeviceInfo _self;
  final $Res Function(_DeviceInfo) _then;

/// Create a copy of DeviceInfo
/// with the given fields replaced by the non-null parameter values.
@override @pragma('vm:prefer-inline') $Res call({Object? id = null,Object? name = null,Object? platform = null,Object? createdAt = freezed,Object? lastSeenAt = freezed,Object? current = null,}) {
  return _then(_DeviceInfo(
id: null == id ? _self.id : id // ignore: cast_nullable_to_non_nullable
as String,name: null == name ? _self.name : name // ignore: cast_nullable_to_non_nullable
as String,platform: null == platform ? _self.platform : platform // ignore: cast_nullable_to_non_nullable
as pb.Platform,createdAt: freezed == createdAt ? _self.createdAt : createdAt // ignore: cast_nullable_to_non_nullable
as DateTime?,lastSeenAt: freezed == lastSeenAt ? _self.lastSeenAt : lastSeenAt // ignore: cast_nullable_to_non_nullable
as DateTime?,current: null == current ? _self.current : current // ignore: cast_nullable_to_non_nullable
as bool,
  ));
}


}

/// @nodoc
mixin _$InviteInfo {

 String get id; DateTime? get createdAt; DateTime? get expiresAt; bool get used; bool get revoked; String get usedBy; String get createdBy;
/// Create a copy of InviteInfo
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$InviteInfoCopyWith<InviteInfo> get copyWith => _$InviteInfoCopyWithImpl<InviteInfo>(this as InviteInfo, _$identity);



@override
bool operator ==(Object other) {
  final _this = this as InviteInfo;
  return identical(this, other) || (other.runtimeType == runtimeType&&other is InviteInfo&&(identical(other.id, _this.id) || other.id == _this.id)&&(identical(other.createdAt, _this.createdAt) || other.createdAt == _this.createdAt)&&(identical(other.expiresAt, _this.expiresAt) || other.expiresAt == _this.expiresAt)&&(identical(other.used, _this.used) || other.used == _this.used)&&(identical(other.revoked, _this.revoked) || other.revoked == _this.revoked)&&(identical(other.usedBy, _this.usedBy) || other.usedBy == _this.usedBy)&&(identical(other.createdBy, _this.createdBy) || other.createdBy == _this.createdBy));
}


@override
int get hashCode {
  final _this = this as InviteInfo;
  return Object.hash(runtimeType,_this.id,_this.createdAt,_this.expiresAt,_this.used,_this.revoked,_this.usedBy,_this.createdBy);
}

@override
String toString() {
  final _this = this as InviteInfo;
  return 'InviteInfo(id: ${_this.id}, createdAt: ${_this.createdAt}, expiresAt: ${_this.expiresAt}, used: ${_this.used}, revoked: ${_this.revoked}, usedBy: ${_this.usedBy}, createdBy: ${_this.createdBy})';
}


}

/// @nodoc
abstract mixin class $InviteInfoCopyWith<$Res>  {
  factory $InviteInfoCopyWith(InviteInfo value, $Res Function(InviteInfo) _then) = _$InviteInfoCopyWithImpl;
@useResult
$Res call({
 String id, DateTime? createdAt, DateTime? expiresAt, bool used, bool revoked, String usedBy, String createdBy
});




}
/// @nodoc
class _$InviteInfoCopyWithImpl<$Res>
    implements $InviteInfoCopyWith<$Res> {
  _$InviteInfoCopyWithImpl(this._self, this._then);

  final InviteInfo _self;
  final $Res Function(InviteInfo) _then;

/// Create a copy of InviteInfo
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') @override $Res call({Object? id = null,Object? createdAt = freezed,Object? expiresAt = freezed,Object? used = null,Object? revoked = null,Object? usedBy = null,Object? createdBy = null,}) {
  return _then(InviteInfo(
id: null == id ? _self.id : id // ignore: cast_nullable_to_non_nullable
as String,createdAt: freezed == createdAt ? _self.createdAt : createdAt // ignore: cast_nullable_to_non_nullable
as DateTime?,expiresAt: freezed == expiresAt ? _self.expiresAt : expiresAt // ignore: cast_nullable_to_non_nullable
as DateTime?,used: null == used ? _self.used : used // ignore: cast_nullable_to_non_nullable
as bool,revoked: null == revoked ? _self.revoked : revoked // ignore: cast_nullable_to_non_nullable
as bool,usedBy: null == usedBy ? _self.usedBy : usedBy // ignore: cast_nullable_to_non_nullable
as String,createdBy: null == createdBy ? _self.createdBy : createdBy // ignore: cast_nullable_to_non_nullable
as String,
  ));
}

}


/// Adds pattern-matching-related methods to [InviteInfo].
extension InviteInfoPatterns on InviteInfo {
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

@optionalTypeArgs TResult maybeMap<TResult extends Object?>(TResult Function( _InviteInfo value)?  $default,{required TResult orElse(),}){
final _that = this;
switch (_that) {
case _InviteInfo() when $default != null:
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

@optionalTypeArgs TResult map<TResult extends Object?>(TResult Function( _InviteInfo value)  $default,){
final _that = this;
switch (_that) {
case _InviteInfo():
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

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>(TResult? Function( _InviteInfo value)?  $default,){
final _that = this;
switch (_that) {
case _InviteInfo() when $default != null:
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

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>(TResult Function( String id,  DateTime? createdAt,  DateTime? expiresAt,  bool used,  bool revoked,  String usedBy,  String createdBy)?  $default,{required TResult orElse(),}) {final _that = this;
switch (_that) {
case _InviteInfo() when $default != null:
return $default(_that.id,_that.createdAt,_that.expiresAt,_that.used,_that.revoked,_that.usedBy,_that.createdBy);case _:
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

@optionalTypeArgs TResult when<TResult extends Object?>(TResult Function( String id,  DateTime? createdAt,  DateTime? expiresAt,  bool used,  bool revoked,  String usedBy,  String createdBy)  $default,) {final _that = this;
switch (_that) {
case _InviteInfo():
return $default(_that.id,_that.createdAt,_that.expiresAt,_that.used,_that.revoked,_that.usedBy,_that.createdBy);case _:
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

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>(TResult? Function( String id,  DateTime? createdAt,  DateTime? expiresAt,  bool used,  bool revoked,  String usedBy,  String createdBy)?  $default,) {final _that = this;
switch (_that) {
case _InviteInfo() when $default != null:
return $default(_that.id,_that.createdAt,_that.expiresAt,_that.used,_that.revoked,_that.usedBy,_that.createdBy);case _:
  return null;

}
}

}

/// @nodoc


class _InviteInfo implements InviteInfo {
  const _InviteInfo({required this.id, this.createdAt, this.expiresAt, required this.used, required this.revoked, required this.usedBy, required this.createdBy});
  

@override final  String id;
@override final  DateTime? createdAt;
@override final  DateTime? expiresAt;
@override final  bool used;
@override final  bool revoked;
@override final  String usedBy;
@override final  String createdBy;

/// Create a copy of InviteInfo
/// with the given fields replaced by the non-null parameter values.
@override @JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
_$InviteInfoCopyWith<_InviteInfo> get copyWith => __$InviteInfoCopyWithImpl<_InviteInfo>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is _InviteInfo&&(identical(other.id, id) || other.id == id)&&(identical(other.createdAt, createdAt) || other.createdAt == createdAt)&&(identical(other.expiresAt, expiresAt) || other.expiresAt == expiresAt)&&(identical(other.used, used) || other.used == used)&&(identical(other.revoked, revoked) || other.revoked == revoked)&&(identical(other.usedBy, usedBy) || other.usedBy == usedBy)&&(identical(other.createdBy, createdBy) || other.createdBy == createdBy));
}


@override
int get hashCode {
    return Object.hash(runtimeType,id,createdAt,expiresAt,used,revoked,usedBy,createdBy);
}

@override
String toString() {
    return 'InviteInfo(id: $id, createdAt: $createdAt, expiresAt: $expiresAt, used: $used, revoked: $revoked, usedBy: $usedBy, createdBy: $createdBy)';
}


}

/// @nodoc
abstract mixin class _$InviteInfoCopyWith<$Res> implements $InviteInfoCopyWith<$Res> {
  factory _$InviteInfoCopyWith(_InviteInfo value, $Res Function(_InviteInfo) _then) = __$InviteInfoCopyWithImpl;
@override @useResult
$Res call({
 String id, DateTime? createdAt, DateTime? expiresAt, bool used, bool revoked, String usedBy, String createdBy
});




}
/// @nodoc
class __$InviteInfoCopyWithImpl<$Res>
    implements _$InviteInfoCopyWith<$Res> {
  __$InviteInfoCopyWithImpl(this._self, this._then);

  final _InviteInfo _self;
  final $Res Function(_InviteInfo) _then;

/// Create a copy of InviteInfo
/// with the given fields replaced by the non-null parameter values.
@override @pragma('vm:prefer-inline') $Res call({Object? id = null,Object? createdAt = freezed,Object? expiresAt = freezed,Object? used = null,Object? revoked = null,Object? usedBy = null,Object? createdBy = null,}) {
  return _then(_InviteInfo(
id: null == id ? _self.id : id // ignore: cast_nullable_to_non_nullable
as String,createdAt: freezed == createdAt ? _self.createdAt : createdAt // ignore: cast_nullable_to_non_nullable
as DateTime?,expiresAt: freezed == expiresAt ? _self.expiresAt : expiresAt // ignore: cast_nullable_to_non_nullable
as DateTime?,used: null == used ? _self.used : used // ignore: cast_nullable_to_non_nullable
as bool,revoked: null == revoked ? _self.revoked : revoked // ignore: cast_nullable_to_non_nullable
as bool,usedBy: null == usedBy ? _self.usedBy : usedBy // ignore: cast_nullable_to_non_nullable
as String,createdBy: null == createdBy ? _self.createdBy : createdBy // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc
mixin _$ProfileInfo {

 String get username; String get displayName; Uint8List? get avatar; String get avatarMime; String get accountKey;
/// Create a copy of ProfileInfo
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$ProfileInfoCopyWith<ProfileInfo> get copyWith => _$ProfileInfoCopyWithImpl<ProfileInfo>(this as ProfileInfo, _$identity);



@override
bool operator ==(Object other) {
  final _this = this as ProfileInfo;
  return identical(this, other) || (other.runtimeType == runtimeType&&other is ProfileInfo&&(identical(other.username, _this.username) || other.username == _this.username)&&(identical(other.displayName, _this.displayName) || other.displayName == _this.displayName)&&const DeepCollectionEquality().equals(other.avatar, _this.avatar)&&(identical(other.avatarMime, _this.avatarMime) || other.avatarMime == _this.avatarMime)&&(identical(other.accountKey, _this.accountKey) || other.accountKey == _this.accountKey));
}


@override
int get hashCode {
  final _this = this as ProfileInfo;
  return Object.hash(runtimeType,_this.username,_this.displayName,const DeepCollectionEquality().hash(_this.avatar),_this.avatarMime,_this.accountKey);
}

@override
String toString() {
  final _this = this as ProfileInfo;
  return 'ProfileInfo(username: ${_this.username}, displayName: ${_this.displayName}, avatar: ${_this.avatar}, avatarMime: ${_this.avatarMime}, accountKey: ${_this.accountKey})';
}


}

/// @nodoc
abstract mixin class $ProfileInfoCopyWith<$Res>  {
  factory $ProfileInfoCopyWith(ProfileInfo value, $Res Function(ProfileInfo) _then) = _$ProfileInfoCopyWithImpl;
@useResult
$Res call({
 String username, String displayName, Uint8List? avatar, String avatarMime, String accountKey
});




}
/// @nodoc
class _$ProfileInfoCopyWithImpl<$Res>
    implements $ProfileInfoCopyWith<$Res> {
  _$ProfileInfoCopyWithImpl(this._self, this._then);

  final ProfileInfo _self;
  final $Res Function(ProfileInfo) _then;

/// Create a copy of ProfileInfo
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') @override $Res call({Object? username = null,Object? displayName = null,Object? avatar = freezed,Object? avatarMime = null,Object? accountKey = null,}) {
  return _then(ProfileInfo(
username: null == username ? _self.username : username // ignore: cast_nullable_to_non_nullable
as String,displayName: null == displayName ? _self.displayName : displayName // ignore: cast_nullable_to_non_nullable
as String,avatar: freezed == avatar ? _self.avatar : avatar // ignore: cast_nullable_to_non_nullable
as Uint8List?,avatarMime: null == avatarMime ? _self.avatarMime : avatarMime // ignore: cast_nullable_to_non_nullable
as String,accountKey: null == accountKey ? _self.accountKey : accountKey // ignore: cast_nullable_to_non_nullable
as String,
  ));
}

}


/// Adds pattern-matching-related methods to [ProfileInfo].
extension ProfileInfoPatterns on ProfileInfo {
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

@optionalTypeArgs TResult maybeMap<TResult extends Object?>(TResult Function( _ProfileInfo value)?  $default,{required TResult orElse(),}){
final _that = this;
switch (_that) {
case _ProfileInfo() when $default != null:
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

@optionalTypeArgs TResult map<TResult extends Object?>(TResult Function( _ProfileInfo value)  $default,){
final _that = this;
switch (_that) {
case _ProfileInfo():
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

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>(TResult? Function( _ProfileInfo value)?  $default,){
final _that = this;
switch (_that) {
case _ProfileInfo() when $default != null:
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

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>(TResult Function( String username,  String displayName,  Uint8List? avatar,  String avatarMime,  String accountKey)?  $default,{required TResult orElse(),}) {final _that = this;
switch (_that) {
case _ProfileInfo() when $default != null:
return $default(_that.username,_that.displayName,_that.avatar,_that.avatarMime,_that.accountKey);case _:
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

@optionalTypeArgs TResult when<TResult extends Object?>(TResult Function( String username,  String displayName,  Uint8List? avatar,  String avatarMime,  String accountKey)  $default,) {final _that = this;
switch (_that) {
case _ProfileInfo():
return $default(_that.username,_that.displayName,_that.avatar,_that.avatarMime,_that.accountKey);case _:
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

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>(TResult? Function( String username,  String displayName,  Uint8List? avatar,  String avatarMime,  String accountKey)?  $default,) {final _that = this;
switch (_that) {
case _ProfileInfo() when $default != null:
return $default(_that.username,_that.displayName,_that.avatar,_that.avatarMime,_that.accountKey);case _:
  return null;

}
}

}

/// @nodoc


class _ProfileInfo implements ProfileInfo {
  const _ProfileInfo({required this.username, required this.displayName, this.avatar, required this.avatarMime, required this.accountKey});
  

@override final  String username;
@override final  String displayName;
@override final  Uint8List? avatar;
@override final  String avatarMime;
@override final  String accountKey;

/// Create a copy of ProfileInfo
/// with the given fields replaced by the non-null parameter values.
@override @JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
_$ProfileInfoCopyWith<_ProfileInfo> get copyWith => __$ProfileInfoCopyWithImpl<_ProfileInfo>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is _ProfileInfo&&(identical(other.username, username) || other.username == username)&&(identical(other.displayName, displayName) || other.displayName == displayName)&&const DeepCollectionEquality().equals(other.avatar, avatar)&&(identical(other.avatarMime, avatarMime) || other.avatarMime == avatarMime)&&(identical(other.accountKey, accountKey) || other.accountKey == accountKey));
}


@override
int get hashCode {
    return Object.hash(runtimeType,username,displayName,const DeepCollectionEquality().hash(avatar),avatarMime,accountKey);
}

@override
String toString() {
    return 'ProfileInfo(username: $username, displayName: $displayName, avatar: $avatar, avatarMime: $avatarMime, accountKey: $accountKey)';
}


}

/// @nodoc
abstract mixin class _$ProfileInfoCopyWith<$Res> implements $ProfileInfoCopyWith<$Res> {
  factory _$ProfileInfoCopyWith(_ProfileInfo value, $Res Function(_ProfileInfo) _then) = __$ProfileInfoCopyWithImpl;
@override @useResult
$Res call({
 String username, String displayName, Uint8List? avatar, String avatarMime, String accountKey
});




}
/// @nodoc
class __$ProfileInfoCopyWithImpl<$Res>
    implements _$ProfileInfoCopyWith<$Res> {
  __$ProfileInfoCopyWithImpl(this._self, this._then);

  final _ProfileInfo _self;
  final $Res Function(_ProfileInfo) _then;

/// Create a copy of ProfileInfo
/// with the given fields replaced by the non-null parameter values.
@override @pragma('vm:prefer-inline') $Res call({Object? username = null,Object? displayName = null,Object? avatar = freezed,Object? avatarMime = null,Object? accountKey = null,}) {
  return _then(_ProfileInfo(
username: null == username ? _self.username : username // ignore: cast_nullable_to_non_nullable
as String,displayName: null == displayName ? _self.displayName : displayName // ignore: cast_nullable_to_non_nullable
as String,avatar: freezed == avatar ? _self.avatar : avatar // ignore: cast_nullable_to_non_nullable
as Uint8List?,avatarMime: null == avatarMime ? _self.avatarMime : avatarMime // ignore: cast_nullable_to_non_nullable
as String,accountKey: null == accountKey ? _self.accountKey : accountKey // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc
mixin _$UserCardInfo {

 ProfileInfo get profile; int get deviceCount; int get invalidDevices;
/// Create a copy of UserCardInfo
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$UserCardInfoCopyWith<UserCardInfo> get copyWith => _$UserCardInfoCopyWithImpl<UserCardInfo>(this as UserCardInfo, _$identity);



@override
bool operator ==(Object other) {
  final _this = this as UserCardInfo;
  return identical(this, other) || (other.runtimeType == runtimeType&&other is UserCardInfo&&(identical(other.profile, _this.profile) || other.profile == _this.profile)&&(identical(other.deviceCount, _this.deviceCount) || other.deviceCount == _this.deviceCount)&&(identical(other.invalidDevices, _this.invalidDevices) || other.invalidDevices == _this.invalidDevices));
}


@override
int get hashCode {
  final _this = this as UserCardInfo;
  return Object.hash(runtimeType,_this.profile,_this.deviceCount,_this.invalidDevices);
}

@override
String toString() {
  final _this = this as UserCardInfo;
  return 'UserCardInfo(profile: ${_this.profile}, deviceCount: ${_this.deviceCount}, invalidDevices: ${_this.invalidDevices})';
}


}

/// @nodoc
abstract mixin class $UserCardInfoCopyWith<$Res>  {
  factory $UserCardInfoCopyWith(UserCardInfo value, $Res Function(UserCardInfo) _then) = _$UserCardInfoCopyWithImpl;
@useResult
$Res call({
 ProfileInfo profile, int deviceCount, int invalidDevices
});


$ProfileInfoCopyWith<$Res> get profile;

}
/// @nodoc
class _$UserCardInfoCopyWithImpl<$Res>
    implements $UserCardInfoCopyWith<$Res> {
  _$UserCardInfoCopyWithImpl(this._self, this._then);

  final UserCardInfo _self;
  final $Res Function(UserCardInfo) _then;

/// Create a copy of UserCardInfo
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') @override $Res call({Object? profile = null,Object? deviceCount = null,Object? invalidDevices = null,}) {
  return _then(UserCardInfo(
profile: null == profile ? _self.profile : profile // ignore: cast_nullable_to_non_nullable
as ProfileInfo,deviceCount: null == deviceCount ? _self.deviceCount : deviceCount // ignore: cast_nullable_to_non_nullable
as int,invalidDevices: null == invalidDevices ? _self.invalidDevices : invalidDevices // ignore: cast_nullable_to_non_nullable
as int,
  ));
}
/// Create a copy of UserCardInfo
/// with the given fields replaced by the non-null parameter values.
@override
@pragma('vm:prefer-inline')
$ProfileInfoCopyWith<$Res> get profile {
  
  return $ProfileInfoCopyWith<$Res>(_self.profile, (value) {
    return _then(_self.copyWith(profile: value));
  });
}
}


/// Adds pattern-matching-related methods to [UserCardInfo].
extension UserCardInfoPatterns on UserCardInfo {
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

@optionalTypeArgs TResult maybeMap<TResult extends Object?>(TResult Function( _UserCardInfo value)?  $default,{required TResult orElse(),}){
final _that = this;
switch (_that) {
case _UserCardInfo() when $default != null:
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

@optionalTypeArgs TResult map<TResult extends Object?>(TResult Function( _UserCardInfo value)  $default,){
final _that = this;
switch (_that) {
case _UserCardInfo():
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

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>(TResult? Function( _UserCardInfo value)?  $default,){
final _that = this;
switch (_that) {
case _UserCardInfo() when $default != null:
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

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>(TResult Function( ProfileInfo profile,  int deviceCount,  int invalidDevices)?  $default,{required TResult orElse(),}) {final _that = this;
switch (_that) {
case _UserCardInfo() when $default != null:
return $default(_that.profile,_that.deviceCount,_that.invalidDevices);case _:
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

@optionalTypeArgs TResult when<TResult extends Object?>(TResult Function( ProfileInfo profile,  int deviceCount,  int invalidDevices)  $default,) {final _that = this;
switch (_that) {
case _UserCardInfo():
return $default(_that.profile,_that.deviceCount,_that.invalidDevices);case _:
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

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>(TResult? Function( ProfileInfo profile,  int deviceCount,  int invalidDevices)?  $default,) {final _that = this;
switch (_that) {
case _UserCardInfo() when $default != null:
return $default(_that.profile,_that.deviceCount,_that.invalidDevices);case _:
  return null;

}
}

}

/// @nodoc


class _UserCardInfo implements UserCardInfo {
  const _UserCardInfo({required this.profile, required this.deviceCount, required this.invalidDevices});
  

@override final  ProfileInfo profile;
@override final  int deviceCount;
@override final  int invalidDevices;

/// Create a copy of UserCardInfo
/// with the given fields replaced by the non-null parameter values.
@override @JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
_$UserCardInfoCopyWith<_UserCardInfo> get copyWith => __$UserCardInfoCopyWithImpl<_UserCardInfo>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is _UserCardInfo&&(identical(other.profile, profile) || other.profile == profile)&&(identical(other.deviceCount, deviceCount) || other.deviceCount == deviceCount)&&(identical(other.invalidDevices, invalidDevices) || other.invalidDevices == invalidDevices));
}


@override
int get hashCode {
    return Object.hash(runtimeType,profile,deviceCount,invalidDevices);
}

@override
String toString() {
    return 'UserCardInfo(profile: $profile, deviceCount: $deviceCount, invalidDevices: $invalidDevices)';
}


}

/// @nodoc
abstract mixin class _$UserCardInfoCopyWith<$Res> implements $UserCardInfoCopyWith<$Res> {
  factory _$UserCardInfoCopyWith(_UserCardInfo value, $Res Function(_UserCardInfo) _then) = __$UserCardInfoCopyWithImpl;
@override @useResult
$Res call({
 ProfileInfo profile, int deviceCount, int invalidDevices
});


@override $ProfileInfoCopyWith<$Res> get profile;

}
/// @nodoc
class __$UserCardInfoCopyWithImpl<$Res>
    implements _$UserCardInfoCopyWith<$Res> {
  __$UserCardInfoCopyWithImpl(this._self, this._then);

  final _UserCardInfo _self;
  final $Res Function(_UserCardInfo) _then;

/// Create a copy of UserCardInfo
/// with the given fields replaced by the non-null parameter values.
@override @pragma('vm:prefer-inline') $Res call({Object? profile = null,Object? deviceCount = null,Object? invalidDevices = null,}) {
  return _then(_UserCardInfo(
profile: null == profile ? _self.profile : profile // ignore: cast_nullable_to_non_nullable
as ProfileInfo,deviceCount: null == deviceCount ? _self.deviceCount : deviceCount // ignore: cast_nullable_to_non_nullable
as int,invalidDevices: null == invalidDevices ? _self.invalidDevices : invalidDevices // ignore: cast_nullable_to_non_nullable
as int,
  ));
}

/// Create a copy of UserCardInfo
/// with the given fields replaced by the non-null parameter values.
@override
@pragma('vm:prefer-inline')
$ProfileInfoCopyWith<$Res> get profile {
  
  return $ProfileInfoCopyWith<$Res>(_self.profile, (value) {
    return _then(_self.copyWith(profile: value));
  });
}
}

// dart format on
