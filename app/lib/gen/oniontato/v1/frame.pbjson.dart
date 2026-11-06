// This is a generated file - do not edit.
//
// Generated from oniontato/v1/frame.proto.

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

@$core.Deprecated('Use clientFrameDescriptor instead')
const ClientFrame$json = {
  '1': 'ClientFrame',
  '2': [
    {'1': 'request_id', '3': 1, '4': 1, '5': 4, '10': 'requestId'},
    {
      '1': 'ping',
      '3': 2,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.Ping',
      '9': 0,
      '10': 'ping'
    },
    {
      '1': 'authenticate',
      '3': 10,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.Authenticate',
      '9': 0,
      '10': 'authenticate'
    },
    {
      '1': 'resume',
      '3': 11,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.ResumeSession',
      '9': 0,
      '10': 'resume'
    },
    {
      '1': 'register',
      '3': 12,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.RegisterRequest',
      '9': 0,
      '10': 'register'
    },
    {
      '1': 'link_open',
      '3': 13,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.LinkOpenRequest',
      '9': 0,
      '10': 'linkOpen'
    },
    {
      '1': 'create_invite',
      '3': 20,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.CreateInviteRequest',
      '9': 0,
      '10': 'createInvite'
    },
    {
      '1': 'list_invites',
      '3': 21,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.ListInvitesRequest',
      '9': 0,
      '10': 'listInvites'
    },
    {
      '1': 'revoke_invite',
      '3': 22,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.RevokeInviteRequest',
      '9': 0,
      '10': 'revokeInvite'
    },
    {
      '1': 'get_profile',
      '3': 30,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.GetProfileRequest',
      '9': 0,
      '10': 'getProfile'
    },
    {
      '1': 'update_profile',
      '3': 31,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.UpdateProfileRequest',
      '9': 0,
      '10': 'updateProfile'
    },
    {
      '1': 'search_username',
      '3': 32,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.SearchUsernameRequest',
      '9': 0,
      '10': 'searchUsername'
    },
    {
      '1': 'list_devices',
      '3': 40,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.ListDevicesRequest',
      '9': 0,
      '10': 'listDevices'
    },
    {
      '1': 'revoke_device',
      '3': 41,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.RevokeDeviceRequest',
      '9': 0,
      '10': 'revokeDevice'
    },
    {
      '1': 'rename_device',
      '3': 42,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.RenameDeviceRequest',
      '9': 0,
      '10': 'renameDevice'
    },
    {
      '1': 'link_offer',
      '3': 43,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.LinkOfferRequest',
      '9': 0,
      '10': 'linkOffer'
    },
    {
      '1': 'upload_key_packages',
      '3': 50,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.UploadKeyPackagesRequest',
      '9': 0,
      '10': 'uploadKeyPackages'
    },
    {
      '1': 'key_package_count',
      '3': 51,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.KeyPackageCountRequest',
      '9': 0,
      '10': 'keyPackageCount'
    },
  ],
  '8': [
    {'1': 'body'},
  ],
};

