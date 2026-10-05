//! Core library for mycodexbar: usage model, data sources, cache, and rendering.

pub mod cache;
pub mod claude;
pub mod codex;
pub mod config;
pub mod error;
pub mod model;

pub use config::Config;
pub use error::SourceError;
pub use model::{Credits, Provider, Snapshot, Source, Window};
