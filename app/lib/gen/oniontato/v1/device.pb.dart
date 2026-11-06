// This is a generated file - do not edit.
//
// Generated from oniontato/v1/device.proto.

// @dart = 3.3

// ignore_for_file: annotate_overrides, camel_case_types, comment_references
// ignore_for_file: constant_identifier_names
// ignore_for_file: curly_braces_in_flow_control_structures
// ignore_for_file: deprecated_member_use_from_same_package, library_prefixes
// ignore_for_file: non_constant_identifier_names, prefer_relative_imports

import 'dart:core' as $core;

import 'package:fixnum/fixnum.dart' as $fixnum;
import 'package:protobuf/protobuf.dart' as $pb;

import 'account.pb.dart' as $0;
import 'common.pbenum.dart' as $1;

export 'package:protobuf/protobuf.dart' show GeneratedMessageGenericExtensions;

class Device extends $pb.GeneratedMessage {
  factory Device({
    $core.List<$core.int>? deviceId,
    $core.String? name,
    $1.Platform? platform,
    $fixnum.Int64? createdAt,
    $fixnum.Int64? lastSeenAt,
    $core.bool? current,
  }) {
    final result = Device._();
    if (deviceId != null) result.deviceId = deviceId;
    if (name != null) result.name = name;
    if (platform != null) result.platform = platform;
    if (createdAt != null) result.createdAt = createdAt;
    if (lastSeenAt != null) result.lastSeenAt = lastSeenAt;
    if (current != null) result.current = current;
    return result;
  }

  Device._();

  factory Device.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      Device()..mergeFromBuffer(data, registry);
  factory Device.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      Device()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(
      _omitMessageNames ? '' : 'Device',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'oniontato.v1'),
      createEmptyInstance: Device.$_createMessage)
    ..a<$core.List<$core.int>>(
        1, _omitFieldNames ? '' : 'deviceId', $pb.PbFieldType.OY)
    ..aOS(2, _omitFieldNames ? '' : 'name')
    ..aE<$1.Platform>(3, _omitFieldNames ? '' : 'platform',
        enumValues: $1.Platform.values)
    ..aInt64(4, _omitFieldNames ? '' : 'createdAt')
    ..aInt64(5, _omitFieldNames ? '' : 'lastSeenAt')
    ..aOB(6, _omitFieldNames ? '' : 'current')
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  Device clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  Device copyWith(void Function(Device) updates) =>
      super.copyWith((message) => updates(message as Device)) as Device;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use Device() / Device.new instead')
  static Device create() => Device._();
  static $pb.GeneratedMessage $_createMessage() => Device._();
  @$core.override
  Device createEmptyInstance() => Device._();
  @$core.pragma('dart2js:noInline')
  static Device getDefault() => _defaultInstance ??=
      $pb.GeneratedMessage.$_defaultFor<Device>(Device.$_createMessage);
  static Device? _defaultInstance;

  @$pb.TagNumber(1)
  $core.List<$core.int> get deviceId => $_getN(0);
  @$pb.TagNumber(1)
  set deviceId($core.List<$core.int> value) => $_setBytes(0, value);
  @$pb.TagNumber(1)
  $core.bool hasDeviceId() => $_has(0);
  @$pb.TagNumber(1)
  void clearDeviceId() => $_clearField(1);

  @$pb.TagNumber(2)
  $core.String get name => $_getSZ(1);
  @$pb.TagNumber(2)
  set name($core.String value) => $_setString(1, value);
  @$pb.TagNumber(2)
  $core.bool hasName() => $_has(1);
  @$pb.TagNumber(2)
  void clearName() => $_clearField(2);

  @$pb.TagNumber(3)
  $1.Platform get platform => $_getN(2);
  @$pb.TagNumber(3)
  set platform($1.Platform value) => $_setField(3, value);
  @$pb.TagNumber(3)
  $core.bool hasPlatform() => $_has(2);
  @$pb.TagNumber(3)
  void clearPlatform() => $_clearField(3);

  @$pb.TagNumber(4)
  $fixnum.Int64 get createdAt => $_getI64(3);
  @$pb.TagNumber(4)
  set createdAt($fixnum.Int64 value) => $_setInt64(3, value);
  @$pb.TagNumber(4)
  $core.bool hasCreatedAt() => $_has(3);
  @$pb.TagNumber(4)
  void clearCreatedAt() => $_clearField(4);

  @$pb.TagNumber(5)
  $fixnum.Int64 get lastSeenAt => $_getI64(4);
  @$pb.TagNumber(5)
  set lastSeenAt($fixnum.Int64 value) => $_setInt64(4, value);
  @$pb.TagNumber(5)
  $core.bool hasLastSeenAt() => $_has(4);
  @$pb.TagNumber(5)
  void clearLastSeenAt() => $_clearField(5);

  @$pb.TagNumber(6)
  $core.bool get current => $_getBF(5);
  @$pb.TagNumber(6)
  set current($core.bool value) => $_setBool(5, value);
  @$pb.TagNumber(6)
  $core.bool hasCurrent() => $_has(5);
  @$pb.TagNumber(6)
  void clearCurrent() => $_clearField(6);
}