/// Descriptor for `ClientFrame`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List clientFrameDescriptor = $convert.base64Decode(
    'CgtDbGllbnRGcmFtZRIdCgpyZXF1ZXN0X2lkGAEgASgEUglyZXF1ZXN0SWQSKAoEcGluZxgCIA'
    'EoCzISLm9uaW9udGF0by52MS5QaW5nSABSBHBpbmcSQAoMYXV0aGVudGljYXRlGAogASgLMhou'
    'b25pb250YXRvLnYxLkF1dGhlbnRpY2F0ZUgAUgxhdXRoZW50aWNhdGUSNQoGcmVzdW1lGAsgAS'
    'gLMhsub25pb250YXRvLnYxLlJlc3VtZVNlc3Npb25IAFIGcmVzdW1lEjsKCHJlZ2lzdGVyGAwg'
    'ASgLMh0ub25pb250YXRvLnYxLlJlZ2lzdGVyUmVxdWVzdEgAUghyZWdpc3RlchI8CglsaW5rX2'
    '9wZW4YDSABKAsyHS5vbmlvbnRhdG8udjEuTGlua09wZW5SZXF1ZXN0SABSCGxpbmtPcGVuEkgK'
    'DWNyZWF0ZV9pbnZpdGUYFCABKAsyIS5vbmlvbnRhdG8udjEuQ3JlYXRlSW52aXRlUmVxdWVzdE'
    'gAUgxjcmVhdGVJbnZpdGUSRQoMbGlzdF9pbnZpdGVzGBUgASgLMiAub25pb250YXRvLnYxLkxp'
    'c3RJbnZpdGVzUmVxdWVzdEgAUgtsaXN0SW52aXRlcxJICg1yZXZva2VfaW52aXRlGBYgASgLMi'
    'Eub25pb250YXRvLnYxLlJldm9rZUludml0ZVJlcXVlc3RIAFIMcmV2b2tlSW52aXRlEkIKC2dl'
    'dF9wcm9maWxlGB4gASgLMh8ub25pb250YXRvLnYxLkdldFByb2ZpbGVSZXF1ZXN0SABSCmdldF'
    'Byb2ZpbGUSSwoOdXBkYXRlX3Byb2ZpbGUYHyABKAsyIi5vbmlvbnRhdG8udjEuVXBkYXRlUHJv'
    'ZmlsZVJlcXVlc3RIAFINdXBkYXRlUHJvZmlsZRJOCg9zZWFyY2hfdXNlcm5hbWUYICABKAsyIy'
    '5vbmlvbnRhdG8udjEuU2VhcmNoVXNlcm5hbWVSZXF1ZXN0SABSDnNlYXJjaFVzZXJuYW1lEkUK'
    'DGxpc3RfZGV2aWNlcxgoIAEoCzIgLm9uaW9udGF0by52MS5MaXN0RGV2aWNlc1JlcXVlc3RIAF'
    'ILbGlzdERldmljZXMSSAoNcmV2b2tlX2RldmljZRgpIAEoCzIhLm9uaW9udGF0by52MS5SZXZv'
    'a2VEZXZpY2VSZXF1ZXN0SABSDHJldm9rZURldmljZRJICg1yZW5hbWVfZGV2aWNlGCogASgLMi'
    'Eub25pb250YXRvLnYxLlJlbmFtZURldmljZVJlcXVlc3RIAFIMcmVuYW1lRGV2aWNlEj8KCmxp'
    'bmtfb2ZmZXIYKyABKAsyHi5vbmlvbnRhdG8udjEuTGlua09mZmVyUmVxdWVzdEgAUglsaW5rT2'
    'ZmZXISWAoTdXBsb2FkX2tleV9wYWNrYWdlcxgyIAEoCzImLm9uaW9udGF0by52MS5VcGxvYWRL'
    'ZXlQYWNrYWdlc1JlcXVlc3RIAFIRdXBsb2FkS2V5UGFja2FnZXMSUgoRa2V5X3BhY2thZ2VfY2'
    '91bnQYMyABKAsyJC5vbmlvbnRhdG8udjEuS2V5UGFja2FnZUNvdW50UmVxdWVzdEgAUg9rZXlQ'
    'YWNrYWdlQ291bnRCBgoEYm9keQ==');

@$core.Deprecated('Use serverFrameDescriptor instead')
const ServerFrame$json = {
  '1': 'ServerFrame',
  '2': [
    {'1': 'request_id', '3': 1, '4': 1, '5': 4, '10': 'requestId'},
    {
      '1': 'error',
      '3': 2,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.Error',
      '9': 0,
      '10': 'error'
    },
    {
      '1': 'ack',
      '3': 3,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.Ack',
      '9': 0,
      '10': 'ack'
    },
    {
      '1': 'pong',
      '3': 4,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.Pong',
      '9': 0,
      '10': 'pong'
    },
    {
      '1': 'challenge',
      '3': 5,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.Challenge',
      '9': 0,
      '10': 'challenge'
    },
    {
      '1': 'link_offered',
      '3': 6,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.LinkOffered',
      '9': 0,
      '10': 'linkOffered'
    },
    {
      '1': 'device_revoked',
      '3': 7,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.DeviceRevoked',
      '9': 0,
      '10': 'deviceRevoked'
    },
    {
      '1': 'session',
      '3': 10,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.Session',
      '9': 0,
      '10': 'session'
    },
    {
      '1': 'link_open',
      '3': 13,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.LinkOpenResponse',
      '9': 0,
      '10': 'linkOpen'
    },
    {
      '1': 'invite',
      '3': 20,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.Invite',
      '9': 0,
      '10': 'invite'
    },
    {
      '1': 'invites',
      '3': 21,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.ListInvitesResponse',
      '9': 0,
      '10': 'invites'
    },
    {
      '1': 'profile',
      '3': 30,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.Profile',
      '9': 0,
      '10': 'profile'
    },
    {
      '1': 'search',
      '3': 32,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.SearchUsernameResponse',
      '9': 0,
      '10': 'search'
    },
    {
      '1': 'devices',
      '3': 40,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.ListDevicesResponse',
      '9': 0,
      '10': 'devices'
    },
    {
      '1': 'link_offer',
      '3': 43,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.LinkOfferResponse',
      '9': 0,
      '10': 'linkOffer'
    },
    {
      '1': 'key_package_count',
      '3': 50,
      '4': 1,
      '5': 11,
      '6': '.oniontato.v1.KeyPackageCountResponse',
      '9': 0,
      '10': 'keyPackageCount'
    },
  ],
  '8': [
    {'1': 'body'},
  ],
};

