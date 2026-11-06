// This is a generated file - do not edit.
//
// Generated from oniontato/v1/frame.proto.

// @dart = 3.3

// ignore_for_file: annotate_overrides, camel_case_types, comment_references
// ignore_for_file: constant_identifier_names
// ignore_for_file: curly_braces_in_flow_control_structures
// ignore_for_file: deprecated_member_use_from_same_package, library_prefixes
// ignore_for_file: non_constant_identifier_names, prefer_relative_imports

import 'dart:core' as $core;

import 'package:fixnum/fixnum.dart' as $fixnum;
import 'package:protobuf/protobuf.dart' as $pb;

import 'account.pb.dart' as $1;
import 'common.pb.dart' as $0;
import 'device.pb.dart' as $2;
import 'keys.pb.dart' as $3;

export 'package:protobuf/protobuf.dart' show GeneratedMessageGenericExtensions;

enum ClientFrame_Body {
  ping,
  authenticate,
  resume,
  register,
  linkOpen,
  createInvite,
  listInvites,
  revokeInvite,
  getProfile,
  updateProfile,
  searchUsername,
  listDevices,
  revokeDevice,
  renameDevice,
  linkOffer,
  uploadKeyPackages,
  keyPackageCount,
  notSet
}

class ClientFrame extends $pb.GeneratedMessage {
  factory ClientFrame({
    $fixnum.Int64? requestId,
    $0.Ping? ping,
    $1.Authenticate? authenticate,
    $1.ResumeSession? resume,
    $1.RegisterRequest? register,
    $2.LinkOpenRequest? linkOpen,
    $1.CreateInviteRequest? createInvite,
    $1.ListInvitesRequest? listInvites,
    $1.RevokeInviteRequest? revokeInvite,
    $1.GetProfileRequest? getProfile,
    $1.UpdateProfileRequest? updateProfile,
    $1.SearchUsernameRequest? searchUsername,
    $2.ListDevicesRequest? listDevices,
    $2.RevokeDeviceRequest? revokeDevice,
    $2.RenameDeviceRequest? renameDevice,
    $2.LinkOfferRequest? linkOffer,
    $3.UploadKeyPackagesRequest? uploadKeyPackages,
    $3.KeyPackageCountRequest? keyPackageCount,
  }) {
    final result = ClientFrame._();
    if (requestId != null) result.requestId = requestId;
    if (ping != null) result.ping = ping;
    if (authenticate != null) result.authenticate = authenticate;
    if (resume != null) result.resume = resume;
    if (register != null) result.register = register;
    if (linkOpen != null) result.linkOpen = linkOpen;
    if (createInvite != null) result.createInvite = createInvite;
    if (listInvites != null) result.listInvites = listInvites;
    if (revokeInvite != null) result.revokeInvite = revokeInvite;
    if (getProfile != null) result.getProfile = getProfile;
    if (updateProfile != null) result.updateProfile = updateProfile;
    if (searchUsername != null) result.searchUsername = searchUsername;
    if (listDevices != null) result.listDevices = listDevices;
    if (revokeDevice != null) result.revokeDevice = revokeDevice;
    if (renameDevice != null) result.renameDevice = renameDevice;
    if (linkOffer != null) result.linkOffer = linkOffer;
    if (uploadKeyPackages != null) result.uploadKeyPackages = uploadKeyPackages;
    if (keyPackageCount != null) result.keyPackageCount = keyPackageCount;
    return result;
  }

  ClientFrame._();

  factory ClientFrame.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      ClientFrame()..mergeFromBuffer(data, registry);
  factory ClientFrame.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      ClientFrame()..mergeFromJson(json, registry);

