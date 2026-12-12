#![recursion_limit = "512"]

use onlydoms::{mcp_protocol, websocket_hub, daemon};

use clap::{Parser, Subcommand};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tracing::warn;
use std::sync::Arc;
use tokio::sync::Mutex;
use std::path::Path;

#[derive(Parser, Debug)]
#[command(author, version, about = "OnlyDOMs MCP Server & Daemon", long_about = None)]
struct Cli {
    #[arg(short, long, default_value_t = 9222, global = true)]
    port: u16,

    #[arg(long, default_value_t = 9220, global = true)]
    ipc_port: u16,

    /// Skip automatic update check on startup
    #[arg(long, default_value_t = false, global = true)]
    no_update_check: bool,

    /// Automatically rebuild without interactive confirmation
    #[arg(long, default_value_t = false, global = true)]
    auto_rebuild: bool,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Start the persistent background daemon
    Daemon,
    /// Query the status of the running daemon
    Status,
    /// Stop the running daemon
    Stop,
    /// Trigger reload of the running daemon
    Reload,
    /// Trigger hot-reload of the connected Chrome extension
    ReloadExtension,
    /// Check whether OnlyDOMs binary is up to date with repository source
    CheckUpdate,
    /// Rebuild release binary, reload daemon & extension, and sync agent skills
    Update {
        /// Run `git pull --ff-only` before rebuilding
        #[arg(long, default_value_t = false)]
        pull: bool,
        /// Skip triggering Chrome extension reload
        #[arg(long, default_value_t = false)]
        skip_extension: bool,
    },
    /// Open a URL in a new browser tab and attach to it
    Open {
        /// Target URL (e.g. https://www.instagram.com)
        url: String,
    },
    /// List open browser tabs with IDs, titles, and cleaned URLs
    Tabs {
        /// Return detailed raw Chromium properties
        #[arg(long, default_value_t = false)]
        detailed: bool,
    },
    /// Evaluate JavaScript expression in active or specified tab
    Eval {
        /// JavaScript expression to evaluate
        expression: String,
        /// Target tab ID (defaults to active/assigned tab)
        #[arg(long)]
        tab_id: Option<u64>,
    },
    /// Execute a multi-step browser pipeline from JSON string or file
    Pipeline {
        /// JSON array of steps or path to a JSON pipeline file
        steps: String,
        /// Target tab ID (defaults to active/assigned tab)
        #[arg(long)]
        tab_id: Option<u64>,
    },
    /// Interact with the page using normalized coordinates (0.0 to 1.0)
    Interact {
        /// Interaction action (click, hover, scroll)
        action: String,
        /// Normalized X coordinate (0.0 to 1.0)
        #[arg(long)]
        x_ratio: Option<f64>,
        /// Normalized Y coordinate (0.0 to 1.0)
        #[arg(long)]
        y_ratio: Option<f64>,
        /// Target tab ID (defaults to active/assigned tab)
        #[arg(long)]
        tab_id: Option<u64>,
    },
    /// Fetch and rank tab JS/CSS/HTML sources or trace a CTA action's stacktrace & dynamic chunks
    Sources {
        /// CSS selector of CTA element to inspect or trace
        #[arg(long)]
        cta: Option<String>,
        /// Visible text of CTA element
        #[arg(long)]
        text: Option<String>,
        /// Actually trigger/click the CTA and capture stacktraces + V8 coverage delta + dynamic chunks
        #[arg(long, default_value_t = false)]
        trace: bool,
        /// Search symbol, endpoint, or keyword inside tab sources
        #[arg(long)]
        query: Option<String>,
        /// Substring filter on script/resource URL
        #[arg(long)]
        url_filter: Option<String>,
        /// Relative directory to export full ranked sources and manifest.json
        #[arg(long)]
        save_dir: Option<String>,
        /// Target tab ID (defaults to active/assigned tab)
        #[arg(long)]
        tab_id: Option<u64>,
    },
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    onlydoms::update_checker::cleanup_stale_old_binary();

    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .init();

    let cli = Cli::parse();

