# Cobalt Cloud Services (Phase 2)

This directory will house the Remote Control & Grading Plane services in Rust:

- `cobalt-control-plane/` — Axum + PostgreSQL API (Auth, Problem Catalog, Session Service, Code Defense Engine)
- `cobalt-grader-worker/` — Internal job queue consumer + Firecracker / Kata Containers air-gapped microVM runner (`egress: []`)

Both services share DTOs and provenance schemas directly with the desktop client via `crates/cobalt-protocol`.
