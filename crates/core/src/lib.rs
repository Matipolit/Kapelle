//! Everything of Kapelle that isn't the window: the model, the store, the
//! agents and the service that runs them. Nothing here draws or needs a
//! desktop.

pub mod access;
pub mod agent;
pub mod attachments;
pub mod clock;
pub mod composer_style;
pub mod config;
pub mod demo;
pub mod edits;
pub mod files;
pub use kapelle_text::{highlight, title};
pub mod listing;
pub mod local;
pub mod logging;
pub mod machine;
pub mod markdown;
pub mod mcp;
pub mod model;
pub mod profiles;
pub mod protocol;
pub mod scratch;
pub mod search;
pub mod secrets;
pub mod service;
pub mod shell;
pub mod store;
pub mod t3;
pub mod task;
pub mod usage;
pub mod window;

