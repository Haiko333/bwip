//! Cœur de bwip : toutes les mesures, sans interface.
//!
//! [`run`] déroule un test et publie des [`Event`] au fil de l'eau ; la TUI, la CLI et le web
//! n'affichent que ces événements et le [`Report`] final.

pub mod cloudflare;
pub mod diag;
pub mod local;
pub mod model;
pub mod runner;
pub mod stats;
pub mod throughput;
pub mod verdict;

pub use model::*;
pub use reqwest::Url;
pub use runner::{Options, run};
