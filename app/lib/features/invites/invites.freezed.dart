// GENERATED CODE - DO NOT MODIFY BY HAND
// coverage:ignore-file
// ignore_for_file: type=lint, type=warning, deprecated_member_use, deprecated_member_use_from_same_package
// ignore_for_file: unused_element, deprecated_member_use, deprecated_member_use_from_same_package, use_function_type_syntax_for_parameters, unnecessary_const, avoid_init_to_null, invalid_override_different_default_values_named, prefer_expression_function_bodies, annotate_overrides, invalid_annotation_target, unnecessary_question_mark

part of 'invites.dart';

// **************************************************************************
// FreezedGenerator
// **************************************************************************

// GENERATED CODE - DO NOT MODIFY BY HAND
// dart format off
T _$identity<T>(T value) => value;
/// @nodoc
mixin _$InvitesState {

 List<InviteInfo> get items;/// The code of the invite just created; shown once, then forgotten.
 String? get lastCode; bool get loading; String? get error;
/// Create a copy of InvitesState
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$InvitesStateCopyWith<InvitesState> get copyWith => _$InvitesStateCopyWithImpl<InvitesState>(this as InvitesState, _$identity);



@override
bool operator ==(Object other) {
  final _this = this as InvitesState;
  return identical(this, other) || (other.runtimeType == runtimeType&&other is InvitesState&&const DeepCollectionEquality().equals(other.items, _this.items)&&(identical(other.lastCode, _this.lastCode) || other.lastCode == _this.lastCode)&&(identical(other.loading, _this.loading) || other.loading == _this.loading)&&(identical(other.error, _this.error) || other.error == _this.error));
}


@override
int get hashCode {
  final _this = this as InvitesState;
  return Object.hash(runtimeType,const DeepCollectionEquality().hash(_this.items),_this.lastCode,_this.loading,_this.error);
}

@override
String toString() {
  final _this = this as InvitesState;
  return 'InvitesState(items: ${_this.items}, lastCode: ${_this.lastCode}, loading: ${_this.loading}, error: ${_this.error})';
}


}

/// @nodoc
abstract mixin class $InvitesStateCopyWith<$Res>  {
  factory $InvitesStateCopyWith(InvitesState value, $Res Function(InvitesState) _then) = _$InvitesStateCopyWithImpl;
@useResult
$Res call({
 List<InviteInfo> items, String? lastCode, bool loading, String? error
});




}
/// @nodoc
class _$InvitesStateCopyWithImpl<$Res>
    implements $InvitesStateCopyWith<$Res> {
  _$InvitesStateCopyWithImpl(this._self, this._then);

  final InvitesState _self;
  final $Res Function(InvitesState) _then;

/// Create a copy of InvitesState
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') @override $Res call({Object? items = null,Object? lastCode = freezed,Object? loading = null,Object? error = freezed,}) {
  return _then(InvitesState(
items: null == items ? _self.items : items // ignore: cast_nullable_to_non_nullable
as List<InviteInfo>,lastCode: freezed == lastCode ? _self.lastCode : lastCode // ignore: cast_nullable_to_non_nullable
as String?,loading: null == loading ? _self.loading : loading // ignore: cast_nullable_to_non_nullable
as bool,error: freezed == error ? _self.error : error // ignore: cast_nullable_to_non_nullable
as String?,
  ));
}

}


