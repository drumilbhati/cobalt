# ADR 0004: Cobalt Platform Authentication (Self-Hosted Axum + OAuth PKCE + B2B Invites)

- **Status:** Accepted
- **Date:** 2026-12-12

## Context

Cobalt has two strictly separated authentication domains:
1. **Local Coding Agent Auth** (Anthropic, OpenAI, Google, etc.) — completely untouched by Cobalt (see [ADR 0002](0002-byo-local-agents-acp-and-pty.md) and [Security & Compliance](../security/security-and-compliance.md)).
2. **Cobalt Platform Auth** (Desktop Client ↔ Control Plane API) — authenticates candidates and hiring teams, issues time-boxed session tokens, and signs provenance logs.

We need an auth design that avoids third-party vendor lock-in, works seamlessly in a native cross-platform Rust desktop app (macOS, Windows, Linux), and provides frictionless entry for both B2C practice users and B2B employer-invited candidates.

## Decision

1. **Self-Hosted in Axum + PostgreSQL:** Implement authentication directly in the Phase 2 Rust Control Plane (`services/cobalt-control-plane`) using GitHub and Google OAuth 2.0, short-lived signed JWT access tokens, rotating refresh tokens stored in PostgreSQL, and zero external auth vendor lock-in.
2. **Native Desktop Sign-In (OAuth 2.0 + PKCE + Loopback + OS Keychain):**
   - The desktop client launches the user's system browser with an OAuth 2.0 PKCE challenge and listens on an ephemeral localhost loopback port (`http://127.0.0.1:<port>/callback`).
   - Upon callback, the client exchanges the authorization code for tokens and persists the refresh token securely in the native OS keychain via the Rust `keyring` crate (macOS Keychain, Windows Credential Manager, Linux Secret Service).
3. **Dual B2C & B2B Candidate Entry:**
   - **B2C Practice:** Standard GitHub / Google OAuth sign-in.
   - **B2B Employer Screens:** Passwordless **single-use signed invite links / codes** that authenticate the candidate directly into the employer's time-boxed assessment session without requiring full account creation.
4. **Per-Session Tokens & Provenance Signing:**
   - Every assessment session receives a time-boxed JWT scoped to `(user_id, problem_version_id, mode)` plus an ephemeral per-session HMAC-SHA256 key used by `cobalt-provenance` to sign `SignedProvenanceLog`.

## Consequences

### Positive
- Zero per-MAU auth SaaS costs and full control over B2B invite semantics and session lifetimes.
- Localhost loopback OAuth + PKCE works reliably across macOS, Windows, and Linux without OS-specific custom URL scheme registration issues during development.
- Frictionless B2B candidate onboarding via single-use invite links.

### Negative / Risks
- Enterprise B2B SAML/OIDC SSO will need to be added later (Post-MVP) if larger hiring teams require it.
- Must maintain careful token rotation, CSRF/state validation, and key rotation practices in Axum.
