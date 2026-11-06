# Shared commands for people, agents and CI. Run from the repo root.
.PHONY: gen gen-proto gen-dart gen-rust test test-server test-rust test-rust-wasm test-app analyze \
        run-server run-desktop run-web build-web check-gen

PROTOC_DART := PATH="$(PATH):$(HOME)/.pub-cache/bin" protoc

gen: gen-proto gen-rust gen-dart

## Dart protobuf code (committed) from protocol/
gen-proto:
	rm -rf app/lib/gen && mkdir -p app/lib/gen
	$(PROTOC_DART) -I protocol --dart_out=app/lib/gen protocol/oniontato/v1/*.proto

## flutter_rust_bridge bindings (committed)
gen-rust:
	cd app && flutter_rust_bridge_codegen generate

## freezed / drift (committed)
gen-dart:
	cd app && dart run build_runner build -d

## Fails if generated code is out of date (CI).
check-gen: gen
	git diff --exit-code -- app/lib/gen app/lib/src/rust app/rust/src/frb_generated.rs
	git diff --exit-code -- 'app/lib/**/*.freezed.dart' 'app/lib/**/*.g.dart'

test: test-server test-rust test-app

test-server:
	cd server && zig build test

test-rust:
	cd app/rust && cargo test

test-rust-wasm:
	cd app/rust && CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER=wasm-bindgen-test-runner cargo test --target wasm32-unknown-unknown

test-app:
	cd app && flutter test

analyze:
	cd app && flutter analyze
	cd app/rust && cargo clippy --all-targets -- -D warnings

run-server:
	cd server && zig build run

## Desktop app. A second instance: make run-desktop PROFILE=second
PROFILE ?= default
run-desktop:
	cd app && flutter run -d $(shell uname -s | sed 's/Darwin/macos/;s/Linux/linux/') --dart-define=ONIONTATO_PROFILE=$(PROFILE)

## Web: builds the Rust wasm and the Flutter web app into app/build/web, which
## the server serves (same origin, with the COOP/COEP/CSP headers it needs).
build-web:
	cd app && flutter_rust_bridge_codegen build-web --release
	cd app && flutter build web --release --no-web-resources-cdn

run-web: build-web run-server
