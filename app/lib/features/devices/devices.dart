import 'package:freezed_annotation/freezed_annotation.dart';

import '../../core/models.dart';
import '../session/session.dart';

part 'devices.freezed.dart';

@freezed
abstract class DevicesState with _$DevicesState {
  const factory DevicesState({
    @Default(<DeviceInfo>[]) List<DeviceInfo> items,
    @Default(false) bool loading,
    String? error,
  }) = _DevicesState;
}

class DevicesRequested {
  const DevicesRequested();
}

class DevicesLoaded {
  const DevicesLoaded(this.items);
  final List<DeviceInfo> items;
}

class DevicesFailed {
  const DevicesFailed(this.message);
  final String message;
}

class DeviceRenameRequested {
  const DeviceRenameRequested(this.deviceId, this.name);
  final String deviceId;
  final String name;
}

class DeviceRevokeRequested {
  const DeviceRevokeRequested(this.deviceId);
  final String deviceId;
}

DevicesState devicesReducer(DevicesState s, Object a) => switch (a) {
      DevicesRequested() || DeviceRenameRequested() || DeviceRevokeRequested() =>
        s.copyWith(loading: true, error: null),
      DevicesLoaded(:final items) => s.copyWith(loading: false, items: List.unmodifiable(items)),
      DevicesFailed(:final message) => s.copyWith(loading: false, error: message),
      SignedOut() => const DevicesState(),
      _ => s,
    };
