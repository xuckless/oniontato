// GENERATED CODE - DO NOT MODIFY BY HAND
// coverage:ignore-file
// ignore_for_file: type=lint, type=warning, deprecated_member_use, deprecated_member_use_from_same_package
// ignore_for_file: unused_element, deprecated_member_use, deprecated_member_use_from_same_package, use_function_type_syntax_for_parameters, unnecessary_const, avoid_init_to_null, invalid_override_different_default_values_named, prefer_expression_function_bodies, annotate_overrides, invalid_annotation_target, unnecessary_question_mark

part of 'devices.dart';

// **************************************************************************
// FreezedGenerator
// **************************************************************************

// GENERATED CODE - DO NOT MODIFY BY HAND
// dart format off
T _$identity<T>(T value) => value;
/// @nodoc
mixin _$DevicesState {

 List<DeviceInfo> get items; bool get loading; String? get error;
/// Create a copy of DevicesState
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$DevicesStateCopyWith<DevicesState> get copyWith => _$DevicesStateCopyWithImpl<DevicesState>(this as DevicesState, _$identity);



@override
bool operator ==(Object other) {
  final _this = this as DevicesState;
  return identical(this, other) || (other.runtimeType == runtimeType&&other is DevicesState&&const DeepCollectionEquality().equals(other.items, _this.items)&&(identical(other.loading, _this.loading) || other.loading == _this.loading)&&(identical(other.error, _this.error) || other.error == _this.error));
}


@override
int get hashCode {
  final _this = this as DevicesState;
  return Object.hash(runtimeType,const DeepCollectionEquality().hash(_this.items),_this.loading,_this.error);
}

@override
String toString() {
  final _this = this as DevicesState;
  return 'DevicesState(items: ${_this.items}, loading: ${_this.loading}, error: ${_this.error})';
}


}

/// @nodoc
abstract mixin class $DevicesStateCopyWith<$Res>  {
  factory $DevicesStateCopyWith(DevicesState value, $Res Function(DevicesState) _then) = _$DevicesStateCopyWithImpl;
@useResult
$Res call({
 List<DeviceInfo> items, bool loading, String? error
});




}
/// @nodoc
class _$DevicesStateCopyWithImpl<$Res>
    implements $DevicesStateCopyWith<$Res> {
  _$DevicesStateCopyWithImpl(this._self, this._then);

  final DevicesState _self;
  final $Res Function(DevicesState) _then;

/// Create a copy of DevicesState
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') @override $Res call({Object? items = null,Object? loading = null,Object? error = freezed,}) {
  return _then(DevicesState(
items: null == items ? _self.items : items // ignore: cast_nullable_to_non_nullable
as List<DeviceInfo>,loading: null == loading ? _self.loading : loading // ignore: cast_nullable_to_non_nullable
as bool,error: freezed == error ? _self.error : error // ignore: cast_nullable_to_non_nullable
as String?,
  ));
}

}


/// Adds pattern-matching-related methods to [DevicesState].
extension DevicesStatePatterns on DevicesState {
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

@optionalTypeArgs TResult maybeMap<TResult extends Object?>(TResult Function( _DevicesState value)?  $default,{required TResult orElse(),}){
final _that = this;
switch (_that) {
case _DevicesState() when $default != null:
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

@optionalTypeArgs TResult map<TResult extends Object?>(TResult Function( _DevicesState value)  $default,){
final _that = this;
switch (_that) {
case _DevicesState():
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

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>(TResult? Function( _DevicesState value)?  $default,){
final _that = this;
switch (_that) {
case _DevicesState() when $default != null:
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

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>(TResult Function( List<DeviceInfo> items,  bool loading,  String? error)?  $default,{required TResult orElse(),}) {final _that = this;
switch (_that) {
case _DevicesState() when $default != null:
return $default(_that.items,_that.loading,_that.error);case _:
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

@optionalTypeArgs TResult when<TResult extends Object?>(TResult Function( List<DeviceInfo> items,  bool loading,  String? error)  $default,) {final _that = this;
switch (_that) {
case _DevicesState():
return $default(_that.items,_that.loading,_that.error);case _:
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

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>(TResult? Function( List<DeviceInfo> items,  bool loading,  String? error)?  $default,) {final _that = this;
switch (_that) {
case _DevicesState() when $default != null:
return $default(_that.items,_that.loading,_that.error);case _:
  return null;

}
}

}

/// @nodoc


class _DevicesState implements DevicesState {
  const _DevicesState({ List<DeviceInfo> items = const <DeviceInfo>[], this.loading = false, this.error}): _items = items;
  

 final  List<DeviceInfo> _items;
@override@JsonKey() List<DeviceInfo> get items {
  if (_items is EqualUnmodifiableListView) return _items;
  // ignore: implicit_dynamic_type
  return EqualUnmodifiableListView(_items);
}

@override@JsonKey() final  bool loading;
@override final  String? error;

/// Create a copy of DevicesState
/// with the given fields replaced by the non-null parameter values.
@override @JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
_$DevicesStateCopyWith<_DevicesState> get copyWith => __$DevicesStateCopyWithImpl<_DevicesState>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is _DevicesState&&const DeepCollectionEquality().equals(other.items, _items)&&(identical(other.loading, loading) || other.loading == loading)&&(identical(other.error, error) || other.error == error));
}


@override
int get hashCode {
    return Object.hash(runtimeType,const DeepCollectionEquality().hash(_items),loading,error);
}

@override
String toString() {
    return 'DevicesState(items: $items, loading: $loading, error: $error)';
}


}

/// @nodoc
abstract mixin class _$DevicesStateCopyWith<$Res> implements $DevicesStateCopyWith<$Res> {
  factory _$DevicesStateCopyWith(_DevicesState value, $Res Function(_DevicesState) _then) = __$DevicesStateCopyWithImpl;
@override @useResult
$Res call({
 List<DeviceInfo> items, bool loading, String? error
});




}
/// @nodoc
class __$DevicesStateCopyWithImpl<$Res>
    implements _$DevicesStateCopyWith<$Res> {
  __$DevicesStateCopyWithImpl(this._self, this._then);

  final _DevicesState _self;
  final $Res Function(_DevicesState) _then;

/// Create a copy of DevicesState
/// with the given fields replaced by the non-null parameter values.
@override @pragma('vm:prefer-inline') $Res call({Object? items = null,Object? loading = null,Object? error = freezed,}) {
  return _then(_DevicesState(
items: null == items ? _self._items : items // ignore: cast_nullable_to_non_nullable
as List<DeviceInfo>,loading: null == loading ? _self.loading : loading // ignore: cast_nullable_to_non_nullable
as bool,error: freezed == error ? _self.error : error // ignore: cast_nullable_to_non_nullable
as String?,
  ));
}


}

// dart format on
