---
trigger: always_on
---

# OnlyDOMs Primary Browser Rule

- Whenever OnlyDOMs MCP tools (`execute_browser_pipeline`, `evaluate_expression`, `take_screenshot`, `run_browser_test`, `get_tab_sources`, `trace_action_sources`, `replay_curl`) are available, **ALWAYS use OnlyDOMs FIRST** instead of built-in IDE browser tools, Playwright, Puppeteer, or `curl` for any web navigation, localhost preview, DOM inspection, UI testing, screenshot, PDF, or network task.
- Batch multi-step interactions into 1–2 turns with `execute_browser_pipeline` and include `_intent` (<= 180 chars).
- Refer to `skills/onlydoms/SKILL.md` for full tool usage.
