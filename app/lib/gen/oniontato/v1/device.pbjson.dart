// This is a generated file - do not edit.
//
// Generated from oniontato/v1/device.proto.

// @dart = 3.3

// ignore_for_file: annotate_overrides, camel_case_types, comment_references
// ignore_for_file: constant_identifier_names
// ignore_for_file: curly_braces_in_flow_control_structures
// ignore_for_file: deprecated_member_use_from_same_package, library_prefixes
// ignore_for_file: non_constant_identifier_names, prefer_relative_imports
// ignore_for_file: unused_import

import 'dart:convert' as $convert;
import 'dart:core' as $core;
import 'dart:typed_data' as $typed_data;

@$core.Deprecated('Use deviceDescriptor instead')
const Device$json = {
  '1': 'Device',
  '2': [
    {'1': 'device_id', '3': 1, '4': 1, '5': 12, '10': 'deviceId'},
    {'1': 'name', '3': 2, '4': 1, '5': 9, '10': 'name'},
    {
      '1': 'platform',
      '3': 3,
      '4': 1,
      '5': 14,
      '6': '.oniontato.v1.Platform',
      '10': 'platform'
    },
    {'1': 'created_at', '3': 4, '4': 1, '5': 3, '10': 'createdAt'},
    {'1': 'last_seen_at', '3': 5, '4': 1, '5': 3, '10': 'lastSeenAt'},
    {'1': 'current', '3': 6, '4': 1, '5': 8, '10': 'current'},
  ],
};

/// Descriptor for `Device`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List deviceDescriptor = $convert.base64Decode(
    'CgZEZXZpY2USGwoJZGV2aWNlX2lkGAEgASgMUghkZXZpY2VJZBISCgRuYW1lGAIgASgJUgRuYW'
    '1lEjIKCHBsYXRmb3JtGAMgASgOMhYub25pb250YXRvLnYxLlBsYXRmb3JtUghwbGF0Zm9ybRId'
    'CgpjcmVhdGVkX2F0GAQgASgDUgljcmVhdGVkQXQSIAoMbGFzdF9zZWVuX2F0GAUgASgDUgpsYX'
    'N0U2VlbkF0EhgKB2N1cnJlbnQYBiABKAhSB2N1cnJlbnQ=');

@$core.Deprecated('Use listDevicesRequestDescriptor instead')
const ListDevicesRequest$json = {
  '1': 'ListDevicesRequest',
};

/// Descriptor for `ListDevicesRequest`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List listDevicesRequestDescriptor =
    $convert.base64Decode('ChJMaXN0RGV2aWNlc1JlcXVlc3Q=');

@$core.Deprecated('Use listDevicesResponseDescriptor instead')
const ListDevicesResponse$json = {
  '1': 'ListDevicesResponse',
  '2': [
    {
      '1': 'devices',
      '3': 1,
      '4': 3,
      '5': 11,
      '6': '.oniontato.v1.Device',
      '10': 'devices'
    },
  ],
};

/// Descriptor for `ListDevicesResponse`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List listDevicesResponseDescriptor = $convert.base64Decode(
    'ChNMaXN0RGV2aWNlc1Jlc3BvbnNlEi4KB2RldmljZXMYASADKAsyFC5vbmlvbnRhdG8udjEuRG'
    'V2aWNlUgdkZXZpY2Vz');

@$core.Deprecated('Use revokeDeviceRequestDescriptor instead')
const RevokeDeviceRequest$json = {
  '1': 'RevokeDeviceRequest',
  '2': [
    {'1': 'device_id', '3': 1, '4': 1, '5': 12, '10': 'deviceId'},
  ],
};

/// Descriptor for `RevokeDeviceRequest`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List revokeDeviceRequestDescriptor =
    $convert.base64Decode(
        'ChNSZXZva2VEZXZpY2VSZXF1ZXN0EhsKCWRldmljZV9pZBgBIAEoDFIIZGV2aWNlSWQ=');

@$core.Deprecated('Use renameDeviceRequestDescriptor instead')
const RenameDeviceRequest$json = {
  '1': 'RenameDeviceRequest',
  '2': [
    {'1': 'device_id', '3': 1, '4': 1, '5': 12, '10': 'deviceId'},
    {'1': 'name', '3': 2, '4': 1, '5': 9, '10': 'name'},
  ],
};

