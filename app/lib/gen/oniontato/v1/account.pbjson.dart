// This is a generated file - do not edit.
//
// Generated from oniontato/v1/account.proto.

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

@$core.Deprecated('Use challengeDescriptor instead')
const Challenge$json = {
  '1': 'Challenge',
  '2': [
    {'1': 'nonce', '3': 1, '4': 1, '5': 12, '10': 'nonce'},
    {'1': 'server_time', '3': 2, '4': 1, '5': 3, '10': 'serverTime'},
  ],
};

/// Descriptor for `Challenge`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List challengeDescriptor = $convert.base64Decode(
    'CglDaGFsbGVuZ2USFAoFbm9uY2UYASABKAxSBW5vbmNlEh8KC3NlcnZlcl90aW1lGAIgASgDUg'
    'pzZXJ2ZXJUaW1l');

@$core.Deprecated('Use authenticateDescriptor instead')
const Authenticate$json = {
  '1': 'Authenticate',
  '2': [
    {'1': 'device_id', '3': 1, '4': 1, '5': 12, '10': 'deviceId'},
    {'1': 'signature', '3': 2, '4': 1, '5': 12, '10': 'signature'},
  ],
};

/// Descriptor for `Authenticate`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List authenticateDescriptor = $convert.base64Decode(
    'CgxBdXRoZW50aWNhdGUSGwoJZGV2aWNlX2lkGAEgASgMUghkZXZpY2VJZBIcCglzaWduYXR1cm'
    'UYAiABKAxSCXNpZ25hdHVyZQ==');

@$core.Deprecated('Use resumeSessionDescriptor instead')
const ResumeSession$json = {
  '1': 'ResumeSession',
  '2': [
    {'1': 'token', '3': 1, '4': 1, '5': 9, '10': 'token'},
  ],
};

/// Descriptor for `ResumeSession`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List resumeSessionDescriptor = $convert
    .base64Decode('Cg1SZXN1bWVTZXNzaW9uEhQKBXRva2VuGAEgASgJUgV0b2tlbg==');

@$core.Deprecated('Use accountDescriptor instead')
const Account$json = {
  '1': 'Account',
  '2': [
    {'1': 'user_id', '3': 1, '4': 1, '5': 12, '10': 'userId'},
    {'1': 'username', '3': 2, '4': 1, '5': 9, '10': 'username'},
    {'1': 'account_key', '3': 3, '4': 1, '5': 12, '10': 'accountKey'},
    {'1': 'is_admin', '3': 4, '4': 1, '5': 8, '10': 'isAdmin'},
  ],
};

/// Descriptor for `Account`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List accountDescriptor = $convert.base64Decode(
    'CgdBY2NvdW50EhcKB3VzZXJfaWQYASABKAxSBnVzZXJJZBIaCgh1c2VybmFtZRgCIAEoCVIIdX'
    'Nlcm5hbWUSHwoLYWNjb3VudF9rZXkYAyABKAxSCmFjY291bnRLZXkSGQoIaXNfYWRtaW4YBCAB'
    'KAhSB2lzQWRtaW4=');

@$core.Deprecated('Use sessionDescriptor instead')
const Session$json = {
  '1': 'Session',
  '2': [
    {'1': 'token', '3': 1, '4': 1, '5': 9, '10': 'token'},
    {'1': 'expires_at', '3': 2, '4': 1, '5': 3, '10': 'expiresAt'},
    {
      '1': 'account',
      '3': 3,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.Account',
      '10': 'account'
    },
    {'1': 'device_id', '3': 4, '4': 1, '5': 12, '10': 'deviceId'},
  ],
};

/// Descriptor for `Session`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List sessionDescriptor = $convert.base64Decode(
    'CgdTZXNzaW9uEhQKBXRva2VuGAEgASgJUgV0b2tlbhIdCgpleHBpcmVzX2F0GAIgASgDUglleH'
    'BpcmVzQXQSLwoHYWNjb3VudBgDIAEoCzIVLm9uaW9udGF0by52MS5BY2NvdW50UgdhY2NvdW50'
    'EhsKCWRldmljZV9pZBgEIAEoDFIIZGV2aWNlSWQ=');

