//! Cobalt Platform Authentication (`cobalt-auth`).
//!
//! Implements OAuth 2.0 PKCE challenge generation, localhost loopback callback
//! handling, local session token storage, HTTP Control Plane integration, and
//! B2B single-use invite redemption per ADR 0004. Never touches third-party
//! local coding agent credentials.

pub mod http_backend;
pub mod loopback;
pub mod pkce;
pub mod service;
pub mod store;

pub use http_backend::ControlPlaneAuthBackend;
pub use loopback::LoopbackServer;
pub use pkce::{s256_challenge, PkceChallenge};
pub use service::{
    build_authorize_url, open_system_browser, AuthBackend, AuthManager, LocalDevAuthBackend,
};
pub use store::{FileTokenStore, TokenStore};
