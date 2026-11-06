import 'package:flutter/foundation.dart';

/// The only logger the app uses. It never prints byte arrays, tokens, invite
/// codes or link codes: callers pass short event names and safe fields only,
/// and [redact] masks anything that looks like a secret as a second line of
/// defence.
class Log {
  const Log._();

  static final _secretish = RegExp(
    r'(oniontato-link:[A-Za-z0-9_\-]+)|([A-Za-z0-9_\-]{32,})|(\[\d+(, \d+){15,}\])',
  );

  static String redact(String input) =>
      input.replaceAllMapped(_secretish, (_) => '<redacted>');

  static void info(String event, [Map<String, Object?> fields = const {}]) =>
      _emit('I', event, fields);

  static void warn(String event, [Map<String, Object?> fields = const {}]) =>
      _emit('W', event, fields);

  static void error(String event, Object error, [StackTrace? stack]) {
    _emit('E', event, {'error': error.runtimeType.toString()});
    if (kDebugMode && stack != null) debugPrint(redact(stack.toString()));
  }

  static void _emit(String level, String event, Map<String, Object?> fields) {
    if (kReleaseMode && level == 'I') return;
    final f = fields.entries
        .map((e) => '${e.key}=${e.value is List<int> ? '<bytes>' : e.value}')
        .join(' ');
    debugPrint(redact('[$level] $event $f'));
  }
}
