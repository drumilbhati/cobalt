//! Provenance & Diff-Lineage Engine.
//!
//! Correlates workspace file changes against active agent tool/diff streams to
//! classify edits into `AgentGenerated`, `ManualCandidate`, or
//! `UnattributedBulkInsert`, and signs the session timeline with HMAC-SHA256.

use std::collections::HashMap;
use std::time::Duration;

use anyhow::Result;
use chrono::{DateTime, Utc};
use cobalt_protocol::{EditAttribution, ProvenanceEvent, SignedProvenanceLog};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use uuid::Uuid;

type HmacSha256 = Hmac<Sha256>;

/// Heuristic thresholds for diff-lineage attribution.
#[derive(Debug, Clone)]
pub struct AttributionConfig {
    /// How long after an agent tool call/diff proposal a file change on that
    /// path is attributed to the agent.
    pub agent_attribution_window: Duration,
    /// Minimum net added lines in a single unattributed edit event to flag as
    /// `UnattributedBulkInsert`.
    pub bulk_insert_line_threshold: usize,
}

impl Default for AttributionConfig {
    fn default() -> Self {
        Self {
            agent_attribution_window: Duration::from_secs(5),
            bulk_insert_line_threshold: 25,
        }
    }
}

/// Records session provenance events and computes diff-lineage attributions.
pub struct ProvenanceEngine {
    session_id: Uuid,
    config: AttributionConfig,
    events: Vec<ProvenanceEvent>,
    /// Tracks the most recent timestamp an agent touched or proposed a diff for a path.
    recent_agent_paths: HashMap<String, DateTime<Utc>>,
    /// Tracks the most recent timestamp the embedded AI terminal emitted output.
    last_pty_activity: Option<DateTime<Utc>>,
}

impl ProvenanceEngine {
    pub fn new(session_id: Uuid, problem_id: String, base_commit: String) -> Self {
        let mut engine = Self {
            session_id,
            config: AttributionConfig::default(),
            events: Vec::new(),
            recent_agent_paths: HashMap::new(),
            last_pty_activity: None,
        };
        engine.events.push(ProvenanceEvent::SessionStarted {
            timestamp: Utc::now(),
            problem_id,
            base_commit,
        });
        engine
    }

    pub fn with_config(mut self, config: AttributionConfig) -> Self {
        self.config = config;
        self
    }

    pub fn record_agent_prompt(&mut self, turn_id: String, char_count: usize) {
        self.events.push(ProvenanceEvent::AgentPromptSent {
            timestamp: Utc::now(),
            turn_id,
            char_count,
        });
    }

    /// Marks an agent tool invocation and optionally registers the target path
    /// so immediate filesystem edits are attributed to the agent.
    pub fn record_agent_tool(
        &mut self,
        tool_id: String,
        tool_name: String,
        target_path: Option<String>,
    ) {
        let now = Utc::now();
        if let Some(path) = target_path {
            self.recent_agent_paths.insert(path, now);
        }
        self.events.push(ProvenanceEvent::AgentToolInvoked {
            timestamp: now,
            tool_id,
            tool_name,
        });
    }

    /// Classifies and records a workspace file edit event.
    pub fn record_file_edit(
        &mut self,
        path: String,
        lines_added: usize,
        lines_removed: usize,
        snapshot_ref: Option<String>,
    ) -> EditAttribution {
        let now = Utc::now();
        let attribution = self.classify_edit(&path, lines_added, now);

        self.events.push(ProvenanceEvent::FileEditRecorded {
            timestamp: now,
            path,
            lines_added,
            lines_removed,
            attribution,
            snapshot_ref,
        });
        attribution
    }

    pub fn record_local_test_run(&mut self, passed: bool, duration_ms: u64) {
        self.events.push(ProvenanceEvent::LocalTestsExecuted {
            timestamp: Utc::now(),
            passed,
            duration_ms,
        });
    }

    pub fn record_submission(&mut self, patch_sha256: String) {
        self.events.push(ProvenanceEvent::Submitted {
            timestamp: Utc::now(),
            patch_sha256,
        });
    }

    /// Marks recent output activity from the embedded PTY terminal so disk edits
    /// occurring within `agent_attribution_window` are attributed to the local CLI agent.
    pub fn record_pty_activity(&mut self) {
        self.last_pty_activity = Some(Utc::now());
    }

