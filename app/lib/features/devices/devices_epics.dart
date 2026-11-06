import 'package:redux_epics/redux_epics.dart';
import 'package:rxdart/rxdart.dart';

import '../../app/epic_utils.dart';
import '../../app/services.dart';
import '../../app/state.dart';
import '../../core/models.dart';
import '../../gen/oniontato/v1/device.pb.dart';
import '../../gen/oniontato/v1/frame.pb.dart';
import 'devices.dart';

List<Epic<AppState>> devicesEpics(Services s) {
  Future<Object> list() async {
    final reply = await s.connection.request(ClientFrame(listDevices: ListDevicesRequest()));
    return DevicesLoaded(reply.devices.devices.map(DeviceInfo.fromPb).toList());
  }

  Stream<Object> guarded(Future<void> Function() op) async* {
    try {
      await op();
      yield await list();
    } catch (e) {
      yield DevicesFailed(friendlyError(e));
    }
  }

  return [
    (actions, store) => actions.whereType<DevicesRequested>().switchMap((_) => guarded(() async {})),
    (actions, store) => actions.whereType<DeviceRenameRequested>().asyncExpand((a) => guarded(() =>
        s.connection.request(ClientFrame(renameDevice: RenameDeviceRequest(deviceId: fromHex(a.deviceId), name: a.name.trim()))))),
    (actions, store) => actions.whereType<DeviceRevokeRequested>().asyncExpand((a) => guarded(() =>
        s.connection.request(ClientFrame(revokeDevice: RevokeDeviceRequest(deviceId: fromHex(a.deviceId)))))),
  ];
}