  static const $core.Map<$core.int, ClientFrame_Body> _ClientFrame_BodyByTag = {
    2: ClientFrame_Body.ping,
    10: ClientFrame_Body.authenticate,
    11: ClientFrame_Body.resume,
    12: ClientFrame_Body.register,
    13: ClientFrame_Body.linkOpen,
    20: ClientFrame_Body.createInvite,
    21: ClientFrame_Body.listInvites,
    22: ClientFrame_Body.revokeInvite,
    30: ClientFrame_Body.getProfile,
    31: ClientFrame_Body.updateProfile,
    32: ClientFrame_Body.searchUsername,
    40: ClientFrame_Body.listDevices,
    41: ClientFrame_Body.revokeDevice,
    42: ClientFrame_Body.renameDevice,
    43: ClientFrame_Body.linkOffer,
    50: ClientFrame_Body.uploadKeyPackages,
    51: ClientFrame_Body.keyPackageCount,
    0: ClientFrame_Body.notSet
  };
  static final $pb.BuilderInfo _i = $pb.BuilderInfo(
      _omitMessageNames ? '' : 'ClientFrame',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'oniontato.v1'),
      createEmptyInstance: ClientFrame.$_createMessage)
    ..oo(0, [2, 10, 11, 12, 13, 20, 21, 22, 30, 31, 32, 40, 41, 42, 43, 50, 51])
    ..a<$fixnum.Int64>(
        1, _omitFieldNames ? '' : 'requestId', $pb.PbFieldType.OU6,
        defaultOrMaker: $fixnum.Int64.ZERO)
    ..aOM<$0.Ping>(2, _omitFieldNames ? '' : 'ping',
        subBuilder: $0.Ping.$_createMessage)
    ..aOM<$1.Authenticate>(10, _omitFieldNames ? '' : 'authenticate',
        subBuilder: $1.Authenticate.$_createMessage)
    ..aOM<$1.ResumeSession>(11, _omitFieldNames ? '' : 'resume',
        subBuilder: $1.ResumeSession.$_createMessage)
    ..aOM<$1.RegisterRequest>(12, _omitFieldNames ? '' : 'register',
        subBuilder: $1.RegisterRequest.$_createMessage)
    ..aOM<$2.LinkOpenRequest>(13, _omitFieldNames ? '' : 'linkOpen',
        subBuilder: $2.LinkOpenRequest.$_createMessage)
    ..aOM<$1.CreateInviteRequest>(20, _omitFieldNames ? '' : 'createInvite',
        subBuilder: $1.CreateInviteRequest.$_createMessage)
    ..aOM<$1.ListInvitesRequest>(21, _omitFieldNames ? '' : 'listInvites',
        subBuilder: $1.ListInvitesRequest.$_createMessage)
    ..aOM<$1.RevokeInviteRequest>(22, _omitFieldNames ? '' : 'revokeInvite',
        subBuilder: $1.RevokeInviteRequest.$_createMessage)
    ..aOM<$1.GetProfileRequest>(30, _omitFieldNames ? '' : 'getProfile',
        subBuilder: $1.GetProfileRequest.$_createMessage)
    ..aOM<$1.UpdateProfileRequest>(31, _omitFieldNames ? '' : 'updateProfile',
        subBuilder: $1.UpdateProfileRequest.$_createMessage)
    ..aOM<$1.SearchUsernameRequest>(32, _omitFieldNames ? '' : 'searchUsername',
        subBuilder: $1.SearchUsernameRequest.$_createMessage)
    ..aOM<$2.ListDevicesRequest>(40, _omitFieldNames ? '' : 'listDevices',
        subBuilder: $2.ListDevicesRequest.$_createMessage)
    ..aOM<$2.RevokeDeviceRequest>(41, _omitFieldNames ? '' : 'revokeDevice',
        subBuilder: $2.RevokeDeviceRequest.$_createMessage)
    ..aOM<$2.RenameDeviceRequest>(42, _omitFieldNames ? '' : 'renameDevice',
        subBuilder: $2.RenameDeviceRequest.$_createMessage)
    ..aOM<$2.LinkOfferRequest>(43, _omitFieldNames ? '' : 'linkOffer',
        subBuilder: $2.LinkOfferRequest.$_createMessage)
    ..aOM<$3.UploadKeyPackagesRequest>(
        50, _omitFieldNames ? '' : 'uploadKeyPackages',
        subBuilder: $3.UploadKeyPackagesRequest.$_createMessage)
    ..aOM<$3.KeyPackageCountRequest>(
        51, _omitFieldNames ? '' : 'keyPackageCount',
        subBuilder: $3.KeyPackageCountRequest.$_createMessage)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  ClientFrame clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  ClientFrame copyWith(void Function(ClientFrame) updates) =>
      super.copyWith((message) => updates(message as ClientFrame))
          as ClientFrame;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use ClientFrame() / ClientFrame.new instead')
  static ClientFrame create() => ClientFrame._();
  static $pb.GeneratedMessage $_createMessage() => ClientFrame._();
  @$core.override
  ClientFrame createEmptyInstance() => ClientFrame._();
  @$core.pragma('dart2js:noInline')
  static ClientFrame getDefault() =>
      _defaultInstance ??= $pb.GeneratedMessage.$_defaultFor<ClientFrame>(
          ClientFrame.$_createMessage);
  static ClientFrame? _defaultInstance;

  @$pb.TagNumber(2)
  @$pb.TagNumber(10)
  @$pb.TagNumber(11)
  @$pb.TagNumber(12)
  @$pb.TagNumber(13)
  @$pb.TagNumber(20)
  @$pb.TagNumber(21)
  @$pb.TagNumber(22)
  @$pb.TagNumber(30)
  @$pb.TagNumber(31)
  @$pb.TagNumber(32)
  @$pb.TagNumber(40)
  @$pb.TagNumber(41)
  @$pb.TagNumber(42)
  @$pb.TagNumber(43)
  @$pb.TagNumber(50)
  @$pb.TagNumber(51)
  ClientFrame_Body whichBody() => _ClientFrame_BodyByTag[$_whichOneof(0)]!;
  @$pb.TagNumber(2)
  @$pb.TagNumber(10)
  @$pb.TagNumber(11)
  @$pb.TagNumber(12)
  @$pb.TagNumber(13)
  @$pb.TagNumber(20)
  @$pb.TagNumber(21)
  @$pb.TagNumber(22)
  @$pb.TagNumber(30)
  @$pb.TagNumber(31)
  @$pb.TagNumber(32)
  @$pb.TagNumber(40)
  @$pb.TagNumber(41)
  @$pb.TagNumber(42)
  @$pb.TagNumber(43)
  @$pb.TagNumber(50)
  @$pb.TagNumber(51)
  void clearBody() => $_clearField($_whichOneof(0));

  @$pb.TagNumber(1)
  $fixnum.Int64 get requestId => $_getI64(0);
  @$pb.TagNumber(1)
  set requestId($fixnum.Int64 value) => $_setInt64(0, value);
  @$pb.TagNumber(1)
  $core.bool hasRequestId() => $_has(0);
  @$pb.TagNumber(1)
  void clearRequestId() => $_clearField(1);

  @$pb.TagNumber(2)
  $0.Ping get ping => $_getN(1);
  @$pb.TagNumber(2)
  set ping($0.Ping value) => $_setField(2, value);
  @$pb.TagNumber(2)
  $core.bool hasPing() => $_has(1);
  @$pb.TagNumber(2)
  void clearPing() => $_clearField(2);
  @$pb.TagNumber(2)
  $0.Ping ensurePing() => $_ensure(1);

  /// Unauthenticated
  @$pb.TagNumber(10)
  $1.Authenticate get authenticate => $_getN(2);
  @$pb.TagNumber(10)
  set authenticate($1.Authenticate value) => $_setField(10, value);
  @$pb.TagNumber(10)
  $core.bool hasAuthenticate() => $_has(2);
  @$pb.TagNumber(10)
  void clearAuthenticate() => $_clearField(10);
  @$pb.TagNumber(10)
  $1.Authenticate ensureAuthenticate() => $_ensure(2);

  @$pb.TagNumber(11)
  $1.ResumeSession get resume => $_getN(3);
  @$pb.TagNumber(11)
  set resume($1.ResumeSession value) => $_setField(11, value);
  @$pb.TagNumber(11)
  $core.bool hasResume() => $_has(3);
  @$pb.TagNumber(11)
  void clearResume() => $_clearField(11);
  @$pb.TagNumber(11)
  $1.ResumeSession ensureResume() => $_ensure(3);

  @$pb.TagNumber(12)
  $1.RegisterRequest get register => $_getN(4);
  @$pb.TagNumber(12)
  set register($1.RegisterRequest value) => $_setField(12, value);
  @$pb.TagNumber(12)
  $core.bool hasRegister() => $_has(4);
  @$pb.TagNumber(12)
  void clearRegister() => $_clearField(12);
  @$pb.TagNumber(12)
  $1.RegisterRequest ensureRegister() => $_ensure(4);

  @$pb.TagNumber(13)
  $2.LinkOpenRequest get linkOpen => $_getN(5);
  @$pb.TagNumber(13)
  set linkOpen($2.LinkOpenRequest value) => $_setField(13, value);
  @$pb.TagNumber(13)
  $core.bool hasLinkOpen() => $_has(5);
  @$pb.TagNumber(13)
  void clearLinkOpen() => $_clearField(13);
  @$pb.TagNumber(13)
  $2.LinkOpenRequest ensureLinkOpen() => $_ensure(5);

  /// Authenticated
  @$pb.TagNumber(20)
  $1.CreateInviteRequest get createInvite => $_getN(6);
  @$pb.TagNumber(20)
  set createInvite($1.CreateInviteRequest value) => $_setField(20, value);
  @$pb.TagNumber(20)
  $core.bool hasCreateInvite() => $_has(6);
  @$pb.TagNumber(20)
  void clearCreateInvite() => $_clearField(20);
  @$pb.TagNumber(20)
  $1.CreateInviteRequest ensureCreateInvite() => $_ensure(6);

  @$pb.TagNumber(21)
  $1.ListInvitesRequest get listInvites => $_getN(7);
  @$pb.TagNumber(21)
  set listInvites($1.ListInvitesRequest value) => $_setField(21, value);
  @$pb.TagNumber(21)
  $core.bool hasListInvites() => $_has(7);
  @$pb.TagNumber(21)
  void clearListInvites() => $_clearField(21);
  @$pb.TagNumber(21)
  $1.ListInvitesRequest ensureListInvites() => $_ensure(7);

  @$pb.TagNumber(22)
  $1.RevokeInviteRequest get revokeInvite => $_getN(8);
  @$pb.TagNumber(22)
  set revokeInvite($1.RevokeInviteRequest value) => $_setField(22, value);
  @$pb.TagNumber(22)
  $core.bool hasRevokeInvite() => $_has(8);
  @$pb.TagNumber(22)
  void clearRevokeInvite() => $_clearField(22);
  @$pb.TagNumber(22)
  $1.RevokeInviteRequest ensureRevokeInvite() => $_ensure(8);

  @$pb.TagNumber(30)
  $1.GetProfileRequest get getProfile => $_getN(9);
  @$pb.TagNumber(30)
  set getProfile($1.GetProfileRequest value) => $_setField(30, value);
  @$pb.TagNumber(30)
  $core.bool hasGetProfile() => $_has(9);
  @$pb.TagNumber(30)
  void clearGetProfile() => $_clearField(30);
  @$pb.TagNumber(30)
  $1.GetProfileRequest ensureGetProfile() => $_ensure(9);

  @$pb.TagNumber(31)
  $1.UpdateProfileRequest get updateProfile => $_getN(10);
  @$pb.TagNumber(31)
  set updateProfile($1.UpdateProfileRequest value) => $_setField(31, value);
  @$pb.TagNumber(31)
  $core.bool hasUpdateProfile() => $_has(10);
  @$pb.TagNumber(31)
  void clearUpdateProfile() => $_clearField(31);
  @$pb.TagNumber(31)
  $1.UpdateProfileRequest ensureUpdateProfile() => $_ensure(10);

  @$pb.TagNumber(32)
  $1.SearchUsernameRequest get searchUsername => $_getN(11);
  @$pb.TagNumber(32)
  set searchUsername($1.SearchUsernameRequest value) => $_setField(32, value);
  @$pb.TagNumber(32)
  $core.bool hasSearchUsername() => $_has(11);
  @$pb.TagNumber(32)
  void clearSearchUsername() => $_clearField(32);
  @$pb.TagNumber(32)
  $1.SearchUsernameRequest ensureSearchUsername() => $_ensure(11);

  @$pb.TagNumber(40)
  $2.ListDevicesRequest get listDevices => $_getN(12);
  @$pb.TagNumber(40)
  set listDevices($2.ListDevicesRequest value) => $_setField(40, value);
  @$pb.TagNumber(40)
  $core.bool hasListDevices() => $_has(12);
  @$pb.TagNumber(40)
  void clearListDevices() => $_clearField(40);
  @$pb.TagNumber(40)
  $2.ListDevicesRequest ensureListDevices() => $_ensure(12);

  @$pb.TagNumber(41)
  $2.RevokeDeviceRequest get revokeDevice => $_getN(13);
  @$pb.TagNumber(41)
  set revokeDevice($2.RevokeDeviceRequest value) => $_setField(41, value);
  @$pb.TagNumber(41)
  $core.bool hasRevokeDevice() => $_has(13);
  @$pb.TagNumber(41)
  void clearRevokeDevice() => $_clearField(41);
  @$pb.TagNumber(41)
  $2.RevokeDeviceRequest ensureRevokeDevice() => $_ensure(13);

  @$pb.TagNumber(42)
  $2.RenameDeviceRequest get renameDevice => $_getN(14);
  @$pb.TagNumber(42)
  set renameDevice($2.RenameDeviceRequest value) => $_setField(42, value);
  @$pb.TagNumber(42)
  $core.bool hasRenameDevice() => $_has(14);
  @$pb.TagNumber(42)
  void clearRenameDevice() => $_clearField(42);
  @$pb.TagNumber(42)
  $2.RenameDeviceRequest ensureRenameDevice() => $_ensure(14);

  @$pb.TagNumber(43)
  $2.LinkOfferRequest get linkOffer => $_getN(15);
  @$pb.TagNumber(43)
  set linkOffer($2.LinkOfferRequest value) => $_setField(43, value);
  @$pb.TagNumber(43)
  $core.bool hasLinkOffer() => $_has(15);
  @$pb.TagNumber(43)
  void clearLinkOffer() => $_clearField(43);
  @$pb.TagNumber(43)
  $2.LinkOfferRequest ensureLinkOffer() => $_ensure(15);

  @$pb.TagNumber(50)
  $3.UploadKeyPackagesRequest get uploadKeyPackages => $_getN(16);
  @$pb.TagNumber(50)
  set uploadKeyPackages($3.UploadKeyPackagesRequest value) =>
      $_setField(50, value);
  @$pb.TagNumber(50)
  $core.bool hasUploadKeyPackages() => $_has(16);
  @$pb.TagNumber(50)
  void clearUploadKeyPackages() => $_clearField(50);
  @$pb.TagNumber(50)
  $3.UploadKeyPackagesRequest ensureUploadKeyPackages() => $_ensure(16);

  @$pb.TagNumber(51)
  $3.KeyPackageCountRequest get keyPackageCount => $_getN(17);
  @$pb.TagNumber(51)
  set keyPackageCount($3.KeyPackageCountRequest value) => $_setField(51, value);
  @$pb.TagNumber(51)
  $core.bool hasKeyPackageCount() => $_has(17);
  @$pb.TagNumber(51)
  void clearKeyPackageCount() => $_clearField(51);
  @$pb.TagNumber(51)
  $3.KeyPackageCountRequest ensureKeyPackageCount() => $_ensure(17);
}

