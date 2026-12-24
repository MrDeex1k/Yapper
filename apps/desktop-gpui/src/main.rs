#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(any(target_os = "windows", target_os = "linux"))]
mod app;
#[cfg(any(target_os = "windows", target_os = "linux"))]
mod copy;
#[cfg(any(target_os = "windows", target_os = "linux"))]
mod picture;
#[cfg(any(target_os = "windows", target_os = "linux"))]
mod server;
#[cfg(any(target_os = "windows", target_os = "linux"))]
mod signaling;
#[cfg(any(target_os = "windows", target_os = "linux"))]
mod voice;

#[cfg(any(target_os = "windows", target_os = "linux"))]
fn main() -> gpui::Result<()> {
    install_tls_provider();
    app::run()
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
fn install_tls_provider() {
    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .expect("install the TLS provider before starting Yapper networking");
}

#[cfg(all(test, any(target_os = "windows", target_os = "linux")))]
pub(crate) fn ensure_tls_provider_for_tests() {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(install_tls_provider);
}

#[cfg(all(test, any(target_os = "windows", target_os = "linux")))]
mod tests {
    use super::ensure_tls_provider_for_tests;

    #[test]
    fn test_tls_provider_init_is_idempotent() {
        ensure_tls_provider_for_tests();
        ensure_tls_provider_for_tests();
    }
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
compile_error!("Yapper GPUI targets Windows and Linux. Use the SwiftUI client on macOS.");
