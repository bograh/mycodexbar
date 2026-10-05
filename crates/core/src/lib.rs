//! Core library for mycodexbar: usage model, data sources, cache, and rendering.

pub mod codex;
pub mod error;
pub mod model;

pub use error::SourceError;
pub use model::{Credits, Provider, Snapshot, Source, Window};