/// Descriptor for `RenameDeviceRequest`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List renameDeviceRequestDescriptor = $convert.base64Decode(
    'ChNSZW5hbWVEZXZpY2VSZXF1ZXN0EhsKCWRldmljZV9pZBgBIAEoDFIIZGV2aWNlSWQSEgoEbm'
    'FtZRgCIAEoCVIEbmFtZQ==');

@$core.Deprecated('Use linkOpenRequestDescriptor instead')
const LinkOpenRequest$json = {
  '1': 'LinkOpenRequest',
  '2': [
    {'1': 'link_id', '3': 1, '4': 1, '5': 12, '10': 'linkId'},
    {'1': 'hpke_key', '3': 2, '4': 1, '5': 12, '10': 'hpkeKey'},
    {'1': 'device_id', '3': 3, '4': 1, '5': 12, '10': 'deviceId'},
    {'1': 'device_name', '3': 4, '4': 1, '5': 9, '10': 'deviceName'},
    {
      '1': 'platform',
      '3': 5,
      '4': 1,
      '5': 14,
      '6': '.oniontato.v1.Platform',
      '10': 'platform'
    },
  ],
};

/// Descriptor for `LinkOpenRequest`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List linkOpenRequestDescriptor = $convert.base64Decode(
    'Cg9MaW5rT3BlblJlcXVlc3QSFwoHbGlua19pZBgBIAEoDFIGbGlua0lkEhkKCGhwa2Vfa2V5GA'
    'IgASgMUgdocGtlS2V5EhsKCWRldmljZV9pZBgDIAEoDFIIZGV2aWNlSWQSHwoLZGV2aWNlX25h'
    'bWUYBCABKAlSCmRldmljZU5hbWUSMgoIcGxhdGZvcm0YBSABKA4yFi5vbmlvbnRhdG8udjEuUG'
    'xhdGZvcm1SCHBsYXRmb3Jt');

@$core.Deprecated('Use linkOpenResponseDescriptor instead')
const LinkOpenResponse$json = {
  '1': 'LinkOpenResponse',
  '2': [
    {'1': 'expires_at', '3': 1, '4': 1, '5': 3, '10': 'expiresAt'},
  ],
};

/// Descriptor for `LinkOpenResponse`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List linkOpenResponseDescriptor = $convert.base64Decode(
    'ChBMaW5rT3BlblJlc3BvbnNlEh0KCmV4cGlyZXNfYXQYASABKANSCWV4cGlyZXNBdA==');

@$core.Deprecated('Use linkPayloadDescriptor instead')
const LinkPayload$json = {
  '1': 'LinkPayload',
  '2': [
    {'1': 'server', '3': 1, '4': 1, '5': 9, '10': 'server'},
    {'1': 'link_id', '3': 2, '4': 1, '5': 12, '10': 'linkId'},
    {'1': 'hpke_key', '3': 3, '4': 1, '5': 12, '10': 'hpkeKey'},
    {'1': 'device_id', '3': 4, '4': 1, '5': 12, '10': 'deviceId'},
    {'1': 'device_name', '3': 5, '4': 1, '5': 9, '10': 'deviceName'},
    {
      '1': 'platform',
      '3': 6,
      '4': 1,
      '5': 14,
      '6': '.oniontato.v1.Platform',
      '10': 'platform'
    },
  ],
};

/// Descriptor for `LinkPayload`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List linkPayloadDescriptor = $convert.base64Decode(
    'CgtMaW5rUGF5bG9hZBIWCgZzZXJ2ZXIYASABKAlSBnNlcnZlchIXCgdsaW5rX2lkGAIgASgMUg'
    'ZsaW5rSWQSGQoIaHBrZV9rZXkYAyABKAxSB2hwa2VLZXkSGwoJZGV2aWNlX2lkGAQgASgMUghk'
    'ZXZpY2VJZBIfCgtkZXZpY2VfbmFtZRgFIAEoCVIKZGV2aWNlTmFtZRIyCghwbGF0Zm9ybRgGIA'
    'EoDjIWLm9uaW9udGF0by52MS5QbGF0Zm9ybVIIcGxhdGZvcm0=');

@$core.Deprecated('Use sealedBoxDescriptor instead')
const SealedBox$json = {
  '1': 'SealedBox',
  '2': [
    {'1': 'enc', '3': 1, '4': 1, '5': 12, '10': 'enc'},
    {'1': 'ciphertext', '3': 2, '4': 1, '5': 12, '10': 'ciphertext'},
  ],
};

