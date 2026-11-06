// This is a generated file - do not edit.
//
// Generated from oniontato/v1/keys.proto.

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

@$core.Deprecated('Use uploadKeyPackagesRequestDescriptor instead')
const UploadKeyPackagesRequest$json = {
  '1': 'UploadKeyPackagesRequest',
  '2': [
    {'1': 'key_packages', '3': 1, '4': 3, '5': 12, '10': 'keyPackages'},
  ],
};

/// Descriptor for `UploadKeyPackagesRequest`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List uploadKeyPackagesRequestDescriptor =
    $convert.base64Decode(
        'ChhVcGxvYWRLZXlQYWNrYWdlc1JlcXVlc3QSIQoMa2V5X3BhY2thZ2VzGAEgAygMUgtrZXlQYW'
        'NrYWdlcw==');

@$core.Deprecated('Use keyPackageCountRequestDescriptor instead')
const KeyPackageCountRequest$json = {
  '1': 'KeyPackageCountRequest',
};

/// Descriptor for `KeyPackageCountRequest`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List keyPackageCountRequestDescriptor =
    $convert.base64Decode('ChZLZXlQYWNrYWdlQ291bnRSZXF1ZXN0');

@$core.Deprecated('Use keyPackageCountResponseDescriptor instead')
const KeyPackageCountResponse$json = {
  '1': 'KeyPackageCountResponse',
  '2': [
    {'1': 'count', '3': 1, '4': 1, '5': 13, '10': 'count'},
  ],
};

/// Descriptor for `KeyPackageCountResponse`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List keyPackageCountResponseDescriptor =
    $convert.base64Decode(
        'ChdLZXlQYWNrYWdlQ291bnRSZXNwb25zZRIUCgVjb3VudBgBIAEoDVIFY291bnQ=');
