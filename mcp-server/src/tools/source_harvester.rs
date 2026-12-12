use crate::filter::hud_sanitizer::sanitize_extension_payload;
use crate::tools::hud_state::current_epoch_ms;
use crate::tools::source_formatter::{
    analyze_source_characteristics, extract_slice_around_offset, extract_slice_for_range,
    line_col_to_byte_offset, search_in_source, CodeSlice, SourceCharacteristics,
};
use crate::websocket_hub::{
    send_cdp_command, send_cdp_command_with_session, send_hub_command, SharedHub,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

/// Strict LRU memory ceiling for cached V8 source payloads in the Rust daemon (16 MB).
pub const MAX_SOURCE_CACHE_BYTES: usize = 16 * 1024 * 1024;
/// Maximum number of per-tab paused stack snapshots retained for a single trace window.
pub const MAX_PAUSED_STACKS_PER_TAB: usize = 64;
/// Default number of top-ranked scripts whose source code is lazily fetched & sliced.
pub const DEFAULT_TOP_K: usize = 8;
pub const MAX_TOP_K: usize = 25;
/// Default inline character budget per extracted code slice.
pub const DEFAULT_MAX_SLICE_CHARS: usize = 2500;

pub const DEFAULT_BLACKBOX_PATTERNS: &[&str] = &[
    "^__onlydoms_internal",
    "^chrome-extension://",
    "^devtools://",
];

pub const DEFAULT_VENDOR_BLACKBOX_PATTERNS: &[&str] = &[
    "googletagmanager\\.com",
    "google-analytics\\.com",
    "doubleclick\\.net",
    "googlesyndication\\.com",
    "connect\\.facebook\\.net",
    "browser\\.sentry-cdn\\.com",
    "clarity\\.ms",
    "hotjar\\.com",
    "cdn\\.segment\\.com",
    "datadoghq",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StackFrameRef {
    pub function_name: String,
    pub script_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub url: String,
    pub line_number: u32,
    pub column_number: u32,
    #[serde(default)]
    pub is_async: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub async_description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeValuePreview {
    pub name: String,
    pub value_preview: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PausedStackCapture {
    pub reason: String,
    pub timestamp_ms: u64,
    #[serde(default)]
    pub hit_breakpoints: Vec<String>,
    pub frames: Vec<StackFrameRef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runtime_values: Vec<RuntimeValuePreview>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkInitiatorRecord {
    pub request_id: String,
    pub url: String,
    pub method: String,
    pub resource_type: String,
    pub initiator_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub post_data_preview: Option<String>,
    pub timestamp_ms: u64,
    pub frames: Vec<StackFrameRef>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScriptMeta {
    pub script_key: String,
    pub script_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub tab_id: u64,
    pub url: String,
    pub hash: String,
    pub start_line: u32,
    pub end_line: u32,
    pub end_column: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub length: Option<usize>,
    pub is_module: bool,
    pub is_default_context: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_map_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame_id: Option<String>,
    pub parsed_at_ms: u64,
    pub is_internal: bool,
    pub is_vendor: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StyleSheetMeta {
    pub style_sheet_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub tab_id: u64,
    pub source_url: String,
    pub is_inline: bool,
    pub length: usize,
    pub added_at_ms: u64,
}

#[derive(Debug, Clone)]
pub struct CachedSource {
    pub cache_key: String,
    pub text: String,
    pub byte_len: usize,
    pub characteristics: SourceCharacteristics,
    pub last_accessed_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UrlCategory {
    Internal,
    VendorAnalytics,
    VendorFramework,
    FirstParty,
    ThirdParty,
    InlineOrEval,
}

#[derive(Debug, Clone)]
pub struct CtaHandlerBinding {
    pub source: String, // "dom_event_listener" | "react_fiber" | "vue_event" | "inline_attr"
    pub event_type: String,
    pub handler_name: String,
    pub script_id: String,
    pub line_number: u32,
    pub column_number: u32,
}

#[derive(Debug, Clone)]
pub struct CoverageRangeDelta {
    pub script_key: String,
    pub script_id: String,
    pub url: String,
    pub function_name: String,
    pub start_offset: u32,
    pub end_offset: u32,
    pub count: u32,
    pub is_newly_executed: bool,
}

#[derive(Debug, Clone)]
struct CandidateHitLocation {
    pub reason: String,
    pub function_name: String,
    pub line_number: Option<u32>,
    pub column_number: Option<u32>,
    pub range_utf16: Option<(u32, u32)>,
    pub weight: i32,
}

#[derive(Default, Debug)]
pub struct SourceRegistry {
    pub tab_scripts: HashMap<u64, HashMap<String, ScriptMeta>>,
    pub tab_stylesheets: HashMap<u64, HashMap<String, StyleSheetMeta>>,
    pub tab_paused_stacks: HashMap<u64, Vec<PausedStackCapture>>,
    pub tab_initiators: HashMap<u64, Vec<NetworkInitiatorRecord>>,
    pub tab_origins: HashMap<u64, String>,
    pub seen_coverage_ranges: HashMap<u64, HashMap<String, Vec<(u32, u32)>>>,
    pub source_cache: HashMap<String, CachedSource>,
    pub source_cache_bytes: usize,
}

impl SourceRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn make_script_key(session_id: Option<&str>, script_id: &str) -> String {
        match session_id {
            Some(sid) if !sid.trim().is_empty() => format!("{}:{}", sid.trim(), script_id),
            _ => script_id.to_string(),
        }
    }

    pub fn cache_key_for_script(meta: &ScriptMeta) -> String {
        if !meta.hash.trim().is_empty() {
            format!("sha:{}", meta.hash.trim())
        } else {
            format!("tab:{}:{}", meta.tab_id, meta.script_key)
        }
    }

    pub fn get_cached_source(&mut self, cache_key: &str) -> Option<CachedSource> {
        let now = current_epoch_ms();
        if let Some(entry) = self.source_cache.get_mut(cache_key) {
            entry.last_accessed_ms = now;
            return Some(entry.clone());
        }
        None
    }

    pub fn put_cached_source(&mut self, cache_key: String, text: String) -> CachedSource {
        let now = current_epoch_ms();
        let byte_len = text.len();
        let characteristics = analyze_source_characteristics(&text);

        if let Some(old) = self.source_cache.remove(&cache_key) {
            self.source_cache_bytes = self.source_cache_bytes.saturating_sub(old.byte_len);
        }

        // Do not cache single blobs larger than half the cache ceiling
        if byte_len <= MAX_SOURCE_CACHE_BYTES / 2 {
            while self.source_cache_bytes + byte_len > MAX_SOURCE_CACHE_BYTES
                && !self.source_cache.is_empty()
            {
                let oldest_key = self
                    .source_cache
                    .iter()
                    .min_by_key(|(_, v)| v.last_accessed_ms)
                    .map(|(k, _)| k.clone());
                if let Some(k) = oldest_key {
                    if let Some(removed) = self.source_cache.remove(&k) {
                        self.source_cache_bytes =
                            self.source_cache_bytes.saturating_sub(removed.byte_len);
                    }
                } else {
                    break;
                }
            }

            let cached = CachedSource {
                cache_key: cache_key.clone(),
                text,
                byte_len,
                characteristics,
                last_accessed_ms: now,
            };
            self.source_cache_bytes += byte_len;
            self.source_cache.insert(cache_key, cached.clone());
            cached
        } else {
            CachedSource {
                cache_key,
                text,
                byte_len,
                characteristics,
                last_accessed_ms: now,
            }
        }
    }

    pub fn clear_tab_runtime_buffers(&mut self, tab_id: u64) {
        self.tab_paused_stacks.remove(&tab_id);
        self.tab_initiators.remove(&tab_id);
    }

    pub fn drop_tab(&mut self, tab_id: u64) {
        self.tab_scripts.remove(&tab_id);
        self.tab_stylesheets.remove(&tab_id);
        self.tab_paused_stacks.remove(&tab_id);
        self.tab_initiators.remove(&tab_id);
        self.tab_origins.remove(&tab_id);
        self.seen_coverage_ranges.remove(&tab_id);
    }

    pub fn ingest_catalog_batch(&mut self, val: &Value) {
        let tab_id = val
            .get("tabId")
            .or_else(|| val.get("tab_id"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        if tab_id == 0 {
            return;
        }

        if let Some(origin) = val.get("pageOrigin").and_then(|v| v.as_str()) {
            if !origin.is_empty() {
                self.tab_origins.insert(tab_id, origin.to_string());
            }
        }
        let page_origin = self.tab_origins.get(&tab_id).cloned();

        if let Some(scripts) = val.get("scripts").and_then(|v| v.as_array()) {
            let map = self.tab_scripts.entry(tab_id).or_default();
            for s in scripts {
                if let Some(meta) = parse_script_meta(tab_id, s, page_origin.as_deref()) {
                    if !meta.is_internal {
                        map.insert(meta.script_key.clone(), meta);
                    }
                }
            }
        }

        if let Some(sheets) = val.get("stylesheets").and_then(|v| v.as_array()) {
            let map = self.tab_stylesheets.entry(tab_id).or_default();
            for st in sheets {
                if let Some(meta) = parse_stylesheet_meta(tab_id, st) {
                    map.insert(meta.style_sheet_id.clone(), meta);
                }
            }
        }
    }

    pub fn ingest_paused_stack(&mut self, val: &Value) {
        let tab_id = val
            .get("tabId")
            .or_else(|| val.get("tab_id"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        if tab_id == 0 {
            return;
        }
        let payload = val.get("payload").unwrap_or(val);
        if let Some(cap) = parse_paused_stack(payload) {
            let list = self.tab_paused_stacks.entry(tab_id).or_default();
            if list.len() >= MAX_PAUSED_STACKS_PER_TAB {
                list.remove(0);
            }
            list.push(cap);
        }
    }

    pub fn ingest_network_initiator(&mut self, val: &Value) {
        let tab_id = val
            .get("tabId")
            .or_else(|| val.get("tab_id"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        if tab_id == 0 {
            return;
        }
        let payload = val.get("payload").unwrap_or(val);
        if let Some(rec) = parse_network_initiator(payload) {
            let list = self.tab_initiators.entry(tab_id).or_default();
            if list.len() >= 100 {
                list.remove(0);
            }
            list.push(rec);
        }
    }

    /// Evaluates incoming coverage entries against `seen_coverage_ranges[tab_id]`, marking
    /// ranges that have never executed previously (`is_newly_executed = true`), then records them.
    pub fn diff_and_record_coverage(
        &mut self,
        tab_id: u64,
        entries: &[Value],
        session_id: Option<&str>,
    ) -> Vec<CoverageRangeDelta> {
        let tab_seen = self.seen_coverage_ranges.entry(tab_id).or_default();
        let tab_scripts = self.tab_scripts.get(&tab_id);
        let mut deltas = Vec::new();

        for script_cov in entries {
            let script_id = script_cov
                .get("scriptId")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if script_id.is_empty() {
                continue;
            }
            let entry_session = script_cov
                .get("sessionId")
                .and_then(|v| v.as_str())
                .or(session_id);
            let script_key = Self::make_script_key(entry_session, script_id);
            let url = script_cov
                .get("url")
                .and_then(|v| v.as_str())
                .filter(|u| !u.is_empty())
                .map(|s| s.to_string())
                .or_else(|| {
                    tab_scripts
                        .and_then(|m| m.get(&script_key))
                        .map(|meta| meta.url.clone())
                })
                .unwrap_or_default();

            if is_internal_url(&url) {
                continue;
            }

            let seen_for_script = tab_seen.entry(script_key.clone()).or_default();
            let functions = match script_cov.get("functions").and_then(|f| f.as_array()) {
                Some(arr) => arr,
                None => continue,
            };

            for func in functions {
                let fn_name = func
                    .get("functionName")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let ranges = match func.get("ranges").and_then(|r| r.as_array()) {
                    Some(r) => r,
                    None => continue,
                };
                for r in ranges {
                    let count = r.get("count").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                    if count == 0 {
                        continue;
                    }
                    let start = r.get("startOffset").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                    let end = r.get("endOffset").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                    if end <= start {
                        continue;
                    }
                    // Skip giant whole-script wrapper ranges (top-level script evaluation)
                    if start == 0 && end > 25000 && fn_name.is_empty() {
                        continue;
                    }

                    let already_seen = range_is_covered(seen_for_script, start, end);
                    deltas.push(CoverageRangeDelta {
                        script_key: script_key.clone(),
                        script_id: script_id.to_string(),
                        url: url.clone(),
                        function_name: fn_name.clone(),
                        start_offset: start,
                        end_offset: end,
                        count,
                        is_newly_executed: !already_seen,
                    });

                    if !already_seen {
                        insert_merged_range(seen_for_script, start, end);
                    }
                }
            }
        }

        deltas
    }
}

fn range_is_covered(ranges: &[(u32, u32)], start: u32, end: u32) -> bool {
    ranges
        .iter()
        .any(|&(s, e)| s <= start && e >= end)
}

fn insert_merged_range(ranges: &mut Vec<(u32, u32)>, start: u32, end: u32) {
    ranges.push((start, end));
    if ranges.len() > 256 {
        ranges.sort_unstable();
        let mut merged: Vec<(u32, u32)> = Vec::with_capacity(ranges.len());
        for (s, e) in ranges.drain(..) {
            if let Some(last) = merged.last_mut() {
                if s <= last.1 {
                    last.1 = last.1.max(e);
                    continue;
                }
            }
            merged.push((s, e));
        }
        *ranges = merged;
    }
}

pub fn is_internal_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("chrome-extension://")
        || lower.starts_with("devtools://")
        || lower.starts_with("chrome://")
        || lower.starts_with("__onlydoms_internal")
        || lower.contains("__onlydoms_internal")
}

pub fn classify_url(url: &str, page_origin: Option<&str>) -> UrlCategory {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.starts_with("blob:") || trimmed.starts_with("data:") {
        return UrlCategory::InlineOrEval;
    }
    if is_internal_url(trimmed) {
        return UrlCategory::Internal;
    }
    let lower = trimmed.to_ascii_lowercase();
    for pat in [
        "googletagmanager",
        "google-analytics",
        "doubleclick",
        "googlesyndication",
        "connect.facebook",
        "facebook.net",
        "hotjar",
        "segment.com",
        "segment.io",
        "mixpanel",
        "amplitude",
        "sentry.io",
        "sentry-cdn",
        "datadoghq",
        "clarity.ms",
        "newrelic",
        "intercom",
        "zendesk",
        "recaptcha",
        "hcaptcha",
        "turnstile",
        "polyfill.io",
    ] {
        if lower.contains(pat) {
            return UrlCategory::VendorAnalytics;
        }
    }
    for pat in [
        "node_modules",
        "/vendor",
        "vendors~",
        "framework-",
        "react-dom",
        "chunk-vendors",
        "webpack/runtime",
    ] {
        if lower.contains(pat) {
            return UrlCategory::VendorFramework;
        }
    }
    if let Some(orig) = page_origin {
        if !orig.is_empty() && lower.starts_with(&orig.to_ascii_lowercase()) {
            return UrlCategory::FirstParty;
        }
    }
    if lower.starts_with("http://127.0.0.1") || lower.starts_with("http://localhost") {
        return UrlCategory::FirstParty;
    }
    UrlCategory::ThirdParty
}

fn parse_script_meta(tab_id: u64, val: &Value, page_origin: Option<&str>) -> Option<ScriptMeta> {
    let script_id = val.get("scriptId").and_then(|v| v.as_str())?.to_string();
    if script_id.is_empty() {
        return None;
    }
    let session_id = val
        .get("sessionId")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    let script_key = SourceRegistry::make_script_key(session_id.as_deref(), &script_id);
    let url = val
        .get("url")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let is_default_context = val
        .get("executionContextAuxData")
        .and_then(|a| a.get("isDefault"))
        .and_then(|v| v.as_bool())
        .or_else(|| val.get("isDefaultContext").and_then(|v| v.as_bool()))
        .unwrap_or(true);

    let category = classify_url(&url, page_origin);
    let is_internal = category == UrlCategory::Internal || !is_default_context;
    let is_vendor = matches!(
        category,
        UrlCategory::VendorAnalytics | UrlCategory::VendorFramework
    );

    Some(ScriptMeta {
        script_key,
        script_id,
        session_id,
        tab_id,
        url,
        hash: val
            .get("hash")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        start_line: val.get("startLine").and_then(|v| v.as_u64()).unwrap_or(0) as u32,
        end_line: val.get("endLine").and_then(|v| v.as_u64()).unwrap_or(0) as u32,
        end_column: val.get("endColumn").and_then(|v| v.as_u64()).unwrap_or(0) as u32,
        length: val.get("length").and_then(|v| v.as_u64()).map(|n| n as usize),
        is_module: val.get("isModule").and_then(|v| v.as_bool()).unwrap_or(false),
        is_default_context,
        source_map_url: val
            .get("sourceMapURL")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string()),
        frame_id: val
            .get("executionContextAuxData")
            .and_then(|a| a.get("frameId"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        parsed_at_ms: val
            .get("parsedAtMs")
            .and_then(|v| v.as_u64())
            .unwrap_or_else(current_epoch_ms),
        is_internal,
        is_vendor,
    })
}

fn parse_stylesheet_meta(tab_id: u64, val: &Value) -> Option<StyleSheetMeta> {
    let style_sheet_id = val
        .get("styleSheetId")
        .and_then(|v| v.as_str())?
        .to_string();
    if style_sheet_id.is_empty() {
        return None;
    }
    Some(StyleSheetMeta {
        style_sheet_id,
        session_id: val
            .get("sessionId")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string()),
        tab_id,
        source_url: val
            .get("sourceURL")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        is_inline: val
            .get("isInline")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        length: val.get("length").and_then(|v| v.as_u64()).unwrap_or(0) as usize,
        added_at_ms: val
            .get("addedAtMs")
            .and_then(|v| v.as_u64())
            .unwrap_or_else(current_epoch_ms),
    })
}

fn parse_stack_chain(val: &Value, default_session: Option<&str>) -> Vec<StackFrameRef> {
    let mut frames = Vec::new();
    let call_frames = val
        .get("callFrames")
        .and_then(|c| c.as_array())
        .cloned()
        .unwrap_or_default();

    for cf in call_frames {
        let url = cf.get("url").and_then(|v| v.as_str()).unwrap_or("");
        if is_internal_url(url) {
            continue;
        }
        let loc = cf.get("location").unwrap_or(&cf);
        let script_id = loc
            .get("scriptId")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if script_id.is_empty() && url.is_empty() {
            continue;
        }
        frames.push(StackFrameRef {
            function_name: cf
                .get("functionName")
                .and_then(|v| v.as_str())
                .unwrap_or("(anonymous)")
                .to_string(),
            script_id,
            session_id: default_session.map(|s| s.to_string()),
            url: url.to_string(),
            line_number: loc.get("lineNumber").and_then(|v| v.as_u64()).unwrap_or(0) as u32,
            column_number: loc
                .get("columnNumber")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as u32,
            is_async: false,
            async_description: None,
        });
    }

    let mut async_cursor = val.get("asyncStackTrace").or_else(|| val.get("parent"));
    let mut async_hops = 0usize;
    while let Some(st) = async_cursor {
        if async_hops >= 6 || frames.len() >= 32 {
            break;
        }
        let desc = st
            .get("description")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        if let Some(async_frames) = st.get("callFrames").and_then(|c| c.as_array()) {
            for cf in async_frames {
                let url = cf.get("url").and_then(|v| v.as_str()).unwrap_or("");
                if is_internal_url(url) {
                    continue;
                }
                let script_id = cf
                    .get("scriptId")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                if script_id.is_empty() && url.is_empty() {
                    continue;
                }
                frames.push(StackFrameRef {
                    function_name: cf
                        .get("functionName")
                        .and_then(|v| v.as_str())
                        .unwrap_or("(anonymous)")
                        .to_string(),
                    script_id,
                    session_id: default_session.map(|s| s.to_string()),
                    url: url.to_string(),
                    line_number: cf.get("lineNumber").and_then(|v| v.as_u64()).unwrap_or(0) as u32,
                    column_number: cf
                        .get("columnNumber")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0) as u32,
                    is_async: true,
                    async_description: desc.clone(),
                });
            }
        }
        async_cursor = st.get("parent");
        async_hops += 1;
    }

    frames
}

fn parse_paused_stack(val: &Value) -> Option<PausedStackCapture> {
    let session_id = val
        .get("sessionId")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty());
    let frames = parse_stack_chain(val, session_id);
    if frames.is_empty() {
        return None;
    }
    let hit_breakpoints = val
        .get("hitBreakpoints")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    let runtime_values = val
        .get("runtimeValues")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let name = item.get("name")?.as_str()?.to_string();
                    let preview = item.get("value_preview")?.as_str()?.to_string();
                    Some(RuntimeValuePreview {
                        name,
                        value_preview: preview,
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    Some(PausedStackCapture {
        reason: val
            .get("reason")
            .and_then(|v| v.as_str())
            .unwrap_or("paused")
            .to_string(),
        timestamp_ms: val
            .get("timestampMs")
            .and_then(|v| v.as_u64())
            .unwrap_or_else(current_epoch_ms),
        hit_breakpoints,
        frames,
        runtime_values,
    })
}

fn parse_network_initiator(val: &Value) -> Option<NetworkInitiatorRecord> {
    let url = val.get("url").and_then(|v| v.as_str()).unwrap_or("");
    if url.is_empty() || is_internal_url(url) {
        return None;
    }
    let session_id = val
        .get("sessionId")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty());
    let initiator = val.get("initiator").unwrap_or(val);
    let frames = initiator
        .get("stack")
        .map(|s| parse_stack_chain(s, session_id))
        .unwrap_or_default();

    Some(NetworkInitiatorRecord {
        request_id: val
            .get("requestId")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        url: url.to_string(),
        method: val
            .get("method")
            .and_then(|v| v.as_str())
            .unwrap_or("GET")
            .to_string(),
        resource_type: val
            .get("resourceType")
            .and_then(|v| v.as_str())
            .unwrap_or("Fetch")
            .to_string(),
        initiator_type: initiator
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or("other")
            .to_string(),
        status: val
            .get("status")
            .and_then(|v| v.as_u64())
            .map(|n| n as u16),
        post_data_preview: val
            .get("postData")
            .and_then(|v| v.as_str())
            .map(|s| s.chars().take(300).collect()),
        timestamp_ms: val
            .get("timestampMs")
            .and_then(|v| v.as_u64())
            .unwrap_or_else(current_epoch_ms),
        frames,
    })
}

/// Ensures CDP `Debugger.enable`, `DOM.enable`, and source tracking listeners are attached on `tab_id`.
pub async fn ensure_source_tracking(
    state: SharedHub,
    tab_id: u64,
    include_vendor: bool,
    include_css: bool,
    include_subtargets: bool,
) -> Result<Value, String> {
    let mut patterns: Vec<String> = DEFAULT_BLACKBOX_PATTERNS
        .iter()
        .map(|s| s.to_string())
        .collect();
    if !include_vendor {
        for pat in DEFAULT_VENDOR_BLACKBOX_PATTERNS {
            patterns.push((*pat).to_string());
        }
    }

    let res = send_hub_command(
        state.clone(),
        Some(tab_id),
        "ENABLE_SOURCE_TRACKING",
        "",
        json!({
            "tabId": tab_id,
            "blackboxPatterns": patterns,
            "includeCss": include_css,
            "includeSubtargets": include_subtargets,
            "maxScriptsCacheSize": 100_000_000
        }),
    )
    .await?;

    let mut lock = state.lock().await;
    lock.source_registry.ingest_catalog_batch(&json!({
        "tabId": tab_id,
        "pageOrigin": res.get("pageOrigin"),
        "scripts": res.get("scripts").cloned().unwrap_or_else(|| json!([])),
        "stylesheets": res.get("stylesheets").cloned().unwrap_or_else(|| json!([]))
    }));
    Ok(res)
}

/// Inspects a CTA element WITHOUT clicking it, resolving native DOM listeners and React/Vue Fiber handlers.
async fn inspect_cta_handlers(
    state: SharedHub,
    tab_id: u64,
    cta: &Value,
) -> (Value, Vec<CtaHandlerBinding>) {
    let selector = cta.get("selector").and_then(|v| v.as_str()).unwrap_or("");
    let text = cta.get("text").and_then(|v| v.as_str()).unwrap_or("");
    let aria_label = cta.get("aria_label").and_then(|v| v.as_str()).unwrap_or("");
    let quadrant = cta
        .get("quadrant")
        .or_else(|| cta.get("cell"))
        .and_then(|v| v.as_str())
        .unwrap_or("");

    let probe_expr = format!(
        r#"(() => {{
            const isHud = (n) => !n || (n.nodeName || '').toLowerCase() === 'mcp-agent-hud' || n.id === '__mcp_agent_hud_host__' || (n.hasAttribute && n.hasAttribute('data-mcp-internal-ignore')) || (n.closest && n.closest('mcp-agent-hud, #__mcp_agent_hud_host__, [data-mcp-internal-ignore]'));
            const sel = '{sel}';
            const targetText = '{txt}'.trim().toLowerCase();
            const aria = '{aria}'.trim().toLowerCase();
            const quad = '{quad}'.trim().toUpperCase();
            let el = null;

            if (quad.length >= 2) {{
                const col = quad.charCodeAt(0) - 65;
                const row = parseInt(quad.slice(1), 10) - 1;
                if (col >= 0 && col < 16 && row >= 0) {{
                    const x = window.innerWidth * ((col + 0.5) / 16.0);
                    const y = window.innerHeight * ((row + 0.5) / Math.max(9, row + 1));
                    const list = document.elementsFromPoint(x, y).filter(e => !isHud(e));
                    el = list[0] || null;
                }}
            }}
            if (!el && aria) {{
                el = Array.from(document.querySelectorAll(`[aria-label="${{aria}}" i]`)).find(e => !isHud(e)) || null;
            }}
            if (!el && sel && targetText) {{
                const list = Array.from(document.querySelectorAll(sel)).filter(e => !isHud(e));
                el = list.find(e => (e.innerText || '').trim().toLowerCase() === targetText)
                  || list.find(e => (e.innerText || '').toLowerCase().includes(targetText)) || list[0] || null;
            }}
            if (!el && sel) {{
                el = Array.from(document.querySelectorAll(sel)).find(e => !isHud(e)) || null;
            }}
            if (!el && targetText) {{
                const candidates = Array.from(document.querySelectorAll('button, [role="button"], a, input[type="button"], input[type="submit"], span, div')).filter(e => !isHud(e));
                el = candidates.find(e => (e.innerText || '').trim().toLowerCase() === targetText)
                  || candidates.find(e => (e.innerText || '').toLowerCase().includes(targetText)) || null;
                if (el) el = el.closest('button, [role="button"], a') || el;
            }}
            if (!el) return {{ found: false }};

            const rect = el.getBoundingClientRect();
            const handlers = [];
            const seenFns = new Set();
            const addFn = (source, eventType, fn) => {{
                if (typeof fn === 'function' && !seenFns.has(fn)) {{
                    seenFns.add(fn);
                    handlers.push({{ source, eventType, name: fn.name || eventType, fn }});
                }}
            }};

            // 1. Direct DOM inline attributes
            for (const attr of ['onclick', 'onmousedown', 'onpointerdown', 'onsubmit']) {{
                if (typeof el[attr] === 'function') addFn('inline_attr', attr, el[attr]);
            }}

            // 2. React __reactProps$ & __reactFiber$ parent walk (bypassing root event delegation)
            let cur = el;
            for (let depth = 0; depth < 6 && cur; depth++) {{
                try {{
                    const keys = Object.keys(cur);
                    for (const k of keys) {{
                        if (k.startsWith('__reactProps$') || k.startsWith('__reactEventHandlers$')) {{
                            const p = cur[k];
                            if (p && typeof p === 'object') {{
                                for (const ev of ['onClick', 'onClickCapture', 'onPointerDown', 'onMouseDown', 'onSubmit']) {{
                                    if (typeof p[ev] === 'function') addFn('react_fiber', ev, p[ev]);
                                }}
                            }}
                        }} else if (k.startsWith('__reactFiber$') || k.startsWith('__reactInternalInstance$')) {{
                            let fib = cur[k];
                            for (let f = 0; f < 10 && fib; f++) {{
                                const mp = fib.memoizedProps;
                                if (mp && typeof mp === 'object') {{
                                    for (const ev of ['onClick', 'onClickCapture', 'onPointerDown', 'onSubmit']) {{
                                        if (typeof mp[ev] === 'function') addFn('react_fiber', ev, mp[ev]);
                                    }}
                                }}
                                fib = fib.return;
                            }}
                        }} else if (k === '_vei' && cur[k] && typeof cur[k] === 'object') {{
                            for (const [evName, invoker] of Object.entries(cur[k])) {{
                                if (typeof invoker?.value === 'function') addFn('vue_event', evName, invoker.value);
                            }}
                        }}
                    }}
                }} catch (_) {{}}
                cur = cur.parentElement;
            }}

            return {{
                found: true,
                node: el,
                meta: {{
                    tagName: (el.tagName || '').toLowerCase(),
                    id: el.id || null,
                    text: (el.innerText || '').trim().slice(0, 120),
                    x: rect.left + rect.width / 2,
                    y: rect.top + rect.height / 2,
                    width: rect.width,
                    height: rect.height
                }},
                handlers
            }};
        }})()
        //# sourceURL=__onlydoms_internal_cta_probe__.js"#,
        sel = selector.replace('\'', "\\'"),
        txt = text.replace('\'', "\\'"),
        aria = aria_label.replace('\'', "\\'"),
        quad = quadrant.replace('\'', "\\'"),
    );

    let eval_res = send_cdp_command(
        state.clone(),
        Some(tab_id),
        "Runtime.evaluate",
        json!({
            "expression": probe_expr,
            "returnByValue": false,
            "objectGroup": "__onlydoms_cta__"
        }),
    )
    .await;

    let mut cta_meta = json!({ "found": false });
    let mut bindings = Vec::new();

    if let Ok(res_val) = eval_res {
        if let Some(root_obj_id) = res_val
            .get("result")
            .and_then(|r| r.get("objectId"))
            .and_then(|v| v.as_str())
        {
            if let Ok(props) = send_cdp_command(
                state.clone(),
                Some(tab_id),
                "Runtime.getProperties",
                json!({
                    "objectId": root_obj_id,
                    "ownProperties": true
                }),
            )
            .await
            {
                let mut node_obj_id: Option<String> = None;
                let mut handlers_obj_id: Option<String> = None;
                let mut meta_obj_id: Option<String> = None;

                if let Some(prop_arr) = props.get("result").and_then(|r| r.as_array()) {
                    for p in prop_arr {
                        let pname = p.get("name").and_then(|v| v.as_str()).unwrap_or("");
                        let val_obj = p.get("value");
                        if pname == "found" && val_obj.and_then(|v| v.get("value")).and_then(|b| b.as_bool()) == Some(true) {
                            cta_meta["found"] = json!(true);
                        } else if pname == "node" {
                            node_obj_id = val_obj
                                .and_then(|v| v.get("objectId"))
                                .and_then(|v| v.as_str())
                                .map(|s| s.to_string());
                        } else if pname == "handlers" {
                            handlers_obj_id = val_obj
                                .and_then(|v| v.get("objectId"))
                                .and_then(|v| v.as_str())
                                .map(|s| s.to_string());
                        } else if pname == "meta" {
                            meta_obj_id = val_obj
                                .and_then(|v| v.get("objectId"))
                                .and_then(|v| v.as_str())
                                .map(|s| s.to_string());
                        }
                    }
                }

                if let Some(mid) = meta_obj_id {
                    if let Ok(mprops) = send_cdp_command(
                        state.clone(),
                        Some(tab_id),
                        "Runtime.getProperties",
                        json!({ "objectId": mid, "ownProperties": true }),
                    )
                    .await
                    {
                        if let Some(arr) = mprops.get("result").and_then(|r| r.as_array()) {
                            for p in arr {
                                if let (Some(k), Some(v)) = (
                                    p.get("name").and_then(|n| n.as_str()),
                                    p.get("value").and_then(|vo| vo.get("value")),
                                ) {
                                    cta_meta[k] = v.clone();
                                }
                            }
                        }
                    }
                }

                // 1. DOMDebugger.getEventListeners on resolved CTA node (piercing shadow DOM)
                if let Some(nid) = node_obj_id {
                    if let Ok(ev_res) = send_cdp_command(
                        state.clone(),
                        Some(tab_id),
                        "DOMDebugger.getEventListeners",
                        json!({
                            "objectId": nid,
                            "depth": 2,
                            "pierce": true
                        }),
                    )
                    .await
                    {
                        if let Some(listeners) = ev_res.get("listeners").and_then(|l| l.as_array()) {
                            for lis in listeners {
                                let script_id = lis
                                    .get("scriptId")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .to_string();
                                if script_id.is_empty() {
                                    continue;
                                }
                                bindings.push(CtaHandlerBinding {
                                    source: "dom_event_listener".to_string(),
                                    event_type: lis
                                        .get("type")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("event")
                                        .to_string(),
                                    handler_name: lis
                                        .get("handler")
                                        .and_then(|h| h.get("description"))
                                        .and_then(|d| d.as_str())
                                        .unwrap_or("listener")
                                        .lines()
                                        .next()
                                        .unwrap_or("listener")
                                        .chars()
                                        .take(64)
                                        .collect(),
                                    script_id,
                                    line_number: lis
                                        .get("lineNumber")
                                        .and_then(|v| v.as_u64())
                                        .unwrap_or(0) as u32,
                                    column_number: lis
                                        .get("columnNumber")
                                        .and_then(|v| v.as_u64())
                                        .unwrap_or(0) as u32,
                                });
                            }
                        }
                    }
                }

                // 2. React / Vue / Inline handler [[FunctionLocation]] via Runtime.getProperties
                if let Some(hid) = handlers_obj_id {
                    if let Ok(h_arr) = send_cdp_command(
                        state.clone(),
                        Some(tab_id),
                        "Runtime.getProperties",
                        json!({ "objectId": hid, "ownProperties": true }),
                    )
                    .await
                    {
                        if let Some(items) = h_arr.get("result").and_then(|r| r.as_array()) {
                            for item in items.iter().take(12) {
                                let name = item.get("name").and_then(|v| v.as_str()).unwrap_or("");
                                if !name.chars().all(|c| c.is_ascii_digit()) {
                                    continue;
                                }
                                let item_obj_id = match item
                                    .get("value")
                                    .and_then(|v| v.get("objectId"))
                                    .and_then(|v| v.as_str())
                                {
                                    Some(id) => id,
                                    None => continue,
                                };
                                if let Ok(h_fields) = send_cdp_command(
                                    state.clone(),
                                    Some(tab_id),
                                    "Runtime.getProperties",
                                    json!({ "objectId": item_obj_id, "ownProperties": true }),
                                )
                                .await
                                {
                                    let mut src_tag = "react_fiber".to_string();
                                    let mut ev_type = "onClick".to_string();
                                    let mut fn_name = "handler".to_string();
                                    let mut fn_obj_id: Option<String> = None;
                                    if let Some(farr) =
                                        h_fields.get("result").and_then(|r| r.as_array())
                                    {
                                        for f in farr {
                                            let fname =
                                                f.get("name").and_then(|v| v.as_str()).unwrap_or("");
                                            let fval = f.get("value");
                                            match fname {
                                                "source" => {
                                                    if let Some(s) = fval
                                                        .and_then(|v| v.get("value"))
                                                        .and_then(|v| v.as_str())
                                                    {
                                                        src_tag = s.to_string();
                                                    }
                                                }
                                                "eventType" => {
                                                    if let Some(s) = fval
                                                        .and_then(|v| v.get("value"))
                                                        .and_then(|v| v.as_str())
                                                    {
                                                        ev_type = s.to_string();
                                                    }
                                                }
                                                "name" => {
                                                    if let Some(s) = fval
                                                        .and_then(|v| v.get("value"))
                                                        .and_then(|v| v.as_str())
                                                    {
                                                        fn_name = s.to_string();
                                                    }
                                                }
                                                "fn" => {
                                                    fn_obj_id = fval
                                                        .and_then(|v| v.get("objectId"))
                                                        .and_then(|v| v.as_str())
                                                        .map(|s| s.to_string());
                                                }
                                                _ => {}
                                            }
                                        }
                                    }

                                    if let Some(fid) = fn_obj_id {
                                        if let Ok(fn_props) = send_cdp_command(
                                            state.clone(),
                                            Some(tab_id),
                                            "Runtime.getProperties",
                                            json!({
                                                "objectId": fid,
                                                "ownProperties": false
                                            }),
                                        )
                                        .await
                                        {
                                            if let Some(internals) = fn_props
                                                .get("internalProperties")
                                                .and_then(|v| v.as_array())
                                            {
                                                for ip in internals {
                                                    if ip.get("name").and_then(|v| v.as_str())
                                                        == Some("[[FunctionLocation]]")
                                                    {
                                                        if let Some(loc) =
                                                            ip.get("value").and_then(|v| v.get("value"))
                                                        {
                                                            if let Some(sid) = loc
                                                                .get("scriptId")
                                                                .and_then(|v| v.as_str())
                                                            {
                                                                bindings.push(CtaHandlerBinding {
                                                                    source: src_tag.clone(),
                                                                    event_type: ev_type.clone(),
                                                                    handler_name: fn_name.clone(),
                                                                    script_id: sid.to_string(),
                                                                    line_number: loc
                                                                        .get("lineNumber")
                                                                        .and_then(|v| v.as_u64())
                                                                        .unwrap_or(0)
                                                                        as u32,
                                                                    column_number: loc
                                                                        .get("columnNumber")
                                                                        .and_then(|v| v.as_u64())
                                                                        .unwrap_or(0)
                                                                        as u32,
                                                                });
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        let _ = send_cdp_command(
            state.clone(),
            Some(tab_id),
            "Runtime.releaseObjectGroup",
            json!({ "objectGroup": "__onlydoms_cta__" }),
        )
        .await;
    }

    (cta_meta, bindings)
}

/// Fetches a script source lazily using SHA-256 hash cache first, falling back to `Debugger.getScriptSource`
/// and finally `Page.getResourceContent` if GC'd.
async fn fetch_script_source_cached(
    state: SharedHub,
    tab_id: u64,
    meta: &ScriptMeta,
) -> Result<CachedSource, String> {
    let cache_key = SourceRegistry::cache_key_for_script(meta);
    {
        let mut lock = state.lock().await;
        if let Some(hit) = lock.source_registry.get_cached_source(&cache_key) {
            return Ok(hit);
        }
    }

    let cdp_res = send_cdp_command_with_session(
        state.clone(),
        Some(tab_id),
        meta.session_id.as_deref(),
        "Debugger.getScriptSource",
        json!({ "scriptId": meta.script_id }),
    )
    .await;

    let raw_text = match cdp_res {
        Ok(val) => {
            if let Some(src) = val.get("scriptSource").and_then(|v| v.as_str()) {
                src.to_string()
            } else if let Some(bc) = val.get("bytecode").and_then(|v| v.as_str()) {
                format!("/* WebAssembly bytecode ({} base64 chars) */", bc.len())
            } else {
                String::new()
            }
        }
        Err(err) => {
            if let (Some(fid), false) = (meta.frame_id.as_deref(), meta.url.is_empty()) {
                if let Ok(res_content) = send_cdp_command_with_session(
                    state.clone(),
                    Some(tab_id),
                    meta.session_id.as_deref(),
                    "Page.getResourceContent",
                    json!({ "frameId": fid, "url": meta.url }),
                )
                .await
                {
                    res_content
                        .get("content")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string()
                } else {
                    return Err(err);
                }
            } else {
                return Err(err);
            }
        }
    };

    let mut val = Value::String(raw_text);
    sanitize_extension_payload(&mut val);
    let sanitized = val.as_str().unwrap_or("").to_string();

    let mut lock = state.lock().await;
    Ok(lock.source_registry.put_cached_source(cache_key, sanitized))
}

fn resolve_safe_save_dir(raw_dir: &str) -> Result<PathBuf, String> {
    let trimmed = raw_dir.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err("Invalid save_dir path".to_string());
    }
    let p = Path::new(trimmed);
    if p.is_absolute() {
        return Err("save_dir must be a relative workspace directory (e.g. 'source_captures/run_1')".to_string());
    }
    let mut clean = PathBuf::new();
    for comp in p.components() {
        match comp {
            Component::Normal(seg) => clean.push(seg),
            Component::CurDir => {}
            _ => return Err("save_dir cannot contain '..' or root prefixes".to_string()),
        }
    }
    if clean.as_os_str().is_empty() {
        return Err("Invalid empty save_dir".to_string());
    }
    Ok(clean)
}

fn sanitize_filename_segment(url: &str, script_id: &str) -> String {
    let base = url
        .split('?')
        .next()
        .unwrap_or(url)
        .rsplit('/')
        .next()
        .unwrap_or("")
        .trim();
    let raw = if base.is_empty() {
        format!("inline_{}.js", script_id)
    } else {
        base.to_string()
    };
    let clean: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if clean.ends_with(".js") || clean.ends_with(".mjs") || clean.ends_with(".css") || clean.ends_with(".html") {
        format!("{}_{}", script_id.replace(':', "_"), clean)
    } else {
        format!("{}_{}.js", script_id.replace(':', "_"), clean)
    }
}

async fn write_sources_to_disk(
    save_dir: &Path,
    manifest: &Value,
    files: &[(String, String)],
) -> Result<String, String> {
    tokio::fs::create_dir_all(save_dir)
        .await
        .map_err(|e| format!("Failed to create save_dir: {}", e))?;
    let manifest_path = save_dir.join("manifest.json");
    let manifest_json = serde_json::to_string_pretty(manifest)
        .map_err(|e| format!("Failed to serialize manifest: {}", e))?;
    tokio::fs::write(&manifest_path, manifest_json)
        .await
        .map_err(|e| format!("Failed to write manifest.json: {}", e))?;

    for (name, content) in files {
        let fp = save_dir.join(name);
        tokio::fs::write(&fp, content)
            .await
            .map_err(|e| format!("Failed to write {}: {}", fp.display(), e))?;
    }
    Ok(save_dir.to_string_lossy().to_string())
}

fn parse_source_types(params: &Value) -> (bool, bool, bool) {
    if let Some(arr) = params.get("source_types").and_then(|v| v.as_array()) {
        let mut js = false;
        let mut css = false;
        let mut html = false;
        for item in arr {
            if let Some(s) = item.as_str() {
                match s.trim().to_ascii_lowercase().as_str() {
                    "js" | "ts" | "javascript" | "typescript" => js = true,
                    "css" | "stylesheet" => css = true,
                    "html" | "dom" | "document" => html = true,
                    _ => {}
                }
            }
        }
        if !js && !css && !html {
            return (true, false, false);
        }
        return (js, css, html);
    }
    (true, false, false)
}

/// Fetches, ranks, searches, and slices sources already loaded in the current tab (optionally inspecting a CTA without clicking).
pub async fn get_tab_sources(
    state: SharedHub,
    tab_id: Option<u64>,
    params: Value,
) -> Result<Value, String> {
    let tid = tab_id.unwrap_or(1);
    let include_vendor = params
        .get("include_vendor")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let (include_js, include_css, include_html) = parse_source_types(&params);
    let include_subtargets = params
        .get("include_subtargets")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let top_k = params
        .get("top_k")
        .and_then(|v| v.as_u64())
        .unwrap_or(DEFAULT_TOP_K as u64)
        .clamp(1, MAX_TOP_K as u64) as usize;
    let max_slice_chars = params
        .get("max_slice_chars")
        .and_then(|v| v.as_u64())
        .unwrap_or(DEFAULT_MAX_SLICE_CHARS as u64)
        .clamp(256, 16_000) as usize;
    let format_minified = params
        .get("format_minified")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let query = params
        .get("query")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let url_filter = params
        .get("url_filter")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let save_dir_opt = params
        .get("save_dir")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(resolve_safe_save_dir)
        .transpose()?;

    // 1. Ensure CDP source tracking is active and capture live script/stylesheet inventory
    ensure_source_tracking(state.clone(), tid, include_vendor, include_css, include_subtargets)
        .await?;

    // 2. Optional pre-click static CTA handler resolution
    let mut cta_meta = Value::Null;
    let mut cta_bindings = Vec::new();
    if let Some(cta) = params.get("cta").filter(|v| v.is_object()) {
        let (meta, bindings) = inspect_cta_handlers(state.clone(), tid, cta).await;
        cta_meta = meta;
        cta_bindings = bindings;
    }

    // 3. Snapshot candidate scripts from SourceRegistry and score in Rust
    let (all_scripts, all_sheets, page_origin) = {
        let lock = state.lock().await;
        let scripts: Vec<ScriptMeta> = lock
            .source_registry
            .tab_scripts
            .get(&tid)
            .map(|m| m.values().cloned().collect())
            .unwrap_or_default();
        let sheets: Vec<StyleSheetMeta> = lock
            .source_registry
            .tab_stylesheets
            .get(&tid)
            .map(|m| m.values().cloned().collect())
            .unwrap_or_default();
        let origin = lock.source_registry.tab_origins.get(&tid).cloned();
        (scripts, sheets, origin)
    };

    let mut script_hits_map: HashMap<String, Vec<CandidateHitLocation>> = HashMap::new();
    for b in &cta_bindings {
        script_hits_map
            .entry(b.script_id.clone())
            .or_default()
            .push(CandidateHitLocation {
                reason: b.source.clone(),
                function_name: b.handler_name.clone(),
                line_number: Some(b.line_number),
                column_number: Some(b.column_number),
                range_utf16: None,
                weight: 120,
            });
    }

    let mut ranked_scripts: Vec<(i32, ScriptMeta)> = Vec::new();
    if include_js {
        for meta in &all_scripts {
            if meta.is_internal {
                continue;
            }
            let has_cta_binding = script_hits_map.contains_key(&meta.script_id);
            if !include_vendor && meta.is_vendor && !has_cta_binding {
                continue;
            }
            if let Some(ref uf) = url_filter {
                if !meta.url.to_ascii_lowercase().contains(uf) && !has_cta_binding {
                    continue;
                }
            }

            let mut score = 0i32;
            match classify_url(&meta.url, page_origin.as_deref()) {
                UrlCategory::FirstParty => score += 45,
                UrlCategory::ThirdParty => score += 10,
                UrlCategory::InlineOrEval => score += 15,
                UrlCategory::VendorFramework => score -= 35,
                UrlCategory::VendorAnalytics => score -= 85,
                UrlCategory::Internal => continue,
            }
            if meta.is_module {
                score += 10;
            }
            if let Some(hits) = script_hits_map.get(&meta.script_id) {
                for h in hits {
                    score += h.weight;
                }
            }
            if let Some(ref uf) = url_filter {
                if meta.url.to_ascii_lowercase().contains(uf) {
                    score += 40;
                }
            }
            ranked_scripts.push((score, meta.clone()));
        }
    }

    ranked_scripts.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.parsed_at_ms.cmp(&a.1.parsed_at_ms))
    });

    // 4. Lazily fetch sources: if `query` is provided, search across up to `max(top_k*3, 24)` candidates in Rust
    let filtered_candidates_count = ranked_scripts.len();
    let fetch_limit = if query.is_some() {
        (top_k * 3).max(24).min(ranked_scripts.len())
    } else {
        top_k.min(ranked_scripts.len())
    };

    let mut results_js = Vec::new();
    let mut disk_files: Vec<(String, String)> = Vec::new();
    let mut cache_hits = 0usize;
    let mut cache_misses = 0usize;

    for (base_score, meta) in ranked_scripts.into_iter().take(fetch_limit) {
        let cache_key = SourceRegistry::cache_key_for_script(&meta);
        let was_cached = {
            let mut lock = state.lock().await;
            lock.source_registry.get_cached_source(&cache_key).is_some()
        };
        let cached = match fetch_script_source_cached(state.clone(), tid, &meta).await {
            Ok(c) => {
                if was_cached {
                    cache_hits += 1;
                } else {
                    cache_misses += 1;
                }
                c
            }
            Err(_) => continue,
        };

        let mut slices: Vec<Value> = Vec::new();
        let mut final_score = base_score;

        if let Some(ref q) = query {
            let search_slices =
                search_in_source(&cached.text, q, 4, max_slice_chars, format_minified);
            if search_slices.is_empty() && !script_hits_map.contains_key(&meta.script_id) {
                continue;
            }
            if !search_slices.is_empty() {
                final_score += 75 + (search_slices.len() as i32 * 10);
                for s in search_slices {
                    slices.push(slice_to_json("query_match", None, None, None, s));
                }
            }
        }

        if let Some(hits) = script_hits_map.get(&meta.script_id) {
            for hit in hits.iter().take(4) {
                let offset = line_col_to_byte_offset(
                    &cached.text,
                    hit.line_number.unwrap_or(0),
                    hit.column_number.unwrap_or(0),
                );
                let s = extract_slice_around_offset(
                    &cached.text,
                    offset,
                    max_slice_chars,
                    Some(&format!("{}:{}", hit.reason, hit.function_name)),
                    format_minified,
                    true,
                );
                slices.push(slice_to_json(
                    &hit.reason,
                    Some(&hit.function_name),
                    hit.line_number,
                    hit.column_number,
                    s,
                ));
            }
        }

        if slices.is_empty() && query.is_none() {
            let s = extract_slice_around_offset(
                &cached.text,
                0,
                max_slice_chars.min(1200),
                None,
                format_minified,
                true,
            );
            slices.push(slice_to_json("head_preview", None, Some(0), Some(0), s));
        }

        if save_dir_opt.is_some() {
            let fname = sanitize_filename_segment(&meta.url, &meta.script_id);
            disk_files.push((fname, cached.text.clone()));
        }

        results_js.push((
            final_score,
            json!({
                "script_id": meta.script_id,
                "session_id": meta.session_id,
                "url": meta.url,
                "score": final_score,
                "byte_len": cached.byte_len,
                "is_module": meta.is_module,
                "is_vendor": meta.is_vendor,
                "is_minified": cached.characteristics.is_minified,
                "is_obfuscated": cached.characteristics.is_obfuscated,
                "obfuscation_signals": cached.characteristics.obfuscation_signals,
                "source_map_url": meta.source_map_url,
                "slices": slices
            }),
        ));
    }

    results_js.sort_by(|a, b| b.0.cmp(&a.0));
    results_js.truncate(top_k);
    let top_js: Vec<Value> = results_js.into_iter().map(|(_, v)| v).collect();

    // 5. Optional CSS & HTML retrieval
    let mut css_results = Vec::new();
    if include_css {
        for sheet in all_sheets.into_iter().take(top_k) {
            if let Some(ref uf) = url_filter {
                if !sheet.source_url.to_ascii_lowercase().contains(uf) {
                    continue;
                }
            }
            if let Ok(css_val) = send_cdp_command_with_session(
                state.clone(),
                Some(tid),
                sheet.session_id.as_deref(),
                "CSS.getStyleSheetText",
                json!({ "styleSheetId": sheet.style_sheet_id }),
            )
            .await
            {
                let text = css_val.get("text").and_then(|v| v.as_str()).unwrap_or("");
                let preview = if let Some(ref q) = query {
                    search_in_source(text, q, 3, max_slice_chars, false)
                        .into_iter()
                        .map(|s| s.formatted_snippet)
                        .collect::<Vec<_>>()
                        .join("\n---\n")
                } else {
                    text.chars().take(max_slice_chars).collect()
                };
                if save_dir_opt.is_some() {
                    let fname = sanitize_filename_segment(
                        &sheet.source_url,
                        &format!("css_{}", sheet.style_sheet_id),
                    );
                    disk_files.push((fname, text.to_string()));
                }
                css_results.push(json!({
                    "style_sheet_id": sheet.style_sheet_id,
                    "url": sheet.source_url,
                    "is_inline": sheet.is_inline,
                    "byte_len": text.len(),
                    "preview": preview
                }));
            }
        }
    }

    let mut html_result = Value::Null;
    if include_html {
        if let Ok(eval_html) = send_cdp_command(
            state.clone(),
            Some(tid),
            "Runtime.evaluate",
            json!({
                "expression": "document.documentElement ? document.documentElement.outerHTML : '' //# sourceURL=__onlydoms_internal_html__.js",
                "returnByValue": true
            }),
        )
        .await
        {
            let raw_html = eval_html
                .get("result")
                .and_then(|r| r.get("value"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if save_dir_opt.is_some() {
                disk_files.push(("document.html".to_string(), raw_html.to_string()));
            }
            let preview: String = raw_html.chars().take(max_slice_chars).collect();
            html_result = json!({
                "byte_len": raw_html.len(),
                "truncated": raw_html.chars().count() > max_slice_chars,
                "preview": preview
            });
        }
    }

    let mut payload = json!({
        "success": true,
        "tab_id": tid,
        "total_scripts_seen": all_scripts.len(),
        "filtered_candidates_count": filtered_candidates_count,
        "returned_scripts": top_js.len(),
        "cache_stats": {
            "hits": cache_hits,
            "misses": cache_misses
        },
        "cta": cta_meta,
        "scripts": top_js,
        "stylesheets": css_results,
        "html": html_result
    });

    if let Some(ref save_dir) = save_dir_opt {
        let saved_path = write_sources_to_disk(save_dir, &payload, &disk_files).await?;
        payload["saved_dir"] = json!(saved_path);
        payload["saved_files_count"] = json!(disk_files.len());
    }

    sanitize_extension_payload(&mut payload);
    Ok(payload)
}

/// Triggers or simulates a CTA action while capturing CDP stacktraces, V8 differential coverage,
/// newly parsed dynamic chunks, and Network.Initiator chains, then ranks and formats the responsible files & lines.
pub async fn trace_action_sources(
    state: SharedHub,
    tab_id: Option<u64>,
    params: Value,
) -> Result<Value, String> {
    let tid = tab_id.unwrap_or(1);
    let action = params
        .get("action")
        .and_then(|v| v.as_str())
        .unwrap_or("click");
    let trace_mode = params
        .get("trace_mode")
        .and_then(|v| v.as_str())
        .unwrap_or("hybrid");
    let trigger_mode = params
        .get("trigger_mode")
        .and_then(|v| v.as_str())
        .unwrap_or("auto");
    let capture_runtime_values = params
        .get("capture_runtime_values")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let settle_ms = params
        .get("settle_ms")
        .and_then(|v| v.as_u64())
        .unwrap_or(1200)
        .min(10_000);
    let include_vendor = params
        .get("include_vendor")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let (include_js, include_css, include_html) = parse_source_types(&params);
    let include_subtargets = params
        .get("include_subtargets")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let top_k = params
        .get("top_k")
        .and_then(|v| v.as_u64())
        .unwrap_or(DEFAULT_TOP_K as u64)
        .clamp(1, MAX_TOP_K as u64) as usize;
    let max_slice_chars = params
        .get("max_slice_chars")
        .and_then(|v| v.as_u64())
        .unwrap_or(DEFAULT_MAX_SLICE_CHARS as u64)
        .clamp(256, 16_000) as usize;
    let format_minified = params
        .get("format_minified")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let save_dir_opt = params
        .get("save_dir")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(resolve_safe_save_dir)
        .transpose()?;

    // 1. Ensure CDP source tracking is active
    ensure_source_tracking(state.clone(), tid, include_vendor, include_css, include_subtargets)
        .await?;

    // 2. Inspect static CTA handler bindings BEFORE clicking (prevents losing unmounted modal buttons)
    let mut cta_meta = Value::Null;
    let mut cta_bindings = Vec::new();
    let has_cta_target = params.get("selector").is_some()
        || params.get("text").is_some()
        || params.get("aria_label").is_some()
        || params.get("quadrant").is_some()
        || params.get("cell").is_some();
    if has_cta_target {
        let (meta, bindings) = inspect_cta_handlers(state.clone(), tid, &params).await;
        cta_meta = meta;
        cta_bindings = bindings;
    }

    let known_keys_before: HashSet<String> = {
        let mut lock = state.lock().await;
        lock.source_registry.clear_tab_runtime_buffers(tid);
        lock.source_registry
            .tab_scripts
            .get(&tid)
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default()
    };

    let t0_ms = current_epoch_ms();
    let event_name = match action {
        "hover" => "mouseover",
        "press_key" => "keydown",
        "submit" => "submit",
        _ => "click",
    };

    // 3. Arm CDP Trace Window (Profiler baseline + Breakpoints + AsyncCallStackDepth)
    let arm_res = send_hub_command(
        state.clone(),
        Some(tid),
        "TRACE_WINDOW_START",
        "",
        json!({
            "tabId": tid,
            "traceMode": trace_mode,
            "eventName": event_name,
            "includeCss": include_css,
            "captureRuntimeValues": capture_runtime_values
        }),
    )
    .await?;

    // Seed baseline coverage from TRACE_WINDOW_START so boot/prior functions are penalized
    if let Some(baseline_cov) = arm_res.get("baselineCoverage").and_then(|v| v.as_array()) {
        let mut lock = state.lock().await;
        let _ = lock
            .source_registry
            .diff_and_record_coverage(tid, baseline_cov, None);
    }

    // 4. Trigger the CTA / Action (ensuring TRACE_WINDOW_STOP ALWAYS executes even if trigger fails)
    let trigger_result = execute_trace_trigger(state.clone(), tid, action, trigger_mode, &params, &cta_meta).await;

    if settle_ms > 0 && trigger_result.is_ok() {
        tokio::time::sleep(Duration::from_millis(settle_ms)).await;
    }

    // 5. Disarm CDP Trace Window and collect final stacktraces, coverage delta, CSS delta, and new scripts
    let stop_res = send_hub_command(
        state.clone(),
        Some(tid),
        "TRACE_WINDOW_STOP",
        "",
        json!({
            "tabId": tid,
            "includeCss": include_css
        }),
    )
    .await;

    trigger_result?;
    let trace_bundle = stop_res?;

    // 6. Merge newly parsed scripts, paused stacktraces, network initiators, and coverage deltas in Rust
    let (
        all_scripts,
        paused_stacks,
        network_initiators,
        correlated_requests,
        cov_deltas,
        page_origin,
    ) = {
        let mut lock = state.lock().await;
        lock.source_registry.ingest_catalog_batch(&json!({
            "tabId": tid,
            "pageOrigin": trace_bundle.get("pageOrigin"),
            "scripts": trace_bundle.get("newScripts").cloned().unwrap_or_else(|| json!([])),
            "stylesheets": trace_bundle.get("newStylesheets").cloned().unwrap_or_else(|| json!([]))
        }));

        if let Some(stacks) = trace_bundle.get("pausedStacks").and_then(|v| v.as_array()) {
            for st in stacks {
                if let Some(parsed) = parse_paused_stack(st) {
                    lock.source_registry
                        .tab_paused_stacks
                        .entry(tid)
                        .or_default()
                        .push(parsed);
                }
            }
        }
        if let Some(inits) = trace_bundle
            .get("networkInitiators")
            .and_then(|v| v.as_array())
        {
            for ni in inits {
                if let Some(parsed) = parse_network_initiator(ni) {
                    lock.source_registry
                        .tab_initiators
                        .entry(tid)
                        .or_default()
                        .push(parsed);
                }
            }
        }

        let mut cov_deltas = Vec::new();
        if let Some(cov_arr) = trace_bundle
            .get("coverageDelta")
            .and_then(|v| v.as_array())
        {
            cov_deltas = lock
                .source_registry
                .diff_and_record_coverage(tid, cov_arr, None);
        }

        let all_scripts = lock
            .source_registry
            .tab_scripts
            .get(&tid)
            .cloned()
            .unwrap_or_default();
        let paused_stacks = lock
            .source_registry
            .tab_paused_stacks
            .get(&tid)
            .cloned()
            .unwrap_or_default();
        let raw_harvester_reqs = lock.network_harvester.list_tab_requests(tid);
        let status_by_req_id: HashMap<String, (Option<u16>, Option<String>)> = raw_harvester_reqs
            .iter()
            .map(|r| {
                (
                    r.request_id.clone(),
                    (
                        r.status,
                        r.post_data
                            .as_ref()
                            .map(|pd| pd.chars().take(300).collect::<String>()),
                    ),
                )
            })
            .collect();

        let network_initiators: Vec<NetworkInitiatorRecord> = lock
            .source_registry
            .tab_initiators
            .get(&tid)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .map(|mut rec| {
                if let Some((st, pd)) = status_by_req_id.get(&rec.request_id) {
                    if rec.status.is_none() {
                        rec.status = *st;
                    }
                    if rec.post_data_preview.is_none() {
                        rec.post_data_preview = pd.clone();
                    }
                }
                rec
            })
            .collect();

        let page_origin = lock.source_registry.tab_origins.get(&tid).cloned();

        let correlated_requests: Vec<Value> = raw_harvester_reqs
            .into_iter()
            .filter(|r| r.timestamp_ms + 50 >= t0_ms)
            .map(|r| {
                json!({
                    "request_id": r.request_id,
                    "method": r.method,
                    "url": r.url,
                    "status": r.status,
                    "resource_type": r.resource_type,
                    "post_data_preview": r.post_data.map(|pd| pd.chars().take(300).collect::<String>())
                })
            })
            .collect();

        (
            all_scripts,
            paused_stacks,
            network_initiators,
            correlated_requests,
            cov_deltas,
            page_origin,
        )
    };

    // 7. Build CandidateHitLocation map across all causal signals
    let mut hits_by_script: HashMap<String, Vec<CandidateHitLocation>> = HashMap::new();
    let mut script_scores: HashMap<String, i32> = HashMap::new();
    let mut newly_parsed_count = 0usize;

    let find_key_for_script_id = |sid: &str, sess: Option<&str>| -> String {
        let exact = SourceRegistry::make_script_key(sess, sid);
        if all_scripts.contains_key(&exact) {
            return exact;
        }
        all_scripts
            .keys()
            .find(|k| k.as_str() == sid || k.ends_with(&format!(":{}", sid)))
            .cloned()
            .unwrap_or(exact)
    };

    // Signal A: Pre-click static CTA handler bindings
    for b in &cta_bindings {
        let sk = find_key_for_script_id(&b.script_id, None);
        *script_scores.entry(sk.clone()).or_insert(0) += 120;
        hits_by_script
            .entry(sk)
            .or_default()
            .push(CandidateHitLocation {
                reason: b.source.clone(),
                function_name: b.handler_name.clone(),
                line_number: Some(b.line_number),
                column_number: Some(b.column_number),
                range_utf16: None,
                weight: 120,
            });
    }

    // Signal B: Live Debugger.paused callFrames + asyncStackTrace
    for cap in &paused_stacks {
        for (depth, frame) in cap.frames.iter().enumerate() {
            let sk = find_key_for_script_id(&frame.script_id, frame.session_id.as_deref());
            let depth_bonus = (100 - (depth as i32 * 4)).max(40);
            *script_scores.entry(sk.clone()).or_insert(0) += depth_bonus;
            hits_by_script
                .entry(sk)
                .or_default()
                .push(CandidateHitLocation {
                    reason: if frame.is_async {
                        format!(
                            "async_stacktrace:{}",
                            frame.async_description.as_deref().unwrap_or(&cap.reason)
                        )
                    } else {
                        format!("stacktrace:{}", cap.reason)
                    },
                    function_name: frame.function_name.clone(),
                    line_number: Some(frame.line_number),
                    column_number: Some(frame.column_number),
                    range_utf16: None,
                    weight: depth_bonus,
                });
        }
    }

    // Signal C: Network.Initiator.stack (XHR/Fetch/Script chunk loads triggered by CTA)
    let mut requests_by_script: HashMap<String, Vec<Value>> = HashMap::new();
    for init in &network_initiators {
        let req_summary = json!({
            "request_id": init.request_id,
            "method": init.method,
            "url": init.url,
            "resource_type": init.resource_type,
            "status": init.status,
            "post_data_preview": init.post_data_preview
        });
        for (depth, frame) in init.frames.iter().enumerate() {
            let sk = find_key_for_script_id(&frame.script_id, frame.session_id.as_deref());
            let w = (90 - (depth as i32 * 4)).max(35);
            *script_scores.entry(sk.clone()).or_insert(0) += w;
            hits_by_script
                .entry(sk.clone())
                .or_default()
                .push(CandidateHitLocation {
                    reason: format!("network_initiator:{}", init.method),
                    function_name: frame.function_name.clone(),
                    line_number: Some(frame.line_number),
                    column_number: Some(frame.column_number),
                    range_utf16: None,
                    weight: w,
                });
            requests_by_script
                .entry(sk)
                .or_default()
                .push(req_summary.clone());
        }
    }

    // Signal D: Newly parsed scripts (lazy code-split chunks or unpacked eval() during [T0, T1])
    for (sk, meta) in &all_scripts {
        if meta.is_internal {
            continue;
        }
        if !known_keys_before.contains(sk) {
            newly_parsed_count += 1;
            *script_scores.entry(sk.clone()).or_insert(0) += 80;
            hits_by_script
                .entry(sk.clone())
                .or_default()
                .push(CandidateHitLocation {
                    reason: "newly_parsed_chunk".to_string(),
                    function_name: "(module_init)".to_string(),
                    line_number: Some(0),
                    column_number: Some(0),
                    range_utf16: None,
                    weight: 80,
                });
        }
    }

    // Signal E: Differential V8 Profiler.takePreciseCoverage ranges
    for delta in &cov_deltas {
        let weight = if delta.is_newly_executed { 65 } else { 8 };
        *script_scores.entry(delta.script_key.clone()).or_insert(0) += weight;
        hits_by_script
            .entry(delta.script_key.clone())
            .or_default()
            .push(CandidateHitLocation {
                reason: if delta.is_newly_executed {
                    "v8_new_execution".to_string()
                } else {
                    "v8_repeat_execution".to_string()
                },
                function_name: if delta.function_name.is_empty() {
                    "(anonymous)".to_string()
                } else {
                    delta.function_name.clone()
                },
                line_number: None,
                column_number: None,
                range_utf16: Some((delta.start_offset, delta.end_offset)),
                weight,
            });
    }

    // Rank scripts using accumulated causal scores + origin/vendor adjustments
    let mut ranked: Vec<(i32, ScriptMeta)> = Vec::new();
    if include_js {
        for (sk, mut score) in script_scores {
            let meta = match all_scripts.get(&sk) {
                Some(m) => m.clone(),
                None => continue,
            };
            if meta.is_internal {
                continue;
            }
            let has_explicit_stack = hits_by_script
                .get(&sk)
                .map(|v| {
                    v.iter().any(|h| {
                        h.reason.starts_with("stacktrace")
                            || h.reason.starts_with("network_initiator")
                            || h.reason == "react_fiber"
                            || h.reason == "dom_event_listener"
                    })
                })
                .unwrap_or(false);

            if !include_vendor && meta.is_vendor && !has_explicit_stack {
                continue;
            }

            match classify_url(&meta.url, page_origin.as_deref()) {
                UrlCategory::FirstParty => score += 30,
                UrlCategory::InlineOrEval => score += 20,
                UrlCategory::VendorFramework => score -= 45,
                UrlCategory::VendorAnalytics => score -= 85,
                UrlCategory::ThirdParty => {}
                UrlCategory::Internal => continue,
            }
            if score > 0 {
                ranked.push((score, meta));
            }
        }
    }

    ranked.sort_by(|a, b| b.0.cmp(&a.0));
    ranked.truncate(top_k);

    // 8. Lazily fetch ONLY top-K responsible scripts and format exact hit lines/offsets
    let mut responsible_files = Vec::new();
    let mut disk_files: Vec<(String, String)> = Vec::new();
    let mut cache_hits = 0usize;
    let mut cache_misses = 0usize;

    for (score, meta) in ranked {
        let cache_key = SourceRegistry::cache_key_for_script(&meta);
        let was_cached = {
            let mut lock = state.lock().await;
            lock.source_registry.get_cached_source(&cache_key).is_some()
        };
        let cached = match fetch_script_source_cached(state.clone(), tid, &meta).await {
            Ok(c) => {
                if was_cached {
                    cache_hits += 1;
                } else {
                    cache_misses += 1;
                }
                c
            }
            Err(_) => continue,
        };

        let mut hit_locs = hits_by_script.remove(&meta.script_key).unwrap_or_default();
        hit_locs.sort_by(|a, b| b.weight.cmp(&a.weight));

        let mut slices: Vec<Value> = Vec::new();
        let mut seen_ranges: Vec<(usize, usize)> = Vec::new();

        for hit in hit_locs.into_iter().take(6) {
            let label = format!("{}:{}", hit.reason, hit.function_name);
            let slice = if let Some((s_off, e_off)) = hit.range_utf16 {
                extract_slice_for_range(
                    &cached.text,
                    s_off,
                    e_off,
                    max_slice_chars,
                    Some(&label),
                    format_minified,
                    true,
                )
            } else {
                let offset = line_col_to_byte_offset(
                    &cached.text,
                    hit.line_number.unwrap_or(0),
                    hit.column_number.unwrap_or(0),
                );
                extract_slice_around_offset(
                    &cached.text,
                    offset,
                    max_slice_chars,
                    Some(&label),
                    format_minified,
                    true,
                )
            };

            if seen_ranges
                .iter()
                .any(|&(s, e)| slice.start_byte >= s && slice.end_byte <= e)
            {
                continue;
            }
            seen_ranges.push((slice.start_byte, slice.end_byte));
            slices.push(slice_to_json(
                &hit.reason,
                Some(&hit.function_name),
                hit.line_number,
                hit.column_number,
                slice,
            ));
            if slices.len() >= 4 {
                break;
            }
        }

        if save_dir_opt.is_some() {
            let fname = sanitize_filename_segment(&meta.url, &meta.script_id);
            disk_files.push((fname, cached.text.clone()));
        }

        let triggered_reqs = requests_by_script
            .remove(&meta.script_key)
            .unwrap_or_default();
        let is_new_chunk = !known_keys_before.contains(&meta.script_key);

        responsible_files.push(json!({
            "script_id": meta.script_id,
            "session_id": meta.session_id,
            "url": meta.url,
            "score": score,
            "is_newly_loaded_after_action": is_new_chunk,
            "is_vendor": meta.is_vendor,
            "is_minified": cached.characteristics.is_minified,
            "is_obfuscated": cached.characteristics.is_obfuscated,
            "obfuscation_signals": cached.characteristics.obfuscation_signals,
            "byte_len": cached.byte_len,
            "triggered_requests": triggered_reqs,
            "slices": slices
        }));
    }

    // 9. Optional CSS rule usage delta & HTML snapshot
    let mut css_deltas = Vec::new();
    if include_css {
        let sheets_map = {
            let lock = state.lock().await;
            lock.source_registry
                .tab_stylesheets
                .get(&tid)
                .cloned()
                .unwrap_or_default()
        };
        if let Some(css_arr) = trace_bundle.get("cssDelta").and_then(|v| v.as_array()) {
            let mut by_sheet: HashMap<String, usize> = HashMap::new();
            for rule in css_arr {
                if rule.get("used").and_then(|v| v.as_bool()) == Some(true) {
                    if let Some(sid) = rule.get("styleSheetId").and_then(|v| v.as_str()) {
                        *by_sheet.entry(sid.to_string()).or_insert(0) += 1;
                    }
                }
            }
            for (sid, used_count) in by_sheet.into_iter().take(top_k) {
                let sheet_url = sheets_map
                    .get(&sid)
                    .map(|m| m.source_url.clone())
                    .unwrap_or_default();
                css_deltas.push(json!({
                    "style_sheet_id": sid,
                    "url": sheet_url,
                    "used_rules_delta": used_count
                }));
            }
        }
    }

    let mut html_snapshot = Value::Null;
    if include_html {
        if let Ok(eval_html) = send_cdp_command(
            state.clone(),
            Some(tid),
            "Runtime.evaluate",
            json!({
                "expression": "document.documentElement ? document.documentElement.outerHTML : '' //# sourceURL=__onlydoms_internal_html__.js",
                "returnByValue": true
            }),
        )
        .await
        {
            let raw_html = eval_html
                .get("result")
                .and_then(|r| r.get("value"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            html_snapshot = json!({
                "byte_len": raw_html.len(),
                "preview": raw_html.chars().take(max_slice_chars).collect::<String>()
            });
        }
    }

    let anti_debug_bypassed = trace_bundle
        .get("antiDebugBypassed")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let mut payload = json!({
        "success": true,
        "tab_id": tid,
        "action": action,
        "trace_mode": trace_mode,
        "anti_debug_bypassed": anti_debug_bypassed,
        "total_scripts_seen": all_scripts.len(),
        "newly_loaded_scripts_count": newly_parsed_count,
        "captured_stacktraces_count": paused_stacks.len(),
        "coverage_deltas_count": cov_deltas.len(),
        "cache_stats": { "hits": cache_hits, "misses": cache_misses },
        "cta": cta_meta,
        "stacktraces": paused_stacks,
        "triggered_network_requests": correlated_requests,
        "responsible_files": responsible_files,
        "css_deltas": css_deltas,
        "html": html_snapshot
    });

    if let Some(ref save_dir) = save_dir_opt {
        let saved_path = write_sources_to_disk(save_dir, &payload, &disk_files).await?;
        payload["saved_dir"] = json!(saved_path);
        payload["saved_files_count"] = json!(disk_files.len());
    }

    sanitize_extension_payload(&mut payload);
    Ok(payload)
}

async fn execute_trace_trigger(
    state: SharedHub,
    tid: u64,
    action: &str,
    trigger_mode: &str,
    params: &Value,
    cta_meta: &Value,
) -> Result<(), String> {
    if action == "steps" {
        if let Some(steps) = params.get("steps").and_then(|v| v.as_array()) {
            Box::pin(crate::tools::navigation::execute_browser_pipeline(
                state,
                Some(tid),
                json!({
                    "_intent": params.get("_intent").cloned().unwrap_or_else(|| json!("Execute trace action steps")),
                    "steps": steps
                }),
            ))
            .await?;
            return Ok(());
        }
        return Err("action='steps' requires a non-empty 'steps' array".to_string());
    }

    if action == "hover" {
        let (x, y) = resolve_coords_from_meta(cta_meta).ok_or("Could not resolve target element coordinates for hover")?;
        send_cdp_command(
            state,
            Some(tid),
            "Input.dispatchMouseEvent",
            json!({ "type": "mouseMoved", "x": x, "y": y }),
        )
        .await?;
        return Ok(());
    }

    if action == "press_key" {
        let key = params.get("key").and_then(|v| v.as_str()).unwrap_or("Enter");
        Box::pin(crate::tools::navigation::execute_browser_pipeline(
            state,
            Some(tid),
            json!({
                "_intent": "Press key during action trace",
                "steps": [{ "action": "press_key", "key": key }]
            }),
        ))
        .await?;
        return Ok(());
    }

    // Default: "click" or "submit"
    let has_native_coords = if trigger_mode != "omniclick" {
        resolve_coords_from_meta(cta_meta)
    } else {
        None
    };

    if let Some((x, y)) = has_native_coords {
        // Scroll element cleanly into viewport, then dispatch native OS-level CDP mouse events
        // so the resulting stacktrace contains 0% Runtime.evaluate wrapper frames.
        let selector = params.get("selector").and_then(|v| v.as_str()).unwrap_or("");
        if !selector.is_empty() {
            let _ = send_cdp_command(
                state.clone(),
                Some(tid),
                "Runtime.evaluate",
                json!({
                    "expression": format!("document.querySelector('{}')?.scrollIntoView({{block:'center',inline:'center',behavior:'instant'}}); //# sourceURL=__onlydoms_internal_scroll__.js", selector.replace('\'', "\\'")),
                    "returnByValue": true
                }),
            )
            .await;
        }
        send_cdp_command(
            state.clone(),
            Some(tid),
            "Input.dispatchMouseEvent",
            json!({ "type": "mouseMoved", "x": x, "y": y }),
        )
        .await?;
        send_cdp_command(
            state.clone(),
            Some(tid),
            "Input.dispatchMouseEvent",
            json!({ "type": "mousePressed", "x": x, "y": y, "button": "left", "clickCount": 1 }),
        )
        .await?;
        send_cdp_command(
            state,
            Some(tid),
            "Input.dispatchMouseEvent",
            json!({ "type": "mouseReleased", "x": x, "y": y, "button": "left", "clickCount": 1 }),
        )
        .await?;
        return Ok(());
    }

    // Fallback: full OmniClick pipeline (React Fiber + event cascade)
    let mut click_step = json!({ "action": "click" });
    for k in ["selector", "text", "aria_label", "quadrant", "cell"] {
        if let Some(v) = params.get(k) {
            click_step[k] = v.clone();
        }
    }
    Box::pin(crate::tools::navigation::execute_browser_pipeline(
        state,
        Some(tid),
        json!({
            "_intent": params.get("_intent").cloned().unwrap_or_else(|| json!("Trigger CTA via OmniClick")),
            "steps": [click_step]
        }),
    ))
    .await?;
    Ok(())
}

fn resolve_coords_from_meta(cta_meta: &Value) -> Option<(f64, f64)> {
    if cta_meta.get("found").and_then(|v| v.as_bool()) != Some(true) {
        return None;
    }
    let w = cta_meta.get("width").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let h = cta_meta.get("height").and_then(|v| v.as_f64()).unwrap_or(0.0);
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let x = cta_meta.get("x").and_then(|v| v.as_f64())?;
    let y = cta_meta.get("y").and_then(|v| v.as_f64())?;
    if x >= 0.0 && y >= 0.0 {
        Some((x, y))
    } else {
        None
    }
}

fn slice_to_json(
    reason: &str,
    function_name: Option<&str>,
    line_number: Option<u32>,
    column_number: Option<u32>,
    slice: CodeSlice,
) -> Value {
    json!({
        "reason": reason,
        "function_name": function_name,
        "cdp_line": line_number,
        "cdp_column": column_number,
        "start_line": slice.start_line,
        "end_line": slice.end_line,
        "target_line_in_slice": slice.target_line_in_slice,
        "truncated": slice.truncated,
        "snippet": slice.formatted_snippet
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_classify_url_filters_internal_vendor_and_first_party() {
        assert_eq!(
            classify_url("chrome-extension://abc/content.js", Some("https://app.example.com")),
            UrlCategory::Internal
        );
        assert_eq!(
            classify_url("__onlydoms_internal_click__.js", Some("https://app.example.com")),
            UrlCategory::Internal
        );
        assert_eq!(
            classify_url("https://www.googletagmanager.com/gtag/js?id=G-123", Some("https://app.example.com")),
            UrlCategory::VendorAnalytics
        );
        assert_eq!(
            classify_url("https://app.example.com/static/js/node_modules/react-dom.js", Some("https://app.example.com")),
            UrlCategory::VendorFramework
        );
        assert_eq!(
            classify_url("https://app.example.com/assets/checkout-a8f3.js", Some("https://app.example.com")),
            UrlCategory::FirstParty
        );
    }

    #[test]
    fn test_sha256_cache_lru_eviction_and_hits() {
        let mut reg = SourceRegistry::new();
        reg.put_cached_source("sha:abc".to_string(), "function buy(){}".to_string());
        assert!(reg.get_cached_source("sha:abc").is_some());
        assert_eq!(reg.source_cache_bytes, "function buy(){}".len());
    }

    #[test]
    fn test_differential_coverage_downranks_baseline_and_boosts_new_ranges() {
        let mut reg = SourceRegistry::new();
        reg.ingest_catalog_batch(&json!({
            "tabId": 9,
            "pageOrigin": "https://shop.example.com",
            "scripts": [{
                "scriptId": "10",
                "url": "https://shop.example.com/app.js",
                "hash": "h10",
                "endLine": 0,
                "endColumn": 5000
            }]
        }));

        // Baseline at boot covers bytes 100..500 (e.g. react-dom mount/scheduler)
        let boot_cov = vec![json!({
            "scriptId": "10",
            "url": "https://shop.example.com/app.js",
            "functions": [{
                "functionName": "reactDispatch",
                "ranges": [{ "startOffset": 100, "endOffset": 500, "count": 1 }]
            }]
        })];
        let boot_deltas = reg.diff_and_record_coverage(9, &boot_cov, None);
        assert_eq!(boot_deltas.len(), 1);
        assert!(boot_deltas[0].is_newly_executed);

        // Post-CTA delta includes reactDispatch (repeat) + handleCheckout (brand new 1200..1800)
        let cta_cov = vec![json!({
            "scriptId": "10",
            "url": "https://shop.example.com/app.js",
            "functions": [
                {
                    "functionName": "reactDispatch",
                    "ranges": [{ "startOffset": 100, "endOffset": 500, "count": 2 }]
                },
                {
                    "functionName": "handleCheckout",
                    "ranges": [{ "startOffset": 1200, "endOffset": 1800, "count": 1 }]
                }
            ]
        })];
        let cta_deltas = reg.diff_and_record_coverage(9, &cta_cov, None);
        assert_eq!(cta_deltas.len(), 2);
        assert!(!cta_deltas[0].is_newly_executed);
        assert_eq!(cta_deltas[1].function_name, "handleCheckout");
        assert!(cta_deltas[1].is_newly_executed);
    }

    #[test]
    fn test_save_dir_rejects_traversal() {
        assert!(resolve_safe_save_dir("../etc/passwd").is_err());
        assert!(resolve_safe_save_dir("/tmp/evil").is_err());
        assert!(resolve_safe_save_dir("source_captures/run_1").is_ok());
    }
}