class ListDevicesRequest extends $pb.GeneratedMessage {
  factory ListDevicesRequest() => ListDevicesRequest._();

  ListDevicesRequest._();

  factory ListDevicesRequest.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      ListDevicesRequest()..mergeFromBuffer(data, registry);
  factory ListDevicesRequest.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      ListDevicesRequest()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(
      _omitMessageNames ? '' : 'ListDevicesRequest',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'oniontato.v1'),
      createEmptyInstance: ListDevicesRequest.$_createMessage)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  ListDevicesRequest clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  ListDevicesRequest copyWith(void Function(ListDevicesRequest) updates) =>
      super.copyWith((message) => updates(message as ListDevicesRequest))
          as ListDevicesRequest;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use ListDevicesRequest() / ListDevicesRequest.new instead')
  static ListDevicesRequest create() => ListDevicesRequest._();
  static $pb.GeneratedMessage $_createMessage() => ListDevicesRequest._();
  @$core.override
  ListDevicesRequest createEmptyInstance() => ListDevicesRequest._();
  @$core.pragma('dart2js:noInline')
  static ListDevicesRequest getDefault() => _defaultInstance ??=
      $pb.GeneratedMessage.$_defaultFor<ListDevicesRequest>(
          ListDevicesRequest.$_createMessage);
  static ListDevicesRequest? _defaultInstance;
}

class ListDevicesResponse extends $pb.GeneratedMessage {
  factory ListDevicesResponse({
    $core.Iterable<Device>? devices,
  }) {
    final result = ListDevicesResponse._();
    if (devices != null) result.devices.addAll(devices);
    return result;
  }

  ListDevicesResponse._();

  factory ListDevicesResponse.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      ListDevicesResponse()..mergeFromBuffer(data, registry);
  factory ListDevicesResponse.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      ListDevicesResponse()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(
      _omitMessageNames ? '' : 'ListDevicesResponse',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'oniontato.v1'),
      createEmptyInstance: ListDevicesResponse.$_createMessage)
    ..pPM<Device>(1, _omitFieldNames ? '' : 'devices',
        subBuilder: Device.$_createMessage)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  ListDevicesResponse clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  ListDevicesResponse copyWith(void Function(ListDevicesResponse) updates) =>
      super.copyWith((message) => updates(message as ListDevicesResponse))
          as ListDevicesResponse;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core
      .Deprecated('Use ListDevicesResponse() / ListDevicesResponse.new instead')
  static ListDevicesResponse create() => ListDevicesResponse._();
  static $pb.GeneratedMessage $_createMessage() => ListDevicesResponse._();
  @$core.override
  ListDevicesResponse createEmptyInstance() => ListDevicesResponse._();
  @$core.pragma('dart2js:noInline')
  static ListDevicesResponse getDefault() => _defaultInstance ??=
      $pb.GeneratedMessage.$_defaultFor<ListDevicesResponse>(
          ListDevicesResponse.$_createMessage);
  static ListDevicesResponse? _defaultInstance;

  @$pb.TagNumber(1)
  $pb.PbList<Device> get devices => $_getList(0);
}

class RevokeDeviceRequest extends $pb.GeneratedMessage {
  factory RevokeDeviceRequest({
    $core.List<$core.int>? deviceId,
  }) {
    final result = RevokeDeviceRequest._();
    if (deviceId != null) result.deviceId = deviceId;
    return result;
  }

  RevokeDeviceRequest._();

  factory RevokeDeviceRequest.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      RevokeDeviceRequest()..mergeFromBuffer(data, registry);
  factory RevokeDeviceRequest.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      RevokeDeviceRequest()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(
      _omitMessageNames ? '' : 'RevokeDeviceRequest',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'oniontato.v1'),
      createEmptyInstance: RevokeDeviceRequest.$_createMessage)
    ..a<$core.List<$core.int>>(
        1, _omitFieldNames ? '' : 'deviceId', $pb.PbFieldType.OY)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  RevokeDeviceRequest clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  RevokeDeviceRequest copyWith(void Function(RevokeDeviceRequest) updates) =>
      super.copyWith((message) => updates(message as RevokeDeviceRequest))
          as RevokeDeviceRequest;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core
      .Deprecated('Use RevokeDeviceRequest() / RevokeDeviceRequest.new instead')
  static RevokeDeviceRequest create() => RevokeDeviceRequest._();
  static $pb.GeneratedMessage $_createMessage() => RevokeDeviceRequest._();
  @$core.override
  RevokeDeviceRequest createEmptyInstance() => RevokeDeviceRequest._();
  @$core.pragma('dart2js:noInline')
  static RevokeDeviceRequest getDefault() => _defaultInstance ??=
      $pb.GeneratedMessage.$_defaultFor<RevokeDeviceRequest>(
          RevokeDeviceRequest.$_createMessage);
  static RevokeDeviceRequest? _defaultInstance;

  @$pb.TagNumber(1)
  $core.List<$core.int> get deviceId => $_getN(0);
  @$pb.TagNumber(1)
  set deviceId($core.List<$core.int> value) => $_setBytes(0, value);
  @$pb.TagNumber(1)
  $core.bool hasDeviceId() => $_has(0);
  @$pb.TagNumber(1)
  void clearDeviceId() => $_clearField(1);
}

