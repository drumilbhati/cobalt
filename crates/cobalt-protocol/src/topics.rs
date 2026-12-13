//! Extensive engineering topic taxonomy for AI-scaffolded practice workspaces.

use serde::{Deserialize, Serialize};

use crate::ProblemArchetype;

/// Supported languages for AI-scaffolded workspaces.
pub const SUPPORTED_LANGUAGES: &[&str] = &[
    "rust",
    "python",
    "go",
    "typescript",
    "javascript",
    "cpp",
    "java",
    "csharp",
    "kotlin",
    "swift",
    "ruby",
    "php",
];

/// Supported difficulty levels.
pub const SUPPORTED_DIFFICULTIES: &[&str] = &["easy", "medium", "hard"];

/// Predefined engineering domains for custom problem scaffolding.
pub const CUSTOM_DOMAINS: &[&str] = &[
    "Payment & Ledger Engine",
    "API Gateway & Rate Limiter",
    "Distributed Job / Webhook Queue",
    "In-Memory Cache & Storage",
    "Event Stream / Log Consumer",
    "RPC / Auth & Session Control",
    "Observability & Metrics Collector",
    "General Systems / Custom",
];

/// Predefined starter repository structures for the AI scaffolder.
pub const CUSTOM_REPO_SHAPES: &[&str] = &[
    "Multi-module service + unit & concurrency tests (5-8 files)",
    "Focused library module + edge-case tests (3-4 files)",
    "Worker pipeline + deterministic fake clock + benchmark harness",
    "HTTP/RPC handler + in-memory store + integration test suite",
];

/// Common production failure modes / starter gaps to embed.
pub const CUSTOM_FAILURE_MODES: &[&str] = &[
    "Lock-ordering deadlock or race condition under concurrent workers",
    "Duplicate side-effects / non-idempotent retries on partial failure",
    "O(n^2) hot path, cache stampede, or unbounded memory growth",
    "Missing feature / contract extension with 100% API compatibility",
    "Silent state corruption, precision drift, or incomplete rollback",
    "Let local AI choose a realistic production bug aligned with topic",
];

/// Selectable engineering invariants & test focus areas.
pub const CUSTOM_FOCUS_AREAS: &[&str] = &[
    "Thread safety & deadlock-free locking",
    "Deterministic Clock / I/O traits",
    "Idempotency & retry deduplication",
    "Bounded memory & backpressure",
    "Strict API backward-compatibility",
    "Graceful shutdown & cancellation",
    "High-contention stress tests",
    "O(1) / O(log N) hot-path complexity",
];

/// Time budget presets (minutes).
pub const CUSTOM_TIME_LIMITS: &[u32] = &[30, 45, 60, 75, 90];

/// Structured engineering inputs attached to a custom or customized topic
/// so the local AI CLI receives a rich, concrete scaffolding specification.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomProblemSpec {
    pub domain: String,
    pub repo_shape: String,
    pub failure_mode: String,
    pub focus_areas: Vec<String>,
    pub scenario_details: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopicDefinition {
    pub slug: String,
    pub category: String,
    pub title: String,
    pub summary: String,
    pub archetype: ProblemArchetype,
    pub default_time_limit_minutes: u32,
    #[serde(default)]
    pub custom_spec: Option<CustomProblemSpec>,
}

impl TopicDefinition {
    pub fn custom(title: impl Into<String>, archetype: ProblemArchetype) -> Self {
        let title = title.into();
        let slug = slugify(&title);
        Self {
            slug: if slug.is_empty() {
                "custom-topic".to_string()
            } else {
                slug
            },
            category: "Custom".to_string(),
            title,
            summary:
                "Custom engineering scenario scaffolded by your local coding agent directly in an isolated Git workspace."
                    .to_string(),
            archetype,
            default_time_limit_minutes: 45,
            custom_spec: None,
        }
    }

