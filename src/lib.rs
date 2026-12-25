//! Closure analysis for the Nix store.
//!
//! Data flows one way: [`nix`] turns `nix path-info` JSON into records,
//! [`graph`] turns records into a validated graph, [`packages`] and [`diff`]
//! compute metrics on it, and [`report`] and [`svg`] render the results.

pub mod diff;
pub mod error;
pub mod graph;
pub mod name;
pub mod nix;
pub mod packages;
pub mod report;
pub mod svg;

pub use error::{Error, Result};
