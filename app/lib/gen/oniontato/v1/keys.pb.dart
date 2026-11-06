// This is a generated file - do not edit.
//
// Generated from oniontato/v1/keys.proto.

// @dart = 3.3

// ignore_for_file: annotate_overrides, camel_case_types, comment_references
// ignore_for_file: constant_identifier_names
// ignore_for_file: curly_braces_in_flow_control_structures
// ignore_for_file: deprecated_member_use_from_same_package, library_prefixes
// ignore_for_file: non_constant_identifier_names, prefer_relative_imports

import 'dart:core' as $core;

import 'package:protobuf/protobuf.dart' as $pb;

export 'package:protobuf/protobuf.dart' show GeneratedMessageGenericExtensions;

/// MLS KeyPackages (RFC 9420), uploaded ahead of time so others can add this
/// device to a group while it is offline. Each is used at most once (claiming
/// arrives in step 2). Ciphersuite: see AGENTS.md (X-Wing draft, 0x004D).
class UploadKeyPackagesRequest extends $pb.GeneratedMessage {
  factory UploadKeyPackagesRequest({
    $core.Iterable<$core.List<$core.int>>? keyPackages,
  }) {
    final result = UploadKeyPackagesRequest._();
    if (keyPackages != null) result.keyPackages.addAll(keyPackages);
    return result;
  }

  UploadKeyPackagesRequest._();

  factory UploadKeyPackagesRequest.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      UploadKeyPackagesRequest()..mergeFromBuffer(data, registry);
  factory UploadKeyPackagesRequest.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      UploadKeyPackagesRequest()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(
      _omitMessageNames ? '' : 'UploadKeyPackagesRequest',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'oniontato.v1'),
      createEmptyInstance: UploadKeyPackagesRequest.$_createMessage)
    ..p<$core.List<$core.int>>(
        1, _omitFieldNames ? '' : 'keyPackages', $pb.PbFieldType.PY)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  UploadKeyPackagesRequest clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  UploadKeyPackagesRequest copyWith(
          void Function(UploadKeyPackagesRequest) updates) =>
      super.copyWith((message) => updates(message as UploadKeyPackagesRequest))
          as UploadKeyPackagesRequest;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated(
      'Use UploadKeyPackagesRequest() / UploadKeyPackagesRequest.new instead')
  static UploadKeyPackagesRequest create() => UploadKeyPackagesRequest._();
  static $pb.GeneratedMessage $_createMessage() => UploadKeyPackagesRequest._();
  @$core.override
  UploadKeyPackagesRequest createEmptyInstance() =>
      UploadKeyPackagesRequest._();
  @$core.pragma('dart2js:noInline')
  static UploadKeyPackagesRequest getDefault() => _defaultInstance ??=
      $pb.GeneratedMessage.$_defaultFor<UploadKeyPackagesRequest>(
          UploadKeyPackagesRequest.$_createMessage);
  static UploadKeyPackagesRequest? _defaultInstance;

  @$pb.TagNumber(1)
  $pb.PbList<$core.List<$core.int>> get keyPackages => $_getList(0);
}

class KeyPackageCountRequest extends $pb.GeneratedMessage {
  factory KeyPackageCountRequest() => KeyPackageCountRequest._();

  KeyPackageCountRequest._();

  factory KeyPackageCountRequest.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      KeyPackageCountRequest()..mergeFromBuffer(data, registry);
  factory KeyPackageCountRequest.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      KeyPackageCountRequest()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(
      _omitMessageNames ? '' : 'KeyPackageCountRequest',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'oniontato.v1'),
      createEmptyInstance: KeyPackageCountRequest.$_createMessage)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  KeyPackageCountRequest clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  KeyPackageCountRequest copyWith(
          void Function(KeyPackageCountRequest) updates) =>
      super.copyWith((message) => updates(message as KeyPackageCountRequest))
          as KeyPackageCountRequest;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated(
      'Use KeyPackageCountRequest() / KeyPackageCountRequest.new instead')
  static KeyPackageCountRequest create() => KeyPackageCountRequest._();
  static $pb.GeneratedMessage $_createMessage() => KeyPackageCountRequest._();
  @$core.override
  KeyPackageCountRequest createEmptyInstance() => KeyPackageCountRequest._();
  @$core.pragma('dart2js:noInline')
  static KeyPackageCountRequest getDefault() => _defaultInstance ??=
      $pb.GeneratedMessage.$_defaultFor<KeyPackageCountRequest>(
          KeyPackageCountRequest.$_createMessage);
  static KeyPackageCountRequest? _defaultInstance;
}

class KeyPackageCountResponse extends $pb.GeneratedMessage {
  factory KeyPackageCountResponse({
    $core.int? count,
  }) {
    final result = KeyPackageCountResponse._();
    if (count != null) result.count = count;
    return result;
  }

  KeyPackageCountResponse._();

  factory KeyPackageCountResponse.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      KeyPackageCountResponse()..mergeFromBuffer(data, registry);
  factory KeyPackageCountResponse.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      KeyPackageCountResponse()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(
      _omitMessageNames ? '' : 'KeyPackageCountResponse',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'oniontato.v1'),
      createEmptyInstance: KeyPackageCountResponse.$_createMessage)
    ..aI(1, _omitFieldNames ? '' : 'count', fieldType: $pb.PbFieldType.OU3)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  KeyPackageCountResponse clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  KeyPackageCountResponse copyWith(
          void Function(KeyPackageCountResponse) updates) =>
      super.copyWith((message) => updates(message as KeyPackageCountResponse))
          as KeyPackageCountResponse;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated(
      'Use KeyPackageCountResponse() / KeyPackageCountResponse.new instead')
  static KeyPackageCountResponse create() => KeyPackageCountResponse._();
  static $pb.GeneratedMessage $_createMessage() => KeyPackageCountResponse._();
  @$core.override
  KeyPackageCountResponse createEmptyInstance() => KeyPackageCountResponse._();
  @$core.pragma('dart2js:noInline')
  static KeyPackageCountResponse getDefault() => _defaultInstance ??=
      $pb.GeneratedMessage.$_defaultFor<KeyPackageCountResponse>(
          KeyPackageCountResponse.$_createMessage);
  static KeyPackageCountResponse? _defaultInstance;

  @$pb.TagNumber(1)
  $core.int get count => $_getIZ(0);
  @$pb.TagNumber(1)
  set count($core.int value) => $_setUnsignedInt32(0, value);
  @$pb.TagNumber(1)
  $core.bool hasCount() => $_has(0);
  @$pb.TagNumber(1)
  void clearCount() => $_clearField(1);
}

const $core.bool _omitFieldNames =
    $core.bool.fromEnvironment('protobuf.omit_field_names');
const $core.bool _omitMessageNames =
    $core.bool.fromEnvironment('protobuf.omit_message_names');