@$core.Deprecated('Use deviceCertDescriptor instead')
const DeviceCert$json = {
  '1': 'DeviceCert',
  '2': [
    {'1': 'device_id', '3': 1, '4': 1, '5': 12, '10': 'deviceId'},
    {'1': 'cert', '3': 2, '4': 1, '5': 12, '10': 'cert'},
  ],
};

/// Descriptor for `DeviceCert`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List deviceCertDescriptor = $convert.base64Decode(
    'CgpEZXZpY2VDZXJ0EhsKCWRldmljZV9pZBgBIAEoDFIIZGV2aWNlSWQSEgoEY2VydBgCIAEoDF'
    'IEY2VydA==');

@$core.Deprecated('Use registerRequestDescriptor instead')
const RegisterRequest$json = {
  '1': 'RegisterRequest',
  '2': [
    {'1': 'invite_code', '3': 1, '4': 1, '5': 9, '10': 'inviteCode'},
    {'1': 'username', '3': 2, '4': 1, '5': 9, '10': 'username'},
    {'1': 'account_key', '3': 3, '4': 1, '5': 12, '10': 'accountKey'},
    {
      '1': 'device',
      '3': 4,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.DeviceCert',
      '10': 'device'
    },
    {'1': 'signature', '3': 5, '4': 1, '5': 12, '10': 'signature'},
    {'1': 'device_name', '3': 6, '4': 1, '5': 9, '10': 'deviceName'},
    {
      '1': 'platform',
      '3': 7,
      '4': 1,
      '5': 14,
      '6': '.oniontato.v1.Platform',
      '10': 'platform'
    },
    {'1': 'display_name', '3': 8, '4': 1, '5': 9, '10': 'displayName'},
  ],
};

/// Descriptor for `RegisterRequest`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List registerRequestDescriptor = $convert.base64Decode(
    'Cg9SZWdpc3RlclJlcXVlc3QSHwoLaW52aXRlX2NvZGUYASABKAlSCmludml0ZUNvZGUSGgoIdX'
    'Nlcm5hbWUYAiABKAlSCHVzZXJuYW1lEh8KC2FjY291bnRfa2V5GAMgASgMUgphY2NvdW50S2V5'
    'EjAKBmRldmljZRgEIAEoCzIYLm9uaW9udGF0by52MS5EZXZpY2VDZXJ0UgZkZXZpY2USHAoJc2'
    'lnbmF0dXJlGAUgASgMUglzaWduYXR1cmUSHwoLZGV2aWNlX25hbWUYBiABKAlSCmRldmljZU5h'
    'bWUSMgoIcGxhdGZvcm0YByABKA4yFi5vbmlvbnRhdG8udjEuUGxhdGZvcm1SCHBsYXRmb3JtEi'
    'EKDGRpc3BsYXlfbmFtZRgIIAEoCVILZGlzcGxheU5hbWU=');

@$core.Deprecated('Use inviteDescriptor instead')
const Invite$json = {
  '1': 'Invite',
  '2': [
    {'1': 'invite_id', '3': 1, '4': 1, '5': 12, '10': 'inviteId'},
    {'1': 'code', '3': 2, '4': 1, '5': 9, '10': 'code'},
    {'1': 'created_at', '3': 3, '4': 1, '5': 3, '10': 'createdAt'},
    {'1': 'expires_at', '3': 4, '4': 1, '5': 3, '10': 'expiresAt'},
    {'1': 'used', '3': 5, '4': 1, '5': 8, '10': 'used'},
    {'1': 'revoked', '3': 6, '4': 1, '5': 8, '10': 'revoked'},
    {'1': 'used_by', '3': 7, '4': 1, '5': 9, '10': 'usedBy'},
    {'1': 'created_by', '3': 8, '4': 1, '5': 9, '10': 'createdBy'},
  ],
};

/// Descriptor for `Invite`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List inviteDescriptor = $convert.base64Decode(
    'CgZJbnZpdGUSGwoJaW52aXRlX2lkGAEgASgMUghpbnZpdGVJZBISCgRjb2RlGAIgASgJUgRjb2'
    'RlEh0KCmNyZWF0ZWRfYXQYAyABKANSCWNyZWF0ZWRBdBIdCgpleHBpcmVzX2F0GAQgASgDUgll'
    'eHBpcmVzQXQSEgoEdXNlZBgFIAEoCFIEdXNlZBIYCgdyZXZva2VkGAYgASgIUgdyZXZva2VkEh'
    'cKB3VzZWRfYnkYByABKAlSBnVzZWRCeRIdCgpjcmVhdGVkX2J5GAggASgJUgljcmVhdGVkQnk=');

