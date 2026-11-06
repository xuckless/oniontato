// GENERATED CODE - DO NOT MODIFY BY HAND
// coverage:ignore-file
// ignore_for_file: type=lint, type=warning, deprecated_member_use, deprecated_member_use_from_same_package
// ignore_for_file: unused_element, deprecated_member_use, deprecated_member_use_from_same_package, use_function_type_syntax_for_parameters, unnecessary_const, avoid_init_to_null, invalid_override_different_default_values_named, prefer_expression_function_bodies, annotate_overrides, invalid_annotation_target, unnecessary_question_mark

part of 'state.dart';

// **************************************************************************
// FreezedGenerator
// **************************************************************************

// GENERATED CODE - DO NOT MODIFY BY HAND
// dart format off
T _$identity<T>(T value) => value;
/// @nodoc
mixin _$AppState {

 NavState get nav; SessionState get session; OnboardingState get onboarding; LinkState get link; DevicesState get devices; ProfileState get profile; InvitesState get invites; SearchState get search;/// The server origin to prefill on the setup screen (the page origin on web).
 String? get suggestedOrigin;
/// Create a copy of AppState
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$AppStateCopyWith<AppState> get copyWith => _$AppStateCopyWithImpl<AppState>(this as AppState, _$identity);



@override
bool operator ==(Object other) {
  final _this = this as AppState;
  return identical(this, other) || (other.runtimeType == runtimeType&&other is AppState&&(identical(other.nav, _this.nav) || other.nav == _this.nav)&&(identical(other.session, _this.session) || other.session == _this.session)&&(identical(other.onboarding, _this.onboarding) || other.onboarding == _this.onboarding)&&(identical(other.link, _this.link) || other.link == _this.link)&&(identical(other.devices, _this.devices) || other.devices == _this.devices)&&(identical(other.profile, _this.profile) || other.profile == _this.profile)&&(identical(other.invites, _this.invites) || other.invites == _this.invites)&&(identical(other.search, _this.search) || other.search == _this.search)&&(identical(other.suggestedOrigin, _this.suggestedOrigin) || other.suggestedOrigin == _this.suggestedOrigin));
}


@override
int get hashCode {
  final _this = this as AppState;
  return Object.hash(runtimeType,_this.nav,_this.session,_this.onboarding,_this.link,_this.devices,_this.profile,_this.invites,_this.search,_this.suggestedOrigin);
}

@override
String toString() {
  final _this = this as AppState;
  return 'AppState(nav: ${_this.nav}, session: ${_this.session}, onboarding: ${_this.onboarding}, link: ${_this.link}, devices: ${_this.devices}, profile: ${_this.profile}, invites: ${_this.invites}, search: ${_this.search}, suggestedOrigin: ${_this.suggestedOrigin})';
}


}