    /// Returns a compact human-readable provenance summary for the IDE status bar.
    pub fn summary(&self, base_commit: &str) -> String {
        let short_base = &base_commit[..base_commit.len().min(8)];
        let mut agent_edits = 0usize;
        let mut manual_edits = 0usize;
        let mut bulk_edits = 0usize;
        for ev in &self.events {
            if let ProvenanceEvent::FileEditRecorded { attribution, .. } = ev {
                match attribution {
                    EditAttribution::AgentGenerated => agent_edits += 1,
                    EditAttribution::ManualCandidate => manual_edits += 1,
                    EditAttribution::UnattributedBulkInsert => bulk_edits += 1,
                }
            }
        }
        let total = self.events.len();
        if agent_edits + manual_edits + bulk_edits == 0 {
            format!("Provenance active · {total} events · base {short_base}")
        } else {
            format!(
                "Provenance · {total} events ({agent_edits} agent, {manual_edits} manual{}) · base {short_base}",
                if bulk_edits > 0 {
                    format!(", {bulk_edits} bulk")
                } else {
                    String::new()
                }
            )
        }
    }

    pub fn events(&self) -> &[ProvenanceEvent] {
        &self.events
    }

    /// Produces a cryptographically signed provenance log using the session key.
    pub fn sign(&self, session_secret: &[u8]) -> Result<SignedProvenanceLog> {
        let signature_hex = compute_signature(&self.events, session_secret)?;
        Ok(SignedProvenanceLog {
            session_id: self.session_id,
            events: self.events.clone(),
            signature_hex,
        })
    }

    /// Verifies that a `SignedProvenanceLog` has not been tampered with.
    pub fn verify(log: &SignedProvenanceLog, session_secret: &[u8]) -> Result<bool> {
        let expected = compute_signature(&log.events, session_secret)?;
        Ok(expected == log.signature_hex)
    }

    fn classify_edit(&self, path: &str, lines_added: usize, now: DateTime<Utc>) -> EditAttribution {
        if let Some(agent_ts) = self.recent_agent_paths.get(path) {
            let elapsed = (now - *agent_ts).to_std().unwrap_or(Duration::MAX);
            if elapsed <= self.config.agent_attribution_window {
                return EditAttribution::AgentGenerated;
            }
        }
        if let Some(pty_ts) = self.last_pty_activity {
            let elapsed = (now - pty_ts).to_std().unwrap_or(Duration::MAX);
            if elapsed <= self.config.agent_attribution_window {
                return EditAttribution::AgentGenerated;
            }
        }
        if lines_added >= self.config.bulk_insert_line_threshold {
            EditAttribution::UnattributedBulkInsert
        } else {
            EditAttribution::ManualCandidate
        }
    }
}

fn compute_signature(events: &[ProvenanceEvent], secret: &[u8]) -> Result<String> {
    let payload = serde_json::to_vec(events)?;
    let mut mac = HmacSha256::new_from_slice(secret)?;
    mac.update(&payload);
    Ok(hex::encode(mac.finalize().into_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_agent_manual_and_bulk_edits_and_verifies_signature() {
        let session_id = Uuid::new_v4();
        let mut engine = ProvenanceEngine::new(
            session_id,
            "sample-concurrency-bug".into(),
            "deadbeef".into(),
        );

        // 1. Agent-attributed edit
        engine.record_agent_tool(
            "tool-1".into(),
            "apply_patch".into(),
            Some("src/ledger.rs".into()),
        );
        let attr_agent =
            engine.record_file_edit("src/ledger.rs".into(), 12, 4, Some("tree1".into()));
        assert_eq!(attr_agent, EditAttribution::AgentGenerated);

        // 2. Small incremental manual edit on another file
        let attr_manual = engine.record_file_edit("src/lib.rs".into(), 3, 1, Some("tree2".into()));
        assert_eq!(attr_manual, EditAttribution::ManualCandidate);

        // 3. Large unattributed bulk insert
        let attr_bulk =
            engine.record_file_edit("src/solver.rs".into(), 60, 0, Some("tree3".into()));
        assert_eq!(attr_bulk, EditAttribution::UnattributedBulkInsert);

        // 4. Sign & verify integrity
        let secret = b"session-ephemeral-signing-key";
        let mut signed = engine.sign(secret).unwrap();
        assert!(ProvenanceEngine::verify(&signed, secret).unwrap());

        // 5. Tampering invalidates signature
        signed.events.pop();
        assert!(!ProvenanceEngine::verify(&signed, secret).unwrap());
    }
}