@$core.Deprecated('Use createInviteRequestDescriptor instead')
const CreateInviteRequest$json = {
  '1': 'CreateInviteRequest',
  '2': [
    {'1': 'ttl_hours', '3': 1, '4': 1, '5': 13, '10': 'ttlHours'},
  ],
};

/// Descriptor for `CreateInviteRequest`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List createInviteRequestDescriptor =
    $convert.base64Decode(
        'ChNDcmVhdGVJbnZpdGVSZXF1ZXN0EhsKCXR0bF9ob3VycxgBIAEoDVIIdHRsSG91cnM=');

@$core.Deprecated('Use listInvitesRequestDescriptor instead')
const ListInvitesRequest$json = {
  '1': 'ListInvitesRequest',
  '2': [
    {'1': 'all', '3': 1, '4': 1, '5': 8, '10': 'all'},
  ],
};

/// Descriptor for `ListInvitesRequest`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List listInvitesRequestDescriptor = $convert
    .base64Decode('ChJMaXN0SW52aXRlc1JlcXVlc3QSEAoDYWxsGAEgASgIUgNhbGw=');

@$core.Deprecated('Use listInvitesResponseDescriptor instead')
const ListInvitesResponse$json = {
  '1': 'ListInvitesResponse',
  '2': [
    {
      '1': 'invites',
      '3': 1,
      '4': 3,
      '5': 11,
      '6': '.oniontato.v1.Invite',
      '10': 'invites'
    },
  ],
};

/// Descriptor for `ListInvitesResponse`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List listInvitesResponseDescriptor = $convert.base64Decode(
    'ChNMaXN0SW52aXRlc1Jlc3BvbnNlEi4KB2ludml0ZXMYASADKAsyFC5vbmlvbnRhdG8udjEuSW'
    '52aXRlUgdpbnZpdGVz');

@$core.Deprecated('Use revokeInviteRequestDescriptor instead')
const RevokeInviteRequest$json = {
  '1': 'RevokeInviteRequest',
  '2': [
    {'1': 'invite_id', '3': 1, '4': 1, '5': 12, '10': 'inviteId'},
  ],
};

/// Descriptor for `RevokeInviteRequest`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List revokeInviteRequestDescriptor =
    $convert.base64Decode(
        'ChNSZXZva2VJbnZpdGVSZXF1ZXN0EhsKCWludml0ZV9pZBgBIAEoDFIIaW52aXRlSWQ=');

@$core.Deprecated('Use profileDescriptor instead')
const Profile$json = {
  '1': 'Profile',
  '2': [
    {'1': 'username', '3': 1, '4': 1, '5': 9, '10': 'username'},
    {'1': 'display_name', '3': 2, '4': 1, '5': 9, '10': 'displayName'},
    {'1': 'avatar', '3': 3, '4': 1, '5': 12, '10': 'avatar'},
    {'1': 'avatar_mime', '3': 4, '4': 1, '5': 9, '10': 'avatarMime'},
    {'1': 'account_key', '3': 5, '4': 1, '5': 12, '10': 'accountKey'},
    {'1': 'updated_at', '3': 6, '4': 1, '5': 3, '10': 'updatedAt'},
  ],
};

/// Descriptor for `Profile`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List profileDescriptor = $convert.base64Decode(
    'CgdQcm9maWxlEhoKCHVzZXJuYW1lGAEgASgJUgh1c2VybmFtZRIhCgxkaXNwbGF5X25hbWUYAi'
    'ABKAlSC2Rpc3BsYXlOYW1lEhYKBmF2YXRhchgDIAEoDFIGYXZhdGFyEh8KC2F2YXRhcl9taW1l'
    'GAQgASgJUgphdmF0YXJNaW1lEh8KC2FjY291bnRfa2V5GAUgASgMUgphY2NvdW50S2V5Eh0KCn'
    'VwZGF0ZWRfYXQYBiABKANSCXVwZGF0ZWRBdA==');

