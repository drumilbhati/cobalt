# ADR 0003: Air-Gapped Firecracker / Kata MicroVM Grading Sandboxes

- **Status:** Accepted
- **Date:** 2026-12-12

## Context

Because the Cobalt desktop client runs on the candidate's machine, local test execution cannot be trusted for scoring, and hidden evaluation suites cannot be distributed to the client without risking extraction. At the same time, grading untrusted candidate patches in shared containers poses kernel-escape, fork-bomb, and hidden-test exfiltration risks.

## Decision

Execute all authoritative grading remotely inside **ephemeral Firecracker or Kata Containers microVMs** (one microVM per submission) with:
- Network policy `egress: []` (completely air-gapped; zero outbound internet access).
- Strict cgroup limits on vCPU, memory, disk I/O, PID count, and wall-clock execution timeout.
- Clean hydration from the base repository + `.patch` application + cloud-only hidden test injection, followed by immediate microVM destruction.

## Consequences

### Positive
- Strong hardware-virtualized isolation per submission.
- Hidden test suites and performance benchmarks never touch the candidate's machine and cannot be exfiltrated over the network.
- Reproducible hardware/cgroup envelopes enable fair latency and memory benchmarking for performance-regression problems.

### Negative / Risks
- Higher infrastructure complexity than plain Docker containers.
- Requires bare-metal or nested-virtualization-capable cloud hosts for Firecracker/Kata.

## Mitigations

- Decouple the Control Plane from the sandbox worker via an internal job queue so sandbox capacity scales independently and the runner backend can evolve cleanly.
