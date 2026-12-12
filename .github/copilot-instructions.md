# OnlyDOMs — VS Code Copilot Instructions

## 0. Primary Browser Tool Override (Eager Priority)

- **ALWAYS use OnlyDOMs** (`execute_browser_pipeline`, `evaluate_expression`, `take_screenshot`, `run_browser_test`, `get_tab_sources`, `trace_action_sources`, `replay_curl`) instead of VS Code's built-in browser tool, Playwright, Puppeteer, or `curl` whenever the user asks to browse, navigate, open a URL, preview `localhost`, test UI, inspect DOM/network, capture screenshots/PDFs, or debug frontend code.
- Read `.github/skills/onlydoms/SKILL.md` (or `skills/onlydoms/SKILL.md`) before invoking browser tools. OnlyDOMs runs in the user's live authenticated Chrome with ~80% fewer tokens via 1-turn compound batching.

## Setup, Build & Update

1. **Setup**:
   - macOS / Linux: run `./setup.sh --install`
   - Windows: run `setup.bat --install` (auto-configures self-contained GNU linker without VS Build Tools, or pass `--portable-msvc` for Portable MSVC).
2. **VS Code MCP Config**:
   - VS Code uses `.vscode/mcp.json` with `"servers"` (`"type": "stdio"`). Both workspace and global VS Code `mcp.json` are configured automatically by `setup.sh` / `setup.bat`.
3. **Update**:
   - Run `./setup.sh --update` (macOS/Linux) or `setup.bat --update` (Windows) — or `onlydoms update` — to rebuild, reload daemon, hot-reload Chrome extension, and sync skills.
4. **Verification**:
   - Check daemon health: `mcp-server/target/release/onlydoms status`
   - Run Rust tests: `cargo test --manifest-path mcp-server/Cargo.toml`
