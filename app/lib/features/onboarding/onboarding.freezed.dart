// GENERATED CODE - DO NOT MODIFY BY HAND
// coverage:ignore-file
// ignore_for_file: type=lint, type=warning, deprecated_member_use, deprecated_member_use_from_same_package
// ignore_for_file: unused_element, deprecated_member_use, deprecated_member_use_from_same_package, use_function_type_syntax_for_parameters, unnecessary_const, avoid_init_to_null, invalid_override_different_default_values_named, prefer_expression_function_bodies, annotate_overrides, invalid_annotation_target, unnecessary_question_mark

part of 'onboarding.dart';

// **************************************************************************
// FreezedGenerator
// **************************************************************************

// GENERATED CODE - DO NOT MODIFY BY HAND
// dart format off
T _$identity<T>(T value) => value;
/// @nodoc
mixin _$OnboardingState {

 bool get checkingServer; String? get serverError; bool get registering; String? get registerError; RegisterField? get registerErrorField;
/// Create a copy of OnboardingState
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$OnboardingStateCopyWith<OnboardingState> get copyWith => _$OnboardingStateCopyWithImpl<OnboardingState>(this as OnboardingState, _$identity);



@override
bool operator ==(Object other) {
  final _this = this as OnboardingState;
  return identical(this, other) || (other.runtimeType == runtimeType&&other is OnboardingState&&(identical(other.checkingServer, _this.checkingServer) || other.checkingServer == _this.checkingServer)&&(identical(other.serverError, _this.serverError) || other.serverError == _this.serverError)&&(identical(other.registering, _this.registering) || other.registering == _this.registering)&&(identical(other.registerError, _this.registerError) || other.registerError == _this.registerError)&&(identical(other.registerErrorField, _this.registerErrorField) || other.registerErrorField == _this.registerErrorField));
}


@override
int get hashCode {
  final _this = this as OnboardingState;
  return Object.hash(runtimeType,_this.checkingServer,_this.serverError,_this.registering,_this.registerError,_this.registerErrorField);
}

@override
String toString() {
  final _this = this as OnboardingState;
  return 'OnboardingState(checkingServer: ${_this.checkingServer}, serverError: ${_this.serverError}, registering: ${_this.registering}, registerError: ${_this.registerError}, registerErrorField: ${_this.registerErrorField})';
}


}

/// @nodoc
abstract mixin class $OnboardingStateCopyWith<$Res>  {
  factory $OnboardingStateCopyWith(OnboardingState value, $Res Function(OnboardingState) _then) = _$OnboardingStateCopyWithImpl;
@useResult
$Res call({
 bool checkingServer, String? serverError, bool registering, String? registerError, RegisterField? registerErrorField
});




}
/// @nodoc
class _$OnboardingStateCopyWithImpl<$Res>
    implements $OnboardingStateCopyWith<$Res> {
  _$OnboardingStateCopyWithImpl(this._self, this._then);

  final OnboardingState _self;
  final $Res Function(OnboardingState) _then;

/// Create a copy of OnboardingState
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') @override $Res call({Object? checkingServer = null,Object? serverError = freezed,Object? registering = null,Object? registerError = freezed,Object? registerErrorField = freezed,}) {
  return _then(OnboardingState(
checkingServer: null == checkingServer ? _self.checkingServer : checkingServer // ignore: cast_nullable_to_non_nullable
as bool,serverError: freezed == serverError ? _self.serverError : serverError // ignore: cast_nullable_to_non_nullable
as String?,registering: null == registering ? _self.registering : registering // ignore: cast_nullable_to_non_nullable
as bool,registerError: freezed == registerError ? _self.registerError : registerError // ignore: cast_nullable_to_non_nullable
as String?,registerErrorField: freezed == registerErrorField ? _self.registerErrorField : registerErrorField // ignore: cast_nullable_to_non_nullable
as RegisterField?,
  ));
}

}


