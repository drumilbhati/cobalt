//! Shared protocol DTOs between the Cobalt desktop client and the
//! Phase 2 Axum Control Plane API.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub mod topics;
pub use topics::{
    default_topics, CustomProblemSpec, TopicDefinition, CUSTOM_DOMAINS, CUSTOM_FAILURE_MODES,
    CUSTOM_FOCUS_AREAS, CUSTOM_REPO_SHAPES, CUSTOM_TIME_LIMITS, SUPPORTED_DIFFICULTIES,
    SUPPORTED_LANGUAGES,
};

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

/// Supported OAuth 2.0 identity providers for B2C sign-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OAuthProvider {
    GitHub,
    Google,
}

impl OAuthProvider {
    pub fn display_name(&self) -> &'static str {
        match self {
            Self::GitHub => "GitHub",
            Self::Google => "Google",
        }
    }
}

/// Authenticated candidate or reviewer identity returned by the Control Plane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthenticatedUser {
    pub id: Uuid,
    pub email: String,
    pub display_name: String,
    pub provider: Option<OAuthProvider>,
}

/// Platform authentication session stored locally in the desktop token store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthSession {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_at: DateTime<Utc>,
    pub user: AuthenticatedUser,
    pub mode: SessionMode,
    pub invite_id: Option<String>,
}

impl AuthSession {
    pub fn is_expired(&self) -> bool {
        Utc::now() >= self.expires_at
    }
}

/// Request sent by the desktop client to exchange an OAuth PKCE authorization code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthExchangeRequest {
    pub provider: OAuthProvider,
    pub code: String,
    pub pkce_verifier: String,
    pub redirect_uri: String,
}

/// Request sent by a B2B candidate redeeming a single-use employer invite code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct B2bInviteRedeemRequest {
    pub invite_code: String,
    pub candidate_name: Option<String>,
    pub candidate_email: Option<String>,
}

/// Control Plane authentication response wrapper.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthResponse {
    pub session: AuthSession,
}

/// Public OAuth client IDs advertised by the Control Plane for desktop PKCE sign-in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthProvidersConfig {
    pub github_client_id: Option<String>,
    pub google_client_id: Option<String>,
}

/// Request sent to rotate an access + refresh token pair.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefreshTokenRequest {
    pub refresh_token: String,
}

/// Request sent on sign-out to revoke an active refresh token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogoutRequest {
    pub refresh_token: String,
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

/// A language implementation available for a given problem.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProblemLanguageOption {
    pub language: String,
    pub latest_version: String,
    pub time_limit_minutes: u32,
    pub runtime_image: String,
}

/// Public catalog listing entry returned by `GET /v1/problems`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProblemSummary {
    pub id: Uuid,
    pub slug: String,
    pub title: String,
    pub archetype: ProblemArchetype,
    pub primary_language: String,
    pub available_languages: Vec<ProblemLanguageOption>,
    pub difficulty: String,
    pub latest_version: String,
    pub time_limit_minutes: u32,
    pub runtime_image: String,
}

/// Request sent to `POST /v1/sessions` to start a problem session in a specific language.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateSessionRequest {
    pub problem_id: Uuid,
    pub language: String,
}

/// Active assessment session returned by `POST /v1/sessions`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssessmentSession {
    pub id: Uuid,
    pub problem_id: Uuid,
    pub problem_version_id: Uuid,
    pub problem_slug: String,
    pub problem_title: String,
    pub language: String,
    pub state: SessionState,
    pub mode: SessionMode,
    pub time_limit_minutes: u32,
    pub expires_at: DateTime<Utc>,
    pub provenance_hmac_key_hex: String,
}

/// Pre-signed MinIO bundle download descriptor returned by `GET /v1/sessions/{id}/bundle`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionBundleResponse {
    pub session_id: Uuid,
    pub download_url: String,
    pub sha256_hex: String,
    pub base_commit_sha: String,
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

/// Which archive artifact is being uploaded or retrieved from MinIO.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArchiveBundleKind {
    Starter,
    Solution,
}

/// Request sent to `POST /v1/archive/starter` once a local AI CLI finishes scaffolding a topic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveStarterArchiveRequest {
    pub workspace_id: Uuid,
    pub topic_slug: String,
    pub topic_category: String,
    pub title: String,
    pub language: String,
    pub difficulty: String,
    pub generator_cli: String,
    pub base_commit_sha: String,
    pub starter_bundle_base64: String,
}

/// Request sent to `POST /v1/archive/{id}/solution` when the candidate saves/submits their solution.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SaveSolutionArchiveRequest {
    pub unified_patch: String,
    pub patch_sha256: String,
    pub solution_bundle_base64: String,
    pub provenance: SignedProvenanceLog,
    pub tests_passed: Option<bool>,
}

/// Summary row returned by `GET /v1/archive` for user-generated & solved workspaces.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedWorkspaceSummary {
    pub id: Uuid,
    pub topic_slug: String,
    pub topic_category: String,
    pub title: String,
    pub language: String,
    pub difficulty: String,
    pub generator_cli: String,
    pub base_commit_sha: String,
    pub status: String,
    pub tests_passed: Option<bool>,
    pub unified_patch: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Pre-signed MinIO download response returned by `GET /v1/archive/{id}/bundle`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchiveBundleResponse {
    pub workspace_id: Uuid,
    pub kind: ArchiveBundleKind,
    pub download_url: String,
    pub sha256_hex: String,
    pub base_commit_sha: String,
    pub unified_patch: Option<String>,
}