/// Descriptor for `ServerFrame`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List serverFrameDescriptor = $convert.base64Decode(
    'CgtTZXJ2ZXJGcmFtZRIdCgpyZXF1ZXN0X2lkGAEgASgEUglyZXF1ZXN0SWQSKwoFZXJyb3IYAi'
    'ABKAsyEy5vbmlvbnRhdG8udjEuRXJyb3JIAFIFZXJyb3ISJQoDYWNrGAMgASgLMhEub25pb250'
    'YXRvLnYxLkFja0gAUgNhY2sSKAoEcG9uZxgEIAEoCzISLm9uaW9udGF0by52MS5Qb25nSABSBH'
    'BvbmcSNwoJY2hhbGxlbmdlGAUgASgLMhcub25pb250YXRvLnYxLkNoYWxsZW5nZUgAUgljaGFs'
    'bGVuZ2USPgoMbGlua19vZmZlcmVkGAYgASgLMhkub25pb250YXRvLnYxLkxpbmtPZmZlcmVkSA'
    'BSC2xpbmtPZmZlcmVkEkQKDmRldmljZV9yZXZva2VkGAcgASgLMhsub25pb250YXRvLnYxLkRl'
    'dmljZVJldm9rZWRIAFINZGV2aWNlUmV2b2tlZBIxCgdzZXNzaW9uGAogASgLMhUub25pb250YX'
    'RvLnYxLlNlc3Npb25IAFIHc2Vzc2lvbhI9CglsaW5rX29wZW4YDSABKAsyHi5vbmlvbnRhdG8u'
    'djEuTGlua09wZW5SZXNwb25zZUgAUghsaW5rT3BlbhIuCgZpbnZpdGUYFCABKAsyFC5vbmlvbn'
    'RhdG8udjEuSW52aXRlSABSBmludml0ZRI9CgdpbnZpdGVzGBUgASgLMiEub25pb250YXRvLnYx'
    'Lkxpc3RJbnZpdGVzUmVzcG9uc2VIAFIHaW52aXRlcxIxCgdwcm9maWxlGB4gASgLMhUub25pb2'
    '50YXRvLnYxLlByb2ZpbGVIAFIHcHJvZmlsZRI+CgZzZWFyY2gYICABKAsyJC5vbmlvbnRhdG8u'
    'djEuU2VhcmNoVXNlcm5hbWVSZXNwb25zZUgAUgZzZWFyY2gSPQoHZGV2aWNlcxgoIAEoCzIhLm'
    '9uaW9udGF0by52MS5MaXN0RGV2aWNlc1Jlc3BvbnNlSABSB2RldmljZXMSQAoKbGlua19vZmZl'
    'chgrIAEoCzIfLm9uaW9udGF0by52MS5MaW5rT2ZmZXJSZXNwb25zZUgAUglsaW5rT2ZmZXISUw'
    'oRa2V5X3BhY2thZ2VfY291bnQYMiABKAsyJS5vbmlvbnRhdG8udjEuS2V5UGFja2FnZUNvdW50'
    'UmVzcG9uc2VIAFIPa2V5UGFja2FnZUNvdW50QgYKBGJvZHk=');