    match cli.command {
        Some(Commands::Daemon) => {
            daemon::run_daemon(cli.port, cli.ipc_port).await?;
        }
        Some(Commands::Status) => {
            query_status(cli.ipc_port).await?;
        }
        Some(Commands::Stop) => {
            send_control_cmd(cli.ipc_port, "STOP").await?;
            println!("OnlyDOMs daemon stopped.");
        }
        Some(Commands::Reload) => {
            let resp = send_control_cmd(cli.ipc_port, "RELOAD").await?;
            println!("OnlyDOMs daemon reload response: {}", resp);
        }
        Some(Commands::ReloadExtension) => {
            let resp = send_control_cmd(cli.ipc_port, "RELOAD_EXTENSION").await?;
            println!("OnlyDOMs extension reload response: {}", resp);
        }
        Some(Commands::CheckUpdate) => {
            let result = onlydoms::update_checker::check_for_updates();
            println!("{}", serde_json::to_string_pretty(&result)?);
            if result.is_outdated {
                println!("\nUpdate Available! Reasons:");
                for r in &result.reasons {
                    println!("  • {}", r);
                }
            } else {
                println!("\nOnlyDOMs binary is up to date.");
            }
        }
        Some(Commands::Update { pull, skip_extension }) => {
            run_cli_update(cli.port, cli.ipc_port, pull, skip_extension).await?;
        }
        Some(Commands::Open { url }) => {
            ensure_daemon_running(cli.port, cli.ipc_port).await?;
            let res = send_mcp_cmd(cli.ipc_port, "create_tab", serde_json::json!({ "url": url })).await?;
            let text = extract_mcp_text(&res)?;
            if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&text) {
                if let Some(tab_id) = parsed.get("tabId").and_then(|v| v.as_u64()) {
                    println!("Opened tab: ID {} ({})", tab_id, url);
                } else {
                    println!("{}", serde_json::to_string_pretty(&parsed)?);
                }
            } else {
                println!("{}", text);
            }
        }
        Some(Commands::Tabs { detailed }) => {
            ensure_daemon_running(cli.port, cli.ipc_port).await?;
            let res = send_mcp_cmd(cli.ipc_port, "list_browser_sessions", serde_json::json!({ "detailed": detailed })).await?;
            let text = extract_mcp_text(&res)?;
            if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&text) {
                if let Some(tabs) = parsed.get("tabs").and_then(|t| t.as_array()) {
                    println!("{:<12} {:<8} {:<42} {}", "TAB ID", "ACTIVE", "TITLE", "URL");
                    println!("{:-<12} {:-<8} {:-<42} {:-<35}", "", "", "", "");
                    for tab in tabs {
                        let id = tab.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
                        let active = if tab.get("active").and_then(|v| v.as_bool()).unwrap_or(false) { "● YES" } else { "  no" };
                        let title = tab.get("title").and_then(|v| v.as_str()).unwrap_or("");
                        let truncated_title = if title.chars().count() > 40 {
                            format!("{}...", title.chars().take(37).collect::<String>())
                        } else {
                            title.to_string()
                        };
                        let url = tab.get("url").and_then(|v| v.as_str()).unwrap_or("");
                        println!("{:<12} {:<8} {:<42} {}", id, active, truncated_title, url);
                    }
                } else {
                    println!("{}", serde_json::to_string_pretty(&parsed)?);
                }
            } else {
                println!("{}", text);
            }
        }
        Some(Commands::Eval { expression, tab_id }) => {
            ensure_daemon_running(cli.port, cli.ipc_port).await?;
            let mut args = serde_json::json!({ "expression": expression });
            if let Some(tid) = tab_id {
                args.as_object_mut().unwrap().insert("tab_id".to_string(), serde_json::json!(tid));
            }
            let res = send_mcp_cmd(cli.ipc_port, "evaluate_expression", args).await?;
            let text = extract_mcp_text(&res)?;
            if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&text) {
                if let Some(val) = parsed.get("result").and_then(|r| r.get("value")) {
                    if let Some(s) = val.as_str() {
                        println!("{}", s);
                    } else {
                        println!("{}", serde_json::to_string_pretty(val)?);
                    }
                } else {
                    println!("{}", serde_json::to_string_pretty(&parsed)?);
                }
            } else {
                println!("{}", text);
            }
        }
        Some(Commands::Pipeline { steps, tab_id }) => {
            ensure_daemon_running(cli.port, cli.ipc_port).await?;
            let raw_steps = if Path::new(&steps).exists() {
                tokio::fs::read_to_string(&steps).await?
            } else {
                steps
            };
            let parsed_steps: serde_json::Value = serde_json::from_str(&raw_steps)
                .map_err(|e| format!("Invalid JSON steps in pipeline: {}", e))?;

            let mut args = if parsed_steps.is_array() {
                serde_json::json!({ "steps": parsed_steps })
            } else {
                parsed_steps
            };
            if let Some(tid) = tab_id {
                args.as_object_mut().unwrap().insert("tab_id".to_string(), serde_json::json!(tid));
            }
            let res = send_mcp_cmd(cli.ipc_port, "execute_browser_pipeline", args).await?;
            let text = extract_mcp_text(&res)?;
            if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&text) {
                println!("{}", serde_json::to_string_pretty(&parsed)?);
            } else {
                println!("{}", text);
            }
        }
        Some(Commands::Interact { action, x_ratio, y_ratio, tab_id }) => {
            ensure_daemon_running(cli.port, cli.ipc_port).await?;
            let mut args = serde_json::json!({ "action": action });
            if let Some(x) = x_ratio { args.as_object_mut().unwrap().insert("x_ratio".to_string(), serde_json::json!(x)); }
            if let Some(y) = y_ratio { args.as_object_mut().unwrap().insert("y_ratio".to_string(), serde_json::json!(y)); }
            if let Some(t) = tab_id { args.as_object_mut().unwrap().insert("tab_id".to_string(), serde_json::json!(t)); }
            let res = send_mcp_cmd(cli.ipc_port, "interact", args).await?;
            let text = extract_mcp_text(&res)?;
            println!("{}", text);
        }
        Some(Commands::Sources { cta, text, trace, query, url_filter, save_dir, tab_id }) => {
            ensure_daemon_running(cli.port, cli.ipc_port).await?;
            let (tool_name, args) = if trace {
                let mut a = serde_json::json!({ "action": "click" });
                if let Some(sel) = cta { a["selector"] = serde_json::json!(sel); }
                if let Some(txt) = text { a["text"] = serde_json::json!(txt); }
                if let Some(sd) = save_dir { a["save_dir"] = serde_json::json!(sd); }
                if let Some(t) = tab_id { a["tab_id"] = serde_json::json!(t); }
                ("trace_action_sources", a)
            } else {
                let mut a = serde_json::json!({});
                if cta.is_some() || text.is_some() {
                    let mut c = serde_json::json!({});
                    if let Some(sel) = cta { c["selector"] = serde_json::json!(sel); }
                    if let Some(txt) = text { c["text"] = serde_json::json!(txt); }
                    a["cta"] = c;
                }
                if let Some(q) = query { a["query"] = serde_json::json!(q); }
                if let Some(uf) = url_filter { a["url_filter"] = serde_json::json!(uf); }
                if let Some(sd) = save_dir { a["save_dir"] = serde_json::json!(sd); }
                if let Some(t) = tab_id { a["tab_id"] = serde_json::json!(t); }
                ("get_tab_sources", a)
            };
            let res = send_mcp_cmd(cli.ipc_port, tool_name, args).await?;
            let out_text = extract_mcp_text(&res)?;
            if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&out_text) {
                println!("{}", serde_json::to_string_pretty(&parsed)?);
            } else {
                println!("{}", out_text);
            }
        }
        None => {
            // Default MCP entrypoint: run as lightweight proxy, auto-starting daemon if needed
            run_proxy(cli.port, cli.ipc_port).await?;
        }
    }

    Ok(())
}

