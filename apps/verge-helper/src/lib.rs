/// Independent program version of the privileged helper binary, separate from
/// the IPC protocol version and the main Verge app version.
pub const HELPER_VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::*;

#[cfg(any(windows, test))]
pub mod windows_validation;

#[cfg(windows)]
pub mod windows_service;
