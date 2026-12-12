use futures_util::{SinkExt, StreamExt};
use onlydoms::mcp_protocol::{handle_mcp_request, McpRequest};
use onlydoms::tools::session::list_browser_sessions;
use onlydoms::websocket_hub::{handle_ws_connection, send_hub_command, HubState, SharedHub};
use serde_json::json;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::TcpListener;
use tokio::sync::Mutex;
use tokio_tungstenite::tungstenite::Message;

async fn spawn_test_hub(
    state: SharedHub,
    ping_interval: Duration,
    liveness_timeout: Duration,
) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let st = state.clone();
            tokio::spawn(async move {
                if let Ok(ws_stream) = tokio_tungstenite::accept_async(stream).await {
                    handle_ws_connection(ws_stream, port, st, ping_interval, liveness_timeout)
                        .await;
                }
            });
        }
    });
    port
}

#[tokio::test]
async fn test_wedged_extension_heartbeat_timeout_clears_session_and_recovers() {
    let state: SharedHub = Arc::new(Mutex::new(HubState::new()));
    let port = spawn_test_hub(
        state.clone(),
        Duration::from_millis(50),
        Duration::from_millis(150),
    )
    .await;

    // 1. Connect a "wedged" extension that never answers PING or commands
    let url = format!("ws://127.0.0.1:{}/mcp-relay", port);
    let (ws_wedged, _) = tokio_tungstenite::connect_async(&url).await.unwrap();

    // Wait until hub registers the connection
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert!(state.lock().await.tx.is_some());

    // 2. Dispatch an in-flight command while the extension is silent/wedged
    let start = Instant::now();
    let res = send_hub_command(
        state.clone(),
        Some(1612897552),
        "CDP_CMD",
        "Runtime.evaluate",
        json!({ "expression": "1+1" }),
    )
    .await;

    // Should fail fast when heartbeat watchdog closes the wedged socket (~150-250ms, well under 20s)
    assert!(res.is_err(), "Expected error from wedged extension");
    let err_msg = res.unwrap_err();
    assert!(
        err_msg.contains("Connection lost") || err_msg.contains("timed out"),
        "Unexpected error: {}",
        err_msg
    );
    assert!(
        start.elapsed() < Duration::from_secs(2),
        "Expected fast fail (< 2s), took {:?}",
        start.elapsed()
    );

    // Hold the old socket handle until after check so it truly tests half-open silence
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        state.lock().await.tx.is_none(),
        "Hub tx must be cleared after heartbeat timeout"
    );
    drop(ws_wedged);

    // 3. Subsequent list_browser_sessions must fail fast (< 5s) with "No active browser session detected"
    let list_start = Instant::now();
    let list_res = list_browser_sessions(state.clone(), "agent_test", json!({})).await;
    assert!(list_res.is_err());
    assert!(
        list_res
            .unwrap_err()
            .contains("No active browser session detected"),
        "Expected 'No active browser session detected'"
    );
    assert!(
        list_start.elapsed() < Duration::from_secs(5),
        "list_browser_sessions took too long: {:?}",
        list_start.elapsed()
    );

    // 4. Reconnect a healthy extension and verify recovery
    let (ws_healthy, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
    let (mut write, mut read) = ws_healthy.split();
    tokio::spawn(async move {
        while let Some(Ok(Message::Text(txt))) = read.next().await {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&txt) {
                let id = val.get("id").and_then(|v| v.as_str()).unwrap_or("");
                let msg_type = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
                if msg_type == "PING" {
                    let _ = write
                        .send(Message::Text(
                            json!({ "id": id, "result": "pong" }).to_string(),
                        ))
                        .await;
                } else if msg_type == "LIST_TABS" {
                    let _ = write
                        .send(Message::Text(
                            json!({
                                "id": id,
                                "result": {
                                    "tabs": [
                                        { "id": 1612897552, "title": "Orders", "url": "https://www.nykaafashion.com/my/orders", "active": true }
                                    ]
                                }
                            })
                            .to_string(),
                        ))
                        .await;
                }
            }
        }
    });

    let recovered = list_browser_sessions(state.clone(), "agent_test", json!({})).await;
    assert!(
        recovered.is_ok(),
        "Expected recovery after extension reconnect: {:?}",
        recovered
    );
    let tabs = recovered.unwrap()["tabs"].as_array().unwrap().clone();
    assert_eq!(tabs.len(), 1);
    assert_eq!(tabs[0]["id"], 1612897552);
}

