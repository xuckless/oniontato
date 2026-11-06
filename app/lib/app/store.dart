import 'package:redux/redux.dart';
import 'package:redux_epics/redux_epics.dart';

import '../core/logging.dart';
import '../features/devices/devices_epics.dart';
import '../features/invites/invites_epics.dart';
import '../features/link/link_epics.dart';
import '../features/onboarding/onboarding_epics.dart';
import '../features/profile/profile_epics.dart';
import '../features/search/search_epics.dart';
import '../features/session/session_epics.dart';
import 'reducer.dart';
import 'services.dart';
import 'state.dart';

Epic<AppState> rootEpic(Services s) => combineEpics<AppState>([
      ...sessionEpics(s),
      ...onboardingEpics(s),
      ...linkEpics(s),
      ...devicesEpics(s),
      ...profileEpics(s),
      ...invitesEpics(s),
      ...searchEpics(s),
    ]);

/// Logs action names only (never their fields: they may carry secrets).
void _logActions(Store<AppState> store, dynamic action, NextDispatcher next) {
  Log.info('action', {'type': action.runtimeType});
  next(action);
}

Store<AppState> createStore(Services services, AppState initial) => Store<AppState>(
      appReducer,
      initialState: initial,
      middleware: [_logActions, EpicMiddleware<AppState>(rootEpic(services)).call],
    );
