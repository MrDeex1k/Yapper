# Stage 7.5 verification

This stage adds local verification commands to the Go server and the Rust desktop client. See [Development](../development.md#go-and-rust-verification-tools) for installation and invocation.

| Tool                                                                | Role                                                                                              | Observed result                                                                                                                                                                                             |
| ------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| [goleak 1.3.0](https://github.com/uber-go/goleak)                   | Detect live goroutines after the HTTP and media test packages finish.                             | The Go 1.27.4 race suite passed on macOS arm64 with disposable PostgreSQL 19 and LiveKit. The HTTP forced-disconnect and self-hosted media integration cases both ran. No goroutine ignore list was needed. |
| [Staticcheck 0.8.2](https://github.com/dominikh/go-tools)           | Analyze correctness, simplification and style across the server.                                  | Passed after replacing five numeric HTTP status codes with their equivalent named constants.                                                                                                                |
| [go-critic 0.15.0](https://github.com/go-critic/go-critic)          | Run selected checks for suspicious expressions, arguments and cleanup.                            | Passed after ensuring the load-test command stops its signal context before exiting on error.                                                                                                               |
| [cargo-geiger 0.14.0](https://github.com/geiger-rs/cargo-geiger)    | Inventory unsafe constructs in Rust source and resolved dependencies.                             | The policy reported zero unsafe constructs on macOS arm64.                                                                                                                                                  |
| [Miri](https://github.com/rust-lang/miri)                           | Interpret the production policy's unit test and check the exercised paths for undefined behavior. | The test passed on macOS arm64 using nightly-2026-11-23.                                                                                                                                                    |
| [cargo-mutants 27.1.0](https://github.com/sourcefrog/cargo-mutants) | Evaluate whether the unit test detects changes to the production rule.                            | The test caught all six production mutants on macOS arm64. The Kani-only harness is excluded from mutation.                                                                                                 |
| [Kani 0.68.0](https://github.com/model-checking/kani)               | Compare the production rule against the expected result for all 16 Boolean inputs.                | One proof harness passed on macOS arm64. The verifier emitted its own `register_tool` nightly warning.                                                                                                      |

`go vet ./...` passed. The separate AUTH and TURN integration fixtures were outside this run. The Rust policy passed rustfmt, Clippy with warnings denied, the stable unit test, and rustdoc. On Linux arm64 the GPUI crate passed rustfmt and Clippy. Ten GPUI tests passed and the opt-in live signaling test was skipped.

The Linux arm64 GPUI Geiger scan compiled the crate and printed a dependency inventory. It reported zero unsafe constructs in Yapper's scanned Rust source and unsafe constructs in third-party crates. The tool exited with status 1 because 303 build inputs were outside its scan, including data files, native headers, assets, and generated Rust. Treat the inventory as partial and retain the diagnostic exit status.

The Rust proof covers the local decision to publish microphone audio. It does not verify the asynchronous room lifecycle, the audio hardware, SDK FFI, or server authorization. The race suite and leak tests cover the Go paths exercised during this run. Windows verification remains open.

## Flashwright browser coverage

The repository previously recorded Playwright smoke results without a versioned browser runner or suite. Flashwright `1.64.1-flashwright.12` now provides the browser test runner. The suite runs against real Go, AUTH, PostgreSQL and LiveKit behind the loopback Compose ingress.

- Invitations cover the initial list, refresh, creation, revocation, and hiding the revoked code. Chromium also exercises the staff sign-in form. Each run reuses an authenticated owner session for setup and other browsers to stay within the fixture's sign-in rate limit.
- Channel management covers validation without a write, focus restoration, keeping and discarding drafts, recovery from an injected HTTP 503, and real create, rename, category change, and archive operations.
- Chat covers delivery between two distinct guest sessions, persistence on reload, and switching to Polish. Voice covers joining muted, switching push-to-talk on and off, and confirming leave through the API.

All 12 tests passed on Linux arm64 with Chromium 156, Firefox 157, and WebKit 27.2. Eight tests passed natively on macOS arm64 with Chromium and WebKit. The bundled Firefox could not start a temporary profile on macOS 27, so its project ran in the matching Linux browser image. The Firefox test profile uses loopback ICE and IP candidates for the local LiveKit fixture. Physical audio and mobile-browser acceptance were outside this run.

The frozen pnpm install, `pnpm check`, and `git diff --check` passed.
