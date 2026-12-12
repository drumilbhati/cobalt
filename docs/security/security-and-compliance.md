# Security, Compliance & Privacy

Security and provider compliance are foundational architectural constraints in Cobalt, not afterthoughts.

---

## 1. Third-Party Provider ToS Compliance

Cobalt enables candidates to use their own local coding agent subscriptions (`claude-code`, `codex`, `agy-acp`, and other ACP-compatible agents) without violating provider Terms of Service:

- **Zero Credential Interception:** The desktop client **never** reads, intercepts, proxies, caches, logs, or transmits Anthropic, OpenAI, Google, or other provider OAuth tokens, session cookies, or API keys.
- **Unmodified Local Binaries:** Official agent binaries execute directly as local child processes on the candidate's machine using the candidate's existing local authentication.
- **No Cloud LLM Proxying:** Cobalt's backend never relays candidate prompts or model traffic to third-party LLM providers on behalf of the candidate's subscription.

---

## 2. Air-Gapped Grading Sandbox Security

Candidate-submitted patches are treated as **untrusted arbitrary code**.

| Threat | Mitigation |
| :--- | :--- |
| **Hidden test exfiltration** | MicroVM network policy enforces `egress: []` (zero outbound internet access). |
| **Container / kernel escape** | Hardware-virtualized isolation via **Firecracker** or **Kata Containers** microVMs (one ephemeral VM per submission). |
| **Fork bombs / resource exhaustion** | Strict cgroup quotas on vCPU, memory, disk I/O, PID count, and wall-clock execution timeout. |
| **Cross-submission state leakage** | MicroVMs and their ephemeral disks are destroyed immediately after collecting test results. |
| **Client-side score tampering** | Local test runs are ignored for scoring; only air-gapped cloud grading results count. |

---

## 3. Provenance Telemetry & Proctoring Privacy

### 3.1 Provenance Engine (Default — B2C & B2B)
- Operates strictly within the problem workspace directory and the active agent I/O stream.
- Captures git tree snapshots, diff-lineage classifications (agent vs. manual vs. unattributed bulk insert), and event timestamps.
- Signed with the session key to detect log tampering in transit or on disk.
- Does **not** inspect unrelated user files, browser history, or OS-wide activity.

### 3.2 Optional Proctoring Module (B2B Mode Only)
- Isolated behind the `ProctorProvider` trait (`darwin`, `windows`, `linux`).
- **Disabled by default** and never active during B2C practice sessions.
- Activated only for employer-sponsored assessments with explicit candidate notice and consent.
- Limited to active window title metadata, connected display count, and periodic running-process snapshots.

---

## 4. Distribution, Code Signing & Auto-Update Security

- **macOS:** All `.dmg` releases are signed with an Apple Developer ID certificate and notarized via Apple's notary service.
- **Windows:** All `.msi`/`.exe` releases are signed via **Microsoft Azure Artifact Signing** to establish publisher trust and prevent SmartScreen warnings.
- **Linux:** `.AppImage` and `.deb` artifacts ship with detached cryptographic signatures and checksums.
- **Auto-Updater:** Verifies cryptographic signatures on both the update manifest and binary payload before applying any update. Unsigned or mismatched artifacts are rejected.
