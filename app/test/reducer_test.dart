import 'package:flutter_test/flutter_test.dart';
import 'package:oniontato/app/reducer.dart';
import 'package:oniontato/app/state.dart';
import 'package:oniontato/core/models.dart';
import 'package:oniontato/core/navigation/nav.dart';
import 'package:oniontato/core/navigation/routes.dart';
import 'package:oniontato/core/net/connection.dart';
import 'package:oniontato/features/session/session.dart';

const _account = AccountInfo(userId: '01', username: 'ali', accountKey: 'aa', isAdmin: true);

AppState _signedIn() =>
    appReducer(AppState.initial(origin: 'https://x', hasAccount: true), const AuthSucceeded(account: _account, deviceId: 'dd'));

void main() {
  test('initial route depends on what is on disk', () {
    expect(AppState.initial(hasAccount: false).nav.top, AppRoute.serverSetup);
    expect(AppState.initial(origin: 'https://x', hasAccount: false).nav.top, AppRoute.welcome);
    expect(AppState.initial(origin: 'https://x', hasAccount: true).nav.top, AppRoute.home);
  });

  test('confirming a server moves to welcome; sign-in resets to home', () {
    var s = AppState.initial(hasAccount: false);
    s = appReducer(s, const ServerConfirmed('https://x'));
    expect(s.nav.stack, [AppRoute.welcome]);
    expect(s.session.origin, 'https://x');
    s = appReducer(s, const NavPush(AppRoute.register));
    s = appReducer(s, const AuthSucceeded(account: _account, deviceId: 'dd'));
    expect(s.nav.stack, [AppRoute.home]);
    expect(s.session.status, SessionStatus.signedIn);
  });

  test('detail screens replace each other; pop returns home', () {
    var s = _signedIn();
    s = appReducer(s, const NavPush(AppRoute.devices));
    s = appReducer(s, const NavPush(AppRoute.invites));
    expect(s.nav.stack, [AppRoute.home, AppRoute.invites]);
    s = appReducer(s, const NavPush(AppRoute.linkApprove)); // a detail too: replaces
    s = appReducer(s, const NavPop());
    expect(s.nav.stack, [AppRoute.home]);
    s = appReducer(s, const NavPop());
    expect(s.nav.stack, [AppRoute.home], reason: 'never pops the last page');
  });

  test('URLs cannot open signed-in screens while signed out, or onboarding when signed in', () {
    var out = AppState.initial(origin: 'https://x', hasAccount: false);
    out = appReducer(out, const NavLocationRequested('/devices'));
    expect(out.nav.top, AppRoute.welcome);
    var inn = _signedIn();
    inn = appReducer(inn, const NavLocationRequested('/register'));
    expect(inn.nav.top, AppRoute.home);
    inn = appReducer(inn, const NavLocationRequested('/devices'));
    expect(inn.nav.stack, [AppRoute.home, AppRoute.devices]);
  });

  test('losing the socket drops back to authenticating; sign-out clears everything', () {
    var s = _signedIn();
    s = appReducer(s, const ConnectionChanged(ConnStatus.disconnected));
    expect(s.session.status, SessionStatus.authenticating);
    s = appReducer(s, const SignedOut(reason: 'removed'));
    expect(s.session.account, isNull);
    expect(s.session.origin, 'https://x');
    expect(s.session.signedOutReason, 'removed');
    expect(s.nav.stack, [AppRoute.serverSetup]);
  });
}
