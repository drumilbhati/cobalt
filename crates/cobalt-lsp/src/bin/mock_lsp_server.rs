//! Minimal deterministic JSON-RPC LSP server binary used by integration tests.

use cobalt_lsp::client::{read_lsp_frame, write_lsp_frame};
use serde_json::{json, Value};
use tokio::io::BufReader;

#[tokio::main]
async fn main() {
    let mut reader = BufReader::new(tokio::io::stdin());
    let mut writer = tokio::io::stdout();

    while let Ok(Some(msg)) = read_lsp_frame(&mut reader).await {
        let id = msg.get("id").cloned();
        let method = msg
            .get("method")
            .and_then(|m| m.as_str())
            .unwrap_or_default();

        match method {
            "initialize" => {
                if let Some(id) = id {
                    let resp = json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "capabilities": {
                                "textDocumentSync": 1,
                                "completionProvider": { "triggerCharacters": ["."] },
                                "hoverProvider": true,
                                "definitionProvider": true
                            },
                            "serverInfo": { "name": "mock-lsp-server", "version": "0.1.0" }
                        }
                    });
                    let _ = write_lsp_frame(&mut writer, &resp).await;
                }
            }
            "textDocument/didOpen" | "textDocument/didChange" => {
                let uri = msg
                    .pointer("/params/textDocument/uri")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                let text = msg
                    .pointer("/params/textDocument/text")
                    .or_else(|| msg.pointer("/params/contentChanges/0/text"))
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();

                let diagnostics = if text.contains("TODO_ERROR") {
                    vec![json!({
                        "range": {
                            "start": { "line": 0, "character": 0 },
                            "end": { "line": 0, "character": 10 }
                        },
                        "severity": 1,
                        "source": "mock-lsp",
                        "message": "mock diagnostic triggered"
                    })]
                } else {
                    Vec::<Value>::new()
                };

                let notif = json!({
                    "jsonrpc": "2.0",
                    "method": "textDocument/publishDiagnostics",
                    "params": {
                        "uri": uri,
                        "diagnostics": diagnostics
                    }
                });
                let _ = write_lsp_frame(&mut writer, &notif).await;
            }
            "textDocument/completion" => {
                if let Some(id) = id {
                    let resp = json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": [
                            { "label": "transfer", "kind": 2, "detail": "fn transfer(from, to, amount)" },
                            { "label": "balance", "kind": 2, "detail": "fn balance(id) -> i64" }
                        ]
                    });
                    let _ = write_lsp_frame(&mut writer, &resp).await;
                }
            }
            "textDocument/hover" => {
                if let Some(id) = id {
                    let resp = json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "contents": {
                                "kind": "markdown",
                                "value": "```rust\npub struct Ledger\n```\nMock LSP hover documentation."
                            }
                        }
                    });
                    let _ = write_lsp_frame(&mut writer, &resp).await;
                }
            }
            "textDocument/definition" => {
                if let Some(id) = id {
                    let uri = msg
                        .pointer("/params/textDocument/uri")
                        .and_then(|v| v.as_str())
                        .unwrap_or("file:///tmp/lib.rs");
                    let resp = json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "uri": uri,
                            "range": {
                                "start": { "line": 0, "character": 4 },
                                "end": { "line": 0, "character": 10 }
                            }
                        }
                    });
                    let _ = write_lsp_frame(&mut writer, &resp).await;
                }
            }
            "shutdown" => {
                if let Some(id) = id {
                    let _ = write_lsp_frame(
                        &mut writer,
                        &json!({ "jsonrpc": "2.0", "id": id, "result": null }),
                    )
                    .await;
                }
            }
            "exit" => break,
            _ => {
                if let Some(id) = id {
                    let _ = write_lsp_frame(
                        &mut writer,
                        &json!({ "jsonrpc": "2.0", "id": id, "result": null }),
                    )
                    .await;
                }
            }
        }
    }
}
