import 'package:redux_epics/redux_epics.dart';
import 'package:rxdart/rxdart.dart';

import '../../app/epic_utils.dart';
import '../../app/services.dart';
import '../../app/state.dart';
import '../../core/models.dart';
import '../../gen/oniontato/v1/account.pb.dart';
import '../../gen/oniontato/v1/frame.pb.dart';
import 'profile.dart';

List<Epic<AppState>> profileEpics(Services s) => [
      (actions, store) => actions.whereType<ProfileRequested>().switchMap((_) async* {
            try {
              final reply = await s.connection.request(ClientFrame(getProfile: GetProfileRequest()));
              yield ProfileLoaded(ProfileInfo.fromPb(reply.profile));
            } catch (e) {
              yield ProfileFailed(friendlyError(e));
            }
          }),
      (actions, store) => actions.whereType<ProfileUpdateRequested>().exhaustMap((a) async* {
            final avatar = a.avatar;
            if (avatar != null && avatar.length > kMaxAvatarBytes) {
              yield const ProfileFailed('Pictures can be at most 512 KB.');
              return;
            }
            try {
              final req = UpdateProfileRequest(avatarMime: a.avatarMime);
              if (a.displayName != null) req.displayName = a.displayName!.trim();
              if (avatar != null) req.avatar = avatar;
              final reply = await s.connection.request(ClientFrame(updateProfile: req));
              yield ProfileLoaded(ProfileInfo.fromPb(reply.profile));
            } catch (e) {
              yield ProfileFailed(friendlyError(e));
            }
          }),
    ];