enum ServerFrame_Body {
  error,
  ack,
  pong,
  challenge,
  linkOffered,
  deviceRevoked,
  session,
  linkOpen,
  invite,
  invites,
  profile,
  search,
  devices,
  linkOffer,
  keyPackageCount,
  notSet
}

class ServerFrame extends $pb.GeneratedMessage {
  factory ServerFrame({
    $fixnum.Int64? requestId,
    $0.Error? error,
    $0.Ack? ack,
    $0.Pong? pong,
    $1.Challenge? challenge,
    $2.LinkOffered? linkOffered,
    $2.DeviceRevoked? deviceRevoked,
    $1.Session? session,
    $2.LinkOpenResponse? linkOpen,
    $1.Invite? invite,
    $1.ListInvitesResponse? invites,
    $1.Profile? profile,
    $1.SearchUsernameResponse? search,
    $2.ListDevicesResponse? devices,
    $2.LinkOfferResponse? linkOffer,
    $3.KeyPackageCountResponse? keyPackageCount,
  }) {
    final result = ServerFrame._();
    if (requestId != null) result.requestId = requestId;
    if (error != null) result.error = error;
    if (ack != null) result.ack = ack;
    if (pong != null) result.pong = pong;
    if (challenge != null) result.challenge = challenge;
    if (linkOffered != null) result.linkOffered = linkOffered;
    if (deviceRevoked != null) result.deviceRevoked = deviceRevoked;
    if (session != null) result.session = session;
    if (linkOpen != null) result.linkOpen = linkOpen;
    if (invite != null) result.invite = invite;
    if (invites != null) result.invites = invites;
    if (profile != null) result.profile = profile;
    if (search != null) result.search = search;
    if (devices != null) result.devices = devices;
    if (linkOffer != null) result.linkOffer = linkOffer;
    if (keyPackageCount != null) result.keyPackageCount = keyPackageCount;
    return result;
  }

