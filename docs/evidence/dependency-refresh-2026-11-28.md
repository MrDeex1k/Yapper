# Dependency refresh on 2026-11-28

The refresh covers pnpm and npm packages, Go modules, both Cargo lockfiles, Gradle and Android libraries, and the LiveKit Swift package. Go LiveKit SDK 2.20.1 builds with upstream Pion WebRTC and ICE. The Rust clients share the ring TLS provider across Reqwest and LiveKit. Android dependencies require compile SDK 37.1. The PostgreSQL 19.0 image digest was verified for Linux ARM64 and AMD64.

The TypeScript versions for the API and landing packages satisfy their tools' peer ranges. GPUI Component 0.5.1 matches the application framework. Later releases depend on `gpui-pre`. Cargo resolves `tokio-tungstenite` 0.29 for the LiveKit transport, and the Linux GPUI build uses the compatible `libc` and `mio` pins documented in the client README.

- The pnpm frozen install, peer check, and `pnpm check` passed. Freshly built AUTH, Go, and ingress images passed all five Chromium scenarios on a disposable Compose installation. The Electron smoke test passed guest join and session restoration on macOS.
- Go module verification, vet, and race tests passed. Linux ARM64 GPUI passed rustfmt, 11 unit tests, Clippy, and its LiveKit signaling smoke test. macOS Terminal passed rustfmt, 11 unit tests, Clippy, a debug build, and the PTY smoke test against the same local stack.
- The Android debug build and Kotlin Multiplatform iOS simulator tests passed on the MacBook with JDK 25.0.2. The iOS ARM64 simulator build and the macOS ARM64 build passed with Xcode 27.2. `pnpm test:turn` verified TLS routing, trusted certificate handling, and an authenticated relay.

The native Windows runtime and physical-device audio were outside this verification run.
