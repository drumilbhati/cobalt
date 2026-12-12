# Cobalt Documentation

Welcome to the engineering and product documentation for **Cobalt**—the AI-Assisted Coding Assessment Platform.

## Structure

```text
docs/
├── README.md                              # This index
├── roadmap.md                             # 8-week MVP plan, milestones, and risk mitigations
├── architecture/
│   ├── overview.md                        # Two-plane architecture, data flow, trust boundaries
│   ├── desktop-client.md                  # Rust + GPUI client, AgentTransport, provenance, proctoring
│   └── backend-and-grading.md             # Control Plane API, Code Defense Engine, microVM sandboxes
├── design/
│   └── problem-design-and-rubric.md       # Problem archetypes, repo format, 3-layer scoring rubric
├── security/
│   └── security-and-compliance.md         # Provider ToS compliance, threat model, signing & privacy
├── development/
│   └── ci-cd-and-testing.md               # Cross-OS dev workflow, CI matrix, mock agents, packaging
└── adr/
    ├── README.md                          # ADR process and index
    ├── 0001-rust-gpui-desktop-client.md   # Desktop UI stack choice & pre-1.0 mitigation
    ├── 0002-byo-local-agents-acp-and-pty.md # Local agent execution model (ACP + PTY + WSL 2)
    └── 0003-air-gapped-microvm-grading.md # Ephemeral Firecracker/Kata grading sandboxes
```

## Reading Order for New Contributors

1. [System Architecture Overview](architecture/overview.md) — Understand the two isolated planes and trust boundaries.
2. [Desktop Client Specification](architecture/desktop-client.md) — Understand the Rust + GPUI client, `AgentTransport` trait, and Provenance Engine.
3. [Backend & Air-Gapped Grading](architecture/backend-and-grading.md) — Understand the Control Plane API and Firecracker/Kata grading pipeline.
4. [Problem Design & Evaluation Rubric](design/problem-design-and-rubric.md) — Understand what makes a good Cobalt problem and how scoring works.
5. [Security & Compliance](security/security-and-compliance.md) — Understand non-negotiable ToS, isolation, and privacy constraints.
6. [Cross-OS Development & CI/CD](development/ci-cd-and-testing.md) — Understand build, test, and release workflows.
7. [Roadmap](roadmap.md) — Understand current phase priorities and deliverables.

## Documentation Conventions

- **Keep specs in sync with code:** Any change to public traits (`AgentTransport`, `ProctorProvider`), API payloads, or sandbox policies must update the corresponding doc in the same PR.
- **Record major decisions as ADRs:** Add a new numbered file in `docs/adr/` whenever making a significant architectural, dependency, or security trade-off.
- **Keep diagrams text-friendly:** Use ASCII diagrams or Mermaid so diffs remain reviewable in Git.
