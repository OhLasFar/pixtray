//! Shared types, errors and config model for `PixTray`.
//!
//! Every other crate in the workspace depends on `pixtray-core`; it must stay
//! small and dependency-light.

pub mod config;
mod error;
pub mod logging;

pub use config::{
    CaptureConfig, Config, ConfigHandle, ConfigStatus, ConfirmConfig, DEFAULT_AGENT_APPS,
    GeneralConfig, RedactConfig, SecurityConfig, ZoneRule,
};
pub use error::{Error, Result};