/// Adds pattern-matching-related methods to [OnboardingState].
extension OnboardingStatePatterns on OnboardingState {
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

@optionalTypeArgs TResult maybeMap<TResult extends Object?>(TResult Function( _OnboardingState value)?  $default,{required TResult orElse(),}){
final _that = this;
switch (_that) {
case _OnboardingState() when $default != null:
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

@optionalTypeArgs TResult map<TResult extends Object?>(TResult Function( _OnboardingState value)  $default,){
final _that = this;
switch (_that) {
case _OnboardingState():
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

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>(TResult? Function( _OnboardingState value)?  $default,){
final _that = this;
switch (_that) {
case _OnboardingState() when $default != null:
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

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>(TResult Function( bool checkingServer,  String? serverError,  bool registering,  String? registerError,  RegisterField? registerErrorField)?  $default,{required TResult orElse(),}) {final _that = this;
switch (_that) {
case _OnboardingState() when $default != null:
return $default(_that.checkingServer,_that.serverError,_that.registering,_that.registerError,_that.registerErrorField);case _:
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

@optionalTypeArgs TResult when<TResult extends Object?>(TResult Function( bool checkingServer,  String? serverError,  bool registering,  String? registerError,  RegisterField? registerErrorField)  $default,) {final _that = this;
switch (_that) {
case _OnboardingState():
return $default(_that.checkingServer,_that.serverError,_that.registering,_that.registerError,_that.registerErrorField);case _:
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

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>(TResult? Function( bool checkingServer,  String? serverError,  bool registering,  String? registerError,  RegisterField? registerErrorField)?  $default,) {final _that = this;
switch (_that) {
case _OnboardingState() when $default != null:
return $default(_that.checkingServer,_that.serverError,_that.registering,_that.registerError,_that.registerErrorField);case _:
  return null;

}
}

}

/// @nodoc


class _OnboardingState implements OnboardingState {
  const _OnboardingState({this.checkingServer = false, this.serverError, this.registering = false, this.registerError, this.registerErrorField});
  

@override@JsonKey() final  bool checkingServer;
@override final  String? serverError;
@override@JsonKey() final  bool registering;
@override final  String? registerError;
@override final  RegisterField? registerErrorField;

/// Create a copy of OnboardingState
/// with the given fields replaced by the non-null parameter values.
@override @JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
_$OnboardingStateCopyWith<_OnboardingState> get copyWith => __$OnboardingStateCopyWithImpl<_OnboardingState>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is _OnboardingState&&(identical(other.checkingServer, checkingServer) || other.checkingServer == checkingServer)&&(identical(other.serverError, serverError) || other.serverError == serverError)&&(identical(other.registering, registering) || other.registering == registering)&&(identical(other.registerError, registerError) || other.registerError == registerError)&&(identical(other.registerErrorField, registerErrorField) || other.registerErrorField == registerErrorField));
}


@override
int get hashCode {
    return Object.hash(runtimeType,checkingServer,serverError,registering,registerError,registerErrorField);
}

@override
String toString() {
    return 'OnboardingState(checkingServer: $checkingServer, serverError: $serverError, registering: $registering, registerError: $registerError, registerErrorField: $registerErrorField)';
}


}

/// @nodoc
abstract mixin class _$OnboardingStateCopyWith<$Res> implements $OnboardingStateCopyWith<$Res> {
  factory _$OnboardingStateCopyWith(_OnboardingState value, $Res Function(_OnboardingState) _then) = __$OnboardingStateCopyWithImpl;
@override @useResult
$Res call({
 bool checkingServer, String? serverError, bool registering, String? registerError, RegisterField? registerErrorField
});




}
/// @nodoc
class __$OnboardingStateCopyWithImpl<$Res>
    implements _$OnboardingStateCopyWith<$Res> {
  __$OnboardingStateCopyWithImpl(this._self, this._then);

  final _OnboardingState _self;
  final $Res Function(_OnboardingState) _then;

/// Create a copy of OnboardingState
/// with the given fields replaced by the non-null parameter values.
@override @pragma('vm:prefer-inline') $Res call({Object? checkingServer = null,Object? serverError = freezed,Object? registering = null,Object? registerError = freezed,Object? registerErrorField = freezed,}) {
  return _then(_OnboardingState(
checkingServer: null == checkingServer ? _self.checkingServer : checkingServer // ignore: cast_nullable_to_non_nullable
as bool,serverError: freezed == serverError ? _self.serverError : serverError // ignore: cast_nullable_to_non_nullable
as String?,registering: null == registering ? _self.registering : registering // ignore: cast_nullable_to_non_nullable
as bool,registerError: freezed == registerError ? _self.registerError : registerError // ignore: cast_nullable_to_non_nullable
as String?,registerErrorField: freezed == registerErrorField ? _self.registerErrorField : registerErrorField // ignore: cast_nullable_to_non_nullable
as RegisterField?,
  ));
}


}

// dart format on