/// Adds pattern-matching-related methods to [InvitesState].
extension InvitesStatePatterns on InvitesState {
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

@optionalTypeArgs TResult maybeMap<TResult extends Object?>(TResult Function( _InvitesState value)?  $default,{required TResult orElse(),}){
final _that = this;
switch (_that) {
case _InvitesState() when $default != null:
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

@optionalTypeArgs TResult map<TResult extends Object?>(TResult Function( _InvitesState value)  $default,){
final _that = this;
switch (_that) {
case _InvitesState():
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

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>(TResult? Function( _InvitesState value)?  $default,){
final _that = this;
switch (_that) {
case _InvitesState() when $default != null:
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

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>(TResult Function( List<InviteInfo> items,  String? lastCode,  bool loading,  String? error)?  $default,{required TResult orElse(),}) {final _that = this;
switch (_that) {
case _InvitesState() when $default != null:
return $default(_that.items,_that.lastCode,_that.loading,_that.error);case _:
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

@optionalTypeArgs TResult when<TResult extends Object?>(TResult Function( List<InviteInfo> items,  String? lastCode,  bool loading,  String? error)  $default,) {final _that = this;
switch (_that) {
case _InvitesState():
return $default(_that.items,_that.lastCode,_that.loading,_that.error);case _:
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

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>(TResult? Function( List<InviteInfo> items,  String? lastCode,  bool loading,  String? error)?  $default,) {final _that = this;
switch (_that) {
case _InvitesState() when $default != null:
return $default(_that.items,_that.lastCode,_that.loading,_that.error);case _:
  return null;

}
}

}

/// @nodoc


class _InvitesState implements InvitesState {
  const _InvitesState({ List<InviteInfo> items = const <InviteInfo>[], this.lastCode, this.loading = false, this.error}): _items = items;
  

 final  List<InviteInfo> _items;
@override@JsonKey() List<InviteInfo> get items {
  if (_items is EqualUnmodifiableListView) return _items;
  // ignore: implicit_dynamic_type
  return EqualUnmodifiableListView(_items);
}

/// The code of the invite just created; shown once, then forgotten.
@override final  String? lastCode;
@override@JsonKey() final  bool loading;
@override final  String? error;

/// Create a copy of InvitesState
/// with the given fields replaced by the non-null parameter values.
@override @JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
_$InvitesStateCopyWith<_InvitesState> get copyWith => __$InvitesStateCopyWithImpl<_InvitesState>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is _InvitesState&&const DeepCollectionEquality().equals(other.items, _items)&&(identical(other.lastCode, lastCode) || other.lastCode == lastCode)&&(identical(other.loading, loading) || other.loading == loading)&&(identical(other.error, error) || other.error == error));
}


@override
int get hashCode {
    return Object.hash(runtimeType,const DeepCollectionEquality().hash(_items),lastCode,loading,error);
}

@override
String toString() {
    return 'InvitesState(items: $items, lastCode: $lastCode, loading: $loading, error: $error)';
}


}

/// @nodoc
abstract mixin class _$InvitesStateCopyWith<$Res> implements $InvitesStateCopyWith<$Res> {
  factory _$InvitesStateCopyWith(_InvitesState value, $Res Function(_InvitesState) _then) = __$InvitesStateCopyWithImpl;
@override @useResult
$Res call({
 List<InviteInfo> items, String? lastCode, bool loading, String? error
});




}
/// @nodoc
class __$InvitesStateCopyWithImpl<$Res>
    implements _$InvitesStateCopyWith<$Res> {
  __$InvitesStateCopyWithImpl(this._self, this._then);

  final _InvitesState _self;
  final $Res Function(_InvitesState) _then;

/// Create a copy of InvitesState
/// with the given fields replaced by the non-null parameter values.
@override @pragma('vm:prefer-inline') $Res call({Object? items = null,Object? lastCode = freezed,Object? loading = null,Object? error = freezed,}) {
  return _then(_InvitesState(
items: null == items ? _self._items : items // ignore: cast_nullable_to_non_nullable
as List<InviteInfo>,lastCode: freezed == lastCode ? _self.lastCode : lastCode // ignore: cast_nullable_to_non_nullable
as String?,loading: null == loading ? _self.loading : loading // ignore: cast_nullable_to_non_nullable
as bool,error: freezed == error ? _self.error : error // ignore: cast_nullable_to_non_nullable
as String?,
  ));
}


}

// dart format on