/// @nodoc
abstract mixin class $AppStateCopyWith<$Res>  {
  factory $AppStateCopyWith(AppState value, $Res Function(AppState) _then) = _$AppStateCopyWithImpl;
@useResult
$Res call({
 NavState nav, SessionState session, OnboardingState onboarding, LinkState link, DevicesState devices, ProfileState profile, InvitesState invites, SearchState search, String? suggestedOrigin
});


$NavStateCopyWith<$Res> get nav;$SessionStateCopyWith<$Res> get session;$OnboardingStateCopyWith<$Res> get onboarding;$LinkStateCopyWith<$Res> get link;$DevicesStateCopyWith<$Res> get devices;$ProfileStateCopyWith<$Res> get profile;$InvitesStateCopyWith<$Res> get invites;$SearchStateCopyWith<$Res> get search;

}
/// @nodoc
class _$AppStateCopyWithImpl<$Res>
    implements $AppStateCopyWith<$Res> {
  _$AppStateCopyWithImpl(this._self, this._then);

  final AppState _self;
  final $Res Function(AppState) _then;

/// Create a copy of AppState
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') @override $Res call({Object? nav = null,Object? session = null,Object? onboarding = null,Object? link = null,Object? devices = null,Object? profile = null,Object? invites = null,Object? search = null,Object? suggestedOrigin = freezed,}) {
  return _then(AppState(
nav: null == nav ? _self.nav : nav // ignore: cast_nullable_to_non_nullable
as NavState,session: null == session ? _self.session : session // ignore: cast_nullable_to_non_nullable
as SessionState,onboarding: null == onboarding ? _self.onboarding : onboarding // ignore: cast_nullable_to_non_nullable
as OnboardingState,link: null == link ? _self.link : link // ignore: cast_nullable_to_non_nullable
as LinkState,devices: null == devices ? _self.devices : devices // ignore: cast_nullable_to_non_nullable
as DevicesState,profile: null == profile ? _self.profile : profile // ignore: cast_nullable_to_non_nullable
as ProfileState,invites: null == invites ? _self.invites : invites // ignore: cast_nullable_to_non_nullable
as InvitesState,search: null == search ? _self.search : search // ignore: cast_nullable_to_non_nullable
as SearchState,suggestedOrigin: freezed == suggestedOrigin ? _self.suggestedOrigin : suggestedOrigin // ignore: cast_nullable_to_non_nullable
as String?,
  ));
}
/// Create a copy of AppState
/// with the given fields replaced by the non-null parameter values.
@override
@pragma('vm:prefer-inline')
$NavStateCopyWith<$Res> get nav {
  
  return $NavStateCopyWith<$Res>(_self.nav, (value) {
    return _then(_self.copyWith(nav: value));
  });
}/// Create a copy of AppState
/// with the given fields replaced by the non-null parameter values.
@override
@pragma('vm:prefer-inline')
$SessionStateCopyWith<$Res> get session {
  
  return $SessionStateCopyWith<$Res>(_self.session, (value) {
    return _then(_self.copyWith(session: value));
  });
}/// Create a copy of AppState
/// with the given fields replaced by the non-null parameter values.
@override
@pragma('vm:prefer-inline')
$OnboardingStateCopyWith<$Res> get onboarding {
  
  return $OnboardingStateCopyWith<$Res>(_self.onboarding, (value) {
    return _then(_self.copyWith(onboarding: value));
  });
}/// Create a copy of AppState
/// with the given fields replaced by the non-null parameter values.
@override
@pragma('vm:prefer-inline')
$LinkStateCopyWith<$Res> get link {
  
  return $LinkStateCopyWith<$Res>(_self.link, (value) {
    return _then(_self.copyWith(link: value));
  });
}/// Create a copy of AppState
/// with the given fields replaced by the non-null parameter values.
@override
@pragma('vm:prefer-inline')
$DevicesStateCopyWith<$Res> get devices {
  
  return $DevicesStateCopyWith<$Res>(_self.devices, (value) {
    return _then(_self.copyWith(devices: value));
  });
}/// Create a copy of AppState
/// with the given fields replaced by the non-null parameter values.
@override
@pragma('vm:prefer-inline')
$ProfileStateCopyWith<$Res> get profile {
  
  return $ProfileStateCopyWith<$Res>(_self.profile, (value) {
    return _then(_self.copyWith(profile: value));
  });
}/// Create a copy of AppState
/// with the given fields replaced by the non-null parameter values.
@override
@pragma('vm:prefer-inline')
$InvitesStateCopyWith<$Res> get invites {
  
  return $InvitesStateCopyWith<$Res>(_self.invites, (value) {
    return _then(_self.copyWith(invites: value));
  });
}/// Create a copy of AppState
/// with the given fields replaced by the non-null parameter values.
@override
@pragma('vm:prefer-inline')
$SearchStateCopyWith<$Res> get search {
  
  return $SearchStateCopyWith<$Res>(_self.search, (value) {
    return _then(_self.copyWith(search: value));
  });
}
}


