//! Store implementation follows DUTH-240 §3.7 (SQLCipher / ephemeral sessions).
//! Profile config is separate from meeting history and contains no credentials.
pub mod history;
pub mod profiles;