    pub fn custom_with_spec(
        title: impl Into<String>,
        archetype: ProblemArchetype,
        time_limit_minutes: u32,
        spec: CustomProblemSpec,
    ) -> Self {
        let title = title.into();
        let slug = slugify(&title);
        let summary = if !spec.scenario_details.trim().is_empty() {
            spec.scenario_details.trim().to_string()
        } else {
            format!("{} — {}", spec.domain, spec.failure_mode)
        };
        let category = if spec.domain.trim().is_empty() {
            "Custom".to_string()
        } else {
            spec.domain.clone()
        };
        Self {
            slug: if slug.is_empty() {
                "custom-topic".to_string()
            } else {
                slug
            },
            category,
            title,
            summary,
            archetype,
            default_time_limit_minutes: time_limit_minutes,
            custom_spec: Some(spec),
        }
    }
}

fn slugify(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

/// Returns Cobalt's curated engineering topic taxonomy across 8 systems categories.
pub fn default_topics() -> Vec<TopicDefinition> {
    let raw: &[(&str, &str, &str, &str, ProblemArchetype, u32)] = &[
        // 1. Concurrency & Locking
        (
            "deadlock-free-multi-account-transfers",
            "Concurrency & Locking",
            "Deadlock-Free Multi-Account Transfers",
            "Fix lock-ordering inversion on concurrent A->B / B->A transfers without global serialization.",
            ProblemArchetype::Concurrency,
            45,
        ),
        (
            "cache-stampede-singleflight",
            "Concurrency & Locking",
            "Cache Stampede & Singleflight Coalescing",
            "Deduplicate concurrent cache misses per key with cancellation-safe error propagation.",
            ProblemArchetype::Concurrency,
            45,
        ),
        (
            "bounded-work-queue-backpressure",
            "Concurrency & Locking",
            "Bounded Worker Queue & Graceful Drain",
            "Coordinate multi-producer multi-consumer shutdown, bounded capacity, and panic recovery.",
            ProblemArchetype::Concurrency,
            45,
        ),
        (
            "rwlock-starvation-fair-pool",
            "Concurrency & Locking",
            "Connection Pool Wait-Queue Fairness",
            "Eliminate writer starvation, leaked permits on timeout, and stale connection eviction races.",
            ProblemArchetype::Concurrency,
            50,
        ),
        (
            "actor-mailbox-deadlock",
            "Concurrency & Locking",
            "Actor Mailbox Request-Reply Cycle",
            "Resolve re-entrant request-reply cycles and bounded mailbox saturation between stateful actors.",
            ProblemArchetype::Concurrency,
            50,
        ),
        // 2. Distributed Systems & Reliability
        (
            "idempotent-webhook-ingestion",
            "Distributed Systems",
            "Idempotent Webhook Ingestion & Deduplication",
            "Make event delivery resilient to duplicate payloads, concurrent retries, and crash windows.",
            ProblemArchetype::Idempotency,
            45,
        ),
        (
            "transactional-outbox-relay",
            "Distributed Systems",
            "Transactional Outbox & At-Least-Once Relay",
            "Fix out-of-order state mutations and lost side effects across storage writes and relay dispatch.",
            ProblemArchetype::Idempotency,
            50,
        ),
        (
            "distributed-lease-fencing-tokens",
            "Distributed Systems",
            "Distributed Lease & Fencing Token Guard",
            "Prevent split-brain stale lock holders from mutating state using monotonic fencing tokens.",
            ProblemArchetype::Idempotency,
            50,
        ),
        (
            "circuit-breaker-retry-budget",
            "Distributed Systems",
            "Circuit Breaker & Adaptive Retry Budget",
            "Implement half-open probing, jittered backoff, and retry-storm suppression across upstreams.",
            ProblemArchetype::Idempotency,
            45,
        ),
        (
            "consistent-hash-ring-vnodes",
            "Distributed Systems",
            "Consistent Hash Ring & Rebalance Minimizer",
            "Support weighted virtual nodes with minimal key movement on node churn and replication factor N.",
            ProblemArchetype::ContractExtension,
            45,
        ),
        (
            "quorum-kv-read-repair",
            "Distributed Systems",
            "Quorum Read-Write Coordinator & Read Repair",
            "Reconcile divergent replica versions with vector/Lamport timestamps under partial node failures.",
            ProblemArchetype::Concurrency,
            60,
        ),
        // 3. Storage Engines & Data Internals
        (
            "lsm-memtable-compaction",
            "Storage Engines",
            "LSM-Tree Memtable & Tombstone Compaction",
            "Fix range-tombstone shadowing bugs and merge overlapping SSTable segments safely.",
            ProblemArchetype::ContractExtension,
            55,
        ),
        (
            "wal-crash-recovery-checksum",
            "Storage Engines",
            "Write-Ahead Log Torn-Write Recovery",
            "Detect partial/corrupt tail records via CRC framing and replay committed batches cleanly.",
            ProblemArchetype::Idempotency,
            50,
        ),
        (
            "sharded-lru-ttl-cache",
            "Storage Engines",
            "Sharded LRU + Lazy/Active TTL Cache",
            "Fix O(1) eviction pointer bugs, expired entry accounting, and per-shard contention.",
            ProblemArchetype::PerformanceRegression,
            45,
        ),
        (
            "timeseries-ring-downsampler",
            "Storage Engines",
            "Time-Series Ring Buffer & Rollup Engine",
            "Handle out-of-order late samples, retention windows, and bounded memory rollover.",
            ProblemArchetype::PerformanceRegression,
            45,
        ),
        (
            "inverted-index-boolean-query",
            "Storage Engines",
            "Inverted Index Posting List Intersector",
            "Optimize multi-term AND/OR/NOT phrase queries with skip pointers and incremental updates.",
            ProblemArchetype::PerformanceRegression,
            50,
        ),
        // 4. Networking, APIs & Rate Limiting
        (
            "multi-tenant-rate-limiter",
            "APIs & Rate Limiting",
            "Multi-Tenant Rate Limiter Contract Extension",
            "Extend a legacy token-bucket limiter with tiered quotas, burst caps, and custom clocks cleanly.",
            ProblemArchetype::ContractExtension,
            45,
        ),
        (
            "sliding-window-quota-aggregator",
            "APIs & Rate Limiting",
            "Sliding Window Log & Counter Hybrid Limiter",
            "Eliminate boundary burst spikes across window edges under concurrent request load.",
            ProblemArchetype::Concurrency,
            45,
        ),
        (
            "chunked-framing-stream-parser",
            "APIs & Rate Limiting",
            "Incremental Wire Framing & Partial Read Parser",
            "Handle arbitrary TCP packet fragmentation, oversized frame guards, and pipelined messages.",
            ProblemArchetype::ContractExtension,
            45,
        ),
        (
            "pubsub-fanout-slow-consumer",
            "APIs & Rate Limiting",
            "Pub/Sub Fanout & Slow-Consumer Isolation",
            "Prevent a stalled subscriber from blocking fast consumers on shared topic broadcasts.",
            ProblemArchetype::Concurrency,
            45,
        ),
        // 5. Performance & Memory Engineering
        (
            "streaming-log-aggregator-memory-cap",
            "Performance & Memory",
            "Streaming Log Aggregator Under Memory Cap",
            "Eliminate O(N) materialization and excessive allocations when computing p99 window metrics.",
            ProblemArchetype::PerformanceRegression,
            45,
        ),
        (
            "batch-write-coalescer-latency-sla",
            "Performance & Memory",
            "Batch Write Coalescer & Tail-Latency SLA",
            "Group concurrent small writes by size/timer thresholds while waking each caller with its result.",
            ProblemArchetype::PerformanceRegression,
            50,
        ),
        (
            "zero-copy-csv-record-scanner",
            "Performance & Memory",
            "Zero-Copy Delimited Record & Escaping Scanner",
            "Replace regex/split allocations with a streaming state machine supporting quoted multiline fields.",
            ProblemArchetype::PerformanceRegression,
            45,
        ),
        (
            "lock-free-metrics-histogram",
            "Performance & Memory",
            "Low-Contention Sharded Latency Histogram",
            "Remove coarse mutex bottlenecks in hot-path metric recording while keeping snapshot accuracy.",
            ProblemArchetype::PerformanceRegression,
            45,
        ),
        // 6. Legacy Codebase & Contract Extension
        (
            "backward-compatible-billing-tiers",
            "Contract Extension",
            "Backward-Compatible Billing & Proration Engine",
            "Add seat/usage tiers and mid-cycle proration without breaking existing invoice callers.",
            ProblemArchetype::ContractExtension,
            45,
        ),
        (
            "event-schema-version-upcaster",
            "Contract Extension",
            "Versioned Event Upcaster & Legacy Replay",
            "Migrate v1/v2 domain events into v3 handlers while preserving deterministic serialization.",
            ProblemArchetype::ContractExtension,
            45,
        ),
        (
            "feature-flag-rule-evaluator",
            "Contract Extension",
            "Hierarchical Feature Flag & Rollout Evaluator",
            "Extend deterministic percentage rollouts with tenant overrides and prerequisite rules.",
            ProblemArchetype::ContractExtension,
            40,
        ),
        (
            "double-entry-ledger-currency-rounding",
            "Contract Extension",
            "Double-Entry Ledger & Multi-Currency Settlement",
            "Enforce zero-sum invariants, fractional remainder allocation, and atomic reversal entries.",
            ProblemArchetype::Idempotency,
            50,
        ),
        // 7. Security, Auth & Cryptography
        (
            "oauth-pkce-state-replay-guard",
            "Security & Auth",
            "PKCE OAuth Flow & Single-Use Token Rotation",
            "Fix refresh-token reuse detection, family revocation, and PKCE S256 verification flaws.",
            ProblemArchetype::Idempotency,
            45,
        ),
        (
            "hmac-webhook-key-rotation",
            "Security & Auth",
            "HMAC Signature Verifier with Dual-Key Rotation",
            "Implement constant-time signature checks, timestamp skew tolerance, and graceful key rollover.",
            ProblemArchetype::ContractExtension,
            40,
        ),
        (
            "rbac-tenant-isolation-policy",
            "Security & Auth",
            "Tenant-Scoped RBAC & Policy Inheritance Engine",
            "Close privilege-escalation edge cases across wildcard scopes and deny-overrides-allow rules.",
            ProblemArchetype::ContractExtension,
            45,
        ),
        // 8. Scheduling, Pipelines & Workflows
        (
            "dag-task-scheduler-cycle-retry",
            "Scheduling & Pipelines",
            "DAG Task Runner with Cycle Detection & Retries",
            "Schedule parallel independent tasks, enforce max concurrency, and propagate upstream failures.",
            ProblemArchetype::Concurrency,
            50,
        ),
        (
            "cron-jitter-misfire-scheduler",
            "Scheduling & Pipelines",
            "Cron Trigger Engine & Misfire Catch-Up Policy",
            "Support skip/coalesce/fire-all misfire policies and DST-safe next-run calculation.",
            ProblemArchetype::ContractExtension,
            45,
        ),
        (
            "dlq-poison-pill-isolator",
            "Scheduling & Pipelines",
            "Worker Consumer & Dead-Letter Quarantine",
            "Isolate poison-pill messages after max attempts without halting healthy partition throughput.",
            ProblemArchetype::Idempotency,
            45,
        ),
        (
            "checkpointed-etl-pipeline-resume",
            "Scheduling & Pipelines",
            "Checkpointed Streaming ETL & Crash Resume",
            "Persist monotonic offsets atomically with sink batches so restarts never drop or duplicate rows.",
            ProblemArchetype::Idempotency,
            50,
        ),
    ];

    raw.iter()
        .map(
            |(slug, category, title, summary, archetype, mins)| TopicDefinition {
                slug: (*slug).to_string(),
                category: (*category).to_string(),
                title: (*title).to_string(),
                summary: (*summary).to_string(),
                archetype: *archetype,
                default_time_limit_minutes: *mins,
                custom_spec: None,
            },
        )
        .collect()
}