class RenameDeviceRequest extends $pb.GeneratedMessage {
  factory RenameDeviceRequest({
    $core.List<$core.int>? deviceId,
    $core.String? name,
  }) {
    final result = RenameDeviceRequest._();
    if (deviceId != null) result.deviceId = deviceId;
    if (name != null) result.name = name;
    return result;
  }

  RenameDeviceRequest._();

  factory RenameDeviceRequest.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      RenameDeviceRequest()..mergeFromBuffer(data, registry);
  factory RenameDeviceRequest.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      RenameDeviceRequest()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(
      _omitMessageNames ? '' : 'RenameDeviceRequest',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'oniontato.v1'),
      createEmptyInstance: RenameDeviceRequest.$_createMessage)
    ..a<$core.List<$core.int>>(
        1, _omitFieldNames ? '' : 'deviceId', $pb.PbFieldType.OY)
    ..aOS(2, _omitFieldNames ? '' : 'name')
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  RenameDeviceRequest clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  RenameDeviceRequest copyWith(void Function(RenameDeviceRequest) updates) =>
      super.copyWith((message) => updates(message as RenameDeviceRequest))
          as RenameDeviceRequest;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core
      .Deprecated('Use RenameDeviceRequest() / RenameDeviceRequest.new instead')
  static RenameDeviceRequest create() => RenameDeviceRequest._();
  static $pb.GeneratedMessage $_createMessage() => RenameDeviceRequest._();
  @$core.override
  RenameDeviceRequest createEmptyInstance() => RenameDeviceRequest._();
  @$core.pragma('dart2js:noInline')
  static RenameDeviceRequest getDefault() => _defaultInstance ??=
      $pb.GeneratedMessage.$_defaultFor<RenameDeviceRequest>(
          RenameDeviceRequest.$_createMessage);
  static RenameDeviceRequest? _defaultInstance;

  @$pb.TagNumber(1)
  $core.List<$core.int> get deviceId => $_getN(0);
  @$pb.TagNumber(1)
  set deviceId($core.List<$core.int> value) => $_setBytes(0, value);
  @$pb.TagNumber(1)
  $core.bool hasDeviceId() => $_has(0);
  @$pb.TagNumber(1)
  void clearDeviceId() => $_clearField(1);

  @$pb.TagNumber(2)
  $core.String get name => $_getSZ(1);
  @$pb.TagNumber(2)
  set name($core.String value) => $_setString(1, value);
  @$pb.TagNumber(2)
  $core.bool hasName() => $_has(1);
  @$pb.TagNumber(2)
  void clearName() => $_clearField(2);
}

class LinkOpenRequest extends $pb.GeneratedMessage {
  factory LinkOpenRequest({
    $core.List<$core.int>? linkId,
    $core.List<$core.int>? hpkeKey,
    $core.List<$core.int>? deviceId,
    $core.String? deviceName,
    $1.Platform? platform,
  }) {
    final result = LinkOpenRequest._();
    if (linkId != null) result.linkId = linkId;
    if (hpkeKey != null) result.hpkeKey = hpkeKey;
    if (deviceId != null) result.deviceId = deviceId;
    if (deviceName != null) result.deviceName = deviceName;
    if (platform != null) result.platform = platform;
    return result;
  }

  LinkOpenRequest._();

