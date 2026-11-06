/// Desktop: lifecycle events cover sleep/wake; there is no cheap, portable
/// "network is back" signal without another plugin, and the heartbeat plus
/// backoff (max 30 s) handles it.
Stream<Object> onlineEvents() => const Stream.empty();
