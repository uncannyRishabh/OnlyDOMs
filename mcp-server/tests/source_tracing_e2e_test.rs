//! End-to-End Integration Suite for Intelligent Tab Source Fetching,
//! CTA Stacktrace Attribution, V8 Differential Coverage, Obfuscation Piercing, and Pipeline Integration.

use onlydoms::mcp_protocol::{get_tools_list, handle_mcp_request, McpRequest};
use onlydoms::websocket_hub::HubState;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::sync::Mutex;

const MINIFIED_OBF_BUNDLE: &str = concat!(
    "function _0x1111(){return 0;}",
    "function _0x2222(){return 1;}",
    "function _0x4a2f(_0x1c){const _0x9='\\x2f\\x61\\x70\\x69\\x2f\\x6f\\x72\\x64\\x65\\x72';return fetch(_0x9,{method:'\\x50\\x4f\\x53\\x54',body:JSON.stringify({item:_0x1c})});}",
    "function _0x3333(){return 2;}"
);

const REACT_BUNDLE: &str = "function reactDispatch(e){return e;}function handleReactBuyClick(){return fetch('/api/react-buy');}";
const DOM_LISTENER_BUNDLE: &str = "document.getElementById('buy').addEventListener('click',function onDomClick(){console.log('dom_clicked');});";
const MODAL_CHUNK: &str = "export function openCheckoutModal(id){return {modal:true,id};}export function unusedModal(){return false;}";

struct MockScriptFixture {
    scripts_catalog: Vec<Value>,
    sources_by_id: HashMap<String, String>,
    get_source_calls: Arc<AtomicUsize>,
    trace_bundle: Value,
    baseline_cov: Vec<Value>,
}

