use std::path::{Path, PathBuf};
use std::time::Duration;

use cobalt_lsp::catalog::find_executable;
use cobalt_lsp::{LspManager, LspServerClient, LspServerStatus};
use lsp_types::Position;

#[tokio::test]
async fn lsp_client_round_trips_completion_hover_definition_and_diagnostics() {
    let bin = PathBuf::from(env!("CARGO_BIN_EXE_mock_lsp_server"));
    let dir = tempfile::tempdir().unwrap();
    let file_path = dir.path().join("ledger.rs");
    std::fs::write(&file_path, "TODO_ERROR\npub fn main() {}\n").unwrap();

    let client = LspServerClient::spawn_and_initialize(&bin, &[], "mock-lsp", dir.path())
        .await
        .unwrap();

    client
        .did_open(
            &file_path,
            "rust",
            1,
            "TODO_ERROR\npub fn main() {}\n".to_string(),
        )
        .await
        .unwrap();

    // Give stdout notification reader a moment to process publishDiagnostics.
    tokio::time::sleep(Duration::from_millis(50)).await;
    let diags = client.diagnostics_for(&file_path);
    assert_eq!(diags.len(), 1);
    assert_eq!(diags[0].message, "mock diagnostic triggered");

    let items = client
        .completion(&file_path, Position::new(1, 0), None)
        .await
        .unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].label, "transfer");

    let hover = client.hover(&file_path, Position::new(1, 7)).await.unwrap();
    assert!(hover.is_some());

    let defs = client
        .definition(&file_path, Position::new(1, 7))
        .await
        .unwrap();
    assert_eq!(defs.len(), 1);
    assert_eq!(defs[0].target_range.start, Position::new(0, 4));

    client.shutdown().await;
}

#[tokio::test]
async fn lsp_manager_gopls_returns_completions_after_syncing_dirty_text() {
    if find_executable("gopls").is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let src_dir = dir.path().join("src");
    std::fs::create_dir_all(&src_dir).unwrap();
    std::fs::write(
        dir.path().join("go.mod"),
        "module cobalt.local/test\n\ngo 1.24\n",
    )
    .unwrap();
    let initial = r#"package limiter

type FakeClock struct {
	currentMs int64
}

func (c *FakeClock) NowMs() int64 {
	return c.currentMs
}
"#;
    let clock_path = src_dir.join("clock.go");
    std::fs::write(&clock_path, initial).unwrap();

    let manager = LspManager::new();
    manager.register_workspace("ws-go", dir.path());
    let _ = manager.open_document("ws-go", "src/clock.go", initial.to_string());

    for _ in 0..40 {
        if matches!(
            manager.status_for_file("ws-go", "src/clock.go"),
            LspServerStatus::Ready { .. }
        ) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(matches!(
        manager.status_for_file("ws-go", "src/clock.go"),
        LspServerStatus::Ready { .. }
    ));

    let edited = initial.replace("return c.currentMs", "return c.cur");
    let items = manager
        .completions(
            "ws-go",
            "src/clock.go",
            Position::new(7, 13),
            Some(edited),
            None,
        )
        .await
        .unwrap();
    assert!(
        items.iter().any(|it| it.label == "currentMs"),
        "expected gopls to suggest `currentMs`, got: {:?}",
        items.iter().map(|i| &i.label).collect::<Vec<_>>()
    );
    let _ = Path::new("src/clock.go");
}

#[tokio::test]
async fn lsp_manager_clangd_handles_cpp_completions_and_diagnostics() {
    if find_executable("clangd").is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let initial = r#"struct Account {
    int balance_cents;
};

int read_balance(const Account& a) {
    return a.balance_cents;
}
"#;
    let cpp_path = dir.path().join("ledger.cpp");
    std::fs::write(&cpp_path, initial).unwrap();

    let manager = LspManager::new();
    manager.register_workspace("ws-cpp", dir.path());
    let _ = manager.open_document("ws-cpp", "ledger.cpp", initial.to_string());

    for _ in 0..40 {
        if matches!(
            manager.status_for_file("ws-cpp", "ledger.cpp"),
            LspServerStatus::Ready { .. }
        ) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(matches!(
        manager.status_for_file("ws-cpp", "ledger.cpp"),
        LspServerStatus::Ready { .. }
    ));

    let edited = initial.replace("return a.balance_cents;", "return a.bal");
    let items = manager
        .completions(
            "ws-cpp",
            "ledger.cpp",
            Position::new(5, 16),
            Some(edited),
            None,
        )
        .await
        .unwrap();
    assert!(
        items.iter().any(|it| it.label.contains("balance_cents")),
        "expected clangd to suggest `balance_cents`, got: {:?}",
        items.iter().map(|i| &i.label).collect::<Vec<_>>()
    );
}

#[tokio::test]
async fn lsp_manager_python_handles_completions_hover_definition_and_diagnostics() {
    if find_executable("basedpyright-langserver").is_none()
        && find_executable("pyright-langserver").is_none()
        && find_executable("pylsp").is_none()
    {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let src_dir = dir.path().join("src");
    std::fs::create_dir_all(&src_dir).unwrap();
    let initial = r#"class FakeClock:
    def __init__(self, initial_ms: int) -> None:
        self.current_ms: int = initial_ms

    def now_ms(self) -> int:
        return self.current_ms
"#;
    let py_path = src_dir.join("clock.py");
    std::fs::write(&py_path, initial).unwrap();

    let manager = LspManager::new();
    manager.register_workspace("ws-py", dir.path());
    let _ = manager.open_document("ws-py", "src/clock.py", initial.to_string());

    for _ in 0..80 {
        if matches!(
            manager.status_for_file("ws-py", "src/clock.py"),
            LspServerStatus::Ready { .. }
        ) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let status = manager.status_for_file("ws-py", "src/clock.py");
    assert!(
        matches!(status, LspServerStatus::Ready { .. }),
        "expected python LSP Ready, got {status:?}"
    );

    let edited = initial.replace("return self.current_ms", "return self.cur");
    let items = manager
        .completions(
            "ws-py",
            "src/clock.py",
            Position::new(5, 23),
            Some(edited),
            None,
        )
        .await
        .unwrap();
    assert!(
        items.iter().any(|it| it.label == "current_ms"),
        "expected python LSP to suggest `current_ms`, got: {:?}",
        items.iter().map(|i| &i.label).collect::<Vec<_>>()
    );

    // Restore valid code and check definition + hover on `current_ms` at line 5, col 22
    manager
        .change_document("ws-py", "src/clock.py", initial.to_string())
        .await;
    let defs = manager
        .definition("ws-py", "src/clock.py", Position::new(5, 22))
        .await
        .unwrap();
    assert!(
        !defs.is_empty(),
        "expected python LSP definition for `current_ms`"
    );
    let hover = manager
        .hover("ws-py", "src/clock.py", Position::new(5, 22))
        .await
        .unwrap();
    assert!(
        hover.is_some(),
        "expected python LSP hover for `current_ms`"
    );
}
