# System Architecture Overview

Cobalt is designed around a strict separation between two isolated planes:

1. **Local Execution & Authoring Plane** — A cross-platform native desktop client (`Rust + GPUI + gpui-kit`) running on the candidate's machine.
2. **Remote Control & Grading Plane** — Cloud infrastructure that manages problem catalogs, sessions, air-gapped grading sandboxes, and post-submission code defense.

This separation eliminates LLM token COGS, preserves third-party provider ToS compliance (BYO local agent subscriptions), and guarantees that scoring is performed in an untampered, air-gapped cloud environment.

---

## System Topology

```text
+-----------------------------------------------------------------------+
|                   CANDIDATE MACHINE (Desktop App)                     |
|                        Rust + GPUI + gpui-kit                         |
|                                                                       |
|  +-----------------------+    +------------------------------------+  |
|  |   IDE & Problem UI    |    |     Local Agent Runtime Layer      |  |
|  | - Problem Brief       |    | - ACP Adapter (JSON-RPC / stdio)   |  |
|  | - Rope Code Editor    |<-->| - PTY/ConPTY Adapter (TUI agents)  |  |
|  | - Split Diff Viewer   |    | - WSL 2 Bridge (Windows)           |  |
|  +-----------+-----------+    +------------------+-----------------+  |
|              |                                   |                    |
|              v                                   v                    |
|  +-----------------------+    +------------------------------------+  |
|  |  Provenance Engine    |    |  Optional Proctor Module (B2B)     |  |
|  | - File Watcher        |    | - OS-specific Process/Window hooks |  |
|  | - Diff-Lineage Tracker|    | - Disabled by default in B2C mode  |  |
|  +-----------+-----------+    +------------------------------------+  |
+--------------|--------------------------------------------------------+
               | HTTPS / WebSocket (Git Diff + Signed Telemetry)
               v
+-----------------------------------------------------------------------+
|                      REMOTE CLOUD INFRASTRUCTURE                      |
|                                                                       |
|  +-----------------------------------------------------------------+  |
|  |                      Control Plane API                          |  |
|  | - Auth & Sessions  - Problem Catalog  - Defense Question Engine |  |
|  +-------------------------------+---------------------------------+  |
|                                  | Internal Job Queue                 |
|                                  v                                    |
|  +-----------------------------------------------------------------+  |
|  |               Air-Gapped Grading Sandboxes                      |  |
|  | - Firecracker / Kata MicroVMs    - Egress: [] (Zero Internet)   |  |
|  | - Hidden Test Suites & Benchmarks - Ephemeral / Strict Quotas   |  |
|  +-----------------------------------------------------------------+  |
+-----------------------------------------------------------------------+
```

---

## Trust Boundaries

| Boundary | Trusted Side | Untrusted Side | Enforcement Mechanism |
| :--- | :--- | :--- | :--- |
| **Client ↔ Control Plane** | Control Plane API | Candidate Desktop App | Short-lived session tokens, signed provenance logs, server-side time-box enforcement, never trusting local test results. |
| **Control Plane ↔ Grading Sandbox** | Control Plane / Job Queue | Candidate `.patch` + user code | Ephemeral Firecracker/Kata microVM per submission, `egress: []`, strict cgroup CPU/RAM/disk/PID/timeout quotas, immediate VM destruction. |
| **Desktop App ↔ Local Agents** | Candidate Machine / Local OS | External network / Cobalt Cloud | Official agent binaries run locally as unmodified child processes; Cobalt never reads, intercepts, or transmits provider OAuth tokens or API keys. |

---

## End-to-End Session Lifecycle

1. **Session Start:** Candidate selects a problem (B2C practice or B2B employer invite). The Control Plane issues a time-boxed session token and serves the versioned base repository bundle (including public tests, excluding hidden tests).
2. **Local Hydration:** Desktop client unpacks the problem repo into an isolated local workspace and records the base commit SHA.
3. **Interactive Authoring:**
   - Candidate reads the Problem Brief, edits files in the GPUI editor, and interacts with their local agent via ACP (structured UI) or PTY/ConPTY (embedded terminal).
   - Candidate runs public tests locally for rapid iteration.
   - Provenance Engine watches filesystem events (`notify`), takes lightweight git tree snapshots (`git2`), and correlates edits against the active agent stream.
4. **Submission:** Candidate clicks **Submit for Grading** (or the session timer expires). The client generates a unified `.patch` relative to the base commit, signs the provenance timeline, and uploads both to the Control Plane.
5. **Air-Gapped Grading:** Control Plane enqueues a grading job. An ephemeral microVM hydrates the clean base repo, applies the `.patch`, injects the hidden test suite & benchmarks, runs tests with zero internet egress, reports structured metrics, and is destroyed.
6. **Code Defense:** Control Plane analyzes the submitted diff and generates 2–3 diff-anchored comprehension questions. Candidate submits short-form explanations.
7. **Final Evaluation:** Platform computes the three-layer score (50% automated correctness/perf, 25% engineering process/provenance, 25% code defense) and makes the session replay available.

---

## Related Specifications

- [Desktop Client Specification](desktop-client.md)
- [Backend & Air-Gapped Grading Infrastructure](backend-and-grading.md)
- [Problem Design & Evaluation Rubric](../design/problem-design-and-rubric.md)
- [Security, Compliance & Privacy](../security/security-and-compliance.md)
