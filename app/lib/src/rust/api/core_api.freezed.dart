// GENERATED CODE - DO NOT MODIFY BY HAND
// coverage:ignore-file
// ignore_for_file: type=lint, type=warning, deprecated_member_use, deprecated_member_use_from_same_package
// ignore_for_file: unused_element, deprecated_member_use, deprecated_member_use_from_same_package, use_function_type_syntax_for_parameters, unnecessary_const, avoid_init_to_null, invalid_override_different_default_values_named, prefer_expression_function_bodies, annotate_overrides, invalid_annotation_target, unnecessary_question_mark

part of 'core_api.dart';

// **************************************************************************
// FreezedGenerator
// **************************************************************************

// GENERATED CODE - DO NOT MODIFY BY HAND
// dart format off
T _$identity<T>(T value) => value;
/// @nodoc
mixin _$CoreError {

 String get field0;
/// Create a copy of CoreError
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$CoreErrorCopyWith<CoreError> get copyWith => _$CoreErrorCopyWithImpl<CoreError>(this as CoreError, _$identity);



@override
bool operator ==(Object other) {
  final _this = this as CoreError;
  return identical(this, other) || (other.runtimeType == runtimeType&&other is CoreError&&(identical(other.field0, _this.field0) || other.field0 == _this.field0));
}


@override
int get hashCode {
  final _this = this as CoreError;
  return Object.hash(runtimeType,_this.field0);
}

@override
String toString() {
  final _this = this as CoreError;
  return 'CoreError(field0: ${_this.field0})';
}


}

/// @nodoc
abstract mixin class $CoreErrorCopyWith<$Res>  {
  factory $CoreErrorCopyWith(CoreError value, $Res Function(CoreError) _then) = _$CoreErrorCopyWithImpl;
@useResult
$Res call({
 String field0
});




}
/// @nodoc
class _$CoreErrorCopyWithImpl<$Res>
    implements $CoreErrorCopyWith<$Res> {
  _$CoreErrorCopyWithImpl(this._self, this._then);

  final CoreError _self;
  final $Res Function(CoreError) _then;

/// Create a copy of CoreError
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') @override $Res call({Object? field0 = null,}) {
  return _then(_self.copyWith(
field0: null == field0 ? _self.field0 : field0 // ignore: cast_nullable_to_non_nullable
as String,
  ));
}

}


