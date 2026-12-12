//! Shared protocol DTOs between the Cobalt desktop client and the
//! Phase 2 Axum Control Plane API.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Problem archetypes supported by Cobalt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProblemArchetype {
    Concurrency,
    Idempotency,
    PerformanceRegression,
    ContractExtension,
}

/// Session execution mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionMode {
    B2cPractice,
    B2bAssessment,
}

/// Lifecycle state of an assessment session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    Created,
    Active,
    Submitted,
    Grading,
    DefensePending,
    Completed,
}

/// Metadata parsed from `cobalt.problem.toml` inside a problem bundle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProblemManifest {
    pub id: String,
    pub version: String,
    pub title: String,
    pub archetype: ProblemArchetype,
    pub language: String,
    pub time_limit_minutes: u32,
    pub public_test_command: Vec<String>,
}

/// Classification assigned by the Provenance & Diff-Lineage Engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EditAttribution {
    AgentGenerated,
    ManualCandidate,
    UnattributedBulkInsert,
}

/// Single event in the candidate's session provenance timeline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ProvenanceEvent {
    SessionStarted {
        timestamp: DateTime<Utc>,
        problem_id: String,
        base_commit: String,
    },
    AgentPromptSent {
        timestamp: DateTime<Utc>,
        turn_id: String,
        char_count: usize,
    },
    AgentToolInvoked {
        timestamp: DateTime<Utc>,
        tool_id: String,
        tool_name: String,
    },
    FileEditRecorded {
        timestamp: DateTime<Utc>,
        path: String,
        lines_added: usize,
        lines_removed: usize,
        attribution: EditAttribution,
        snapshot_ref: Option<String>,
    },
    LocalTestsExecuted {
        timestamp: DateTime<Utc>,
        passed: bool,
        duration_ms: u64,
    },
    Submitted {
        timestamp: DateTime<Utc>,
        patch_sha256: String,
    },
}

/// Signed provenance log uploaded alongside the candidate's unified `.patch`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SignedProvenanceLog {
    pub session_id: Uuid,
    pub events: Vec<ProvenanceEvent>,
    /// Hex-encoded HMAC-SHA256 over the canonical JSON serialization of `events`.
    pub signature_hex: String,
}

/// Final submission payload sent from desktop client to Control Plane.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubmissionPayload {
    pub session_id: Uuid,
    pub base_commit: String,
    pub unified_patch: String,
    pub provenance: SignedProvenanceLog,
}

/// A single diff-anchored comprehension question from the Code Defense Engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DefenseQuestion {
    pub id: String,
    pub file_path: String,
    pub symbol_or_hunk: String,
    pub prompt: String,
}

/// Three-layer final score breakdown (50% / 25% / 25%).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScoreBreakdown {
    pub correctness_and_perf: f32,
    pub process_and_provenance: f32,
    pub code_defense: f32,
    pub total: f32,
}

impl ScoreBreakdown {
    pub fn compute(correctness: f32, process: f32, defense: f32) -> Self {
        let total = (correctness * 0.50) + (process * 0.25) + (defense * 0.25);
        Self {
            correctness_and_perf: correctness,
            process_and_provenance: process,
            code_defense: defense,
            total,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn score_breakdown_weights_match_rubric() {
        let score = ScoreBreakdown::compute(100.0, 80.0, 60.0);
        assert!((score.total - 85.0).abs() < 1e-5);
    }
}