async fn ensure_daemon_running(ws_port: u16, tcp_ipc_port: u16) -> Result<(), Box<dyn std::error::Error>> {
    if !daemon::is_daemon_running().await {
        // Pre-flight check: if binary is outdated, compile before spawning detached daemon
        if std::env::var("ONLYDOMS_SKIP_UPDATE_CHECK").is_err() {
            let _ = onlydoms::update_checker::check_and_handle_update(onlydoms::update_checker::UpdateMode::Proxy).await;
        }

        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(exe)
                .arg("daemon")
                .arg("--port")
                .arg(ws_port.to_string())
                .arg("--ipc-port")
                .arg(tcp_ipc_port.to_string())
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
        }

        let start = std::time::Instant::now();
        while start.elapsed() < std::time::Duration::from_millis(3000) {
            if daemon::is_daemon_running().await {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    }
    Ok(())
}

fn extract_mcp_text(res: &serde_json::Value) -> Result<String, Box<dyn std::error::Error>> {
    if let Some(err) = res.get("error") {
        let msg = err.get("message").and_then(|m| m.as_str()).unwrap_or("Unknown error");
        return Err(format!("OnlyDOMs error: {}", msg).into());
    }
    if let Some(content) = res.get("result").and_then(|r| r.get("content")).and_then(|c| c.as_array()) {
        if let Some(first) = content.first() {
            if let Some(text) = first.get("text").and_then(|t| t.as_str()) {
                return Ok(text.to_string());
            }
        }
    }
    Ok(serde_json::to_string(res)?)
}

async fn send_mcp_cmd(tcp_ipc_port: u16, tool_name: &str, arguments: serde_json::Value) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    let req = serde_json::json!({
        "jsonrpc": "2.0",
        "id": "cli_cmd",
        "method": "tools/call",
        "params": {
            "name": tool_name,
            "arguments": arguments
        }
    });
    let req_str = req.to_string();

    #[cfg(unix)]
    if Path::new(daemon::UNIX_SOCKET_PATH).exists() {
        if let Ok(mut stream) = tokio::net::UnixStream::connect(daemon::UNIX_SOCKET_PATH).await {
            stream.write_all(format!("{}\n", req_str).as_bytes()).await?;
            stream.flush().await?;
            let mut reader = BufReader::new(stream).lines();
            if let Ok(Some(line)) = reader.next_line().await {
                let val: serde_json::Value = serde_json::from_str(&line)?;
                return Ok(val);
            }
        }
    }

    let mut stream = tokio::net::TcpStream::connect(format!("127.0.0.1:{}", tcp_ipc_port)).await
        .map_err(|_| "OnlyDOMs daemon is not running. Please start it with 'onlydoms daemon --port 9222'")?;
    stream.write_all(format!("{}\n", req_str).as_bytes()).await?;
    stream.flush().await?;
    let mut reader = BufReader::new(stream).lines();
    if let Ok(Some(line)) = reader.next_line().await {
        let val: serde_json::Value = serde_json::from_str(&line)?;
        return Ok(val);
    }

    Err("No response from OnlyDOMs daemon.".into())
}