  factory LinkOpenRequest.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      LinkOpenRequest()..mergeFromBuffer(data, registry);
  factory LinkOpenRequest.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      LinkOpenRequest()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(
      _omitMessageNames ? '' : 'LinkOpenRequest',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'oniontato.v1'),
      createEmptyInstance: LinkOpenRequest.$_createMessage)
    ..a<$core.List<$core.int>>(
        1, _omitFieldNames ? '' : 'linkId', $pb.PbFieldType.OY)
    ..a<$core.List<$core.int>>(
        2, _omitFieldNames ? '' : 'hpkeKey', $pb.PbFieldType.OY)
    ..a<$core.List<$core.int>>(
        3, _omitFieldNames ? '' : 'deviceId', $pb.PbFieldType.OY)
    ..aOS(4, _omitFieldNames ? '' : 'deviceName')
    ..aE<$1.Platform>(5, _omitFieldNames ? '' : 'platform',
        enumValues: $1.Platform.values)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  LinkOpenRequest clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  LinkOpenRequest copyWith(void Function(LinkOpenRequest) updates) =>
      super.copyWith((message) => updates(message as LinkOpenRequest))
          as LinkOpenRequest;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use LinkOpenRequest() / LinkOpenRequest.new instead')
  static LinkOpenRequest create() => LinkOpenRequest._();
  static $pb.GeneratedMessage $_createMessage() => LinkOpenRequest._();
  @$core.override
  LinkOpenRequest createEmptyInstance() => LinkOpenRequest._();
  @$core.pragma('dart2js:noInline')
  static LinkOpenRequest getDefault() =>
      _defaultInstance ??= $pb.GeneratedMessage.$_defaultFor<LinkOpenRequest>(
          LinkOpenRequest.$_createMessage);
  static LinkOpenRequest? _defaultInstance;

  @$pb.TagNumber(1)
  $core.List<$core.int> get linkId => $_getN(0);
  @$pb.TagNumber(1)
  set linkId($core.List<$core.int> value) => $_setBytes(0, value);
  @$pb.TagNumber(1)
  $core.bool hasLinkId() => $_has(0);
  @$pb.TagNumber(1)
  void clearLinkId() => $_clearField(1);

  @$pb.TagNumber(2)
  $core.List<$core.int> get hpkeKey => $_getN(1);
  @$pb.TagNumber(2)
  set hpkeKey($core.List<$core.int> value) => $_setBytes(1, value);
  @$pb.TagNumber(2)
  $core.bool hasHpkeKey() => $_has(1);
  @$pb.TagNumber(2)
  void clearHpkeKey() => $_clearField(2);

  @$pb.TagNumber(3)
  $core.List<$core.int> get deviceId => $_getN(2);
  @$pb.TagNumber(3)
  set deviceId($core.List<$core.int> value) => $_setBytes(2, value);
  @$pb.TagNumber(3)
  $core.bool hasDeviceId() => $_has(2);
  @$pb.TagNumber(3)
  void clearDeviceId() => $_clearField(3);

  @$pb.TagNumber(4)
  $core.String get deviceName => $_getSZ(3);
  @$pb.TagNumber(4)
  set deviceName($core.String value) => $_setString(3, value);
  @$pb.TagNumber(4)
  $core.bool hasDeviceName() => $_has(3);
  @$pb.TagNumber(4)
  void clearDeviceName() => $_clearField(4);

  @$pb.TagNumber(5)
  $1.Platform get platform => $_getN(4);
  @$pb.TagNumber(5)
  set platform($1.Platform value) => $_setField(5, value);
  @$pb.TagNumber(5)
  $core.bool hasPlatform() => $_has(4);
  @$pb.TagNumber(5)
  void clearPlatform() => $_clearField(5);
}

class LinkOpenResponse extends $pb.GeneratedMessage {
  factory LinkOpenResponse({
    $fixnum.Int64? expiresAt,
  }) {
    final result = LinkOpenResponse._();
    if (expiresAt != null) result.expiresAt = expiresAt;
    return result;
  }

  LinkOpenResponse._();

  factory LinkOpenResponse.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      LinkOpenResponse()..mergeFromBuffer(data, registry);
  factory LinkOpenResponse.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      LinkOpenResponse()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(
      _omitMessageNames ? '' : 'LinkOpenResponse',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'oniontato.v1'),
      createEmptyInstance: LinkOpenResponse.$_createMessage)
    ..aInt64(1, _omitFieldNames ? '' : 'expiresAt')
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  LinkOpenResponse clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  LinkOpenResponse copyWith(void Function(LinkOpenResponse) updates) =>
      super.copyWith((message) => updates(message as LinkOpenResponse))
          as LinkOpenResponse;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use LinkOpenResponse() / LinkOpenResponse.new instead')
  static LinkOpenResponse create() => LinkOpenResponse._();
  static $pb.GeneratedMessage $_createMessage() => LinkOpenResponse._();
  @$core.override
  LinkOpenResponse createEmptyInstance() => LinkOpenResponse._();
  @$core.pragma('dart2js:noInline')
  static LinkOpenResponse getDefault() =>
      _defaultInstance ??= $pb.GeneratedMessage.$_defaultFor<LinkOpenResponse>(
          LinkOpenResponse.$_createMessage);
  static LinkOpenResponse? _defaultInstance;

  @$pb.TagNumber(1)
  $fixnum.Int64 get expiresAt => $_getI64(0);
  @$pb.TagNumber(1)
  set expiresAt($fixnum.Int64 value) => $_setInt64(0, value);
  @$pb.TagNumber(1)
  $core.bool hasExpiresAt() => $_has(0);
  @$pb.TagNumber(1)
  void clearExpiresAt() => $_clearField(1);
}

/// QR / paste-code content (client-side only; base64url of this message
/// prefixed with "oniontato-link:").
class LinkPayload extends $pb.GeneratedMessage {
  factory LinkPayload({
    $core.String? server,
    $core.List<$core.int>? linkId,
    $core.List<$core.int>? hpkeKey,
    $core.List<$core.int>? deviceId,
    $core.String? deviceName,
    $1.Platform? platform,
  }) {
    final result = LinkPayload._();
    if (server != null) result.server = server;
    if (linkId != null) result.linkId = linkId;
    if (hpkeKey != null) result.hpkeKey = hpkeKey;
    if (deviceId != null) result.deviceId = deviceId;
    if (deviceName != null) result.deviceName = deviceName;
    if (platform != null) result.platform = platform;
    return result;
  }