/// Configuration for optional proctoring during an active workspace session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProctorConfig {
    pub enabled: bool,
    pub poll_interval_secs: u64,
    pub snapshot_interval_secs: u64,
    pub max_allowed_displays: u32,
    pub flag_disallowed_processes: bool,
    pub capture_screenshots: bool,
    #[serde(default)]
    pub capture_camera: bool,
}

impl Default for ProctorConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            poll_interval_secs: 5,
            snapshot_interval_secs: 30,
            max_allowed_displays: 1,
            flag_disallowed_processes: true,
            capture_screenshots: true,
            capture_camera: false,
        }
    }
}

/// Explicit candidate consent captured before starting a proctored session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProctorConsentRecord {
    pub consented: bool,
    pub consented_at: DateTime<Utc>,
    pub mode: SessionMode,
    pub capture_screenshots: bool,
    pub screen_recording_granted: bool,
    #[serde(default)]
    pub capture_camera: bool,
    #[serde(default)]
    pub camera_permission_granted: bool,
}

/// OS-level proctoring metadata snapshot captured at a polling tick.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProctorSample {
    pub captured_at: DateTime<Utc>,
    pub active_app: String,
    pub active_window_title: String,
    pub display_count: u32,
    pub running_processes: Vec<String>,
    pub cobalt_in_focus: bool,
}

/// Classification of proctoring anomalies flagged during a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProctorAnomalyKind {
    MultiDisplay,
    ExternalWindowFocus,
    DisallowedProcess,
    CapturePermissionRevoked,
    NoFaceDetected,
    MultipleFaces,
    PhoneDetected,
    SustainedGazeAway,
    CameraPermissionRevoked,
}

/// Severity of a proctoring anomaly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProctorAnomalySeverity {
    Warning,
    Flag,
}

/// Flagged proctoring event stored in the signed session log and Control Plane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProctorAnomaly {
    pub id: Uuid,
    pub detected_at: DateTime<Utc>,
    pub kind: ProctorAnomalyKind,
    pub severity: ProctorAnomalySeverity,
    pub message: String,
    pub sample: ProctorSample,
}

/// Batch telemetry payload sent to `POST /v1/proctor/events`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProctorBatchRequest {
    pub workspace_id: Uuid,
    pub consent: Option<ProctorConsentRecord>,
    pub samples: Vec<ProctorSample>,
    pub anomalies: Vec<ProctorAnomaly>,
}

fn default_snapshot_source() -> String {
    "screen".to_string()
}

/// Low-FPS screen or camera snapshot upload payload sent to `POST /v1/proctor/snapshots`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProctorSnapshotUploadRequest {
    pub workspace_id: Uuid,
    pub captured_at: DateTime<Utc>,
    pub display_count: u32,
    pub active_app: String,
    pub active_window_title: String,
    pub mime_type: String,
    pub image_base64: String,
    pub sha256_hex: String,
    #[serde(default = "default_snapshot_source")]
    pub source: String,
}

/// Persisted snapshot entry returned by `GET /v1/proctor/{workspace_id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProctorSnapshotSummary {
    pub id: Uuid,
    pub captured_at: DateTime<Utc>,
    pub display_count: u32,
    pub active_app: String,
    pub active_window_title: String,
    pub sha256_hex: String,
    pub download_url: String,
    #[serde(default = "default_snapshot_source")]
    pub source: String,
}

/// Full proctoring timeline & presigned snapshots for a workspace session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProctorSessionReport {
    pub workspace_id: Uuid,
    pub samples_count: usize,
    pub anomalies: Vec<ProctorAnomaly>,
    pub snapshots: Vec<ProctorSnapshotSummary>,
}

/// Pre-flight OS screen-capture and camera permission status shown in the Consent modal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProctorPermissionStatus {
    pub screen_recording_granted: bool,
    #[serde(default)]
    pub camera_permission_granted: bool,
    pub can_prompt: bool,
    pub platform_note: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    #[test]
    fn score_breakdown_weights_match_rubric() {
        let score = ScoreBreakdown::compute(100.0, 80.0, 60.0);
        assert!((score.total - 85.0).abs() < 1e-5);
    }

    #[test]
    fn auth_session_serializes_and_checks_expiration() {
        let active = AuthSession {
            access_token: "tok_live".into(),
            refresh_token: Some("ref_live".into()),
            expires_at: Utc::now() + Duration::hours(1),
            user: AuthenticatedUser {
                id: Uuid::new_v4(),
                email: "dev@example.com".into(),
                display_name: "Dev Engineer".into(),
                provider: Some(OAuthProvider::GitHub),
            },
            mode: SessionMode::B2cPractice,
            invite_id: None,
        };
        assert!(!active.is_expired());

        let json = serde_json::to_string(&active).unwrap();
        let decoded: AuthSession = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, active);

        let expired = AuthSession {
            expires_at: Utc::now() - Duration::seconds(10),
            ..active
        };
        assert!(expired.is_expired());
    }
}
