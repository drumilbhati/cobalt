//! Cobalt Desktop Client entry point.
//!
//! Loads a local problem workspace (defaults to `problems/sample-concurrency-bug`),
//! initializes the Provenance Engine, and launches the native GPUI shell via
//! `cobalt-ui`.

use std::path::PathBuf;

use anyhow::Result;
use cobalt_provenance::ProvenanceEngine;
use cobalt_ui::WorkspaceViewModel;
use cobalt_workspace::ProblemWorkspace;
use uuid::Uuid;

fn main() -> Result<()> {
    tracing_subscriber::fmt::init();

    let problem_dir = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("problems/sample-concurrency-bug"));

    let workspace = ProblemWorkspace::open(&problem_dir)?;
    let session_id = Uuid::new_v4();
    let provenance = ProvenanceEngine::new(
        session_id,
        workspace.manifest().id.clone(),
        workspace.base_commit().to_string(),
    );

    let files: Vec<String> = workspace
        .list_files()?
        .into_iter()
        .map(|p| p.display().to_string())
        .collect();

    let active_file = files
        .iter()
        .find(|f| f.ends_with(".rs"))
        .cloned()
        .unwrap_or_else(|| "PROBLEM.md".to_string());

    let active_file_content = workspace
        .read_file(&active_file)
        .unwrap_or_else(|_| String::new());

    let unified_diff = workspace.generate_unified_patch().unwrap_or_default();

    let view_model = WorkspaceViewModel {
        problem_title: workspace.manifest().title.clone(),
        time_remaining_label: format!("{}:00", workspace.manifest().time_limit_minutes),
        brief_markdown: workspace.brief_markdown().to_string(),
        files,
        active_file,
        active_file_content,
        unified_diff,
        agent_transcript: vec![
            "[ACP] Ready to connect to local agent (agy-acp / mock-acp-agent).".to_string(),
        ],
        provenance_summary: format!(
            "Provenance active • {} events • base {}",
            provenance.events().len(),
            &workspace.base_commit()[..workspace.base_commit().len().min(8)]
        ),
    };

    cobalt_ui::run_desktop_app(view_model);
    Ok(())
}