  LinkPayload._();

  factory LinkPayload.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      LinkPayload()..mergeFromBuffer(data, registry);
  factory LinkPayload.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      LinkPayload()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(
      _omitMessageNames ? '' : 'LinkPayload',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'oniontato.v1'),
      createEmptyInstance: LinkPayload.$_createMessage)
    ..aOS(1, _omitFieldNames ? '' : 'server')
    ..a<$core.List<$core.int>>(
        2, _omitFieldNames ? '' : 'linkId', $pb.PbFieldType.OY)
    ..a<$core.List<$core.int>>(
        3, _omitFieldNames ? '' : 'hpkeKey', $pb.PbFieldType.OY)
    ..a<$core.List<$core.int>>(
        4, _omitFieldNames ? '' : 'deviceId', $pb.PbFieldType.OY)
    ..aOS(5, _omitFieldNames ? '' : 'deviceName')
    ..aE<$1.Platform>(6, _omitFieldNames ? '' : 'platform',
        enumValues: $1.Platform.values)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  LinkPayload clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  LinkPayload copyWith(void Function(LinkPayload) updates) =>
      super.copyWith((message) => updates(message as LinkPayload))
          as LinkPayload;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use LinkPayload() / LinkPayload.new instead')
  static LinkPayload create() => LinkPayload._();
  static $pb.GeneratedMessage $_createMessage() => LinkPayload._();
  @$core.override
  LinkPayload createEmptyInstance() => LinkPayload._();
  @$core.pragma('dart2js:noInline')
  static LinkPayload getDefault() =>
      _defaultInstance ??= $pb.GeneratedMessage.$_defaultFor<LinkPayload>(
          LinkPayload.$_createMessage);
  static LinkPayload? _defaultInstance;

  @$pb.TagNumber(1)
  $core.String get server => $_getSZ(0);
  @$pb.TagNumber(1)
  set server($core.String value) => $_setString(0, value);
  @$pb.TagNumber(1)
  $core.bool hasServer() => $_has(0);
  @$pb.TagNumber(1)
  void clearServer() => $_clearField(1);

  @$pb.TagNumber(2)
  $core.List<$core.int> get linkId => $_getN(1);
  @$pb.TagNumber(2)
  set linkId($core.List<$core.int> value) => $_setBytes(1, value);
  @$pb.TagNumber(2)
  $core.bool hasLinkId() => $_has(1);
  @$pb.TagNumber(2)
  void clearLinkId() => $_clearField(2);

  @$pb.TagNumber(3)
  $core.List<$core.int> get hpkeKey => $_getN(2);
  @$pb.TagNumber(3)
  set hpkeKey($core.List<$core.int> value) => $_setBytes(2, value);
  @$pb.TagNumber(3)
  $core.bool hasHpkeKey() => $_has(2);
  @$pb.TagNumber(3)
  void clearHpkeKey() => $_clearField(3);

  @$pb.TagNumber(4)
  $core.List<$core.int> get deviceId => $_getN(3);
  @$pb.TagNumber(4)
  set deviceId($core.List<$core.int> value) => $_setBytes(3, value);
  @$pb.TagNumber(4)
  $core.bool hasDeviceId() => $_has(3);
  @$pb.TagNumber(4)
  void clearDeviceId() => $_clearField(4);

  @$pb.TagNumber(5)
  $core.String get deviceName => $_getSZ(4);
  @$pb.TagNumber(5)
  set deviceName($core.String value) => $_setString(4, value);
  @$pb.TagNumber(5)
  $core.bool hasDeviceName() => $_has(4);
  @$pb.TagNumber(5)
  void clearDeviceName() => $_clearField(5);

  @$pb.TagNumber(6)
  $1.Platform get platform => $_getN(5);
  @$pb.TagNumber(6)
  set platform($1.Platform value) => $_setField(6, value);
  @$pb.TagNumber(6)
  $core.bool hasPlatform() => $_has(5);
  @$pb.TagNumber(6)
  void clearPlatform() => $_clearField(6);
}

class SealedBox extends $pb.GeneratedMessage {
  factory SealedBox({
    $core.List<$core.int>? enc,
    $core.List<$core.int>? ciphertext,
  }) {
    final result = SealedBox._();
    if (enc != null) result.enc = enc;
    if (ciphertext != null) result.ciphertext = ciphertext;
    return result;
  }

  SealedBox._();

