//! Shared types, errors and config model for `PixTray`.
//!
//! Every other crate in the workspace depends on `pixtray-core`; it must stay
//! small and dependency-light.

mod error;

pub use error::{Error, Result};