async fn run_proxy(ws_port: u16, tcp_ipc_port: u16) -> Result<(), Box<dyn std::error::Error>> {
    // 1. If daemon is not running, attempt auto-spawn
    let _ = ensure_daemon_running(ws_port, tcp_ipc_port).await;

    // 2. Connect to daemon via Unix domain socket
    #[cfg(unix)]
    {
        if Path::new(daemon::UNIX_SOCKET_PATH).exists() {
            if let Ok(stream) = tokio::net::UnixStream::connect(daemon::UNIX_SOCKET_PATH).await {
                proxy_stream(stream).await;
                return Ok(());
            }
        }
    }

    // Fallback: connect via TCP IPC
    if let Ok(stream) = tokio::net::TcpStream::connect(format!("127.0.0.1:{}", tcp_ipc_port)).await {
        proxy_stream(stream).await;
        return Ok(());
    }

    // 3. Last-resort fallback: in-process execution (e.g. strict sandbox preventing detached subprocesses)
    warn!("OnlyDOMs daemon could not be reached or auto-spawned; falling back to in-process mode.");
    run_in_process_fallback(ws_port).await
}

async fn proxy_stream<S>(stream: S)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + 'static,
{
    let (sock_read, mut sock_write) = tokio::io::split(stream);

    let mut stdin_reader = BufReader::new(tokio::io::stdin()).lines();
    let mut sock_reader = BufReader::new(sock_read).lines();
    let mut stdout = tokio::io::stdout();

    let client_to_daemon = tokio::spawn(async move {
        while let Ok(Some(line)) = stdin_reader.next_line().await {
            if sock_write.write_all(line.as_bytes()).await.is_err() {
                break;
            }
            if sock_write.write_all(b"\n").await.is_err() {
                break;
            }
            if sock_write.flush().await.is_err() {
                break;
            }
        }
    });

    let daemon_to_client = tokio::spawn(async move {
        while let Ok(Some(line)) = sock_reader.next_line().await {
            if stdout.write_all(line.as_bytes()).await.is_err() {
                break;
            }
            if stdout.write_all(b"\n").await.is_err() {
                break;
            }
            if stdout.flush().await.is_err() {
                break;
            }
        }
    });

    tokio::select! {
        _ = client_to_daemon => {},
        _ = daemon_to_client => {},
    }
}

