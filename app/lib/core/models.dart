import 'dart:typed_data';

import 'package:freezed_annotation/freezed_annotation.dart';

import '../gen/oniontato/v1/account.pb.dart' as pb;
import '../gen/oniontato/v1/common.pbenum.dart' as pb;
import '../gen/oniontato/v1/device.pb.dart' as pb;

part 'models.freezed.dart';

/// Immutable view models kept in the store. Protobuf messages are mutable, so
/// they never go into state; map them here. Ids and keys are lowercase hex.

String toHex(List<int> bytes) => bytes.map((b) => b.toRadixString(16).padLeft(2, '0')).join();

Uint8List fromHex(String hex) =>
    Uint8List.fromList([for (var i = 0; i < hex.length; i += 2) int.parse(hex.substring(i, i + 2), radix: 16)]);

DateTime? _ms(dynamic v) {
  final n = v.toInt() as int;
  return n == 0 ? null : DateTime.fromMillisecondsSinceEpoch(n);
}

@freezed
abstract class AccountInfo with _$AccountInfo {
  const factory AccountInfo({
    required String userId,
    required String username,
    required String accountKey,
    required bool isAdmin,
  }) = _AccountInfo;

  factory AccountInfo.fromPb(pb.Account a) => AccountInfo(
        userId: toHex(a.userId),
        username: a.username,
        accountKey: toHex(a.accountKey),
        isAdmin: a.isAdmin,
      );
}

@freezed
abstract class DeviceInfo with _$DeviceInfo {
  const factory DeviceInfo({
    required String id,
    required String name,
    required pb.Platform platform,
    DateTime? createdAt,
    DateTime? lastSeenAt,
    required bool current,
  }) = _DeviceInfo;

  factory DeviceInfo.fromPb(pb.Device d) => DeviceInfo(
        id: toHex(d.deviceId),
        name: d.name,
        platform: d.platform,
        createdAt: _ms(d.createdAt),
        lastSeenAt: _ms(d.lastSeenAt),
        current: d.current,
      );
}

@freezed
abstract class InviteInfo with _$InviteInfo {
  const factory InviteInfo({
    required String id,
    DateTime? createdAt,
    DateTime? expiresAt,
    required bool used,
    required bool revoked,
    required String usedBy,
    required String createdBy,
  }) = _InviteInfo;

  factory InviteInfo.fromPb(pb.Invite i) => InviteInfo(
        id: toHex(i.inviteId),
        createdAt: _ms(i.createdAt),
        expiresAt: _ms(i.expiresAt),
        used: i.used,
        revoked: i.revoked,
        usedBy: i.usedBy,
        createdBy: i.createdBy,
      );
}

@freezed
abstract class ProfileInfo with _$ProfileInfo {
  const factory ProfileInfo({
    required String username,
    required String displayName,
    // Compared by identity; replaced wholesale on change.
    Uint8List? avatar,
    required String avatarMime,
    required String accountKey,
  }) = _ProfileInfo;

  factory ProfileInfo.fromPb(pb.Profile p) => ProfileInfo(
        username: p.username,
        displayName: p.displayName,
        avatar: p.avatar.isEmpty ? null : Uint8List.fromList(p.avatar),
        avatarMime: p.avatarMime,
        accountKey: toHex(p.accountKey),
      );
}

@freezed
abstract class UserCardInfo with _$UserCardInfo {
  const factory UserCardInfo({
    required ProfileInfo profile,
    required int deviceCount,
    // Devices whose certificate did NOT verify against the account key.
    required int invalidDevices,
  }) = _UserCardInfo;
}