  factory SealedBox.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      SealedBox()..mergeFromBuffer(data, registry);
  factory SealedBox.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      SealedBox()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(
      _omitMessageNames ? '' : 'SealedBox',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'oniontato.v1'),
      createEmptyInstance: SealedBox.$_createMessage)
    ..a<$core.List<$core.int>>(
        1, _omitFieldNames ? '' : 'enc', $pb.PbFieldType.OY)
    ..a<$core.List<$core.int>>(
        2, _omitFieldNames ? '' : 'ciphertext', $pb.PbFieldType.OY)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  SealedBox clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  SealedBox copyWith(void Function(SealedBox) updates) =>
      super.copyWith((message) => updates(message as SealedBox)) as SealedBox;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use SealedBox() / SealedBox.new instead')
  static SealedBox create() => SealedBox._();
  static $pb.GeneratedMessage $_createMessage() => SealedBox._();
  @$core.override
  SealedBox createEmptyInstance() => SealedBox._();
  @$core.pragma('dart2js:noInline')
  static SealedBox getDefault() => _defaultInstance ??=
      $pb.GeneratedMessage.$_defaultFor<SealedBox>(SealedBox.$_createMessage);
  static SealedBox? _defaultInstance;

  @$pb.TagNumber(1)
  $core.List<$core.int> get enc => $_getN(0);
  @$pb.TagNumber(1)
  set enc($core.List<$core.int> value) => $_setBytes(0, value);
  @$pb.TagNumber(1)
  $core.bool hasEnc() => $_has(0);
  @$pb.TagNumber(1)
  void clearEnc() => $_clearField(1);

  @$pb.TagNumber(2)
  $core.List<$core.int> get ciphertext => $_getN(1);
  @$pb.TagNumber(2)
  set ciphertext($core.List<$core.int> value) => $_setBytes(1, value);
  @$pb.TagNumber(2)
  $core.bool hasCiphertext() => $_has(1);
  @$pb.TagNumber(2)
  void clearCiphertext() => $_clearField(2);
}

/// Plaintext inside SealedBox. Never sent unencrypted.
class LinkBundle extends $pb.GeneratedMessage {
  factory LinkBundle({
    $core.List<$core.int>? accountSecret,
    $core.List<$core.int>? userId,
    $core.String? username,
    $core.List<$core.int>? accountKey,
  }) {
    final result = LinkBundle._();
    if (accountSecret != null) result.accountSecret = accountSecret;
    if (userId != null) result.userId = userId;
    if (username != null) result.username = username;
    if (accountKey != null) result.accountKey = accountKey;
    return result;
  }

  LinkBundle._();

  factory LinkBundle.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      LinkBundle()..mergeFromBuffer(data, registry);
  factory LinkBundle.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      LinkBundle()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(
      _omitMessageNames ? '' : 'LinkBundle',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'oniontato.v1'),
      createEmptyInstance: LinkBundle.$_createMessage)
    ..a<$core.List<$core.int>>(
        1, _omitFieldNames ? '' : 'accountSecret', $pb.PbFieldType.OY)
    ..a<$core.List<$core.int>>(
        2, _omitFieldNames ? '' : 'userId', $pb.PbFieldType.OY)
    ..aOS(3, _omitFieldNames ? '' : 'username')
    ..a<$core.List<$core.int>>(
        4, _omitFieldNames ? '' : 'accountKey', $pb.PbFieldType.OY)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  LinkBundle clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  LinkBundle copyWith(void Function(LinkBundle) updates) =>
      super.copyWith((message) => updates(message as LinkBundle)) as LinkBundle;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use LinkBundle() / LinkBundle.new instead')
  static LinkBundle create() => LinkBundle._();
  static $pb.GeneratedMessage $_createMessage() => LinkBundle._();
  @$core.override
  LinkBundle createEmptyInstance() => LinkBundle._();
  @$core.pragma('dart2js:noInline')
  static LinkBundle getDefault() => _defaultInstance ??=
      $pb.GeneratedMessage.$_defaultFor<LinkBundle>(LinkBundle.$_createMessage);
  static LinkBundle? _defaultInstance;

  @$pb.TagNumber(1)
  $core.List<$core.int> get accountSecret => $_getN(0);
  @$pb.TagNumber(1)
  set accountSecret($core.List<$core.int> value) => $_setBytes(0, value);
  @$pb.TagNumber(1)
  $core.bool hasAccountSecret() => $_has(0);
  @$pb.TagNumber(1)
  void clearAccountSecret() => $_clearField(1);

  @$pb.TagNumber(2)
  $core.List<$core.int> get userId => $_getN(1);
  @$pb.TagNumber(2)
  set userId($core.List<$core.int> value) => $_setBytes(1, value);
  @$pb.TagNumber(2)
  $core.bool hasUserId() => $_has(1);
  @$pb.TagNumber(2)
  void clearUserId() => $_clearField(2);

  @$pb.TagNumber(3)
  $core.String get username => $_getSZ(2);
  @$pb.TagNumber(3)
  set username($core.String value) => $_setString(2, value);
  @$pb.TagNumber(3)
  $core.bool hasUsername() => $_has(2);
  @$pb.TagNumber(3)
  void clearUsername() => $_clearField(3);

  @$pb.TagNumber(4)
  $core.List<$core.int> get accountKey => $_getN(3);
  @$pb.TagNumber(4)
  set accountKey($core.List<$core.int> value) => $_setBytes(3, value);
  @$pb.TagNumber(4)
  $core.bool hasAccountKey() => $_has(3);
  @$pb.TagNumber(4)
  void clearAccountKey() => $_clearField(4);
}