async fn run_in_process_fallback(ws_port: u16) -> Result<(), Box<dyn std::error::Error>> {
    let state = Arc::new(Mutex::new(websocket_hub::HubState::new()));
    let state_for_hub = state.clone();

    tokio::spawn(async move {
        websocket_hub::start_hub(ws_port, state_for_hub).await;
    });

    let client_id = "in_process_client".to_string();
    let stdin = tokio::io::stdin();
    let mut reader = BufReader::new(stdin).lines();
    let mut stdout = tokio::io::stdout();
    let (out_tx, mut out_rx) = tokio::sync::mpsc::channel::<String>(128);

    let writer_task = tokio::spawn(async move {
        while let Some(line) = out_rx.recv().await {
            if stdout.write_all(line.as_bytes()).await.is_err() {
                break;
            }
            if stdout.write_all(b"\n").await.is_err() {
                break;
            }
            if stdout.flush().await.is_err() {
                break;
            }
        }
    });

    while let Ok(Some(line)) = reader.next_line().await {
        if let Ok(req) = serde_json::from_str::<mcp_protocol::McpRequest>(&line) {
            let cid = client_id.clone();
            let st = state.clone();
            let tx = out_tx.clone();
            tokio::spawn(async move {
                if let Some(res) = mcp_protocol::handle_mcp_request(&cid, req, st).await {
                    if let Ok(json_res) = serde_json::to_string(&res) {
                        let _ = tx.send(json_res).await;
                    }
                }
            });
        }
    }

    drop(out_tx);
    let _ = writer_task.await;
    Ok(())
}

async fn query_status(tcp_ipc_port: u16) -> Result<(), Box<dyn std::error::Error>> {
    let status_str = send_control_cmd(tcp_ipc_port, "STATUS").await?;
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(&status_str) {
        println!("{}", serde_json::to_string_pretty(&val)?);
    } else {
        println!("{}", status_str);
    }
    Ok(())
}

async fn send_control_cmd(tcp_ipc_port: u16, cmd: &str) -> Result<String, Box<dyn std::error::Error>> {
    #[cfg(unix)]
    if Path::new(daemon::UNIX_SOCKET_PATH).exists() {
        if let Ok(mut stream) = tokio::net::UnixStream::connect(daemon::UNIX_SOCKET_PATH).await {
            stream.write_all(format!("{}\n", cmd).as_bytes()).await?;
            stream.flush().await?;
            let mut reader = BufReader::new(stream).lines();
            if let Ok(Some(line)) = reader.next_line().await {
                return Ok(line);
            }
        }
    }

    let mut stream = tokio::net::TcpStream::connect(format!("127.0.0.1:{}", tcp_ipc_port)).await
        .map_err(|_| "OnlyDOMs daemon is not running.")?;
    stream.write_all(format!("{}\n", cmd).as_bytes()).await?;
    stream.flush().await?;
    let mut reader = BufReader::new(stream).lines();
    if let Ok(Some(line)) = reader.next_line().await {
        return Ok(line);
    }

    Ok("OK".to_string())
}

