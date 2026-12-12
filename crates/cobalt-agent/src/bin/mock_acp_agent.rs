//! Deterministic mock ACP JSON-RPC agent binary used for headless CI tests
//! and local desktop UI development without external LLM subscriptions.

use std::io::{self, BufRead, Write};

use serde_json::{json, Value};

fn emit(value: Value) {
    let mut out = io::stdout().lock();
    let _ = writeln!(out, "{value}");
    let _ = out.flush();
}

fn main() {
    let stdin = io::stdin();
    for line in stdin.lock().lines().map_while(Result::ok) {
        if line.trim().is_empty() {
            continue;
        }
        let Ok(req) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let method = req.get("method").and_then(Value::as_str).unwrap_or("");
        let id = req.get("id").cloned().unwrap_or(Value::Null);

        match method {
            "initialize" => {
                emit(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "agent": "mock-acp-agent", "protocolVersion": "0.1" }
                }));
            }
            "session/prompt" => {
                let turn_id = req
                    .pointer("/params/turnId")
                    .and_then(Value::as_str)
                    .unwrap_or("turn-0");

                emit(json!({
                    "jsonrpc": "2.0",
                    "method": "session/chatDelta",
                    "params": {
                        "turnId": turn_id,
                        "text": "Inspecting src/ledger.rs for lock-ordering invariants..."
                    }
                }));
                emit(json!({
                    "jsonrpc": "2.0",
                    "method": "session/fileRead",
                    "params": { "path": "src/ledger.rs" }
                }));
                emit(json!({
                    "jsonrpc": "2.0",
                    "method": "session/toolCallStarted",
                    "params": {
                        "id": "tool-1",
                        "name": "apply_patch",
                        "input": { "path": "src/ledger.rs" }
                    }
                }));
                emit(json!({
                    "jsonrpc": "2.0",
                    "method": "session/diffProposal",
                    "params": {
                        "path": "src/ledger.rs",
                        "unifiedDiff": "@@ -22,2 +22,3 @@\n- let mut src = from_lock.lock().unwrap();\n- let mut dst = to_lock.lock().unwrap();\n+ // Acquire locks in canonical ascending account ID order\n"
                    }
                }));
                emit(json!({
                    "jsonrpc": "2.0",
                    "method": "session/toolCallFinished",
                    "params": {
                        "id": "tool-1",
                        "output": { "status": "proposed" }
                    }
                }));
                emit(json!({
                    "jsonrpc": "2.0",
                    "method": "session/turnCompleted",
                    "params": { "turnId": turn_id }
                }));
            }
            _ => {}
        }
    }
}
