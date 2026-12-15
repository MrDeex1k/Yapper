# Dependency refresh — 2026-12-14

Verification completed on 2026-12-15. Maintenance on local `main`, preserving the existing unpublished dependency commit `4fe03fc`. `git fetch --prune origin`, local branch inspection, and `git ls-remote --heads origin` found only `main`; no merged branches remained to delete. No deployments or database upgrades were performed. The refresh and the lint and formatting follow-up below were committed on `main` after `4fe03fc` and pushed together.

## Selected inputs

Versions were checked against npm, Go Proxy, crates.io, Maven Central, Google's Android Maven repository, official runtime release indexes, GitHub releases, and Docker Hub. Context7 supplied pnpm update behavior and current GPUI Component references; it did not supply a complete version-specific GPUI migration guide, so the published crate dependency metadata was checked directly.

- Node 26.15.0, pnpm 12.29.0, Go 1.27.5, Rust 1.100.1, Gradle 9.9.4, and Kotlin 2.5.0. Bun 1.4.5 and Android Gradle Plugin 9.5.3 remain current stable releases.
- npm direct and transitive dependencies refreshed, including Elysia 2.0.0-rc.9, Astro 7.5.1, Electron 45.7.0, Vite 8.4.2, LiveKit JS 2.26.3, Lucide 1.91.0, and Flashwright 1.64.1-flashwright.14. Exact declarations and the Flashwright alias remain in place. pnpm's release-age policy was later shortened, as described below.
- TypeScript 6.0.3 in the landing and 5.9.3 in the API package are intentional compatibility pins: `@astrojs/check` 0.9.12 accepts TypeScript 5/6 and `openapi-typescript` 7.13.0 accepts TypeScript 5. The root remains on TypeScript 7.0.2. These are the only entries reported by the final recursive npm outdated check.
- All imported Go dependencies refreshed with `go get -u all` and `go mod tidy`, including Pion WebRTC 4.2.30, gRPC 1.86.0, and updated `golang.org/x` modules. The LiveKit Go SDK remains 2.20.1.
- Cargo lockfiles refreshed for both clients, including LiveKit 0.13.0, `webrtc-sys` 0.4.0, Rustls 0.23.49, Serde 1.0.230, and Tokio 1.54.2. GPUI 0.3.0 and GPUI Component 1.0.0 replace the earlier pair. Their graph removes the old `xattr` dependency and its `libc` compatibility constraint.
- Native WebRTC fetch pins now match `webrtc-a6e4448` and the locked `webrtc-sys` checksum. Linux ARM64's archive was downloaded and verified with `prepare-webrtc.py`; the Windows and Linux x64 sizes and SHA-256 values were checked against GitHub release asset metadata. This refresh did not run Blaze to generate the fetch lock.
- Android Compose Foundation 1.13.1 and LiveKit Android 2.32.0; Swift LiveKit 2.21.0 and WebRTC 150.7871.10, resolved by Xcode into the committed package lock.
- Docker Node and Go images match the toolchain pins. LiveKit Server moves to 1.14.0. PostgreSQL 19.0 and HAProxy 3.5.0 retain their versions with refreshed manifest digests. Caddy 2.11.9, Bun 1.4.5, and Dockerfile frontend 1.29.0 retain their verified digests. Native build/cache directories are excluded from the Docker context.

## Lint and formatting

Follow-up on 2026-12-15: Oxlint moves from 1.97.0 to 1.98.0 and runs through `pnpm lint`, including `@shadcn/lint` 0.2.5. Bun 1.4.5's `bun fmt --flavor oxfmt` still formats every other supported file.

Prettier 3.10.2 and `prettier-plugin-astro` 1.1.2 are removed. Standalone Oxfmt 0.83.0 now formats `.astro` files. The Oxfmt documentation says its Astro formatter needs the `@astrojs/compiler-rs` peer package and the `astro` option, so the repository pins `@astrojs/compiler-rs` 0.6.0. `oxfmt.astro.json` sets `printWidth: 80` to match the previous Prettier default. It is not named `.oxfmtrc.json` because `bun fmt` auto-loads that file; when it was tested under that name, `bun fmt --check` reported 59 unrelated files and `bun fmt` reformatted none of them. The existing Astro pages already match Oxfmt's output, and an injected formatting error was detected.

Oxlint 1.98.0 and Oxfmt 0.83.0 were published about 20 hours before installation. At the owner's request, pnpm's `minimumReleaseAge` was shortened for the whole repository from 1440 minutes (24 hours) to 180 minutes (3 hours) rather than adding package exceptions.

## Verification

- Passed `pnpm install --frozen-lockfile`, `pnpm peers check`, and `pnpm check` with Node 26.15.0 and Go 1.27.5 on macOS ARM64. The latter covers formatting, lint, generated API drift, type checking, isolated tests, and workspace builds. Vite retains its nonblocking bundle-size warning.
- Passed `go mod verify`, Go race tests, and `scripts/check-go-analysis.sh` (Staticcheck and go-critic).
- Passed `pnpm test:integration` against a newly created disposable PostgreSQL 19.0 volume and LiveKit Server 1.14.0, including AUTH login, JWT/JWKS, session revocation, and the database/media Go race tests. Initial database creation exceeded its healthcheck startup allowance while concurrent builds were running; the test passed after initialization completed.
- Built AUTH, Go, and ingress container images. Passed `pnpm test:turn`, covering authenticated relay, TLS routing, certificate rejection, forwarded address, and restricted-peer policy.
- Passed terminal Rust formatting, 11 unit tests, and Clippy for all targets/features with warnings denied. Passed the shared voice-policy test and Clippy; GPUI formatting passed.
- Passed Android debug assembly and shared Kotlin iOS simulator tests. The first Kotlin/Native link emitted cache warnings. A clean shared-module build with an isolated `KONAN_DATA_DIR` and `-Pkotlin.native.cacheKind=none` passed without those warnings. Android reports existing deprecated Compose API usage.
- Built the macOS ARM64 application and the iOS ARM64 simulator application with Xcode 27.2 and the refreshed Swift package graph. The generic iOS simulator build also selected x86_64, which the shared Kotlin framework does not target; the supported ARM64 build passed.
- Passed the full container smoke test: setup, owner login, invitations, guest chat, retry deduplication, channel management, LiveKit signaling, moderation, revocation, and private ingress. The existing development setup token had expired; the disposable stack used a newly generated token without changing the user’s `.env`.
- Linux ARM64 GPUI `cargo check --locked --all-targets` passed. The GPUI migration adds the explicit platform backend and adapts asynchronous window creation, focus, scroll coordinates, anchors, confirmation dialogs, and Enter event patterns. Clippy with all targets/features and warnings denied passed. The linked Linux test binary passed 12 tests; one LiveKit signaling smoke test remains ignored because it requires a fresh installation invitation. The test image needed `libxkbcommon-x11-dev`, now explicitly listed in the desktop build instructions.

- Follow-up on 2026-12-15: after the Oxlint and Oxfmt change, `pnpm install --frozen-lockfile`, `pnpm peers check`, and the full `pnpm check` passed with Node 26.15.0 and Go 1.27.5. The check covered `bun fmt`, Oxfmt for Astro, Oxlint 1.98.0 with warnings denied, API drift, type checking, tests, and builds. Go was not on the shell `PATH`, so the official go1.27.5 darwin/arm64 archive was used from a temporary directory after its SHA-256 matched go.dev. The Rust, mobile, container, and integration checks above were not rerun because this change does not touch them.

Windows execution, native graphical interaction, physical audio, signing, installers, public networking, and deployment-host acceptance are outside this run. Existing stage acceptance gates remain open.
