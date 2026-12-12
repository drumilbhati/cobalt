# Problem Design & Evaluation Rubric

Cobalt evaluates software engineers on realistic, **repo-scale, stateful engineering tasks**—problems where current coding agents cannot trivially one-shot a correct solution without human architectural decomposition, verification, and debugging discipline.

---

## 1. Problem Archetypes

Every Cobalt problem belongs to one of four core archetypes:

| Archetype | Core Challenge | Why Agents Struggle Alone |
| :--- | :--- | :--- |
| **Concurrency & Race Conditions** | Diagnose and fix subtle deadlocks, lock ordering issues, or race conditions in a multi-service or async codebase. | Requires reproducing non-deterministic timing bugs, reasoning about invariants across modules, and writing targeted stress tests. |
| **Idempotency & Fault Tolerance** | Harden a payment or webhook processing pipeline against duplicate deliveries, retries, and partial failures. | Requires end-to-end state-machine reasoning, transactional boundaries, and careful failure-injection testing. |
| **Performance Regression** | Profile and optimize a slow data-processing service under strict memory and latency budgets. | Requires measuring actual bottlenecks (allocations, lock contention, algorithmic complexity) rather than guessing micro-optimizations. |
| **Contract Extension** | Implement a new feature in an unfamiliar legacy codebase while preserving backward compatibility across multiple modules. | Requires navigating cross-module contracts, subtle implicit invariants, and avoiding regressions in existing behavior. |

---

## 2. Problem Package Specification

Each versioned problem in the Problem Catalog is structured as two separated artifacts:

### 2.1 Candidate Bundle (Distributed to Desktop Client)
```text
problem-bundle/
├── PROBLEM.md           # Problem brief, constraints, architecture diagram, public test guide
├── src/                 # Multi-file base repository source code
├── tests/public/        # Fast, representative public test suite
└── cobalt.problem.toml  # Metadata (language, runtime, local test command, time limit)
```

### 2.2 Hidden Evaluation Bundle (Cloud-Only — Never Sent to Client)
```text
problem-hidden/
├── tests/hidden/        # Edge-case unit, integration, concurrency stress, and benchmark tests
├── rubric.toml          # Scoring weights, benchmark latency/memory thresholds
└── defense_hints.md     # Key invariants & trade-offs to guide Code Defense question generation
```

---

## 3. Three-Layer Scoring Model

A candidate's final score (0–100) combines three distinct dimensions:

| Layer | Weight | Source of Truth | What It Measures |
| :--- | :---: | :--- | :--- |
| **1. Automated Correctness & Performance** | **50%** | Air-gapped microVM sandbox | Hidden test pass rate, edge-case coverage, concurrency stability, and latency/memory benchmark thresholds. |
| **2. Engineering Process & Provenance** | **25%** | Signed Provenance Engine log | Verification cadence (running tests before accepting agent edits), iterative debugging discipline, structured decomposition, and absence of unattributed bulk-paste anomalies. |
| **3. Post-Submission Code Defense** | **25%** | Code Defense Engine | Candidate's written/short-form answers to 2–3 diff-anchored questions explaining *why* their solution handles specific edge cases, failure modes, or trade-offs. |

---

## 4. MVP Problem Set Target (Phase 2)

Phase 2 targets **5 curated repo-scale problems** covering all four archetypes, each with:
- A clean, reproducible base repository commit
- A fast local public test suite
- An air-gapped hidden test + benchmark suite verified in Firecracker/Kata microVMs
- Calibrated difficulty verified against unmodified `claude-code`, `codex`, and `agy-acp` baselines
