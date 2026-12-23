# Dependency refresh — 2026-12-22

Maintenance on `fix/review-improvements`, on top of the [P0](review-p0-2026-12-22.md) and [P1](review-p1-2026-12-22.md) review fixes. No deployment or database upgrade was performed.

## Selected inputs

- Node 26.15.1, Bun 1.5.0, and pnpm 12.30.1. Go 1.27.5, Rust 1.100.1, Gradle, Kotlin, and Android Gradle Plugin were already current.
- npm: TypeScript 7.1.2, Turbo 2.11.17, Vite 8.4.5, Electron 45.8.2, Astro 7.5.3, Elysia 2.0.0-rc.11, Better Auth 1.7.31, Base UI 1.10.0, Oxfmt 0.84.0, and Flashwright 1.64.1-flashwright.19, with refreshed transitive packages.
- TypeScript 5.9.3 in the API package and 6.0.3 in the landing remain compatibility pins for `openapi-typescript` and `@astrojs/check`. They are the only entries in `pnpm outdated -r`.
- Go modules refreshed with `go get -u all` and `go mod tidy`, including `coder/websocket` 1.8.17 and `golang.org/x/crypto` 0.62.0. Staticcheck and go-critic pins were already current.
- Cargo lockfiles for the terminal and GPUI clients, including LiveKit 0.15.0, `webrtc-sys` 0.4.2, GPUI Component 1.1.0, and Tokio 1.55.0. The shared crates had nothing to update. The pinned Miri nightly was not reviewed.
- Ktor 3.6.3 and Activity Compose 1.13.1. The Swift LiveKit package was already current.
- Docker: Node, Go, and Bun images match the pins. LiveKit Server 1.14.1, HAProxy 3.5.1, and a refreshed PostgreSQL 19.0 digest. Caddy, the Dockerfile frontend, and the Playwright image were already current.

LiveKit's Rust SDK 0.15 enables FlexFEC for video by default. Yapper publishes audio only.

`Cargo.fetches.lock` was edited by hand: only the `webrtc-sys` version and checksum changed. The WebRTC tag is still `webrtc-a6e4448`, and the archive sizes and SHA-256 values match the GitHub release metadata. Blaze was not run.

## Bun lint and check

At the owner's request, `bun lint` replaces standalone Oxlint and `bun check` replaces `tsc --noEmit`. This supersedes the [Stage 1 decision](dependency-refresh-2026-11-21.md#bun-tooling-follow-up) to keep Oxlint.

- `bun lint` reads the existing `.oxlintrc.json`. On temporary files with planted violations, `bun lint` and Oxlint reported the same 17 findings, including three `@shadcn/lint` rules, and covered the same 78 files. The `$schema` line was removed because it pointed to the uninstalled `oxlint` package.
- `bun check` rejected planted type errors in Web and in the root scripts. The root has its own `check` script, so type checks pass `--no-script`.
- `astro check` still checks the landing, and `tsc` still emits the Electron files.
- The Web image build copies Bun from its pinned image so that the build still checks types.
- Bun 1.5.0 cannot format `.astro` files. It reports that no parser could be inferred, also with `astro: true` in `.oxfmtrc.json`. Oxfmt still formats them.
- `bun lint --type-aware` is not enabled. It reports 15 findings in existing code.

## Verification

- Passed `pnpm install`, `pnpm peers check`, and `pnpm check:full` with Node 26.15.1 on macOS ARM64. The latter includes `pnpm check`, Go analysis, Go race tests (88 passed, 2 expected skips), AUTH integration, and the container test with a restart.
- Passed `pnpm test:e2e`: 27 tests in Chromium, Firefox, and WebKit on macOS against freshly built images, with a newly generated setup token. The user's `.env` was not changed. This run used Node 26.15.0 on the host.
- Passed `pnpm test:turn` with LiveKit 1.14.1 and HAProxy 3.5.1. This run also used Node 26.15.0 on the host.
- In a Linux ARM64 container, passed Rust formatting, Clippy with warnings denied, and tests: event policy 4, voice policy 2, terminal 29, and GPUI 18 with one ignored. `prepare-webrtc.py` downloaded and verified the Linux ARM64 archive.
- Passed Android debug assembly and the shared Kotlin tests on the iOS simulator. The iOS simulator and macOS ARM64 applications built with Xcode.

Not run: the Rust clients on Windows and macOS, the Electron smoke test, applications on physical devices, and real two-way audio. Existing acceptance gates remain open.