async fn setup_source_mock_hub(
    fixture: MockScriptFixture,
) -> (Arc<Mutex<HubState>>, tokio::task::JoinHandle<()>) {
    let state = Arc::new(Mutex::new(HubState::new()));
    let (tx_hub, mut rx_hub) = tokio::sync::mpsc::channel::<Value>(256);
    let (tx_hud, mut rx_hud) = tokio::sync::mpsc::channel::<Value>(256);

    {
        let mut lock = state.lock().await;
        lock.tx = Some(tx_hub);
        lock.hud_tx = Some(tx_hud);
        lock.conn_token = 1;
    }

    tokio::spawn(async move {
        while rx_hud.recv().await.is_some() {}
    });

    let state_clone = state.clone();
    let handle = tokio::spawn(async move {
        while let Some(msg) = rx_hub.recv().await {
            let msg_type = msg.get("type").and_then(|v| v.as_str()).unwrap_or("");
            if msg_type == "HUD_STATE_UPDATE" {
                continue;
            }
            let id = msg.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");

            let response = match (msg_type, method) {
                ("LIST_TABS", _) => json!({
                    "id": id,
                    "result": {
                        "tabs": [{ "id": 101, "title": "Shop App", "url": "https://shop.example.com/product", "active": true }]
                    }
                }),
                ("ENABLE_SOURCE_TRACKING", _) => json!({
                    "id": id,
                    "result": {
                        "success": true,
                        "tabId": 101,
                        "pageOrigin": "https://shop.example.com",
                        "scripts": fixture.scripts_catalog,
                        "stylesheets": []
                    }
                }),
                ("TRACE_WINDOW_START", _) => json!({
                    "id": id,
                    "result": {
                        "success": true,
                        "tabId": 101,
                        "baselineCoverage": fixture.baseline_cov
                    }
                }),
                ("TRACE_WINDOW_STOP", _) => json!({
                    "id": id,
                    "result": fixture.trace_bundle
                }),
                ("CDP_CMD", "Debugger.getScriptSource") => {
                    fixture.get_source_calls.fetch_add(1, Ordering::SeqCst);
                    let sid = msg
                        .get("params")
                        .and_then(|p| p.get("scriptId"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let src = fixture
                        .sources_by_id
                        .get(sid)
                        .cloned()
                        .unwrap_or_default();
                    json!({
                        "id": id,
                        "result": { "scriptSource": src }
                    })
                }
                ("CDP_CMD", "DOMDebugger.getEventListeners") => {
                    json!({
                        "id": id,
                        "result": {
                            "listeners": [{
                                "type": "click",
                                "scriptId": "s_dom",
                                "lineNumber": 0,
                                "columnNumber": 53,
                                "handler": { "description": "function onDomClick(){console.log('dom_clicked');}" }
                            }]
                        }
                    })
                }
                ("CDP_CMD", "Runtime.evaluate") => {
                    let expr = msg
                        .get("params")
                        .and_then(|p| p.get("expression"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    if expr.contains("__onlydoms_internal_cta_probe__") {
                        json!({
                            "id": id,
                            "result": {
                                "result": {
                                    "type": "object",
                                    "objectId": "obj_cta_root"
                                }
                            }
                        })
                    } else if expr.contains("window.location.href") {
                        json!({
                            "id": id,
                            "result": { "result": { "type": "string", "value": "https://shop.example.com/product" } }
                        })
                    } else {
                        json!({
                            "id": id,
                            "result": { "result": { "type": "boolean", "value": true } }
                        })
                    }
                }
                ("CDP_CMD", "Runtime.getProperties") => {
                    let oid = msg
                        .get("params")
                        .and_then(|p| p.get("objectId"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    match oid {
                        "obj_cta_root" => json!({
                            "id": id,
                            "result": {
                                "result": [
                                    { "name": "found", "value": { "type": "boolean", "value": true } },
                                    { "name": "node", "value": { "type": "object", "objectId": "obj_cta_node" } },
                                    { "name": "meta", "value": { "type": "object", "objectId": "obj_cta_meta" } },
                                    { "name": "handlers", "value": { "type": "object", "objectId": "obj_cta_handlers" } }
                                ]
                            }
                        }),
                        "obj_cta_meta" => json!({
                            "id": id,
                            "result": {
                                "result": [
                                    { "name": "tagName", "value": { "value": "button" } },
                                    { "name": "id", "value": { "value": "checkout-cta" } },
                                    { "name": "x", "value": { "value": 420.0 } },
                                    { "name": "y", "value": { "value": 310.0 } },
                                    { "name": "width", "value": { "value": 160.0 } },
                                    { "name": "height", "value": { "value": 44.0 } }
                                ]
                            }
                        }),
                        "obj_cta_handlers" => json!({
                            "id": id,
                            "result": {
                                "result": [
                                    { "name": "0", "value": { "type": "object", "objectId": "obj_h0" } }
                                ]
                            }
                        }),
                        "obj_h0" => json!({
                            "id": id,
                            "result": {
                                "result": [
                                    { "name": "source", "value": { "value": "react_fiber" } },
                                    { "name": "eventType", "value": { "value": "onClick" } },
                                    { "name": "name", "value": { "value": "handleReactBuyClick" } },
                                    { "name": "fn", "value": { "type": "function", "objectId": "obj_fn0" } }
                                ]
                            }
                        }),
                        "obj_fn0" => json!({
                            "id": id,
                            "result": {
                                "result": [],
                                "internalProperties": [{
                                    "name": "[[FunctionLocation]]",
                                    "value": {
                                        "type": "object",
                                        "value": {
                                            "scriptId": "s_react",
                                            "lineNumber": 0,
                                            "columnNumber": 35
                                        }
                                    }
                                }]
                            }
                        }),
                        _ => json!({ "id": id, "result": { "result": [] } }),
                    }
                }
                ("CDP_CMD", "Runtime.releaseObjectGroup") | ("CDP_CMD", "Input.dispatchMouseEvent") => json!({
                    "id": id,
                    "result": {}
                }),
                _ => json!({ "id": id, "result": {} }),
            };

            let mut lock = state_clone.lock().await;
            if let Some(sender) = lock.pending.remove(&id) {
                let _ = sender.send(response);
            }
        }
    });

    (state, handle)
}

async fn call_mcp_tool(state: Arc<Mutex<HubState>>, name: &str, args: Value) -> Value {
    let req = McpRequest {
        jsonrpc: "2.0".to_string(),
        id: Some(json!("test_call")),
        method: "tools/call".to_string(),
        params: Some(json!({ "name": name, "arguments": args })),
    };
    let resp = handle_mcp_request("agent_test", req, state).await.unwrap();
    assert!(resp.error.is_none(), "Unexpected MCP error: {:?}", resp.error);
    let text = resp.result.unwrap()["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    serde_json::from_str(&text).unwrap()
}

#[test]
fn test_tools_list_exposes_source_tools_and_pipeline_actions() {
    let list = get_tools_list();
    let tools = list["tools"].as_array().unwrap();
    let names: Vec<&str> = tools
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert!(names.contains(&"get_tab_sources"));
    assert!(names.contains(&"trace_action_sources"));

    let pipeline = tools
        .iter()
        .find(|t| t["name"] == "execute_browser_pipeline")
        .unwrap();
    let action_enum = pipeline["inputSchema"]["properties"]["steps"]["items"]["properties"]["action"]["enum"]
        .as_array()
        .unwrap();
    let actions: Vec<&str> = action_enum.iter().filter_map(|v| v.as_str()).collect();
    assert!(actions.contains(&"get_sources"));
    assert!(actions.contains(&"trace_sources"));
}

#[tokio::test]
async fn test_get_tab_sources_filters_100_scripts_and_uses_sha256_cache() {
    let mut catalog = Vec::new();
    let mut sources = HashMap::new();

    for i in 0..85 {
        let sid = format!("vendor_{}", i);
        let url = if i % 2 == 0 {
            format!("https://www.googletagmanager.com/gtag/js?id=G-{}", i)
        } else {
            format!("https://shop.example.com/node_modules/pkg-{}/index.js", i)
        };
        catalog.push(json!({ "scriptId": sid, "url": url, "hash": format!("vh_{}", i) }));
        sources.insert(sid, format!("// vendor {}", i));
    }

    // Internal / isolated scripts that must always be excluded
    catalog.push(json!({
        "scriptId": "ext_1",
        "url": "chrome-extension://xyz/content_hud.js",
        "hash": "eh_1"
    }));
    catalog.push(json!({
        "scriptId": "iso_1",
        "url": "https://shop.example.com/helper.js",
        "hash": "ih_1",
        "executionContextAuxData": { "isDefault": false }
    }));
    catalog.push(json!({
        "scriptId": "internal_eval",
        "url": "__onlydoms_internal_click__.js",
        "hash": "in_1"
    }));

    // 12 first-party scripts
    for i in 0..11 {
        let sid = format!("app_{}", i);
        catalog.push(json!({
            "scriptId": sid,
            "url": format!("https://shop.example.com/assets/chunk-{}.js", i),
            "hash": format!("ah_{}", i)
        }));
        sources.insert(sid, format!("export function view{}(){{return {};}}", i, i));
    }
    catalog.push(json!({
        "scriptId": "s_checkout",
        "url": "https://shop.example.com/assets/checkout-handler.js",
        "hash": "sha_checkout_v1"
    }));
    sources.insert(
        "s_checkout".to_string(),
        "export function submitOrder(){return fetch('/api/v2/checkout',{method:'POST'});}<mcp-agent-hud id=\"__mcp_agent_hud_host__\">noise</mcp-agent-hud>".to_string(),
    );

    let get_calls = Arc::new(AtomicUsize::new(0));
    let (hub, handle) = setup_source_mock_hub(MockScriptFixture {
        scripts_catalog: catalog,
        sources_by_id: sources,
        get_source_calls: get_calls.clone(),
        trace_bundle: json!({}),
        baseline_cov: vec![],
    })
    .await;

    let res1 = call_mcp_tool(
        hub.clone(),
        "get_tab_sources",
        json!({
            "_intent": "Find checkout handler source among 100 loaded scripts",
            "tab_id": 101,
            "query": "/api/v2/checkout",
            "top_k": 5
        }),
    )
    .await;

    assert_eq!(res1["success"], true);
    assert_eq!(res1["total_scripts_seen"], 97);
    assert_eq!(res1["filtered_candidates_count"], 12);
    let scripts = res1["scripts"].as_array().unwrap();
    assert_eq!(scripts.len(), 1);
    assert_eq!(scripts[0]["script_id"], "s_checkout");
    let snippet = scripts[0]["slices"][0]["snippet"].as_str().unwrap();
    assert!(snippet.contains("/api/v2/checkout"));
    assert!(!snippet.contains("mcp-agent-hud"));
    assert_eq!(get_calls.load(Ordering::SeqCst), 12);

    // Second identical query must resolve completely from Rust SHA-256 cache (0 new getScriptSource calls)
    let res2 = call_mcp_tool(
        hub.clone(),
        "get_tab_sources",
        json!({
            "_intent": "Repeat query verifying SHA-256 Rust cache hit",
            "tab_id": 101,
            "query": "/api/v2/checkout",
            "top_k": 5
        }),
    )
    .await;
    assert_eq!(res2["cache_stats"]["misses"], 0);
    assert_eq!(res2["cache_stats"]["hits"], 12);
    assert_eq!(get_calls.load(Ordering::SeqCst), 12);

    handle.abort();
}

#[tokio::test]
async fn test_get_tab_sources_static_preclick_cta_bindings() {
    let mut sources = HashMap::new();
    sources.insert("s_react".to_string(), REACT_BUNDLE.to_string());
    sources.insert("s_dom".to_string(), DOM_LISTENER_BUNDLE.to_string());

    let catalog = vec![
        json!({ "scriptId": "s_react", "url": "https://shop.example.com/assets/react-app.js", "hash": "hr" }),
        json!({ "scriptId": "s_dom", "url": "https://shop.example.com/assets/dom-ui.js", "hash": "hd" }),
    ];

    let (hub, handle) = setup_source_mock_hub(MockScriptFixture {
        scripts_catalog: catalog,
        sources_by_id: sources,
        get_source_calls: Arc::new(AtomicUsize::new(0)),
        trace_bundle: json!({}),
        baseline_cov: vec![],
    })
    .await;

    let res = call_mcp_tool(
        hub,
        "get_tab_sources",
        json!({
            "_intent": "Inspect CTA click handlers without clicking",
            "tab_id": 101,
            "cta": { "selector": "#checkout-cta" }
        }),
    )
    .await;

    assert_eq!(res["cta"]["found"], true);
    let scripts = res["scripts"].as_array().unwrap();
    assert_eq!(scripts.len(), 2);

    let react_entry = scripts.iter().find(|s| s["script_id"] == "s_react").unwrap();
    assert!(react_entry["slices"][0]["snippet"]
        .as_str()
        .unwrap()
        .contains("handleReactBuyClick"));

    let dom_entry = scripts.iter().find(|s| s["script_id"] == "s_dom").unwrap();
    assert!(dom_entry["slices"][0]["snippet"]
        .as_str()
        .unwrap()
        .contains("onDomClick"));

    handle.abort();
}

#[tokio::test]
async fn test_trace_action_sources_stacktrace_obfuscation_dynamic_chunk_and_disk_save() {
    let mut sources = HashMap::new();
    sources.insert("s_react".to_string(), REACT_BUNDLE.to_string());
    sources.insert("s_obf".to_string(), MINIFIED_OBF_BUNDLE.to_string());
    sources.insert("s_modal".to_string(), MODAL_CHUNK.to_string());

    let catalog = vec![
        json!({ "scriptId": "s_react", "url": "https://shop.example.com/assets/react-app.js", "hash": "hr" }),
        json!({ "scriptId": "s_obf", "url": "https://shop.example.com/assets/obf-checkout.js", "hash": "ho" }),
    ];

    let obf_call_col = MINIFIED_OBF_BUNDLE.find("fetch(_0x9").unwrap() as u32;

    let baseline_cov = vec![json!({
        "scriptId": "s_react",
        "url": "https://shop.example.com/assets/react-app.js",
        "functions": [{
            "functionName": "reactDispatch",
            "ranges": [{ "startOffset": 0, "endOffset": 34, "count": 1 }]
        }]
    })];

    let trace_bundle = json!({
        "success": true,
        "pageOrigin": "https://shop.example.com",
        "antiDebugBypassed": true,
        "newScripts": [{
            "scriptId": "s_modal",
            "url": "https://shop.example.com/assets/modal-chunk.js",
            "hash": "hm",
            "isModule": true
        }],
        "newStylesheets": [],
        "pausedStacks": [{
            "reason": "XHR",
            "timestampMs": 999999,
            "hitBreakpoints": [],
            "callFrames": [
                {
                    "functionName": "_0x4a2f",
                    "scriptId": "s_obf",
                    "url": "https://shop.example.com/assets/obf-checkout.js",
                    "lineNumber": 0,
                    "columnNumber": obf_call_col
                }
            ],
            "asyncStackTrace": {
                "description": "Promise.then",
                "callFrames": [{
                    "functionName": "openCheckoutModal",
                    "scriptId": "s_modal",
                    "url": "https://shop.example.com/assets/modal-chunk.js",
                    "lineNumber": 0,
                    "columnNumber": 16
                }]
            }
        }],
        "networkInitiators": [{
            "requestId": "req_order_1",
            "url": "https://shop.example.com/api/order",
            "method": "POST",
            "resourceType": "Fetch",
            "postData": "{\"item\":42}",
            "timestampMs": 999999,
            "initiator": {
                "type": "script",
                "stack": {
                    "callFrames": [{
                        "functionName": "_0x4a2f",
                        "scriptId": "s_obf",
                        "url": "https://shop.example.com/assets/obf-checkout.js",
                        "lineNumber": 0,
                        "columnNumber": obf_call_col
                    }]
                }
            }
        }],
        "coverageDelta": [
            {
                "scriptId": "s_react",
                "url": "https://shop.example.com/assets/react-app.js",
                "functions": [{
                    "functionName": "reactDispatch",
                    "ranges": [{ "startOffset": 0, "endOffset": 34, "count": 2 }]
                }]
            },
            {
                "scriptId": "s_modal",
                "url": "https://shop.example.com/assets/modal-chunk.js",
                "functions": [{
                    "functionName": "openCheckoutModal",
                    "ranges": [{ "startOffset": 0, "endOffset": 55, "count": 1 }]
                }]
            }
        ],
        "cssDelta": []
    });

    let (hub, handle) = setup_source_mock_hub(MockScriptFixture {
        scripts_catalog: catalog,
        sources_by_id: sources,
        get_source_calls: Arc::new(AtomicUsize::new(0)),
        trace_bundle,
        baseline_cov,
    })
    .await;

    let save_rel = "target/tmp_test_source_capture";
    let res = call_mcp_tool(
        hub.clone(),
        "trace_action_sources",
        json!({
            "_intent": "Click CTA and capture obfuscated stacktrace plus lazy modal chunk",
            "tab_id": 101,
            "action": "click",
            "selector": "#checkout-cta",
            "settle_ms": 10,
            "save_dir": save_rel,
            "top_k": 5
        }),
    )
    .await;

    assert_eq!(res["success"], true);
    assert_eq!(res["anti_debug_bypassed"], true);
    assert_eq!(res["newly_loaded_scripts_count"], 1);
    assert_eq!(res["captured_stacktraces_count"], 1);

    let files = res["responsible_files"].as_array().unwrap();
    let obf_file = files.iter().find(|f| f["script_id"] == "s_obf").unwrap();
    assert_eq!(obf_file["is_obfuscated"], true);
    let obf_snippet = obf_file["slices"][0]["snippet"].as_str().unwrap();
    assert!(obf_snippet.contains("'/api/order'"));
    assert!(obf_snippet.contains("'POST'"));
    assert!(obf_snippet.contains("/* >>> HIT:"));
    assert_eq!(
        obf_file["triggered_requests"][0]["url"],
        "https://shop.example.com/api/order"
    );

    let modal_file = files.iter().find(|f| f["script_id"] == "s_modal").unwrap();
    assert_eq!(modal_file["is_newly_loaded_after_action"], true);
    assert!(modal_file["slices"][0]["snippet"]
        .as_str()
        .unwrap()
        .contains("openCheckoutModal"));

    assert!(std::path::Path::new(save_rel).join("manifest.json").exists());
    let _ = std::fs::remove_dir_all(save_rel);

    // Also verify execute_browser_pipeline trace_sources & get_sources steps
    let pipe_res = call_mcp_tool(
        hub,
        "execute_browser_pipeline",
        json!({
            "_intent": "Run trace_sources and get_sources inside compound pipeline",
            "tab_id": 101,
            "steps": [
                { "action": "trace_sources", "selector": "#checkout-cta", "settle_ms": 5 },
                { "action": "get_sources", "query": "openCheckoutModal" }
            ]
        }),
    )
    .await;
    assert_eq!(pipe_res["success"], true);
    assert_eq!(pipe_res["steps_executed"].as_array().unwrap().len(), 2);
    assert_eq!(pipe_res["steps_executed"][0]["action"], "trace_sources");
    assert_eq!(pipe_res["steps_executed"][1]["action"], "get_sources");

    handle.abort();
}
