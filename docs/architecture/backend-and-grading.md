# Backend & Air-Gapped Grading Infrastructure

The Remote Control & Grading Plane is responsible for problem distribution, session management, secure untrusted code execution, and post-submission code comprehension evaluation.

---

## 1. Control Plane API

The Control Plane is built in **Rust (`axum` + PostgreSQL)** inside `services/`, sharing `cobalt-protocol` DTOs and provenance schemas directly with the desktop client. It exposes authenticated HTTPS and WebSocket endpoints to the desktop client and B2B review dashboard.

### 1.1 Problem Catalog Service
Manages immutable, versioned problem packages:
- **Base Repository Commit:** Clean git bundle/archive hydrated onto the candidate's machine.
- **Public Test Suite:** Included in the candidate bundle so engineers can run fast local checks.
- **Hidden Evaluation Suite:** Stored exclusively in the cloud; never transmitted to the client. Includes edge-case unit tests, integration tests, concurrency stress tests, and performance benchmarks.
- **Grading Rubric:** Machine-readable weights, benchmark thresholds, and scoring parameters.

### 1.2 Session Service
Manages the lifecycle of practice and employer-sponsored assessment sessions:
- Issues time-boxed JWT/session tokens bound to a specific `(user_id, problem_version_id, mode)`.
- Serves signed download URLs for the problem base repository bundle.
- Tracks session state transitions: `CREATED -> ACTIVE -> SUBMITTED -> GRADING -> DEFENSE_PENDING -> COMPLETED`.
- Ingests final submissions:
  - Unified `.patch` file against the base commit.
  - Signed provenance & diff-lineage telemetry log.
  - (B2B proctored mode only) Opt-in proctoring snapshots.
- Enqueues asynchronous grading jobs onto the internal job queue.

### 1.3 Code Defense Engine
Evaluates whether the candidate genuinely understands the code they submitted (with or without agent assistance):
- Parses the candidate's submitted `.patch` alongside problem context.
- Generates **2–3 targeted comprehension questions** anchored to specific files, functions, concurrency primitives, or edge cases introduced in the diff.
- Evaluates the candidate's short-form written responses against the diff and expected engineering rationale to produce the **Code Defense (25%)** score.

---

## 2. Air-Gapped Grading Sandboxes

Local test execution is strictly for candidate convenience and is **never trusted** for scoring. All final grading executes in isolated cloud sandboxes.

### 2.1 Isolation & Security Posture
- **Runtime:** **Firecracker** or **Kata Containers** microVMs (one ephemeral microVM per submission; never reused across submissions).
- **Network Policy:** `egress: []` — completely air-gapped with zero outbound internet access. Prevents hidden test exfiltration, external API calls, or cryptomining/abuse.
- **Resource Quotas:** Strict cgroup limits enforced per microVM:
  - Fixed vCPU allocation
  - Hard memory ceiling (OOM-kill contained to VM)
  - Disk I/O and scratch filesystem size caps
  - PID count limit (fork-bomb protection)
  - Wall-clock execution timeout

### 2.2 Grading Pipeline

```text
[Job Queue]
     |
     v
1. Provision ephemeral Firecracker / Kata microVM (egress: [], strict cgroups)
     |
     v
2. Hydrate clean base repository inside VM
     |
     v
3. Apply candidate's submitted `.patch` (fail fast if patch does not apply cleanly)
     |
     v
4. Inject hidden evaluation suite (unit, integration, concurrency, performance tests)
     |
     v
5. Execute test runner & collect structured results:
   - Pass/fail per test case
   - Execution latency & benchmark metrics
   - Peak memory / CPU resource usage
     |
     v
6. Stream structured results back to Control Plane
     |
     v
7. Immediately destroy microVM and wipe ephemeral disk
```

---

## 3. Core API Surface (Draft)

| Endpoint | Method | Purpose |
| :--- | :--- | :--- |
| `/v1/problems` | `GET` | List available problems and metadata (public info only) |
| `/v1/sessions` | `POST` | Start a new time-boxed session for a problem version |
| `/v1/sessions/{id}/bundle` | `GET` | Retrieve signed URL for the base repo + public tests |
| `/v1/sessions/{id}/submit` | `POST` | Upload `.patch` + signed provenance telemetry; trigger grading |
| `/v1/sessions/{id}/status` | `GET` | Poll or stream grading progress and session state |
| `/v1/sessions/{id}/defense` | `GET` | Fetch 2–3 diff-anchored Code Defense questions |
| `/v1/sessions/{id}/defense` | `POST` | Submit candidate's written answers for scoring |
| `/v1/sessions/{id}/report` | `GET` | Retrieve final three-layer score breakdown and replay data |

> Exact JSON schemas and authentication headers will be formalized during Phase 2 (`cobalt-api` crate + OpenAPI spec).
