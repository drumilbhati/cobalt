use std::path::{Path, PathBuf};

use cobalt_agent::acp::{AcpConfig, AcpTransport};
use cobalt_agent::{AgentEvent, AgentInput, AgentTransport};

#[tokio::test]
async fn acp_transport_round_trips_with_mock_agent() {
    let bin = PathBuf::from(env!("CARGO_BIN_EXE_mock-acp-agent"));
    let mut transport = AcpTransport::new(AcpConfig {
        program: bin,
        args: vec![],
    });

    transport.start(Path::new(".")).await.unwrap();
    transport
        .send_input(AgentInput::Prompt {
            turn_id: "turn-1".into(),
            text: "Fix the deadlock in src/ledger.rs".into(),
        })
        .await
        .unwrap();

    let mut events = Vec::new();
    while let Some(ev) = transport.next_event().await {
        let done = matches!(ev, AgentEvent::TurnCompleted { .. });
        events.push(ev);
        if done {
            break;
        }
    }

    assert!(events
        .iter()
        .any(|e| matches!(e, AgentEvent::FileRead { path } if path == Path::new("src/ledger.rs"))));
    assert!(events
        .iter()
        .any(|e| matches!(e, AgentEvent::ToolCallStarted { name, .. } if name == "apply_patch")));
    assert!(events
        .iter()
        .any(|e| matches!(e, AgentEvent::DiffProposal { .. })));
    assert!(events
        .iter()
        .any(|e| matches!(e, AgentEvent::TurnCompleted { turn_id } if turn_id == "turn-1")));

    transport.stop().await.unwrap();
}
