//! VRCS-mod extension modules kept isolated from upstream `core/src/` files.

pub(crate) mod asr;
pub(crate) mod capture;
pub(crate) mod config;
pub(crate) mod config_validation;
pub(crate) mod db;
pub(crate) mod game_ocr;
pub(crate) mod local_engine;
pub(crate) mod osc_relay;
pub(crate) mod output_router;
pub(crate) mod pipeline;
pub(crate) mod room_format;
pub(crate) mod runtime;
pub(crate) mod segments;
pub(crate) mod server;
pub(crate) mod startup;
pub(crate) mod summary;
pub(crate) mod tasks;
pub(crate) mod translation;
#[cfg(any(windows, target_os = "linux", test))]
pub(crate) mod vrchat_location;
