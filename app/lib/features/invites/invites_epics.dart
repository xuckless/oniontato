import 'package:redux_epics/redux_epics.dart';
import 'package:rxdart/rxdart.dart';

import '../../app/epic_utils.dart';
import '../../app/services.dart';
import '../../app/state.dart';
import '../../core/models.dart';
import '../../gen/oniontato/v1/account.pb.dart';
import '../../gen/oniontato/v1/frame.pb.dart';
import 'invites.dart';

List<Epic<AppState>> invitesEpics(Services s) {
  Future<Object> list(AppState st) async {
    final reply = await s.connection.request(ClientFrame(
      listInvites: ListInvitesRequest(all: st.session.account?.isAdmin ?? false),
    ));
    return InvitesLoaded(reply.invites.invites.map(InviteInfo.fromPb).toList());
  }

  return [
    (actions, store) => actions.whereType<InvitesRequested>().switchMap((_) async* {
          try {
            yield await list(store.state);
          } catch (e) {
            yield InvitesFailed(friendlyError(e));
          }
        }),
    (actions, store) => actions.whereType<InviteCreateRequested>().exhaustMap((a) async* {
          try {
            final reply = await s.connection.request(ClientFrame(
              createInvite: CreateInviteRequest(ttlHours: a.ttlHours),
            ));
            yield InviteCreated(reply.invite.code);
            yield await list(store.state);
          } catch (e) {
            yield InvitesFailed(friendlyError(e));
          }
        }),
    (actions, store) => actions.whereType<InviteRevokeRequested>().asyncExpand((a) async* {
          try {
            await s.connection.request(ClientFrame(revokeInvite: RevokeInviteRequest(inviteId: fromHex(a.inviteId))));
            yield await list(store.state);
          } catch (e) {
            yield InvitesFailed(friendlyError(e));
          }
        }),
  ];
}
