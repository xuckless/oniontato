import 'package:flutter/foundation.dart';

import '../gen/oniontato/v1/common.pbenum.dart';

Platform currentPlatform() {
  if (kIsWeb) return Platform.PLATFORM_WEB;
  return switch (defaultTargetPlatform) {
    TargetPlatform.macOS => Platform.PLATFORM_MACOS,
    TargetPlatform.windows => Platform.PLATFORM_WINDOWS,
    TargetPlatform.linux => Platform.PLATFORM_LINUX,
    TargetPlatform.android => Platform.PLATFORM_ANDROID,
    TargetPlatform.iOS => Platform.PLATFORM_IOS,
    _ => Platform.PLATFORM_UNSPECIFIED,
  };
}

String platformLabel(Platform p) => switch (p) {
      Platform.PLATFORM_MACOS => 'macOS',
      Platform.PLATFORM_WINDOWS => 'Windows',
      Platform.PLATFORM_LINUX => 'Linux',
      Platform.PLATFORM_WEB => 'Web',
      Platform.PLATFORM_ANDROID => 'Android',
      Platform.PLATFORM_IOS => 'iOS',
      _ => 'Unknown',
    };

String defaultDeviceName() => kIsWeb ? 'Web browser' : '${platformLabel(currentPlatform())} desktop';

/// Lets two app instances run side by side on one machine during development:
/// `flutter run --dart-define=ONIONTATO_PROFILE=second`.
const kProfile = String.fromEnvironment('ONIONTATO_PROFILE', defaultValue: 'default');

/// Normalises a user-entered server address to the origin the server signs
/// against: scheme://host[:port], no path, no trailing slash. Defaults to https.
String? normalizeOrigin(String input) {
  var s = input.trim();
  if (s.isEmpty) return null;
  if (!s.contains('://')) s = 'https://$s';
  final uri = Uri.tryParse(s);
  if (uri == null || uri.host.isEmpty) return null;
  if (uri.scheme != 'http' && uri.scheme != 'https') return null;
  return uri.hasPort && uri.port != (uri.scheme == 'https' ? 443 : 80)
      ? '${uri.scheme}://${uri.host}:${uri.port}'
      : '${uri.scheme}://${uri.host}';
}
