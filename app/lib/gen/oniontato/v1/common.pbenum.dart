// This is a generated file - do not edit.
//
// Generated from oniontato/v1/common.proto.

// @dart = 3.3

// ignore_for_file: annotate_overrides, camel_case_types, comment_references
// ignore_for_file: constant_identifier_names
// ignore_for_file: curly_braces_in_flow_control_structures
// ignore_for_file: deprecated_member_use_from_same_package, library_prefixes
// ignore_for_file: non_constant_identifier_names, prefer_relative_imports

import 'dart:core' as $core;

import 'package:protobuf/protobuf.dart' as $pb;

class Platform extends $pb.ProtobufEnum {
  static const Platform PLATFORM_UNSPECIFIED =
      Platform._(0, _omitEnumNames ? '' : 'PLATFORM_UNSPECIFIED');
  static const Platform PLATFORM_MACOS =
      Platform._(1, _omitEnumNames ? '' : 'PLATFORM_MACOS');
  static const Platform PLATFORM_WINDOWS =
      Platform._(2, _omitEnumNames ? '' : 'PLATFORM_WINDOWS');
  static const Platform PLATFORM_LINUX =
      Platform._(3, _omitEnumNames ? '' : 'PLATFORM_LINUX');
  static const Platform PLATFORM_WEB =
      Platform._(4, _omitEnumNames ? '' : 'PLATFORM_WEB');
  static const Platform PLATFORM_ANDROID =
      Platform._(5, _omitEnumNames ? '' : 'PLATFORM_ANDROID');
  static const Platform PLATFORM_IOS =
      Platform._(6, _omitEnumNames ? '' : 'PLATFORM_IOS');

  static const $core.List<Platform> values = <Platform>[
    PLATFORM_UNSPECIFIED,
    PLATFORM_MACOS,
    PLATFORM_WINDOWS,
    PLATFORM_LINUX,
    PLATFORM_WEB,
    PLATFORM_ANDROID,
    PLATFORM_IOS,
  ];

  static final $core.List<Platform?> _byValue =
      $pb.ProtobufEnum.$_initByValueList(values, 6);
  static Platform? valueOf($core.int value) =>
      value < 0 || value >= _byValue.length ? null : _byValue[value];

  const Platform._(super.value, super.name);
}

class ErrorCode extends $pb.ProtobufEnum {
  static const ErrorCode ERROR_CODE_UNSPECIFIED =
      ErrorCode._(0, _omitEnumNames ? '' : 'ERROR_CODE_UNSPECIFIED');
  static const ErrorCode ERROR_CODE_BAD_REQUEST =
      ErrorCode._(1, _omitEnumNames ? '' : 'ERROR_CODE_BAD_REQUEST');
  static const ErrorCode ERROR_CODE_UNAUTHENTICATED =
      ErrorCode._(2, _omitEnumNames ? '' : 'ERROR_CODE_UNAUTHENTICATED');
  static const ErrorCode ERROR_CODE_FORBIDDEN =
      ErrorCode._(3, _omitEnumNames ? '' : 'ERROR_CODE_FORBIDDEN');
  static const ErrorCode ERROR_CODE_NOT_FOUND =
      ErrorCode._(4, _omitEnumNames ? '' : 'ERROR_CODE_NOT_FOUND');
  static const ErrorCode ERROR_CODE_CONFLICT =
      ErrorCode._(5, _omitEnumNames ? '' : 'ERROR_CODE_CONFLICT');
  static const ErrorCode ERROR_CODE_RATE_LIMITED =
      ErrorCode._(6, _omitEnumNames ? '' : 'ERROR_CODE_RATE_LIMITED');
  static const ErrorCode ERROR_CODE_INVITE_INVALID =
      ErrorCode._(7, _omitEnumNames ? '' : 'ERROR_CODE_INVITE_INVALID');
  static const ErrorCode ERROR_CODE_USERNAME_TAKEN =
      ErrorCode._(8, _omitEnumNames ? '' : 'ERROR_CODE_USERNAME_TAKEN');
  static const ErrorCode ERROR_CODE_USERNAME_INVALID =
      ErrorCode._(9, _omitEnumNames ? '' : 'ERROR_CODE_USERNAME_INVALID');
  static const ErrorCode ERROR_CODE_EXPIRED =
      ErrorCode._(10, _omitEnumNames ? '' : 'ERROR_CODE_EXPIRED');
  static const ErrorCode ERROR_CODE_TOO_LARGE =
      ErrorCode._(11, _omitEnumNames ? '' : 'ERROR_CODE_TOO_LARGE');
  static const ErrorCode ERROR_CODE_BAD_SIGNATURE =
      ErrorCode._(12, _omitEnumNames ? '' : 'ERROR_CODE_BAD_SIGNATURE');
  static const ErrorCode ERROR_CODE_INTERNAL =
      ErrorCode._(13, _omitEnumNames ? '' : 'ERROR_CODE_INTERNAL');

  static const $core.List<ErrorCode> values = <ErrorCode>[
    ERROR_CODE_UNSPECIFIED,
    ERROR_CODE_BAD_REQUEST,
    ERROR_CODE_UNAUTHENTICATED,
    ERROR_CODE_FORBIDDEN,
    ERROR_CODE_NOT_FOUND,
    ERROR_CODE_CONFLICT,
    ERROR_CODE_RATE_LIMITED,
    ERROR_CODE_INVITE_INVALID,
    ERROR_CODE_USERNAME_TAKEN,
    ERROR_CODE_USERNAME_INVALID,
    ERROR_CODE_EXPIRED,
    ERROR_CODE_TOO_LARGE,
    ERROR_CODE_BAD_SIGNATURE,
    ERROR_CODE_INTERNAL,
  ];

  static final $core.List<ErrorCode?> _byValue =
      $pb.ProtobufEnum.$_initByValueList(values, 13);
  static ErrorCode? valueOf($core.int value) =>
      value < 0 || value >= _byValue.length ? null : _byValue[value];

  const ErrorCode._(super.value, super.name);
}

const $core.bool _omitEnumNames =
    $core.bool.fromEnvironment('protobuf.omit_enum_names');
