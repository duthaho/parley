//! Exercise the actual Secret Service backend without writing any credential.
#![cfg(target_os = "linux")]
use parley_secrets::{CredentialBackend, NativeKeychain, SecretError};

#[test]
fn missing_daemon_child() {
    if std::env::var_os("PARLEY_TEST_MISSING_KEYCHAIN").is_some() {
        assert!(matches!(
            NativeKeychain.read("profile:native-probe"),
            Err(SecretError::Unavailable)
        ));
    }
}

#[test]
fn native_linux_missing_dbus_is_unavailable() {
    // Separate process avoids changing process-global environment in parallel tests.
    let result = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "missing_daemon_child"])
        .env("PARLEY_TEST_MISSING_KEYCHAIN", "1")
        .env(
            "DBUS_SESSION_BUS_ADDRESS",
            "unix:path=/nonexistent/parley-keychain-test",
        )
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "native missing-daemon probe failed"
    );
}