/// Descriptor for `SealedBox`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List sealedBoxDescriptor = $convert.base64Decode(
    'CglTZWFsZWRCb3gSEAoDZW5jGAEgASgMUgNlbmMSHgoKY2lwaGVydGV4dBgCIAEoDFIKY2lwaG'
    'VydGV4dA==');

@$core.Deprecated('Use linkBundleDescriptor instead')
const LinkBundle$json = {
  '1': 'LinkBundle',
  '2': [
    {'1': 'account_secret', '3': 1, '4': 1, '5': 12, '10': 'accountSecret'},
    {'1': 'user_id', '3': 2, '4': 1, '5': 12, '10': 'userId'},
    {'1': 'username', '3': 3, '4': 1, '5': 9, '10': 'username'},
    {'1': 'account_key', '3': 4, '4': 1, '5': 12, '10': 'accountKey'},
  ],
};

/// Descriptor for `LinkBundle`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List linkBundleDescriptor = $convert.base64Decode(
    'CgpMaW5rQnVuZGxlEiUKDmFjY291bnRfc2VjcmV0GAEgASgMUg1hY2NvdW50U2VjcmV0EhcKB3'
    'VzZXJfaWQYAiABKAxSBnVzZXJJZBIaCgh1c2VybmFtZRgDIAEoCVIIdXNlcm5hbWUSHwoLYWNj'
    'b3VudF9rZXkYBCABKAxSCmFjY291bnRLZXk=');

@$core.Deprecated('Use linkOfferRequestDescriptor instead')
const LinkOfferRequest$json = {
  '1': 'LinkOfferRequest',
  '2': [
    {'1': 'link_id', '3': 1, '4': 1, '5': 12, '10': 'linkId'},
    {
      '1': 'device',
      '3': 2,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.DeviceCert',
      '10': 'device'
    },
    {
      '1': 'bundle',
      '3': 3,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.SealedBox',
      '10': 'bundle'
    },
  ],
};

/// Descriptor for `LinkOfferRequest`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List linkOfferRequestDescriptor = $convert.base64Decode(
    'ChBMaW5rT2ZmZXJSZXF1ZXN0EhcKB2xpbmtfaWQYASABKAxSBmxpbmtJZBIwCgZkZXZpY2UYAi'
    'ABKAsyGC5vbmlvbnRhdG8udjEuRGV2aWNlQ2VydFIGZGV2aWNlEi8KBmJ1bmRsZRgDIAEoCzIX'
    'Lm9uaW9udGF0by52MS5TZWFsZWRCb3hSBmJ1bmRsZQ==');

@$core.Deprecated('Use linkOfferResponseDescriptor instead')
const LinkOfferResponse$json = {
  '1': 'LinkOfferResponse',
  '2': [
    {
      '1': 'device',
      '3': 1,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.Device',
      '10': 'device'
    },
  ],
};

/// Descriptor for `LinkOfferResponse`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List linkOfferResponseDescriptor = $convert.base64Decode(
    'ChFMaW5rT2ZmZXJSZXNwb25zZRIsCgZkZXZpY2UYASABKAsyFC5vbmlvbnRhdG8udjEuRGV2aW'
    'NlUgZkZXZpY2U=');

@$core.Deprecated('Use linkOfferedDescriptor instead')
const LinkOffered$json = {
  '1': 'LinkOffered',
  '2': [
    {'1': 'link_id', '3': 1, '4': 1, '5': 12, '10': 'linkId'},
    {
      '1': 'bundle',
      '3': 2,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.SealedBox',
      '10': 'bundle'
    },
  ],
};

/// Descriptor for `LinkOffered`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List linkOfferedDescriptor = $convert.base64Decode(
    'CgtMaW5rT2ZmZXJlZBIXCgdsaW5rX2lkGAEgASgMUgZsaW5rSWQSLwoGYnVuZGxlGAIgASgLMh'
    'cub25pb250YXRvLnYxLlNlYWxlZEJveFIGYnVuZGxl');

@$core.Deprecated('Use deviceRevokedDescriptor instead')
const DeviceRevoked$json = {
  '1': 'DeviceRevoked',
  '2': [
    {'1': 'device_id', '3': 1, '4': 1, '5': 12, '10': 'deviceId'},
  ],
};

/// Descriptor for `DeviceRevoked`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List deviceRevokedDescriptor = $convert.base64Decode(
    'Cg1EZXZpY2VSZXZva2VkEhsKCWRldmljZV9pZBgBIAEoDFIIZGV2aWNlSWQ=');
