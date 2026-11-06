// This is a generated file - do not edit.
//
// Generated from oniontato/v1/common.proto.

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

@$core.Deprecated('Use platformDescriptor instead')
const Platform$json = {
  '1': 'Platform',
  '2': [
    {'1': 'PLATFORM_UNSPECIFIED', '2': 0},
    {'1': 'PLATFORM_MACOS', '2': 1},
    {'1': 'PLATFORM_WINDOWS', '2': 2},
    {'1': 'PLATFORM_LINUX', '2': 3},
    {'1': 'PLATFORM_WEB', '2': 4},
    {'1': 'PLATFORM_ANDROID', '2': 5},
    {'1': 'PLATFORM_IOS', '2': 6},
  ],
};

/// Descriptor for `Platform`. Decode as a `google.protobuf.EnumDescriptorProto`.
final $typed_data.Uint8List platformDescriptor = $convert.base64Decode(
    'CghQbGF0Zm9ybRIYChRQTEFURk9STV9VTlNQRUNJRklFRBAAEhIKDlBMQVRGT1JNX01BQ09TEA'
    'ESFAoQUExBVEZPUk1fV0lORE9XUxACEhIKDlBMQVRGT1JNX0xJTlVYEAMSEAoMUExBVEZPUk1f'
    'V0VCEAQSFAoQUExBVEZPUk1fQU5EUk9JRBAFEhAKDFBMQVRGT1JNX0lPUxAG');

@$core.Deprecated('Use errorCodeDescriptor instead')
const ErrorCode$json = {
  '1': 'ErrorCode',
  '2': [
    {'1': 'ERROR_CODE_UNSPECIFIED', '2': 0},
    {'1': 'ERROR_CODE_BAD_REQUEST', '2': 1},
    {'1': 'ERROR_CODE_UNAUTHENTICATED', '2': 2},
    {'1': 'ERROR_CODE_FORBIDDEN', '2': 3},
    {'1': 'ERROR_CODE_NOT_FOUND', '2': 4},
    {'1': 'ERROR_CODE_CONFLICT', '2': 5},
    {'1': 'ERROR_CODE_RATE_LIMITED', '2': 6},
    {'1': 'ERROR_CODE_INVITE_INVALID', '2': 7},
    {'1': 'ERROR_CODE_USERNAME_TAKEN', '2': 8},
    {'1': 'ERROR_CODE_USERNAME_INVALID', '2': 9},
    {'1': 'ERROR_CODE_EXPIRED', '2': 10},
    {'1': 'ERROR_CODE_TOO_LARGE', '2': 11},
    {'1': 'ERROR_CODE_BAD_SIGNATURE', '2': 12},
    {'1': 'ERROR_CODE_INTERNAL', '2': 13},
  ],
};

/// Descriptor for `ErrorCode`. Decode as a `google.protobuf.EnumDescriptorProto`.
final $typed_data.Uint8List errorCodeDescriptor = $convert.base64Decode(
    'CglFcnJvckNvZGUSGgoWRVJST1JfQ09ERV9VTlNQRUNJRklFRBAAEhoKFkVSUk9SX0NPREVfQk'
    'FEX1JFUVVFU1QQARIeChpFUlJPUl9DT0RFX1VOQVVUSEVOVElDQVRFRBACEhgKFEVSUk9SX0NP'
    'REVfRk9SQklEREVOEAMSGAoURVJST1JfQ09ERV9OT1RfRk9VTkQQBBIXChNFUlJPUl9DT0RFX0'
    'NPTkZMSUNUEAUSGwoXRVJST1JfQ09ERV9SQVRFX0xJTUlURUQQBhIdChlFUlJPUl9DT0RFX0lO'
    'VklURV9JTlZBTElEEAcSHQoZRVJST1JfQ09ERV9VU0VSTkFNRV9UQUtFThAIEh8KG0VSUk9SX0'
    'NPREVfVVNFUk5BTUVfSU5WQUxJRBAJEhYKEkVSUk9SX0NPREVfRVhQSVJFRBAKEhgKFEVSUk9S'
    'X0NPREVfVE9PX0xBUkdFEAsSHAoYRVJST1JfQ09ERV9CQURfU0lHTkFUVVJFEAwSFwoTRVJST1'
    'JfQ09ERV9JTlRFUk5BTBAN');

@$core.Deprecated('Use errorDescriptor instead')
const Error$json = {
  '1': 'Error',
  '2': [
    {
      '1': 'code',
      '3': 1,
      '4': 1,
      '5': 14,
      '6': '.oniontato.v1.ErrorCode',
      '10': 'code'
    },
    {'1': 'message', '3': 2, '4': 1, '5': 9, '10': 'message'},
  ],
};

/// Descriptor for `Error`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List errorDescriptor = $convert.base64Decode(
    'CgVFcnJvchIrCgRjb2RlGAEgASgOMhcub25pb250YXRvLnYxLkVycm9yQ29kZVIEY29kZRIYCg'
    'dtZXNzYWdlGAIgASgJUgdtZXNzYWdl');

@$core.Deprecated('Use ackDescriptor instead')
const Ack$json = {
  '1': 'Ack',
};

/// Descriptor for `Ack`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List ackDescriptor = $convert.base64Decode('CgNBY2s=');

@$core.Deprecated('Use pingDescriptor instead')
const Ping$json = {
  '1': 'Ping',
};

/// Descriptor for `Ping`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List pingDescriptor = $convert.base64Decode('CgRQaW5n');

@$core.Deprecated('Use pongDescriptor instead')
const Pong$json = {
  '1': 'Pong',
  '2': [
    {'1': 'server_time', '3': 1, '4': 1, '5': 3, '10': 'serverTime'},
  ],
};

/// Descriptor for `Pong`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List pongDescriptor = $convert
    .base64Decode('CgRQb25nEh8KC3NlcnZlcl90aW1lGAEgASgDUgpzZXJ2ZXJUaW1l');