@$core.Deprecated('Use getProfileRequestDescriptor instead')
const GetProfileRequest$json = {
  '1': 'GetProfileRequest',
  '2': [
    {'1': 'username', '3': 1, '4': 1, '5': 9, '10': 'username'},
  ],
};

/// Descriptor for `GetProfileRequest`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List getProfileRequestDescriptor = $convert.base64Decode(
    'ChFHZXRQcm9maWxlUmVxdWVzdBIaCgh1c2VybmFtZRgBIAEoCVIIdXNlcm5hbWU=');

@$core.Deprecated('Use updateProfileRequestDescriptor instead')
const UpdateProfileRequest$json = {
  '1': 'UpdateProfileRequest',
  '2': [
    {
      '1': 'display_name',
      '3': 1,
      '4': 1,
      '5': 9,
      '9': 0,
      '10': 'displayName',
      '17': true
    },
    {
      '1': 'avatar',
      '3': 2,
      '4': 1,
      '5': 12,
      '9': 1,
      '10': 'avatar',
      '17': true
    },
    {'1': 'avatar_mime', '3': 3, '4': 1, '5': 9, '10': 'avatarMime'},
  ],
  '8': [
    {'1': '_display_name'},
    {'1': '_avatar'},
  ],
};

/// Descriptor for `UpdateProfileRequest`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List updateProfileRequestDescriptor = $convert.base64Decode(
    'ChRVcGRhdGVQcm9maWxlUmVxdWVzdBImCgxkaXNwbGF5X25hbWUYASABKAlIAFILZGlzcGxheU'
    '5hbWWIAQESGwoGYXZhdGFyGAIgASgMSAFSBmF2YXRhcogBARIfCgthdmF0YXJfbWltZRgDIAEo'
    'CVIKYXZhdGFyTWltZUIPCg1fZGlzcGxheV9uYW1lQgkKB19hdmF0YXI=');

@$core.Deprecated('Use searchUsernameRequestDescriptor instead')
const SearchUsernameRequest$json = {
  '1': 'SearchUsernameRequest',
  '2': [
    {'1': 'username', '3': 1, '4': 1, '5': 9, '10': 'username'},
  ],
};

/// Descriptor for `SearchUsernameRequest`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List searchUsernameRequestDescriptor =
    $convert.base64Decode(
        'ChVTZWFyY2hVc2VybmFtZVJlcXVlc3QSGgoIdXNlcm5hbWUYASABKAlSCHVzZXJuYW1l');

@$core.Deprecated('Use userCardDescriptor instead')
const UserCard$json = {
  '1': 'UserCard',
  '2': [
    {
      '1': 'profile',
      '3': 1,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.Profile',
      '10': 'profile'
    },
    {
      '1': 'devices',
      '3': 2,
      '4': 3,
      '5': 11,
      '6': '.oniontato.v1.DeviceCert',
      '10': 'devices'
    },
  ],
};

/// Descriptor for `UserCard`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List userCardDescriptor = $convert.base64Decode(
    'CghVc2VyQ2FyZBIvCgdwcm9maWxlGAEgASgLMhUub25pb250YXRvLnYxLlByb2ZpbGVSB3Byb2'
    'ZpbGUSMgoHZGV2aWNlcxgCIAMoCzIYLm9uaW9udGF0by52MS5EZXZpY2VDZXJ0UgdkZXZpY2Vz');

@$core.Deprecated('Use searchUsernameResponseDescriptor instead')
const SearchUsernameResponse$json = {
  '1': 'SearchUsernameResponse',
  '2': [
    {
      '1': 'user',
      '3': 1,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.UserCard',
      '9': 0,
      '10': 'user',
      '17': true
    },
  ],
  '8': [
    {'1': '_user'},
  ],
};

/// Descriptor for `SearchUsernameResponse`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List searchUsernameResponseDescriptor =
    $convert.base64Decode(
        'ChZTZWFyY2hVc2VybmFtZVJlc3BvbnNlEi8KBHVzZXIYASABKAsyFi5vbmlvbnRhdG8udjEuVX'
        'NlckNhcmRIAFIEdXNlcogBAUIHCgVfdXNlcg==');
