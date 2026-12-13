//! Local Language Server Protocol (LSP) stdio client & multi-language registry.

pub mod catalog;
pub mod client;
pub mod manager;

pub use catalog::{
    language_spec_for_path, missing_server_hint, resolve_server_command, LanguageSpec,
};
pub use client::{path_to_uri, uri_to_path, LspServerClient};
pub use manager::{LspManager, LspServerStatus};