/// Adds pattern-matching-related methods to [CoreError].
extension CoreErrorPatterns on CoreError {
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

@optionalTypeArgs TResult maybeMap<TResult extends Object?>({TResult Function( CoreError_InvalidInput value)?  invalidInput,TResult Function( CoreError_State value)?  state,TResult Function( CoreError_Storage value)?  storage,TResult Function( CoreError_Crypto value)?  crypto,required TResult orElse(),}){
final _that = this;
switch (_that) {
case CoreError_InvalidInput() when invalidInput != null:
return invalidInput(_that);case CoreError_State() when state != null:
return state(_that);case CoreError_Storage() when storage != null:
return storage(_that);case CoreError_Crypto() when crypto != null:
return crypto(_that);case _:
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

@optionalTypeArgs TResult map<TResult extends Object?>({required TResult Function( CoreError_InvalidInput value)  invalidInput,required TResult Function( CoreError_State value)  state,required TResult Function( CoreError_Storage value)  storage,required TResult Function( CoreError_Crypto value)  crypto,}){
final _that = this;
switch (_that) {
case CoreError_InvalidInput():
return invalidInput(_that);case CoreError_State():
return state(_that);case CoreError_Storage():
return storage(_that);case CoreError_Crypto():
return crypto(_that);}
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

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>({TResult? Function( CoreError_InvalidInput value)?  invalidInput,TResult? Function( CoreError_State value)?  state,TResult? Function( CoreError_Storage value)?  storage,TResult? Function( CoreError_Crypto value)?  crypto,}){
final _that = this;
switch (_that) {
case CoreError_InvalidInput() when invalidInput != null:
return invalidInput(_that);case CoreError_State() when state != null:
return state(_that);case CoreError_Storage() when storage != null:
return storage(_that);case CoreError_Crypto() when crypto != null:
return crypto(_that);case _:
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

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>({TResult Function( String field0)?  invalidInput,TResult Function( String field0)?  state,TResult Function( String field0)?  storage,TResult Function( String field0)?  crypto,required TResult orElse(),}) {final _that = this;
switch (_that) {
case CoreError_InvalidInput() when invalidInput != null:
return invalidInput(_that.field0);case CoreError_State() when state != null:
return state(_that.field0);case CoreError_Storage() when storage != null:
return storage(_that.field0);case CoreError_Crypto() when crypto != null:
return crypto(_that.field0);case _:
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

@optionalTypeArgs TResult when<TResult extends Object?>({required TResult Function( String field0)  invalidInput,required TResult Function( String field0)  state,required TResult Function( String field0)  storage,required TResult Function( String field0)  crypto,}) {final _that = this;
switch (_that) {
case CoreError_InvalidInput():
return invalidInput(_that.field0);case CoreError_State():
return state(_that.field0);case CoreError_Storage():
return storage(_that.field0);case CoreError_Crypto():
return crypto(_that.field0);}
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

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>({TResult? Function( String field0)?  invalidInput,TResult? Function( String field0)?  state,TResult? Function( String field0)?  storage,TResult? Function( String field0)?  crypto,}) {final _that = this;
switch (_that) {
case CoreError_InvalidInput() when invalidInput != null:
return invalidInput(_that.field0);case CoreError_State() when state != null:
return state(_that.field0);case CoreError_Storage() when storage != null:
return storage(_that.field0);case CoreError_Crypto() when crypto != null:
return crypto(_that.field0);case _:
  return null;

}
}

}

/// @nodoc


class CoreError_InvalidInput extends CoreError {
  const CoreError_InvalidInput(this.field0): super._();
  

@override final  String field0;

/// Create a copy of CoreError
/// with the given fields replaced by the non-null parameter values.
@override @JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$CoreError_InvalidInputCopyWith<CoreError_InvalidInput> get copyWith => _$CoreError_InvalidInputCopyWithImpl<CoreError_InvalidInput>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is CoreError_InvalidInput&&(identical(other.field0, field0) || other.field0 == field0));
}


@override
int get hashCode {
    return Object.hash(runtimeType,field0);
}

@override
String toString() {
    return 'CoreError.invalidInput(field0: $field0)';
}


}

/// @nodoc
abstract mixin class $CoreError_InvalidInputCopyWith<$Res> implements $CoreErrorCopyWith<$Res> {
  factory $CoreError_InvalidInputCopyWith(CoreError_InvalidInput value, $Res Function(CoreError_InvalidInput) _then) = _$CoreError_InvalidInputCopyWithImpl;
@override @useResult
$Res call({
 String field0
});




}
/// @nodoc
class _$CoreError_InvalidInputCopyWithImpl<$Res>
    implements $CoreError_InvalidInputCopyWith<$Res> {
  _$CoreError_InvalidInputCopyWithImpl(this._self, this._then);

  final CoreError_InvalidInput _self;
  final $Res Function(CoreError_InvalidInput) _then;

/// Create a copy of CoreError
/// with the given fields replaced by the non-null parameter values.
@override @pragma('vm:prefer-inline') $Res call({Object? field0 = null,}) {
  return _then(CoreError_InvalidInput(
null == field0 ? _self.field0 : field0 // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class CoreError_State extends CoreError {
  const CoreError_State(this.field0): super._();
  

@override final  String field0;

/// Create a copy of CoreError
/// with the given fields replaced by the non-null parameter values.
@override @JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$CoreError_StateCopyWith<CoreError_State> get copyWith => _$CoreError_StateCopyWithImpl<CoreError_State>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is CoreError_State&&(identical(other.field0, field0) || other.field0 == field0));
}


@override
int get hashCode {
    return Object.hash(runtimeType,field0);
}

@override
String toString() {
    return 'CoreError.state(field0: $field0)';
}


}

/// @nodoc
abstract mixin class $CoreError_StateCopyWith<$Res> implements $CoreErrorCopyWith<$Res> {
  factory $CoreError_StateCopyWith(CoreError_State value, $Res Function(CoreError_State) _then) = _$CoreError_StateCopyWithImpl;
@override @useResult
$Res call({
 String field0
});




}
/// @nodoc
class _$CoreError_StateCopyWithImpl<$Res>
    implements $CoreError_StateCopyWith<$Res> {
  _$CoreError_StateCopyWithImpl(this._self, this._then);

  final CoreError_State _self;
  final $Res Function(CoreError_State) _then;

/// Create a copy of CoreError
/// with the given fields replaced by the non-null parameter values.
@override @pragma('vm:prefer-inline') $Res call({Object? field0 = null,}) {
  return _then(CoreError_State(
null == field0 ? _self.field0 : field0 // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class CoreError_Storage extends CoreError {
  const CoreError_Storage(this.field0): super._();
  

@override final  String field0;

/// Create a copy of CoreError
/// with the given fields replaced by the non-null parameter values.
@override @JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$CoreError_StorageCopyWith<CoreError_Storage> get copyWith => _$CoreError_StorageCopyWithImpl<CoreError_Storage>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is CoreError_Storage&&(identical(other.field0, field0) || other.field0 == field0));
}


@override
int get hashCode {
    return Object.hash(runtimeType,field0);
}

@override
String toString() {
    return 'CoreError.storage(field0: $field0)';
}


}

/// @nodoc
abstract mixin class $CoreError_StorageCopyWith<$Res> implements $CoreErrorCopyWith<$Res> {
  factory $CoreError_StorageCopyWith(CoreError_Storage value, $Res Function(CoreError_Storage) _then) = _$CoreError_StorageCopyWithImpl;
@override @useResult
$Res call({
 String field0
});




}
/// @nodoc
class _$CoreError_StorageCopyWithImpl<$Res>
    implements $CoreError_StorageCopyWith<$Res> {
  _$CoreError_StorageCopyWithImpl(this._self, this._then);

  final CoreError_Storage _self;
  final $Res Function(CoreError_Storage) _then;

/// Create a copy of CoreError
/// with the given fields replaced by the non-null parameter values.
@override @pragma('vm:prefer-inline') $Res call({Object? field0 = null,}) {
  return _then(CoreError_Storage(
null == field0 ? _self.field0 : field0 // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class CoreError_Crypto extends CoreError {
  const CoreError_Crypto(this.field0): super._();
  

@override final  String field0;

/// Create a copy of CoreError
/// with the given fields replaced by the non-null parameter values.
@override @JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$CoreError_CryptoCopyWith<CoreError_Crypto> get copyWith => _$CoreError_CryptoCopyWithImpl<CoreError_Crypto>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is CoreError_Crypto&&(identical(other.field0, field0) || other.field0 == field0));
}


@override
int get hashCode {
    return Object.hash(runtimeType,field0);
}

@override
String toString() {
    return 'CoreError.crypto(field0: $field0)';
}


}

/// @nodoc
abstract mixin class $CoreError_CryptoCopyWith<$Res> implements $CoreErrorCopyWith<$Res> {
  factory $CoreError_CryptoCopyWith(CoreError_Crypto value, $Res Function(CoreError_Crypto) _then) = _$CoreError_CryptoCopyWithImpl;
@override @useResult
$Res call({
 String field0
});




}
/// @nodoc
class _$CoreError_CryptoCopyWithImpl<$Res>
    implements $CoreError_CryptoCopyWith<$Res> {
  _$CoreError_CryptoCopyWithImpl(this._self, this._then);

  final CoreError_Crypto _self;
  final $Res Function(CoreError_Crypto) _then;

/// Create a copy of CoreError
/// with the given fields replaced by the non-null parameter values.
@override @pragma('vm:prefer-inline') $Res call({Object? field0 = null,}) {
  return _then(CoreError_Crypto(
null == field0 ? _self.field0 : field0 // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

// dart format on
