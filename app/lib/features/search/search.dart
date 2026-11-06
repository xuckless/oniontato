import 'package:freezed_annotation/freezed_annotation.dart';

import '../../core/models.dart';
import '../session/session.dart';

part 'search.freezed.dart';

@freezed
abstract class SearchState with _$SearchState {
  const factory SearchState({
    @Default('') String query,
    @Default(false) bool loading,
    UserCardInfo? result,
    String? safetyNumber,
    @Default(false) bool notFound,
    String? error,
  }) = _SearchState;
}

class SearchSubmitted {
  const SearchSubmitted(this.query);
  final String query;
}

class SearchSucceeded {
  const SearchSucceeded(this.result, this.safetyNumber);
  final UserCardInfo? result;
  final String? safetyNumber;
}

class SearchFailed {
  const SearchFailed(this.message);
  final String message;
}

SearchState searchReducer(SearchState s, Object a) => switch (a) {
      SearchSubmitted(:final query) => SearchState(query: query, loading: true),
      SearchSucceeded(:final result, :final safetyNumber) =>
        s.copyWith(loading: false, result: result, safetyNumber: safetyNumber, notFound: result == null),
      SearchFailed(:final message) => s.copyWith(loading: false, error: message),
      SignedOut() => const SearchState(),
      _ => s,
    };
