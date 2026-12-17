//! No production providers yet; adapters arrive in DUTH-254 / DUTH-256.
include!(concat!(env!("OUT_DIR"), "/adapters.rs"));

/// Keep this crate linked so inventory submissions are retained by the app.
pub fn link_adapters() {}