class LinkOfferRequest extends $pb.GeneratedMessage {
  factory LinkOfferRequest({
    $core.List<$core.int>? linkId,
    $0.DeviceCert? device,
    SealedBox? bundle,
  }) {
    final result = LinkOfferRequest._();
    if (linkId != null) result.linkId = linkId;
    if (device != null) result.device = device;
    if (bundle != null) result.bundle = bundle;
    return result;
  }

  LinkOfferRequest._();

  factory LinkOfferRequest.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      LinkOfferRequest()..mergeFromBuffer(data, registry);
  factory LinkOfferRequest.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      LinkOfferRequest()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(
      _omitMessageNames ? '' : 'LinkOfferRequest',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'oniontato.v1'),
      createEmptyInstance: LinkOfferRequest.$_createMessage)
    ..a<$core.List<$core.int>>(
        1, _omitFieldNames ? '' : 'linkId', $pb.PbFieldType.OY)
    ..aOM<$0.DeviceCert>(2, _omitFieldNames ? '' : 'device',
        subBuilder: $0.DeviceCert.$_createMessage)
    ..aOM<SealedBox>(3, _omitFieldNames ? '' : 'bundle',
        subBuilder: SealedBox.$_createMessage)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  LinkOfferRequest clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  LinkOfferRequest copyWith(void Function(LinkOfferRequest) updates) =>
      super.copyWith((message) => updates(message as LinkOfferRequest))
          as LinkOfferRequest;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use LinkOfferRequest() / LinkOfferRequest.new instead')
  static LinkOfferRequest create() => LinkOfferRequest._();
  static $pb.GeneratedMessage $_createMessage() => LinkOfferRequest._();
  @$core.override
  LinkOfferRequest createEmptyInstance() => LinkOfferRequest._();
  @$core.pragma('dart2js:noInline')
  static LinkOfferRequest getDefault() =>
      _defaultInstance ??= $pb.GeneratedMessage.$_defaultFor<LinkOfferRequest>(
          LinkOfferRequest.$_createMessage);
  static LinkOfferRequest? _defaultInstance;

  @$pb.TagNumber(1)
  $core.List<$core.int> get linkId => $_getN(0);
  @$pb.TagNumber(1)
  set linkId($core.List<$core.int> value) => $_setBytes(0, value);
  @$pb.TagNumber(1)
  $core.bool hasLinkId() => $_has(0);
  @$pb.TagNumber(1)
  void clearLinkId() => $_clearField(1);

  @$pb.TagNumber(2)
  $0.DeviceCert get device => $_getN(1);
  @$pb.TagNumber(2)
  set device($0.DeviceCert value) => $_setField(2, value);
  @$pb.TagNumber(2)
  $core.bool hasDevice() => $_has(1);
  @$pb.TagNumber(2)
  void clearDevice() => $_clearField(2);
  @$pb.TagNumber(2)
  $0.DeviceCert ensureDevice() => $_ensure(1);

  @$pb.TagNumber(3)
  SealedBox get bundle => $_getN(2);
  @$pb.TagNumber(3)
  set bundle(SealedBox value) => $_setField(3, value);
  @$pb.TagNumber(3)
  $core.bool hasBundle() => $_has(2);
  @$pb.TagNumber(3)
  void clearBundle() => $_clearField(3);
  @$pb.TagNumber(3)
  SealedBox ensureBundle() => $_ensure(2);
}

class LinkOfferResponse extends $pb.GeneratedMessage {
  factory LinkOfferResponse({
    Device? device,
  }) {
    final result = LinkOfferResponse._();
    if (device != null) result.device = device;
    return result;
  }

  LinkOfferResponse._();

  factory LinkOfferResponse.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      LinkOfferResponse()..mergeFromBuffer(data, registry);
  factory LinkOfferResponse.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      LinkOfferResponse()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(
      _omitMessageNames ? '' : 'LinkOfferResponse',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'oniontato.v1'),
      createEmptyInstance: LinkOfferResponse.$_createMessage)
    ..aOM<Device>(1, _omitFieldNames ? '' : 'device',
        subBuilder: Device.$_createMessage)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  LinkOfferResponse clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  LinkOfferResponse copyWith(void Function(LinkOfferResponse) updates) =>
      super.copyWith((message) => updates(message as LinkOfferResponse))
          as LinkOfferResponse;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use LinkOfferResponse() / LinkOfferResponse.new instead')
  static LinkOfferResponse create() => LinkOfferResponse._();
  static $pb.GeneratedMessage $_createMessage() => LinkOfferResponse._();
  @$core.override
  LinkOfferResponse createEmptyInstance() => LinkOfferResponse._();
  @$core.pragma('dart2js:noInline')
  static LinkOfferResponse getDefault() =>
      _defaultInstance ??= $pb.GeneratedMessage.$_defaultFor<LinkOfferResponse>(
          LinkOfferResponse.$_createMessage);
  static LinkOfferResponse? _defaultInstance;

  @$pb.TagNumber(1)
  Device get device => $_getN(0);
  @$pb.TagNumber(1)
  set device(Device value) => $_setField(1, value);
  @$pb.TagNumber(1)
  $core.bool hasDevice() => $_has(0);
  @$pb.TagNumber(1)
  void clearDevice() => $_clearField(1);
  @$pb.TagNumber(1)
  Device ensureDevice() => $_ensure(0);
}