  ServerFrame._();

  factory ServerFrame.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      ServerFrame()..mergeFromBuffer(data, registry);
  factory ServerFrame.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      ServerFrame()..mergeFromJson(json, registry);

  static const $core.Map<$core.int, ServerFrame_Body> _ServerFrame_BodyByTag = {
    2: ServerFrame_Body.error,
    3: ServerFrame_Body.ack,
    4: ServerFrame_Body.pong,
    5: ServerFrame_Body.challenge,
    6: ServerFrame_Body.linkOffered,
    7: ServerFrame_Body.deviceRevoked,
    10: ServerFrame_Body.session,
    13: ServerFrame_Body.linkOpen,
    20: ServerFrame_Body.invite,
    21: ServerFrame_Body.invites,
    30: ServerFrame_Body.profile,
    32: ServerFrame_Body.search,
    40: ServerFrame_Body.devices,
    43: ServerFrame_Body.linkOffer,
    50: ServerFrame_Body.keyPackageCount,
    0: ServerFrame_Body.notSet
  };
  static final $pb.BuilderInfo _i = $pb.BuilderInfo(
      _omitMessageNames ? '' : 'ServerFrame',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'oniontato.v1'),
      createEmptyInstance: ServerFrame.$_createMessage)
    ..oo(0, [2, 3, 4, 5, 6, 7, 10, 13, 20, 21, 30, 32, 40, 43, 50])
    ..a<$fixnum.Int64>(
        1, _omitFieldNames ? '' : 'requestId', $pb.PbFieldType.OU6,
        defaultOrMaker: $fixnum.Int64.ZERO)
    ..aOM<$0.Error>(2, _omitFieldNames ? '' : 'error',
        subBuilder: $0.Error.$_createMessage)
    ..aOM<$0.Ack>(3, _omitFieldNames ? '' : 'ack',
        subBuilder: $0.Ack.$_createMessage)
    ..aOM<$0.Pong>(4, _omitFieldNames ? '' : 'pong',
        subBuilder: $0.Pong.$_createMessage)
    ..aOM<$1.Challenge>(5, _omitFieldNames ? '' : 'challenge',
        subBuilder: $1.Challenge.$_createMessage)
    ..aOM<$2.LinkOffered>(6, _omitFieldNames ? '' : 'linkOffered',
        subBuilder: $2.LinkOffered.$_createMessage)
    ..aOM<$2.DeviceRevoked>(7, _omitFieldNames ? '' : 'deviceRevoked',
        subBuilder: $2.DeviceRevoked.$_createMessage)
    ..aOM<$1.Session>(10, _omitFieldNames ? '' : 'session',
        subBuilder: $1.Session.$_createMessage)
    ..aOM<$2.LinkOpenResponse>(13, _omitFieldNames ? '' : 'linkOpen',
        subBuilder: $2.LinkOpenResponse.$_createMessage)
    ..aOM<$1.Invite>(20, _omitFieldNames ? '' : 'invite',
        subBuilder: $1.Invite.$_createMessage)
    ..aOM<$1.ListInvitesResponse>(21, _omitFieldNames ? '' : 'invites',
        subBuilder: $1.ListInvitesResponse.$_createMessage)
    ..aOM<$1.Profile>(30, _omitFieldNames ? '' : 'profile',
        subBuilder: $1.Profile.$_createMessage)
    ..aOM<$1.SearchUsernameResponse>(32, _omitFieldNames ? '' : 'search',
        subBuilder: $1.SearchUsernameResponse.$_createMessage)
    ..aOM<$2.ListDevicesResponse>(40, _omitFieldNames ? '' : 'devices',
        subBuilder: $2.ListDevicesResponse.$_createMessage)
    ..aOM<$2.LinkOfferResponse>(43, _omitFieldNames ? '' : 'linkOffer',
        subBuilder: $2.LinkOfferResponse.$_createMessage)
    ..aOM<$3.KeyPackageCountResponse>(
        50, _omitFieldNames ? '' : 'keyPackageCount',
        subBuilder: $3.KeyPackageCountResponse.$_createMessage)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  ServerFrame clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  ServerFrame copyWith(void Function(ServerFrame) updates) =>
      super.copyWith((message) => updates(message as ServerFrame))
          as ServerFrame;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use ServerFrame() / ServerFrame.new instead')
  static ServerFrame create() => ServerFrame._();
  static $pb.GeneratedMessage $_createMessage() => ServerFrame._();
  @$core.override
  ServerFrame createEmptyInstance() => ServerFrame._();
  @$core.pragma('dart2js:noInline')
  static ServerFrame getDefault() =>
      _defaultInstance ??= $pb.GeneratedMessage.$_defaultFor<ServerFrame>(
          ServerFrame.$_createMessage);
  static ServerFrame? _defaultInstance;

  @$pb.TagNumber(2)
  @$pb.TagNumber(3)
  @$pb.TagNumber(4)
  @$pb.TagNumber(5)
  @$pb.TagNumber(6)
  @$pb.TagNumber(7)
  @$pb.TagNumber(10)
  @$pb.TagNumber(13)
  @$pb.TagNumber(20)
  @$pb.TagNumber(21)
  @$pb.TagNumber(30)
  @$pb.TagNumber(32)
  @$pb.TagNumber(40)
  @$pb.TagNumber(43)
  @$pb.TagNumber(50)
  ServerFrame_Body whichBody() => _ServerFrame_BodyByTag[$_whichOneof(0)]!;
  @$pb.TagNumber(2)
  @$pb.TagNumber(3)
  @$pb.TagNumber(4)
  @$pb.TagNumber(5)
  @$pb.TagNumber(6)
  @$pb.TagNumber(7)
  @$pb.TagNumber(10)
  @$pb.TagNumber(13)
  @$pb.TagNumber(20)
  @$pb.TagNumber(21)
  @$pb.TagNumber(30)
  @$pb.TagNumber(32)
  @$pb.TagNumber(40)
  @$pb.TagNumber(43)
  @$pb.TagNumber(50)
  void clearBody() => $_clearField($_whichOneof(0));

  @$pb.TagNumber(1)
  $fixnum.Int64 get requestId => $_getI64(0);
  @$pb.TagNumber(1)
  set requestId($fixnum.Int64 value) => $_setInt64(0, value);
  @$pb.TagNumber(1)
  $core.bool hasRequestId() => $_has(0);
  @$pb.TagNumber(1)
  void clearRequestId() => $_clearField(1);

  @$pb.TagNumber(2)
  $0.Error get error => $_getN(1);
  @$pb.TagNumber(2)
  set error($0.Error value) => $_setField(2, value);
  @$pb.TagNumber(2)
  $core.bool hasError() => $_has(1);
  @$pb.TagNumber(2)
  void clearError() => $_clearField(2);
  @$pb.TagNumber(2)
  $0.Error ensureError() => $_ensure(1);

  @$pb.TagNumber(3)
  $0.Ack get ack => $_getN(2);
  @$pb.TagNumber(3)
  set ack($0.Ack value) => $_setField(3, value);
  @$pb.TagNumber(3)
  $core.bool hasAck() => $_has(2);
  @$pb.TagNumber(3)
  void clearAck() => $_clearField(3);
  @$pb.TagNumber(3)
  $0.Ack ensureAck() => $_ensure(2);

  @$pb.TagNumber(4)
  $0.Pong get pong => $_getN(3);
  @$pb.TagNumber(4)
  set pong($0.Pong value) => $_setField(4, value);
  @$pb.TagNumber(4)
  $core.bool hasPong() => $_has(3);
  @$pb.TagNumber(4)
  void clearPong() => $_clearField(4);
  @$pb.TagNumber(4)
  $0.Pong ensurePong() => $_ensure(3);

  /// Pushes (request_id = 0)
  @$pb.TagNumber(5)
  $1.Challenge get challenge => $_getN(4);
  @$pb.TagNumber(5)
  set challenge($1.Challenge value) => $_setField(5, value);
  @$pb.TagNumber(5)
  $core.bool hasChallenge() => $_has(4);
  @$pb.TagNumber(5)
  void clearChallenge() => $_clearField(5);
  @$pb.TagNumber(5)
  $1.Challenge ensureChallenge() => $_ensure(4);

  @$pb.TagNumber(6)
  $2.LinkOffered get linkOffered => $_getN(5);
  @$pb.TagNumber(6)
  set linkOffered($2.LinkOffered value) => $_setField(6, value);
  @$pb.TagNumber(6)
  $core.bool hasLinkOffered() => $_has(5);
  @$pb.TagNumber(6)
  void clearLinkOffered() => $_clearField(6);
  @$pb.TagNumber(6)
  $2.LinkOffered ensureLinkOffered() => $_ensure(5);

  @$pb.TagNumber(7)
  $2.DeviceRevoked get deviceRevoked => $_getN(6);
  @$pb.TagNumber(7)
  set deviceRevoked($2.DeviceRevoked value) => $_setField(7, value);
  @$pb.TagNumber(7)
  $core.bool hasDeviceRevoked() => $_has(6);
  @$pb.TagNumber(7)
  void clearDeviceRevoked() => $_clearField(7);
  @$pb.TagNumber(7)
  $2.DeviceRevoked ensureDeviceRevoked() => $_ensure(6);

  /// Replies
  @$pb.TagNumber(10)
  $1.Session get session => $_getN(7);
  @$pb.TagNumber(10)
  set session($1.Session value) => $_setField(10, value);
  @$pb.TagNumber(10)
  $core.bool hasSession() => $_has(7);
  @$pb.TagNumber(10)
  void clearSession() => $_clearField(10);
  @$pb.TagNumber(10)
  $1.Session ensureSession() => $_ensure(7);

  @$pb.TagNumber(13)
  $2.LinkOpenResponse get linkOpen => $_getN(8);
  @$pb.TagNumber(13)
  set linkOpen($2.LinkOpenResponse value) => $_setField(13, value);
  @$pb.TagNumber(13)
  $core.bool hasLinkOpen() => $_has(8);
  @$pb.TagNumber(13)
  void clearLinkOpen() => $_clearField(13);
  @$pb.TagNumber(13)
  $2.LinkOpenResponse ensureLinkOpen() => $_ensure(8);

  @$pb.TagNumber(20)
  $1.Invite get invite => $_getN(9);
  @$pb.TagNumber(20)
  set invite($1.Invite value) => $_setField(20, value);
  @$pb.TagNumber(20)
  $core.bool hasInvite() => $_has(9);
  @$pb.TagNumber(20)
  void clearInvite() => $_clearField(20);
  @$pb.TagNumber(20)
  $1.Invite ensureInvite() => $_ensure(9);

  @$pb.TagNumber(21)
  $1.ListInvitesResponse get invites => $_getN(10);
  @$pb.TagNumber(21)
  set invites($1.ListInvitesResponse value) => $_setField(21, value);
  @$pb.TagNumber(21)
  $core.bool hasInvites() => $_has(10);
  @$pb.TagNumber(21)
  void clearInvites() => $_clearField(21);
  @$pb.TagNumber(21)
  $1.ListInvitesResponse ensureInvites() => $_ensure(10);

  @$pb.TagNumber(30)
  $1.Profile get profile => $_getN(11);
  @$pb.TagNumber(30)
  set profile($1.Profile value) => $_setField(30, value);
  @$pb.TagNumber(30)
  $core.bool hasProfile() => $_has(11);
  @$pb.TagNumber(30)
  void clearProfile() => $_clearField(30);
  @$pb.TagNumber(30)
  $1.Profile ensureProfile() => $_ensure(11);

  @$pb.TagNumber(32)
  $1.SearchUsernameResponse get search => $_getN(12);
  @$pb.TagNumber(32)
  set search($1.SearchUsernameResponse value) => $_setField(32, value);
  @$pb.TagNumber(32)
  $core.bool hasSearch() => $_has(12);
  @$pb.TagNumber(32)
  void clearSearch() => $_clearField(32);
  @$pb.TagNumber(32)
  $1.SearchUsernameResponse ensureSearch() => $_ensure(12);

  @$pb.TagNumber(40)
  $2.ListDevicesResponse get devices => $_getN(13);
  @$pb.TagNumber(40)
  set devices($2.ListDevicesResponse value) => $_setField(40, value);
  @$pb.TagNumber(40)
  $core.bool hasDevices() => $_has(13);
  @$pb.TagNumber(40)
  void clearDevices() => $_clearField(40);
  @$pb.TagNumber(40)
  $2.ListDevicesResponse ensureDevices() => $_ensure(13);

  @$pb.TagNumber(43)
  $2.LinkOfferResponse get linkOffer => $_getN(14);
  @$pb.TagNumber(43)
  set linkOffer($2.LinkOfferResponse value) => $_setField(43, value);
  @$pb.TagNumber(43)
  $core.bool hasLinkOffer() => $_has(14);
  @$pb.TagNumber(43)
  void clearLinkOffer() => $_clearField(43);
  @$pb.TagNumber(43)
  $2.LinkOfferResponse ensureLinkOffer() => $_ensure(14);

  @$pb.TagNumber(50)
  $3.KeyPackageCountResponse get keyPackageCount => $_getN(15);
  @$pb.TagNumber(50)
  set keyPackageCount($3.KeyPackageCountResponse value) =>
      $_setField(50, value);
  @$pb.TagNumber(50)
  $core.bool hasKeyPackageCount() => $_has(15);
  @$pb.TagNumber(50)
  void clearKeyPackageCount() => $_clearField(50);
  @$pb.TagNumber(50)
  $3.KeyPackageCountResponse ensureKeyPackageCount() => $_ensure(15);
}

const $core.bool _omitFieldNames =
    $core.bool.fromEnvironment('protobuf.omit_field_names');
const $core.bool _omitMessageNames =
    $core.bool.fromEnvironment('protobuf.omit_message_names');