/// Adds pattern-matching-related methods to [AppState].
extension AppStatePatterns on AppState {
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

@optionalTypeArgs TResult maybeMap<TResult extends Object?>(TResult Function( _AppState value)?  $default,{required TResult orElse(),}){
final _that = this;
switch (_that) {
case _AppState() when $default != null:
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

@optionalTypeArgs TResult map<TResult extends Object?>(TResult Function( _AppState value)  $default,){
final _that = this;
switch (_that) {
case _AppState():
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

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>(TResult? Function( _AppState value)?  $default,){
final _that = this;
switch (_that) {
case _AppState() when $default != null:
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

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>(TResult Function( NavState nav,  SessionState session,  OnboardingState onboarding,  LinkState link,  DevicesState devices,  ProfileState profile,  InvitesState invites,  SearchState search,  String? suggestedOrigin)?  $default,{required TResult orElse(),}) {final _that = this;
switch (_that) {
case _AppState() when $default != null:
return $default(_that.nav,_that.session,_that.onboarding,_that.link,_that.devices,_that.profile,_that.invites,_that.search,_that.suggestedOrigin);case _:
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

@optionalTypeArgs TResult when<TResult extends Object?>(TResult Function( NavState nav,  SessionState session,  OnboardingState onboarding,  LinkState link,  DevicesState devices,  ProfileState profile,  InvitesState invites,  SearchState search,  String? suggestedOrigin)  $default,) {final _that = this;
switch (_that) {
case _AppState():
return $default(_that.nav,_that.session,_that.onboarding,_that.link,_that.devices,_that.profile,_that.invites,_that.search,_that.suggestedOrigin);case _:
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

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>(TResult? Function( NavState nav,  SessionState session,  OnboardingState onboarding,  LinkState link,  DevicesState devices,  ProfileState profile,  InvitesState invites,  SearchState search,  String? suggestedOrigin)?  $default,) {final _that = this;
switch (_that) {
case _AppState() when $default != null:
return $default(_that.nav,_that.session,_that.onboarding,_that.link,_that.devices,_that.profile,_that.invites,_that.search,_that.suggestedOrigin);case _:
  return null;

}
}

}

/// @nodoc


class _AppState implements AppState {
  const _AppState({required this.nav, required this.session, this.onboarding = const OnboardingState(), this.link = const LinkState(), this.devices = const DevicesState(), this.profile = const ProfileState(), this.invites = const InvitesState(), this.search = const SearchState(), this.suggestedOrigin});
  

@override final  NavState nav;
@override final  SessionState session;
@override@JsonKey() final  OnboardingState onboarding;
@override@JsonKey() final  LinkState link;
@override@JsonKey() final  DevicesState devices;
@override@JsonKey() final  ProfileState profile;
@override@JsonKey() final  InvitesState invites;
@override@JsonKey() final  SearchState search;
/// The server origin to prefill on the setup screen (the page origin on web).
@override final  String? suggestedOrigin;

/// Create a copy of AppState
/// with the given fields replaced by the non-null parameter values.
@override @JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
_$AppStateCopyWith<_AppState> get copyWith => __$AppStateCopyWithImpl<_AppState>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is _AppState&&(identical(other.nav, nav) || other.nav == nav)&&(identical(other.session, session) || other.session == session)&&(identical(other.onboarding, onboarding) || other.onboarding == onboarding)&&(identical(other.link, link) || other.link == link)&&(identical(other.devices, devices) || other.devices == devices)&&(identical(other.profile, profile) || other.profile == profile)&&(identical(other.invites, invites) || other.invites == invites)&&(identical(other.search, search) || other.search == search)&&(identical(other.suggestedOrigin, suggestedOrigin) || other.suggestedOrigin == suggestedOrigin));
}


@override
int get hashCode {
    return Object.hash(runtimeType,nav,session,onboarding,link,devices,profile,invites,search,suggestedOrigin);
}

@override
String toString() {
    return 'AppState(nav: $nav, session: $session, onboarding: $onboarding, link: $link, devices: $devices, profile: $profile, invites: $invites, search: $search, suggestedOrigin: $suggestedOrigin)';
}


}

/// @nodoc
abstract mixin class _$AppStateCopyWith<$Res> implements $AppStateCopyWith<$Res> {
  factory _$AppStateCopyWith(_AppState value, $Res Function(_AppState) _then) = __$AppStateCopyWithImpl;
@override @useResult
$Res call({
 NavState nav, SessionState session, OnboardingState onboarding, LinkState link, DevicesState devices, ProfileState profile, InvitesState invites, SearchState search, String? suggestedOrigin
});


@override $NavStateCopyWith<$Res> get nav;@override $SessionStateCopyWith<$Res> get session;@override $OnboardingStateCopyWith<$Res> get onboarding;@override $LinkStateCopyWith<$Res> get link;@override $DevicesStateCopyWith<$Res> get devices;@override $ProfileStateCopyWith<$Res> get profile;@override $InvitesStateCopyWith<$Res> get invites;@override $SearchStateCopyWith<$Res> get search;

}
/// @nodoc
class __$AppStateCopyWithImpl<$Res>
    implements _$AppStateCopyWith<$Res> {
  __$AppStateCopyWithImpl(this._self, this._then);

  final _AppState _self;
  final $Res Function(_AppState) _then;

/// Create a copy of AppState
/// with the given fields replaced by the non-null parameter values.
@override @pragma('vm:prefer-inline') $Res call({Object? nav = null,Object? session = null,Object? onboarding = null,Object? link = null,Object? devices = null,Object? profile = null,Object? invites = null,Object? search = null,Object? suggestedOrigin = freezed,}) {
  return _then(_AppState(
nav: null == nav ? _self.nav : nav // ignore: cast_nullable_to_non_nullable
as NavState,session: null == session ? _self.session : session // ignore: cast_nullable_to_non_nullable
as SessionState,onboarding: null == onboarding ? _self.onboarding : onboarding // ignore: cast_nullable_to_non_nullable
as OnboardingState,link: null == link ? _self.link : link // ignore: cast_nullable_to_non_nullable
as LinkState,devices: null == devices ? _self.devices : devices // ignore: cast_nullable_to_non_nullable
as DevicesState,profile: null == profile ? _self.profile : profile // ignore: cast_nullable_to_non_nullable
as ProfileState,invites: null == invites ? _self.invites : invites // ignore: cast_nullable_to_non_nullable
as InvitesState,search: null == search ? _self.search : search // ignore: cast_nullable_to_non_nullable
as SearchState,suggestedOrigin: freezed == suggestedOrigin ? _self.suggestedOrigin : suggestedOrigin // ignore: cast_nullable_to_non_nullable
as String?,
  ));
}

/// Create a copy of AppState
/// with the given fields replaced by the non-null parameter values.
@override
@pragma('vm:prefer-inline')
$NavStateCopyWith<$Res> get nav {
  
  return $NavStateCopyWith<$Res>(_self.nav, (value) {
    return _then(_self.copyWith(nav: value));
  });
}/// Create a copy of AppState
/// with the given fields replaced by the non-null parameter values.
@override
@pragma('vm:prefer-inline')
$SessionStateCopyWith<$Res> get session {
  
  return $SessionStateCopyWith<$Res>(_self.session, (value) {
    return _then(_self.copyWith(session: value));
  });
}/// Create a copy of AppState
/// with the given fields replaced by the non-null parameter values.
@override
@pragma('vm:prefer-inline')
$OnboardingStateCopyWith<$Res> get onboarding {
  
  return $OnboardingStateCopyWith<$Res>(_self.onboarding, (value) {
    return _then(_self.copyWith(onboarding: value));
  });
}/// Create a copy of AppState
/// with the given fields replaced by the non-null parameter values.
@override
@pragma('vm:prefer-inline')
$LinkStateCopyWith<$Res> get link {
  
  return $LinkStateCopyWith<$Res>(_self.link, (value) {
    return _then(_self.copyWith(link: value));
  });
}/// Create a copy of AppState
/// with the given fields replaced by the non-null parameter values.
@override
@pragma('vm:prefer-inline')
$DevicesStateCopyWith<$Res> get devices {
  
  return $DevicesStateCopyWith<$Res>(_self.devices, (value) {
    return _then(_self.copyWith(devices: value));
  });
}/// Create a copy of AppState
/// with the given fields replaced by the non-null parameter values.
@override
@pragma('vm:prefer-inline')
$ProfileStateCopyWith<$Res> get profile {
  
  return $ProfileStateCopyWith<$Res>(_self.profile, (value) {
    return _then(_self.copyWith(profile: value));
  });
}/// Create a copy of AppState
/// with the given fields replaced by the non-null parameter values.
@override
@pragma('vm:prefer-inline')
$InvitesStateCopyWith<$Res> get invites {
  
  return $InvitesStateCopyWith<$Res>(_self.invites, (value) {
    return _then(_self.copyWith(invites: value));
  });
}/// Create a copy of AppState
/// with the given fields replaced by the non-null parameter values.
@override
@pragma('vm:prefer-inline')
$SearchStateCopyWith<$Res> get search {
  
  return $SearchStateCopyWith<$Res>(_self.search, (value) {
    return _then(_self.copyWith(search: value));
  });
}
}

// dart format on