/// Pushed to the waiting new device.
class LinkOffered extends $pb.GeneratedMessage {
  factory LinkOffered({
    $core.List<$core.int>? linkId,
    SealedBox? bundle,
  }) {
    final result = LinkOffered._();
    if (linkId != null) result.linkId = linkId;
    if (bundle != null) result.bundle = bundle;
    return result;
  }

  LinkOffered._();

  factory LinkOffered.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      LinkOffered()..mergeFromBuffer(data, registry);
  factory LinkOffered.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      LinkOffered()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(
      _omitMessageNames ? '' : 'LinkOffered',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'oniontato.v1'),
      createEmptyInstance: LinkOffered.$_createMessage)
    ..a<$core.List<$core.int>>(
        1, _omitFieldNames ? '' : 'linkId', $pb.PbFieldType.OY)
    ..aOM<SealedBox>(2, _omitFieldNames ? '' : 'bundle',
        subBuilder: SealedBox.$_createMessage)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  LinkOffered clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  LinkOffered copyWith(void Function(LinkOffered) updates) =>
      super.copyWith((message) => updates(message as LinkOffered))
          as LinkOffered;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use LinkOffered() / LinkOffered.new instead')
  static LinkOffered create() => LinkOffered._();
  static $pb.GeneratedMessage $_createMessage() => LinkOffered._();
  @$core.override
  LinkOffered createEmptyInstance() => LinkOffered._();
  @$core.pragma('dart2js:noInline')
  static LinkOffered getDefault() =>
      _defaultInstance ??= $pb.GeneratedMessage.$_defaultFor<LinkOffered>(
          LinkOffered.$_createMessage);
  static LinkOffered? _defaultInstance;

  @$pb.TagNumber(1)
  $core.List<$core.int> get linkId => $_getN(0);
  @$pb.TagNumber(1)
  set linkId($core.List<$core.int> value) => $_setBytes(0, value);
  @$pb.TagNumber(1)
  $core.bool hasLinkId() => $_has(0);
  @$pb.TagNumber(1)
  void clearLinkId() => $_clearField(1);

  @$pb.TagNumber(2)
  SealedBox get bundle => $_getN(1);
  @$pb.TagNumber(2)
  set bundle(SealedBox value) => $_setField(2, value);
  @$pb.TagNumber(2)
  $core.bool hasBundle() => $_has(1);
  @$pb.TagNumber(2)
  void clearBundle() => $_clearField(2);
  @$pb.TagNumber(2)
  SealedBox ensureBundle() => $_ensure(1);
}

/// Pushed to a device when it is revoked; the server then closes the socket.
class DeviceRevoked extends $pb.GeneratedMessage {
  factory DeviceRevoked({
    $core.List<$core.int>? deviceId,
  }) {
    final result = DeviceRevoked._();
    if (deviceId != null) result.deviceId = deviceId;
    return result;
  }

  DeviceRevoked._();

  factory DeviceRevoked.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      DeviceRevoked()..mergeFromBuffer(data, registry);
  factory DeviceRevoked.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      DeviceRevoked()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(
      _omitMessageNames ? '' : 'DeviceRevoked',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'oniontato.v1'),
      createEmptyInstance: DeviceRevoked.$_createMessage)
    ..a<$core.List<$core.int>>(
        1, _omitFieldNames ? '' : 'deviceId', $pb.PbFieldType.OY)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  DeviceRevoked clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  DeviceRevoked copyWith(void Function(DeviceRevoked) updates) =>
      super.copyWith((message) => updates(message as DeviceRevoked))
          as DeviceRevoked;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use DeviceRevoked() / DeviceRevoked.new instead')
  static DeviceRevoked create() => DeviceRevoked._();
  static $pb.GeneratedMessage $_createMessage() => DeviceRevoked._();
  @$core.override
  DeviceRevoked createEmptyInstance() => DeviceRevoked._();
  @$core.pragma('dart2js:noInline')
  static DeviceRevoked getDefault() =>
      _defaultInstance ??= $pb.GeneratedMessage.$_defaultFor<DeviceRevoked>(
          DeviceRevoked.$_createMessage);
  static DeviceRevoked? _defaultInstance;

  @$pb.TagNumber(1)
  $core.List<$core.int> get deviceId => $_getN(0);
  @$pb.TagNumber(1)
  set deviceId($core.List<$core.int> value) => $_setBytes(0, value);
  @$pb.TagNumber(1)
  $core.bool hasDeviceId() => $_has(0);
  @$pb.TagNumber(1)
  void clearDeviceId() => $_clearField(1);
}

const $core.bool _omitFieldNames =
    $core.bool.fromEnvironment('protobuf.omit_field_names');
const $core.bool _omitMessageNames =
    $core.bool.fromEnvironment('protobuf.omit_message_names');
