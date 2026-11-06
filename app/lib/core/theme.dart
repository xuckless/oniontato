import 'package:flutter/material.dart';

/// Brand seed colour (onion violet). Change it here only.
const kSeedColor = Color(0xFF7A4E9C);

ThemeData buildTheme(Brightness brightness) {
  final scheme = ColorScheme.fromSeed(seedColor: kSeedColor, brightness: brightness);
  return ThemeData(
    useMaterial3: true,
    colorScheme: scheme,
    inputDecorationTheme: const InputDecorationTheme(border: OutlineInputBorder()),
  );
}

/// Width from which secondary screens open in the detail pane instead of
/// being pushed (Material 3 "expanded" window class).
const kTwoPaneBreakpoint = 840.0;