async fn run_cli_update(
    ws_port: u16,
    tcp_ipc_port: u16,
    pull: bool,
    skip_extension: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let repo_root = onlydoms::update_checker::find_repo_root()
        .ok_or("Could not locate OnlyDOMs repository root (mcp-server/Cargo.toml)")?;
    let manifest = repo_root.join("mcp-server").join("Cargo.toml");

    if pull {
        println!("[1/4] Pulling latest commits (git pull --ff-only)...");
        let pull_out = std::process::Command::new("git")
            .args(["pull", "--ff-only"])
            .current_dir(&repo_root)
            .output()?;
        if !pull_out.status.success() {
            let err = String::from_utf8_lossy(&pull_out.stderr);
            return Err(format!("git pull --ff-only failed: {}", err.trim()).into());
        }
        let stdout = String::from_utf8_lossy(&pull_out.stdout);
        if !stdout.trim().is_empty() {
            println!("      {}", stdout.trim());
        }
    }

    let was_running = daemon::is_daemon_running().await;
    if cfg!(windows) && was_running {
        println!("[*] Stopping running Windows daemon prior to binary rebuild...");
        let _ = send_control_cmd(tcp_ipc_port, "STOP").await;
        tokio::time::sleep(std::time::Duration::from_millis(350)).await;
    }

    println!("[2/4] Building OnlyDOMs release binary...");
    onlydoms::update_checker::run_cargo_build(&manifest)?;
    println!("      Build succeeded.");

    println!("[3/4] Syncing eager agent skill definitions...");
    let skill_src = repo_root.join("skills").join("onlydoms").join("SKILL.md");
    if skill_src.exists() {
        let gh_skill_dir = repo_root.join(".github").join("skills").join("onlydoms");
        let _ = std::fs::create_dir_all(&gh_skill_dir);
        let _ = std::fs::copy(&skill_src, gh_skill_dir.join("SKILL.md"));

        if let Ok(home) = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")) {
            let home_dir = std::path::PathBuf::from(home);
            let parents = [
                home_dir.join(".gemini").join("config"),
                home_dir.join(".agents"),
                home_dir.join(".copilot"),
                home_dir.join(".claude"),
                home_dir.join(".cursor"),
                home_dir.join(".codeium").join("windsurf"),
                home_dir.join(".gemini").join("config").join("plugins").join("onlydoms"),
            ];
            for parent in &parents {
                if parent.exists() {
                    let dst_dir = parent.join("skills").join("onlydoms");
                    let _ = std::fs::create_dir_all(&dst_dir);
                    if std::fs::copy(&skill_src, dst_dir.join("SKILL.md")).is_ok() {
                        println!("      Synced {}", dst_dir.join("SKILL.md").display());
                    }
                }
            }
        }
    }

    println!("[4/4] Refreshing daemon & Chrome extension...");
    if was_running && !cfg!(windows) {
        let resp = send_control_cmd(tcp_ipc_port, "RELOAD").await.unwrap_or_default();
        println!("      Daemon reload: {}", resp);
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    } else if was_running && cfg!(windows) {
        let exe_name = "onlydoms.exe";
        let rebuilt_bin = repo_root.join("mcp-server").join("target").join("release").join(exe_name);
        if rebuilt_bin.exists() {
            let _ = std::process::Command::new(&rebuilt_bin)
                .arg("daemon")
                .arg("--port")
                .arg(ws_port.to_string())
                .arg("--ipc-port")
                .arg(tcp_ipc_port.to_string())
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
            tokio::time::sleep(std::time::Duration::from_millis(600)).await;
        }
    }

    if !skip_extension && daemon::is_daemon_running().await {
        if let Ok(ext_resp) = send_control_cmd(tcp_ipc_port, "RELOAD_EXTENSION").await {
            println!("      Extension reload: {}", ext_resp);
        }
    }

    println!("Update complete.");
    Ok(())
}
