//! Platform backends for the local IPC transport.
//!
//! SAFETY: every `unsafe` in the platform modules wraps documented Win32 /
//! libc calls inside a single audited module. All handles come straight from
//! the OS in the same function that consumes them, wide strings are
//! NUL-terminated buffers that outlive each call, and out-parameters are only
//! read after a success return.
#[cfg(unix)]
#[allow(unsafe_code)]
mod unix;

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows;

#[cfg(unix)]
pub use unix::{Connection, Listener, connect, endpoint_name};

#[cfg(windows)]
pub use windows::{Connection, Listener, connect, endpoint_name};