#[tokio::test]
async fn test_parallel_evaluate_on_two_tabs_and_list_sessions_do_not_deadlock() {
    let state: SharedHub = Arc::new(Mutex::new(HubState::new()));
    let port = spawn_test_hub(
        state.clone(),
        Duration::from_secs(5),
        Duration::from_secs(12),
    )
    .await;

    let url = format!("ws://127.0.0.1:{}/mcp-relay", port);
    let (ws, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
    let (write, mut read) = ws.split();
    let write = Arc::new(Mutex::new(write));

    tokio::spawn(async move {
        while let Some(Ok(Message::Text(txt))) = read.next().await {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&txt) {
                let w = write.clone();
                tokio::spawn(async move {
                    let id = val.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let msg_type = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
                    let tab_id = val.get("tabId").and_then(|v| v.as_u64()).unwrap_or(0);
                    let resp = match msg_type {
                        "PING" => json!({ "id": id, "result": "pong" }),
                        "LIST_TABS" => json!({
                            "id": id,
                            "result": {
                                "tabs": [
                                    { "id": 1612897552, "title": "Nykaa Fashion", "url": "https://www.nykaafashion.com/my/orders", "active": true },
                                    { "id": 1612897559, "title": "Nykaa Man", "url": "https://www.nykaaman.com/my/orders", "active": false }
                                ]
                            }
                        }),
                        "CDP_CMD" => {
                            // Simulate slight async delay for SPA click/navigation
                            tokio::time::sleep(Duration::from_millis(40)).await;
                            json!({
                                "id": id,
                                "result": { "result": { "type": "object", "value": { "clicked": "BUTTON", "tabId": tab_id } } }
                            })
                        }
                        _ => json!({ "id": id, "result": { "success": true } }),
                    };
                    let _ = w.lock().await.send(Message::Text(resp.to_string())).await;
                });
            }
        }
    });

    tokio::time::sleep(Duration::from_millis(30)).await;

    let req1 = McpRequest {
        jsonrpc: "2.0".into(),
        id: Some(json!(1)),
        method: "tools/call".into(),
        params: Some(json!({
            "name": "evaluate_expression",
            "arguments": { "tab_id": 1612897552, "expression": "document.querySelector('button')?.click()" }
        })),
    };
    let req2 = McpRequest {
        jsonrpc: "2.0".into(),
        id: Some(json!(2)),
        method: "tools/call".into(),
        params: Some(json!({
            "name": "evaluate_expression",
            "arguments": { "tab_id": 1612897559, "expression": "document.querySelector('button')?.click()" }
        })),
    };
    let req3 = McpRequest {
        jsonrpc: "2.0".into(),
        id: Some(json!(3)),
        method: "tools/call".into(),
        params: Some(json!({
            "name": "list_browser_sessions",
            "arguments": {}
        })),
    };

    let (r1, r2, r3) = tokio::join!(
        handle_mcp_request("agent_parallel", req1, state.clone()),
        handle_mcp_request("agent_parallel", req2, state.clone()),
        handle_mcp_request("agent_parallel", req3, state.clone()),
    );

    assert!(r1.as_ref().and_then(|r| r.error.as_ref()).is_none(), "req1 failed: {:?}", r1);
    assert!(r2.as_ref().and_then(|r| r.error.as_ref()).is_none(), "req2 failed: {:?}", r2);
    assert!(r3.as_ref().and_then(|r| r.error.as_ref()).is_none(), "req3 failed: {:?}", r3);
}
