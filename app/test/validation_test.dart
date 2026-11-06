import 'package:flutter_test/flutter_test.dart';
import 'package:oniontato/core/models.dart';
import 'package:oniontato/core/platform.dart';
import 'package:oniontato/features/onboarding/onboarding.dart';

void main() {
  test('usernames follow the server rule', () {
    expect(validateUsername('Ali_99'), isNull);
    expect(validateUsername('a.b'), isNull);
    expect(validateUsername('ab'), isNotNull);
    expect(validateUsername('x' * 33), isNotNull);
    expect(validateUsername('ali!'), isNotNull);
    expect(validateUsername('añil'), isNotNull);
  });

  test('origins are normalised to scheme://host[:port]', () {
    expect(normalizeOrigin('chat.example.com'), 'https://chat.example.com');
    expect(normalizeOrigin('https://chat.example.com/'), 'https://chat.example.com');
    expect(normalizeOrigin('http://localhost:3000/v1'), 'http://localhost:3000');
    expect(normalizeOrigin('https://x.com:443'), 'https://x.com');
    expect(normalizeOrigin('ftp://x.com'), isNull);
    expect(normalizeOrigin('  '), isNull);
  });

  test('invite codes come out of links', () {
    expect(parseInviteCode(' ABC '), 'ABC');
    expect(parseInviteCode('https://chat.x/?invite=ABC'), 'ABC');
    expect(parseInviteCode('https://chat.x/invite/ABC'), 'ABC');
  });

  test('hex round trip', () {
    expect(toHex(fromHex('00ff10')), '00ff10');
  });
}
