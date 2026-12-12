const CANDIDATE_PORTS = [9222, 9922, 9223, 9923, 9224, 9924];
let currentPortIndex = 0;
let reconnectDelayMs = 2000;
const MAX_RECONNECT_DELAY_MS = 15000;
let currentWs = null;
let isConnecting = false;
let reconnectTimer = null;
let heartbeatWatchdog = null;
let lastServerMessageAt = 0;
const attachedTabs = new Set();

function safeWsSend(ws, payload) {
    if (!ws || ws.readyState !== WebSocket.OPEN) return false;
    try {
        ws.send(typeof payload === "string" ? payload : JSON.stringify(payload));
        return true;
    } catch (_) {
        return false;
    }
}

// Master Specification § 1.B: Global Task & Network Store
// Map<tabId, AgentTaskState> in memory, backed by chrome.storage.session
const taskStore = new Map();
const completionTimers = new Map();
const hudPorts = new Map(); // Map<Port, tabId>
const pendingNetworkRequests = new Map(); // Map<requestId, partialReq>
const latestStepByTab = new Map(); // Map<tabId, { rpcId, timestamp }>

const MAX_LOGS_PER_TAB = 25;
const MAX_NETWORK_CALLS_PER_TAB = 50;
const IDLE_COMPLETE_HOLD_MS = 5000;
const NETWORK_CORRELATION_WINDOW_MS = 3000;

const pinnedTabs = new Set();
const inspectedTabs = new Set();

const sourceTrackedTabs = new Map(); // Map<tabId, { includeCss, includeSubtargets, pageOrigin, scripts: Map, stylesheets: Map, subSessions: Set }>
const sourceBatchQueues = new Map(); // Map<tabId, { scripts: [], stylesheets: [], timer: number|null }>
const activeTraceWindows = new Map(); // Map<tabId, traceWindowState>
const MAX_SOURCE_BATCH_MS = 80;
const MAX_TRACED_PAUSES_PER_WINDOW = 25;

let activeInteractingTabId = null;
let activeInteractingTabTitle = "";

// Restore task store from session storage upon service worker wake
chrome.storage.session.get(["hudTaskStore"], (res) => {
    if (res?.hudTaskStore && typeof res.hudTaskStore === "object") {
        const now = Date.now();
        for (const [k, val] of Object.entries(res.hudTaskStore)) {
            const tid = Number(k);
            // Only restore tasks updated within the last 10 seconds that are still running
            if (tid && val && now - (val.updatedAt || 0) < 10000 && val.status === "running") {
                taskStore.set(tid, val);
            }
        }
    }
});

function persistTaskStore() {
    const obj = {};
    for (const [tid, state] of taskStore.entries()) {
        obj[tid] = state;
    }
    chrome.storage.session.set({ hudTaskStore: obj }).catch(() => {});
}

// Site Blacklist In-Memory Cache (Feature F9 / Requirement R5)
let blockedPatterns = [];

async function loadBlockedPatterns() {
    try {
        const res = await chrome.storage.local.get("blockedDomains");
        blockedPatterns = Array.isArray(res?.blockedDomains) ? res.blockedDomains : [];
    } catch (_) {
        blockedPatterns = [];
    }
}

loadBlockedPatterns();

chrome.storage.onChanged.addListener(async (changes, areaName) => {
    if (areaName === "local" && changes.blockedDomains) {
        blockedPatterns = Array.isArray(changes.blockedDomains.newValue)
            ? changes.blockedDomains.newValue
            : [];
        await auditAttachedTabsAgainstBlacklist();
    }
});

async function auditAttachedTabsAgainstBlacklist() {
    for (const tabId of Array.from(attachedTabs)) {
        try {
            const tab = await chrome.tabs.get(tabId);
            const url = tab.url || tab.pendingUrl || "";
            if (isUrlBlocked(url, blockedPatterns)) {
                try { await chrome.debugger.detach({ tabId }); } catch (_) {}
                attachedTabs.delete(tabId);
                removeTaskForTab(tabId);
            }
        } catch (_) {}
    }
}

function extractHostAndPath(rawUrl) {
    if (!rawUrl || typeof rawUrl !== "string") {
        return { host: "", path: "" };
    }
    const trimmed = rawUrl.trim();
    const schemeIdx = trimmed.indexOf("://");
    const withoutScheme = schemeIdx !== -1 ? trimmed.slice(schemeIdx + 3) : trimmed;

    const slashIdx = withoutScheme.indexOf("/");
    const hostPart = slashIdx !== -1 ? withoutScheme.slice(0, slashIdx) : withoutScheme;
    const pathPart = slashIdx !== -1 ? withoutScheme.slice(slashIdx) : "";

    const colonIdx = hostPart.indexOf(":");
    const hostClean = colonIdx !== -1 ? hostPart.slice(0, colonIdx) : hostPart;

    return {
        host: hostClean.toLowerCase(),
        path: pathPart
    };
}

function isUrlBlocked(rawUrl, patterns = blockedPatterns) {
    if (!rawUrl || typeof rawUrl !== "string") return false;
    const trimmed = rawUrl.trim();
    if (!trimmed) return false;

    if (
        trimmed === "about:blank" ||
        trimmed.startsWith("about:") ||
        trimmed.startsWith("chrome://") ||
        trimmed.startsWith("chrome-extension://") ||
        trimmed.startsWith("devtools://") ||
        trimmed.startsWith("view-source:")
    ) {
        return false;
    }

    if (trimmed === "://" || trimmed === "http:///" || trimmed === "https:///") {
        return false;
    }

    if (!Array.isArray(patterns) || patterns.length === 0) {
        return false;
    }

    const { host } = extractHostAndPath(trimmed);
    const fullLower = trimmed.toLowerCase();

    for (const rawPattern of patterns) {
        if (!rawPattern || typeof rawPattern !== "string") continue;
        const pattern = rawPattern.trim().toLowerCase();
        if (!pattern) continue;

        if (pattern.startsWith("*.")) {
            const suffix = pattern.slice(2);
            if (host === suffix || host.endsWith("." + suffix)) {
                return true;
            }
        } else if (host === pattern || host.endsWith("." + pattern)) {
            return true;
        } else if (fullLower.startsWith(pattern) || fullLower.includes(pattern)) {
            return true;
        }
    }

    return false;
}

function isScriptableTabUrl(url) {
    if (!url || typeof url !== "string") return false;
    return !(
        url.startsWith("chrome://") ||
        url.startsWith("chrome-extension://") ||
        url.startsWith("edge://") ||
        url.startsWith("devtools://") ||
        url.startsWith("view-source:") ||
        url.startsWith("about:")
    );
}

function isInternalSourceUrl(url) {
    if (!url || typeof url !== "string") return false;
    const lower = url.trim().toLowerCase();
    return (
        lower.startsWith("chrome-extension://") ||
        lower.startsWith("devtools://") ||
        lower.startsWith("chrome://") ||
        lower.includes("__onlydoms_internal")
    );
}

function compactCallFrames(callFrames, maxFrames = 16) {
    if (!Array.isArray(callFrames)) return [];
    const out = [];
    for (const cf of callFrames) {
        if (!cf) continue;
        const url = cf.url || "";
        if (isInternalSourceUrl(url)) continue;
        const loc = cf.location || cf;
        out.push({
            functionName: cf.functionName || "(anonymous)",
            scriptId: loc.scriptId || cf.scriptId || "",
            url,
            lineNumber: Number(loc.lineNumber ?? cf.lineNumber ?? 0),
            columnNumber: Number(loc.columnNumber ?? cf.columnNumber ?? 0)
        });
        if (out.length >= maxFrames) break;
    }
    return out;
}

function compactAsyncStack(asyncStack, depth = 0) {
    if (!asyncStack || depth >= 5) return null;
    return {
        description: asyncStack.description || "async",
        callFrames: compactCallFrames(asyncStack.callFrames, 12),
        parent: asyncStack.parent ? compactAsyncStack(asyncStack.parent, depth + 1) : null
    };
}

function flushSourceBatch(tabId) {
    const q = sourceBatchQueues.get(tabId);
    if (!q) return;
    if (q.timer) {
        clearTimeout(q.timer);
        q.timer = null;
    }
    if (q.scripts.length === 0 && q.stylesheets.length === 0) {
        return;
    }
    const st = sourceTrackedTabs.get(tabId);
    const payload = {
        type: "SOURCE_CATALOG_BATCH",
        tabId,
        pageOrigin: st?.pageOrigin || "",
        scripts: q.scripts.splice(0, q.scripts.length),
        stylesheets: q.stylesheets.splice(0, q.stylesheets.length)
    };
    if (currentWs && currentWs.readyState === WebSocket.OPEN) {
        try {
            currentWs.send(JSON.stringify(payload));
        } catch (_) {}
    }
}

function queueSourceCatalogUpdate(tabId, scriptObj, sheetObj) {
    let q = sourceBatchQueues.get(tabId);
    if (!q) {
        q = { scripts: [], stylesheets: [], timer: null };
        sourceBatchQueues.set(tabId, q);
    }
    if (scriptObj) q.scripts.push(scriptObj);
    if (sheetObj) q.stylesheets.push(sheetObj);
    if (!q.timer) {
        q.timer = setTimeout(() => flushSourceBatch(tabId), MAX_SOURCE_BATCH_MS);
    }
}

async function ensureSourceTracking(tabId, options = {}) {
    const targetTabId = await resolveTargetTab(tabId);
    const tab = await chrome.tabs.get(targetTabId);
    let pageOrigin = "";
    try {
        if (tab?.url) pageOrigin = new URL(tab.url).origin;
    } catch (_) {}

    let st = sourceTrackedTabs.get(targetTabId);
    if (!st) {
        st = {
            enabled: false,
            includeCss: false,
            includeSubtargets: true,
            pageOrigin,
            scripts: new Map(),
            stylesheets: new Map(),
            subSessions: new Set()
        };
        sourceTrackedTabs.set(targetTabId, st);
    } else if (pageOrigin) {
        st.pageOrigin = pageOrigin;
    }

    const includeCss = !!options.includeCss;
    const includeSubtargets = options.includeSubtargets !== false;
    const patterns = Array.isArray(options.blackboxPatterns)
        ? options.blackboxPatterns
        : ["^__onlydoms_internal", "^chrome-extension://", "^devtools://"];
    const maxScriptsCacheSize = Number(options.maxScriptsCacheSize || 100000000);

    if (!st.enabled) {
        await chrome.debugger.sendCommand(
            { tabId: targetTabId },
            "Debugger.enable",
            { maxScriptsCacheSize }
        );
        st.enabled = true;
    }

    await Promise.allSettled([
        chrome.debugger.sendCommand({ tabId: targetTabId }, "Debugger.setAsyncCallStackDepth", { maxDepth: 16 }),
        chrome.debugger.sendCommand({ tabId: targetTabId }, "Debugger.setBlackboxPatterns", { patterns })
    ]);

    if (includeCss && !st.includeCss) {
        await chrome.debugger.sendCommand({ tabId: targetTabId }, "CSS.enable", {}).catch(() => {});
        st.includeCss = true;
    }

    if (includeSubtargets && st.includeSubtargets) {
        await chrome.debugger.sendCommand({ tabId: targetTabId }, "Target.setAutoAttach", {
            autoAttach: true,
            waitForDebuggerOnStart: false,
            flatten: true
        }).catch(() => {});
    }

    // Allow synchronous retroactive Debugger.scriptParsed / CSS.styleSheetAdded events to settle
    await new Promise((r) => setTimeout(r, 100));
    flushSourceBatch(targetTabId);

    return {
        success: true,
        tabId: targetTabId,
        pageOrigin: st.pageOrigin,
        scripts: Array.from(st.scripts.values()),
        stylesheets: Array.from(st.stylesheets.values())
    };
}

async function startTraceWindow(tabId, options = {}) {
    const tracked = await ensureSourceTracking(tabId, options);
    const targetTabId = tracked.tabId;
    const traceMode = options.traceMode || "hybrid";
    const eventName = options.eventName || "click";
    const includeCss = !!options.includeCss;

    const win = {
        traceMode,
        eventName,
        includeCss,
        captureRuntimeValues: !!options.captureRuntimeValues,
        instrumentationBpId: null,
        pausedStacks: [],
        newScripts: [],
        newStylesheets: [],
        networkInitiators: [],
        trapHits: new Map(),
        antiDebugBypassed: false,
        startedAt: Date.now()
    };
    activeTraceWindows.set(targetTabId, win);

    await chrome.debugger.sendCommand({ tabId: targetTabId }, "Profiler.enable", {}).catch(() => {});
    await chrome.debugger.sendCommand({ tabId: targetTabId }, "Profiler.startPreciseCoverage", {
        callCount: true,
        detailed: true
    }).catch(() => {});
    const baselineRes = await chrome.debugger
        .sendCommand({ tabId: targetTabId }, "Profiler.takePreciseCoverage", {})
        .catch(() => ({ result: [] }));

    if (includeCss) {
        await chrome.debugger.sendCommand({ tabId: targetTabId }, "CSS.enable", {}).catch(() => {});
        await chrome.debugger.sendCommand({ tabId: targetTabId }, "CSS.startRuleUsageTracking", {}).catch(() => {});
        await chrome.debugger.sendCommand({ tabId: targetTabId }, "CSS.takeCoverageDelta", {}).catch(() => {});
    }

    if (traceMode === "hybrid" || traceMode === "stacktrace") {
        await chrome.debugger
            .sendCommand({ tabId: targetTabId }, "DOMDebugger.setEventListenerBreakpoint", { eventName })
            .catch(() => {});
        await chrome.debugger
            .sendCommand({ tabId: targetTabId }, "DOMDebugger.setXHRBreakpoint", { url: "" })
            .catch(() => {});
        const instRes = await chrome.debugger
            .sendCommand({ tabId: targetTabId }, "Debugger.setInstrumentationBreakpoint", {
                instrumentation: "beforeScriptExecution"
            })
            .catch(() => null);
        if (instRes?.breakpointId) {
            win.instrumentationBpId = instRes.breakpointId;
        }
    }

    return {
        success: true,
        tabId: targetTabId,
        baselineCoverage: baselineRes?.result || []
    };
}

async function stopTraceWindow(tabId, options = {}) {
    const targetTabId = await resolveTargetTab(tabId);
    const win = activeTraceWindows.get(targetTabId);
    activeTraceWindows.delete(targetTabId);

    const includeCss = !!(options.includeCss || win?.includeCss);
    let coverageDelta = [];
    let cssDelta = [];

    try {
        if (win) {
            if (win.traceMode === "hybrid" || win.traceMode === "stacktrace") {
                await chrome.debugger
                    .sendCommand({ tabId: targetTabId }, "DOMDebugger.removeEventListenerBreakpoint", {
                        eventName: win.eventName
                    })
                    .catch(() => {});
                await chrome.debugger
                    .sendCommand({ tabId: targetTabId }, "DOMDebugger.removeXHRBreakpoint", { url: "" })
                    .catch(() => {});
                if (win.instrumentationBpId) {
                    await chrome.debugger
                        .sendCommand({ tabId: targetTabId }, "Debugger.removeBreakpoint", {
                            breakpointId: win.instrumentationBpId
                        })
                        .catch(() => {});
                }
            }
            await chrome.debugger
                .sendCommand({ tabId: targetTabId }, "Debugger.setSkipAllPauses", { skip: false })
                .catch(() => {});
            await chrome.debugger.sendCommand({ tabId: targetTabId }, "Debugger.resume", {}).catch(() => {});
        }

        const covRes = await chrome.debugger
            .sendCommand({ tabId: targetTabId }, "Profiler.takePreciseCoverage", {})
            .catch(() => ({ result: [] }));
        coverageDelta = covRes?.result || [];
        await chrome.debugger.sendCommand({ tabId: targetTabId }, "Profiler.stopPreciseCoverage", {}).catch(() => {});
        await chrome.debugger.sendCommand({ tabId: targetTabId }, "Profiler.disable", {}).catch(() => {});

        if (includeCss) {
            const cssRes = await chrome.debugger
                .sendCommand({ tabId: targetTabId }, "CSS.takeCoverageDelta", {})
                .catch(() => ({ coverage: [] }));
            cssDelta = cssRes?.coverage || [];
            await chrome.debugger.sendCommand({ tabId: targetTabId }, "CSS.stopRuleUsageTracking", {}).catch(() => {});
        }
    } finally {
        flushSourceBatch(targetTabId);
    }

    const st = sourceTrackedTabs.get(targetTabId);
    return {
        success: true,
        tabId: targetTabId,
        pageOrigin: st?.pageOrigin || "",
        newScripts: win?.newScripts || [],
        newStylesheets: win?.newStylesheets || [],
        pausedStacks: win?.pausedStacks || [],
        networkInitiators: win?.networkInitiators || [],
        coverageDelta,
        cssDelta,
        antiDebugBypassed: !!win?.antiDebugBypassed
    };
}

// ---------------------------------------------------------------------------
// Per-Tab Scoped Floating HUD Injection & 5s Removal Lifecycle
// ---------------------------------------------------------------------------

function getActiveTasksArray() {
    return Array.from(taskStore.values()).sort((a, b) => (b.updatedAt || 0) - (a.updatedAt || 0));
}

async function ensureHudInjectedInTab(tabId) {
    const numericTabId = Number(tabId);
    if (!numericTabId || isNaN(numericTabId)) return false;
    try {
        const tab = await chrome.tabs.get(numericTabId);
        if (!tab || !isScriptableTabUrl(tab.url || tab.pendingUrl)) return false;

        try {
            const ping = await chrome.tabs.sendMessage(numericTabId, { type: "HUD_PING" });
            if (ping && ping.alive) return true;
        } catch (_) {}

        await chrome.scripting.executeScript({
            target: { tabId: numericTabId },
            files: ["content/content_tree.js", "content/content_hud.js"]
        });
        return true;
    } catch (_) {
        return false;
    }
}

async function syncHudToTab(tabId) {
    const numericTabId = Number(tabId);
    if (!numericTabId || isNaN(numericTabId)) return;

    const task = taskStore.get(numericTabId);
    if (!task) {
        await removeHudFromTab(numericTabId);
        return;
    }

    const payload = {
        type: "HUD_SYNC",
        tasks: [task],
        viewerTabId: numericTabId
    };

    let deliveredViaPort = false;
    for (const [port, portTabId] of hudPorts.entries()) {
        if (Number(portTabId) === numericTabId) {
            try {
                port.postMessage(payload);
                deliveredViaPort = true;
            } catch (_) {
                hudPorts.delete(port);
            }
        }
    }

    if (!deliveredViaPort) {
        const injected = await ensureHudInjectedInTab(numericTabId);
        if (!injected) return;
        try {
            await chrome.tabs.sendMessage(numericTabId, payload);
        } catch (_) {}
    } else {
        try {
            await chrome.tabs.sendMessage(numericTabId, payload);
        } catch (_) {}
    }
}

async function removeHudFromTab(tabId) {
    const numericTabId = Number(tabId);
    if (!numericTabId || isNaN(numericTabId)) return;

    for (const [port, portTabId] of hudPorts.entries()) {
        if (Number(portTabId) === numericTabId) {
            try {
                port.postMessage({ type: "REMOVE_HUD", tabId: numericTabId });
            } catch (_) {
                hudPorts.delete(port);
            }
        }
    }

    try {
        await chrome.tabs.sendMessage(numericTabId, {
            type: "REMOVE_HUD",
            tabId: numericTabId
        });
    } catch (_) {}
}

async function broadcastHudStateToAllTabs(targetTabId = null) {
    if (targetTabId != null) {
        await syncHudToTab(targetTabId);
        return;
    }
    for (const tid of Array.from(taskStore.keys())) {
        await syncHudToTab(tid);
    }
}

function scheduleTaskCompletionCleanup(tabId, holdMs = IDLE_COMPLETE_HOLD_MS) {
    const numericTabId = Number(tabId);
    if (!numericTabId || isNaN(numericTabId)) return;
    if (pinnedTabs.has(numericTabId) || inspectedTabs.has(numericTabId)) {
        return;
    }
    if (completionTimers.has(numericTabId)) {
        clearTimeout(completionTimers.get(numericTabId));
    }
    const timer = setTimeout(async () => {
        completionTimers.delete(numericTabId);
        if (pinnedTabs.has(numericTabId) || inspectedTabs.has(numericTabId)) return;
        const state = taskStore.get(numericTabId);
        if (state && (state.status === "completed" || state.status === "error")) {
            taskStore.delete(numericTabId);
            persistTaskStore();
            await removeHudFromTab(numericTabId);
        }
    }, holdMs);
    completionTimers.set(numericTabId, timer);
}

async function upsertAgentTaskState({
    tabId,
    tabTitle,
    intent,
    executingCmd,
    status = "running",
    rpcId = null,
    toolName = null,
    latencyMs = null,
    requestData = null,
    responseData = null
}) {
    const numericTabId = Number(tabId);
    if (!numericTabId || isNaN(numericTabId)) return;

    if (completionTimers.has(numericTabId)) {
        clearTimeout(completionTimers.get(numericTabId));
        completionTimers.delete(numericTabId);
    }

    let resolvedTitle = tabTitle;
    let faviconUrl = null;
    try {
        const tab = await chrome.tabs.get(numericTabId);
        if (tab) {
            if (!resolvedTitle || resolvedTitle === "Active Tab" || resolvedTitle === "Untitled Tab") {
                resolvedTitle = (tab.title && tab.title.trim()) ? tab.title.trim() : "Active Tab";
            }
            faviconUrl = tab.favIconUrl || null;
        }
    } catch (_) {}

    if (!resolvedTitle || !resolvedTitle.trim()) {
        resolvedTitle = "Active Tab";
    }

    const now = Date.now();
    const existing = taskStore.get(numericTabId) || {
        tabId: numericTabId,
        tabTitle: resolvedTitle,
        faviconUrl,
        intent: "",
        executingCmd: "",
        status: "intent_preview",
        updatedAt: now,
        logs: [],
        networkCalls: []
    };

    existing.tabTitle = resolvedTitle;
    if (faviconUrl) existing.faviconUrl = faviconUrl;
    if (intent && intent.trim()) {
        existing.intent = intent.trim().slice(0, 180);
    } else if (!existing.intent) {
        existing.intent = `Automating Tab #${numericTabId} (${resolvedTitle})`.slice(0, 180);
    }

    if (executingCmd && executingCmd.trim()) {
        existing.executingCmd = executingCmd
            .trim()
            .replace(/\(Active Tab\)$/, `(${resolvedTitle})`);
    } else if (!existing.executingCmd) {
        existing.executingCmd = `Executing :: browser action on Tab :: #${numericTabId} (${resolvedTitle})`;
    }

    existing.status = status;
    existing.updatedAt = now;

    if (rpcId || toolName) {
        const existingLog = existing.logs.find(l => l.rpcId === rpcId);
        if (existingLog) {
            existingLog.status = status;
            if (latencyMs != null) existingLog.latencyMs = latencyMs;
            if (requestData != null) existingLog.requestData = requestData;
            if (responseData != null) existingLog.responseData = responseData;
        } else {
            existing.logs.push({
                rpcId: rpcId || `rpc_${now}`,
                toolName: toolName || "cdp_cmd",
                intent: existing.intent,
                executingCmd: existing.executingCmd,
                status,
                latencyMs,
                timestamp: now,
                requestData: requestData || null,
                responseData: responseData || null
            });
            if (existing.logs.length > MAX_LOGS_PER_TAB) {
                existing.logs.shift();
            }
        }
        latestStepByTab.set(numericTabId, {
            rpcId: rpcId || `rpc_${now}`,
            toolName: toolName || "cdp_cmd",
            intent: existing.intent || null,
            timestamp: now
        });
    }

    taskStore.set(numericTabId, existing);
    activeInteractingTabId = numericTabId;
    activeInteractingTabTitle = resolvedTitle;
    persistTaskStore();

    await broadcastHudStateToAllTabs(numericTabId);

    if (status === "completed" || status === "error") {
        scheduleTaskCompletionCleanup(numericTabId, IDLE_COMPLETE_HOLD_MS);
    }
}

function removeTaskForTab(tabId) {
    const numericTabId = Number(tabId);
    if (completionTimers.has(numericTabId)) {
        clearTimeout(completionTimers.get(numericTabId));
        completionTimers.delete(numericTabId);
    }
    pinnedTabs.delete(numericTabId);
    inspectedTabs.delete(numericTabId);
    taskStore.delete(numericTabId);
    persistTaskStore();
    removeHudFromTab(numericTabId);
}

async function clearAllBanners() {
    for (const timer of completionTimers.values()) {
        clearTimeout(timer);
    }
    completionTimers.clear();
    const affectedTabIds = new Set([
        ...Array.from(taskStore.keys()),
        ...Array.from(hudPorts.values()).filter(Boolean)
    ]);
    pinnedTabs.clear();
    inspectedTabs.clear();
    taskStore.clear();
    activeInteractingTabId = null;
    activeInteractingTabTitle = "";
    persistTaskStore();
    for (const tid of affectedTabIds) {
        await removeHudFromTab(tid);
    }
}

// Helper to describe raw CDP commands when no explicit HUD_STATE_UPDATE was sent prior
function summarizeCdpCommand(method, params) {
    switch (method) {
        case "Page.navigate":
            return `navigate(${(params?.url || "").slice(0, 38)})`;
        case "Runtime.evaluate":
            return "evaluate_expression(js)";
        case "Input.dispatchMouseEvent":
            return `mouse_${params?.type || "click"}(${Math.round(params?.x || 0)}, ${Math.round(params?.y || 0)})`;
        case "Input.dispatchKeyEvent":
            return `press_key(${params?.key || "Key"})`;
        case "Page.captureScreenshot":
            return `take_screenshot(${params?.format || "webp"})`;
        case "Page.printToPDF":
            return "print_to_pdf(pdf)";
        case "Page.handleJavaScriptDialog":
            return `handle_dialog(${params?.accept ? "accept" : "dismiss"})`;
        default:
            return method || "command";
    }
}

async function setHudCloakOnTab(tabId, cloak) {
    if (!tabId) return;
    try {
        await chrome.tabs.sendMessage(tabId, {
            type: cloak ? "CLOAK_HUD" : "UNCLOAK_HUD",
            cloak: !!cloak
        });
        if (cloak) {
            await new Promise((r) => setTimeout(r, 60));
        }
    } catch (_) {}
}

// Shell-safe single-quote cURL builder in extension for immediate HUD drawer display
function escapeSingleQuotes(str) {
    return `'${String(str || "").replace(/'/g, "'\\''")}'`;
}

function buildCurlString(method, url, headers, postData) {
    const parts = ["curl", "-X", (method || "GET").toUpperCase(), escapeSingleQuotes(url)];
    if (headers && typeof headers === "object") {
        for (const [k, v] of Object.entries(headers)) {
            parts.push("-H", escapeSingleQuotes(`${k}: ${v}`));
        }
    }
    if (postData) {
        parts.push("--data-raw", escapeSingleQuotes(postData));
    }
    return parts.join(" ");
}

function scheduleReconnect() {
    if (reconnectTimer) clearTimeout(reconnectTimer);
    reconnectTimer = setTimeout(() => {
        connect();
    }, reconnectDelayMs);
    reconnectDelayMs = Math.min(Math.round(reconnectDelayMs * 1.5), MAX_RECONNECT_DELAY_MS);
}

/**
 * Gate 1: Resolves target tab, checks blacklist policy, attaches debugger + Network.enable
 */
async function resolveTargetTab(requestedTabId) {
    let tabId = Number(requestedTabId);
    if (!tabId || isNaN(tabId)) {
        const [activeTab] = await chrome.tabs.query({ active: true, lastFocusedWindow: true });
        if (activeTab) {
            tabId = activeTab.id;
        } else {
            const tabs = await chrome.tabs.query({});
            if (tabs.length > 0) {
                tabId = tabs[0].id;
            }
        }
    }
    if (!tabId) {
        throw new Error("No browser tab available");
    }

    const targetTab = await chrome.tabs.get(tabId);
    const targetUrl = targetTab.url || targetTab.pendingUrl || "";
    if (isUrlBlocked(targetUrl, blockedPatterns)) {
        throw new Error(`BLOCKED_BY_SITE_POLICY: Access to '${targetUrl}' is restricted by site blacklist policy.`);
    }

    if (!attachedTabs.has(tabId)) {
        try {
            await chrome.debugger.attach({ tabId }, "1.3");
        } catch (e) {
            const msg = e?.message || "";
            if (!msg.includes("Already attached") && !msg.includes("Another debugger")) {
                throw e;
            }
        }
        // § 4.A.1: Enable Network.enable({ maxPostDataSize: 65536 }) alongside Page, Runtime, DOM, Input
        await Promise.allSettled([
            chrome.debugger.sendCommand({ tabId }, "Page.enable", {}),
            chrome.debugger.sendCommand({ tabId }, "Runtime.enable", {}),
            chrome.debugger.sendCommand({ tabId }, "DOM.enable", {}),
            chrome.debugger.sendCommand({ tabId }, "Input.enable", {}),
            chrome.debugger.sendCommand({ tabId }, "Network.enable", { maxPostDataSize: 65536 })
        ]);
        attachedTabs.add(tabId);
    }

    return tabId;
}

function connect(overridePort) {
    if (isConnecting) return;
    if (currentWs && (currentWs.readyState === WebSocket.OPEN || currentWs.readyState === WebSocket.CONNECTING)) {
        return;
    }

    isConnecting = true;
    chrome.storage.session.get(["wsUrl", "preferredPort"], async (res) => {
        if (currentWs && (currentWs.readyState === WebSocket.OPEN || currentWs.readyState === WebSocket.CONNECTING)) {
            isConnecting = false;
            return;
        }

        let port = overridePort || res.preferredPort;
        if (!port) {
            port = CANDIDATE_PORTS[currentPortIndex % CANDIDATE_PORTS.length];
        }
        const url = `ws://127.0.0.1:${port}/mcp-relay`;

        let ws;
        try {
            ws = new WebSocket(url);
        } catch (_) {
            isConnecting = false;
            currentPortIndex++;
            scheduleReconnect();
            return;
        }

        currentWs = ws;

        const connectTimeout = setTimeout(() => {
            if (ws && ws.readyState !== WebSocket.OPEN) {
                try { ws.close(); } catch (_) {}
            }
        }, 3000);

        ws.onopen = () => {
            isConnecting = false;
            clearTimeout(connectTimeout);
            lastServerMessageAt = Date.now();
            if (heartbeatWatchdog) clearInterval(heartbeatWatchdog);
            heartbeatWatchdog = setInterval(() => {
                if (currentWs !== ws) {
                    clearInterval(heartbeatWatchdog);
                    heartbeatWatchdog = null;
                    return;
                }
                if (ws.readyState === WebSocket.OPEN && Date.now() - lastServerMessageAt > 20000) {
                    try { ws.close(); } catch (_) {}
                }
            }, 5000);
            chrome.storage.session.set({ connected: true, activePort: port, browserWide: true });
            reconnectDelayMs = 2000;
        };

        ws.onmessage = async (event) => {
            lastServerMessageAt = Date.now();
            let data;
            try {
                data = JSON.parse(event.data);
            } catch (_) {
                return;
            }

            if (data.type === "PING") {
                safeWsSend(ws, { id: data.id, result: "pong" });
                return;
            }

            // § 3.A.2: Pre-Flight & Step-by-Step HUD_STATE_UPDATE from Rust Daemon
            if (data.type === "HUD_STATE_UPDATE") {
                const tid = Number(data.tab_id || data.tabId || activeInteractingTabId || 0);
                if (tid > 0) {
                    await upsertAgentTaskState({
                        tabId: tid,
                        intent: data.intent,
                        executingCmd: data.executing_cmd || data.executingCmd,
                        status: data.status || "running",
                        rpcId: data.rpc_id || `hud_${Date.now()}`,
                        toolName: data.tool_name || data.toolName || "mcp_tool",
                        latencyMs: data.latency_ms || data.latencyMs || null,
                        requestData: data.request_data || null,
                        responseData: data.response_data || null
                    });
                }
                return;
            }

            // § 6.B.1: Synchronous HUD Cloaking before screenshots & PDF exports
            if (data.type === "CLOAK_HUD" || data.type === "UNCLOAK_HUD") {
                const shouldCloak = data.type === "CLOAK_HUD" && data.cloak !== false;
                const tid = Number(data.tabId || activeInteractingTabId || 0);
                if (tid > 0) {
                    await setHudCloakOnTab(tid, shouldCloak);
                }
                ws.send(JSON.stringify({ id: data.id, result: { success: true, cloaked: shouldCloak } }));
                return;
            }

            if (data.type === "CDP_CMD") {
                try {
                    if (data.method === "Page.navigate" && data.params?.url) {
                        const navUrl = data.params.url;
                        if (isUrlBlocked(navUrl, blockedPatterns)) {
                            ws.send(JSON.stringify({
                                id: data.id,
                                error: `BLOCKED_BY_SITE_POLICY: Access to '${navUrl}' is restricted by site blacklist policy.`
                            }));
                            return;
                        }
                    }

                    const targetTabId = await resolveTargetTab(data.tabId);
                    const currentTab = await chrome.tabs.get(targetTabId);
                    const currentUrl = currentTab.url || currentTab.pendingUrl || "";
                    if (isUrlBlocked(currentUrl, blockedPatterns)) {
                        ws.send(JSON.stringify({
                            id: data.id,
                            error: `BLOCKED_BY_SITE_POLICY: Access to '${currentUrl}' is restricted by site blacklist policy.`
                        }));
                        return;
                    }

                    const tabTitle = currentTab.title || "Active Tab";
                    const isVisualCapture = data.method === "Page.captureScreenshot" || data.method === "Page.printToPDF";

                    // Automatically cloak HUD during screenshots / PDFs so zero HUD trace ever leaks
                    if (isVisualCapture) {
                        await setHudCloakOnTab(targetTabId, true);
                    } else {
                        const cmdSummary = summarizeCdpCommand(data.method, data.params);
                        const existingTask = taskStore.get(targetTabId);
                        await upsertAgentTaskState({
                            tabId: targetTabId,
                            tabTitle,
                            intent: existingTask?.intent || `Running ${cmdSummary} on ${tabTitle}`,
                            executingCmd: `Executing :: ${cmdSummary} on Tab :: #${targetTabId} (${tabTitle})`,
                            status: "running",
                            rpcId: data.id,
                            toolName: data.method,
                            requestData: data.params || null
                        });
                    }

                    const cdpTarget = { tabId: targetTabId };
                    if (data.sessionId) {
                        cdpTarget.sessionId = data.sessionId;
                    }
                    const res = await chrome.debugger.sendCommand(
                        cdpTarget,
                        data.method,
                        data.params
                    );

                    if (isVisualCapture) {
                        await setHudCloakOnTab(targetTabId, false);
                    } else {
                        await upsertAgentTaskState({
                            tabId: targetTabId,
                            rpcId: data.id,
                            toolName: data.method,
                            status: "completed",
                            responseData: res || null
                        });
                    }

                    // Safety fallback: if a task remains "running" after a visual capture with no follow-up, mark completed
                    const taskAfter = taskStore.get(targetTabId);
                    if (taskAfter && taskAfter.status === "running") {
                        setTimeout(() => {
                            const current = taskStore.get(targetTabId);
                            if (current && Date.now() - current.updatedAt >= 1400 && current.status === "running") {
                                upsertAgentTaskState({
                                    tabId: targetTabId,
                                    tabTitle: current.tabTitle,
                                    intent: current.intent,
                                    executingCmd: current.executingCmd,
                                    status: "completed"
                                });
                            }
                        }, 1500);
                    }

                    safeWsSend(ws, { id: data.id, result: res });
                } catch (e) {
                    safeWsSend(ws, { id: data.id, error: e?.message || String(e) });
                }
            } else if (data.type === "INJECT_SCRIPT") {
                try {
                    const targetTabId = await resolveTargetTab(data.tabId);
                    await upsertAgentTaskState({
                        tabId: targetTabId,
                        executingCmd: `Executing :: inject(${data.file}) on Tab :: #${targetTabId} (Active Tab)`,
                        status: "running",
                        rpcId: data.id,
                        toolName: "INJECT_SCRIPT"
                    });
                    await chrome.scripting.executeScript({
                        target: { tabId: targetTabId },
                        files: [data.file],
                        world: "MAIN"
                    });
                    ws.send(JSON.stringify({ id: data.id, result: { success: true } }));
                } catch (e) {
                    ws.send(JSON.stringify({ id: data.id, error: e.message }));
                }
            } else if (data.type === "LIST_TABS") {
                try {
                    const tabs = await chrome.tabs.query({});
                    const cleanUrl = (rawUrl) => {
                        if (!rawUrl) return "";
                        try {
                            const u = new URL(rawUrl);
                            if (u.protocol === "http:" || u.protocol === "https:") {
                                let path = u.pathname;
                                if (path === "/") path = "";
                                return `${u.host}${path}`;
                            }
                            return `${u.protocol}//${u.host || ""}${u.pathname}`;
                        } catch (_) {
                            return rawUrl.replace(/^https?:\/\//i, "").split(/[?#]/)[0];
                        }
                    };
                    const resultTabs = data.detailed ? tabs : tabs.map((t) => ({
                        id: t.id,
                        title: t.title || "",
                        url: cleanUrl(t.url),
                        active: !!t.active,
                        windowId: t.windowId,
                        openerTabId: t.openerTabId || null
                    }));
                    ws.send(JSON.stringify({ id: data.id, result: { tabs: resultTabs } }));
                } catch (e) {
                    ws.send(JSON.stringify({ id: data.id, error: e.message }));
                }
            } else if (data.type === "CREATE_TAB") {
                try {
                    const url = data.url || "about:blank";
                    if (isUrlBlocked(url, blockedPatterns)) {
                        ws.send(JSON.stringify({
                            id: data.id,
                            error: `BLOCKED_BY_SITE_POLICY: Access to '${url}' is restricted by site blacklist policy.`
                        }));
                        return;
                    }

                    const activeFlag = data.active !== undefined ? !!data.active : true;
                    const newTab = await chrome.tabs.create({ url, active: activeFlag });
                    try {
                        await resolveTargetTab(newTab.id);
                        await upsertAgentTaskState({
                            tabId: newTab.id,
                            tabTitle: newTab.title || url,
                            intent: `Open ${url} in new tab #${newTab.id}`,
                            executingCmd: `Executing :: create_tab(${url.slice(0, 36)}) on Tab :: #${newTab.id} (${newTab.title || "New Tab"})`,
                            status: "completed",
                            rpcId: data.id,
                            toolName: "create_tab"
                        });
                    } catch (attachErr) {
                        const msg = attachErr?.message || "";
                        if (!msg.includes("Cannot access") && !msg.includes("chrome://")) {
                            throw attachErr;
                        }
                    }
                    ws.send(JSON.stringify({ id: data.id, result: { success: true, tabId: newTab.id } }));
                } catch (e) {
                    ws.send(JSON.stringify({ id: data.id, error: e.message }));
                }
            } else if (data.type === "SWITCH_TAB") {
                try {
                    const tabId = Number(data.tabId);
                    await chrome.tabs.update(tabId, { active: true });
                    try {
                        await resolveTargetTab(tabId);
                        await upsertAgentTaskState({
                            tabId,
                            intent: `Switch agent focus to Tab #${tabId}`,
                            executingCmd: `Executing :: switch_tab(#${tabId}) on Tab :: #${tabId} (Active Tab)`,
                            status: "completed",
                            rpcId: data.id,
                            toolName: "switch_tab"
                        });
                    } catch (attachErr) {
                        const msg = attachErr?.message || "";
                        if (!msg.includes("Cannot access") && !msg.includes("chrome://")) {
                            throw attachErr;
                        }
                    }
                    ws.send(JSON.stringify({ id: data.id, result: { success: true, tabId } }));
                } catch (e) {
                    ws.send(JSON.stringify({ id: data.id, error: e.message }));
                }
            } else if (data.type === "NAVIGATE_TAB") {
                try {
                    const tabId = Number(data.tabId);
                    const url = data.url || "";
                    if (isUrlBlocked(url, blockedPatterns)) {
                        ws.send(JSON.stringify({
                            id: data.id,
                            error: `BLOCKED_BY_SITE_POLICY: Access to '${url}' is restricted by site blacklist policy.`
                        }));
                        return;
                    }

                    await chrome.tabs.update(tabId, { url });
                    await upsertAgentTaskState({
                        tabId,
                        intent: `Navigate Tab #${tabId} to ${url}`,
                        executingCmd: `Executing :: navigate(${url.slice(0, 36)}) on Tab :: #${tabId} (Active Tab)`,
                        status: "completed",
                        rpcId: data.id,
                        toolName: "navigate"
                    });
                    setTimeout(async () => {
                        try { await resolveTargetTab(tabId); } catch (_) {}
                    }, 500);
                    ws.send(JSON.stringify({ id: data.id, result: { success: true, tabId, url } }));
                } catch (e) {
                    ws.send(JSON.stringify({ id: data.id, error: e.message }));
                }
            } else if (data.type === "CLOSE_TAB") {
                try {
                    const tabId = Number(data.tabId);
                    await chrome.tabs.remove(tabId);
                    attachedTabs.delete(tabId);
                    removeTaskForTab(tabId);
                    ws.send(JSON.stringify({ id: data.id, result: { success: true } }));
                } catch (e) {
                    ws.send(JSON.stringify({ id: data.id, error: e.message }));
                }
            } else if (data.type === "ATTACH_TAB") {
                try {
                    const tabId = await resolveTargetTab(data.tabId);
                    await chrome.storage.session.set({ activeSession: tabId });
                    await upsertAgentTaskState({
                        tabId,
                        intent: `Attached debugger to Tab #${tabId}`,
                        executingCmd: `Executing :: select_session(#${tabId}) on Tab :: #${tabId} (Active Tab)`,
                        status: "completed"
                    });
                    ws.send(JSON.stringify({ id: data.id, result: { success: true, tabId } }));
                } catch (e) {
                    ws.send(JSON.stringify({ id: data.id, error: e.message }));
                }
            } else if (data.type === "DETACH_TAB") {
                try {
                    const tabId = Number(data.tabId);
                    if (tabId && attachedTabs.has(tabId)) {
                        try { await chrome.debugger.detach({ tabId }); } catch (_) {}
                        attachedTabs.delete(tabId);
                    }
                    removeTaskForTab(tabId);
                    ws.send(JSON.stringify({ id: data.id, result: { success: true } }));
                } catch (e) {
                    ws.send(JSON.stringify({ id: data.id, error: e.message }));
                }
            } else if (data.type === "ENABLE_SOURCE_TRACKING") {
                try {
                    const res = await ensureSourceTracking(data.tabId, data);
                    safeWsSend(ws, { id: data.id, result: res });
                } catch (e) {
                    safeWsSend(ws, { id: data.id, error: e?.message || String(e) });
                }
            } else if (data.type === "TRACE_WINDOW_START") {
                try {
                    const res = await startTraceWindow(data.tabId, data);
                    safeWsSend(ws, { id: data.id, result: res });
                } catch (e) {
                    safeWsSend(ws, { id: data.id, error: e?.message || String(e) });
                }
            } else if (data.type === "TRACE_WINDOW_STOP") {
                try {
                    const res = await stopTraceWindow(data.tabId, data);
                    safeWsSend(ws, { id: data.id, result: res });
                } catch (e) {
                    safeWsSend(ws, { id: data.id, error: e?.message || String(e) });
                }
            } else if (data.type === "RELOAD_EXTENSION") {
                ws.send(JSON.stringify({ id: data.id, result: { success: true } }));
                setTimeout(() => chrome.runtime.reload(), 100);
            }
        };

        ws.onclose = () => {
            isConnecting = false;
            clearTimeout(connectTimeout);
            if (heartbeatWatchdog) {
                clearInterval(heartbeatWatchdog);
                heartbeatWatchdog = null;
            }
            if (currentWs === ws) {
                currentWs = null;
            }
            chrome.storage.session.set({ connected: false });
            clearAllBanners();
            if (!overridePort && !res.preferredPort) {
                currentPortIndex++;
            }
            scheduleReconnect();
        };

        ws.onerror = () => {
            try { ws.close(); } catch (_) {}
        };
    });
}

// Persistent HUD Port Listener (`mcp-hud-port`) scoped strictly to tabs with active/grace tasks
chrome.runtime.onConnect.addListener((port) => {
    if (port.name !== "mcp-hud-port") return;
    const senderTabId = port.sender?.tab?.id || null;
    hudPorts.set(port, senderTabId);

    try {
        const task = senderTabId ? taskStore.get(Number(senderTabId)) : null;
        if (task) {
            port.postMessage({
                type: "HUD_SYNC",
                tasks: [task],
                viewerTabId: senderTabId
            });
        } else {
            port.postMessage({
                type: "REMOVE_HUD",
                tabId: senderTabId
            });
        }
    } catch (_) {}

    port.onDisconnect.addListener(() => {
        hudPorts.delete(port);
    });
});

// Hydrate HUD on tab switch ONLY if that specific tab has an active/grace-period task
chrome.tabs.onActivated.addListener(async (activeInfo) => {
    if (!taskStore.has(activeInfo.tabId)) return;
    await syncHudToTab(activeInfo.tabId);
});

chrome.runtime.onInstalled.addListener(() => {
    chrome.storage.session.set({ activeSession: null, connected: false, browserWide: true });
    loadBlockedPatterns();
    connect();
});

chrome.tabs.onUpdated.addListener(async (tabId, changeInfo, tab) => {
    const newUrl = changeInfo.url || tab.url || tab.pendingUrl;

    if (newUrl && attachedTabs.has(tabId) && isUrlBlocked(newUrl, blockedPatterns)) {
        try { await chrome.debugger.detach({ tabId }); } catch (_) {}
        attachedTabs.delete(tabId);
        removeTaskForTab(tabId);
        if (currentWs && currentWs.readyState === WebSocket.OPEN) {
            try {
                currentWs.send(JSON.stringify({
                    type: "EVENT",
                    event: "TAB_BLOCKED_DETACHED",
                    tabId,
                    url: newUrl,
                    error: `BLOCKED_BY_SITE_POLICY: Access to '${newUrl}' is restricted by site blacklist policy.`
                }));
            } catch (_) {}
        }
        return;
    }

    if (taskStore.has(tabId)) {
        const existing = taskStore.get(tabId);
        if (existing && changeInfo.title) {
            existing.tabTitle = changeInfo.title;
            taskStore.set(tabId, existing);
            persistTaskStore();
        }
        if (changeInfo.status === "complete" || changeInfo.title) {
            await syncHudToTab(tabId);
        }
    }
});

// § 4.A: Optimistic CDP Network Interception, Source Tracking & Dialog Event Forwarder
chrome.debugger.onEvent.addListener((source, method, params) => {
    const tabId = source.tabId;
    if (!tabId) return;
    const subSessionId = source.sessionId || null;

    if (method === "Debugger.paused") {
        const cdpTarget = subSessionId ? { tabId, sessionId: subSessionId } : { tabId };
        const win = activeTraceWindows.get(tabId);
        if (!win) {
            return;
        }

        const reason = params?.reason || "paused";
        const frames = compactCallFrames(params?.callFrames, 16);
        const topKey = frames[0]
            ? `${frames[0].scriptId}:${frames[0].lineNumber}:${frames[0].columnNumber}`
            : reason;
        const trapCount = (win.trapHits.get(topKey) || 0) + 1;
        win.trapHits.set(topKey, trapCount);

        const isAntiDebugTrap =
            (reason === "other" || reason === "debugCommand") && trapCount >= 3;

        if (isAntiDebugTrap) {
            win.antiDebugBypassed = true;
            chrome.debugger
                .sendCommand(cdpTarget, "Debugger.setSkipAllPauses", { skip: true })
                .catch(() => {});
            chrome.debugger.sendCommand(cdpTarget, "Debugger.resume", {}).catch(() => {});
            return;
        }

        const captureAndResume = async () => {
            const runtimeValues = [];
            try {
                if (
                    win.captureRuntimeValues &&
                    !win.antiDebugBypassed &&
                    frames.length > 0 &&
                    params?.callFrames?.[0]?.scopeChain?.[0]?.object?.objectId
                ) {
                    const scopeObjId = params.callFrames[0].scopeChain[0].object.objectId;
                    const propsRes = await Promise.race([
                        chrome.debugger.sendCommand(cdpTarget, "Runtime.getProperties", {
                            objectId: scopeObjId,
                            ownProperties: true
                        }),
                        new Promise((resolve) => setTimeout(() => resolve(null), 20))
                    ]);
                    if (propsRes?.result) {
                        for (const p of propsRes.result.slice(0, 8)) {
                            const val = p?.value;
                            if (!p?.name || !val) continue;
                            if (val.value !== undefined) {
                                runtimeValues.push({
                                    name: p.name,
                                    value_preview: String(val.value).slice(0, 200)
                                });
                            } else if (val.description) {
                                runtimeValues.push({
                                    name: p.name,
                                    value_preview: String(val.description).slice(0, 200)
                                });
                            }
                        }
                    }
                }
            } catch (_) {
            } finally {
                chrome.debugger.sendCommand(cdpTarget, "Debugger.resume", {}).catch(() => {});
            }

            if (frames.length > 0 && win.pausedStacks.length < MAX_TRACED_PAUSES_PER_WINDOW) {
                const stackEntry = {
                    reason,
                    sessionId: subSessionId,
                    timestampMs: Date.now(),
                    hitBreakpoints: params?.hitBreakpoints || [],
                    callFrames: frames,
                    asyncStackTrace: compactAsyncStack(params?.asyncStackTrace, 0),
                    runtimeValues
                };
                win.pausedStacks.push(stackEntry);
                if (currentWs && currentWs.readyState === WebSocket.OPEN) {
                    try {
                        currentWs.send(
                            JSON.stringify({
                                type: "TRACE_PAUSED_STACK",
                                tabId,
                                payload: stackEntry
                            })
                        );
                    } catch (_) {}
                }
            }
        };

        captureAndResume();
        return;
    }

    if (method === "Debugger.scriptParsed") {
        const url = params?.url || "";
        const isDefaultCtx = params?.executionContextAuxData?.isDefault !== false;
        if (!isDefaultCtx || isInternalSourceUrl(url)) {
            return;
        }
        const scriptObj = {
            scriptId: params.scriptId,
            sessionId: subSessionId,
            url,
            hash: params.hash || "",
            startLine: params.startLine || 0,
            endLine: params.endLine || 0,
            endColumn: params.endColumn || 0,
            length: params.length || null,
            isModule: !!params.isModule,
            sourceMapURL: params.sourceMapURL || "",
            executionContextAuxData: params.executionContextAuxData || null,
            parsedAtMs: Date.now()
        };
        const st = sourceTrackedTabs.get(tabId);
        const key = subSessionId ? `${subSessionId}:${params.scriptId}` : params.scriptId;
        if (st) {
            st.scripts.set(key, scriptObj);
        }
        const win = activeTraceWindows.get(tabId);
        if (win) {
            win.newScripts.push(scriptObj);
        }
        queueSourceCatalogUpdate(tabId, scriptObj, null);
        return;
    }

    if (method === "CSS.styleSheetAdded") {
        const hdr = params?.header;
        if (!hdr?.styleSheetId) return;
        const url = hdr.sourceURL || "";
        if (isInternalSourceUrl(url)) return;
        const sheetObj = {
            styleSheetId: hdr.styleSheetId,
            sessionId: subSessionId,
            sourceURL: url,
            isInline: !!hdr.isInline,
            length: hdr.length || 0,
            addedAtMs: Date.now()
        };
        const st = sourceTrackedTabs.get(tabId);
        if (st) {
            st.stylesheets.set(hdr.styleSheetId, sheetObj);
        }
        const win = activeTraceWindows.get(tabId);
        if (win) {
            win.newStylesheets.push(sheetObj);
        }
        queueSourceCatalogUpdate(tabId, null, sheetObj);
        return;
    }

    if (method === "Target.attachedToTarget") {
        const childSessionId = params?.sessionId;
        const targetType = params?.targetInfo?.type || "";
        const st = sourceTrackedTabs.get(tabId);
        if (childSessionId && st && st.includeSubtargets && (targetType === "iframe" || targetType === "worker")) {
            st.subSessions.add(childSessionId);
            const subTarget = { tabId, sessionId: childSessionId };
            chrome.debugger.sendCommand(subTarget, "Debugger.enable", { maxScriptsCacheSize: 50000000 }).catch(() => {});
            chrome.debugger.sendCommand(subTarget, "Runtime.enable", {}).catch(() => {});
            chrome.debugger.sendCommand(subTarget, "Network.enable", { maxPostDataSize: 65536 }).catch(() => {});
        }
        return;
    }

    if (method === "Page.javascriptDialogOpening" || method === "Page.javascriptDialogClosed") {
        if (currentWs && currentWs.readyState === WebSocket.OPEN) {
            try {
                currentWs.send(JSON.stringify({
                    type: "EVENT",
                    event: method,
                    tabId,
                    payload: params || {}
                }));
            } catch (_) {}
        }
        return;
    }

    // § 4.A.2 & 4.A.3: Capture XHR/Fetch/Document for cURL replay + Script/Stylesheet initiator stacks for Source Tracing
    if (method === "Network.requestWillBeSent") {
        const resourceType = params?.type || "Fetch";
        const lowerType = String(resourceType).toLowerCase();
        const isCurlTarget = lowerType === "xhr" || lowerType === "fetch" || lowerType === "document";
        const isSourceTarget = lowerType === "script" || lowerType === "stylesheet";
        if (!isCurlTarget && !isSourceTarget) {
            return;
        }
        const now = Date.now();
        const reqObj = params?.request || {};
        const requestId = params?.requestId || `req_${now}`;
        const url = reqObj.url || "";
        const httpMethod = (reqObj.method || "GET").toUpperCase();
        const postData = reqObj.postData ? String(reqObj.postData).slice(0, 65536) : null;

        const rawInit = params?.initiator;
        const compactInitiator = rawInit ? {
            type: rawInit.type || "other",
            url: rawInit.url || "",
            lineNumber: rawInit.lineNumber ?? 0,
            columnNumber: rawInit.columnNumber ?? 0,
            stack: rawInit.stack ? {
                callFrames: compactCallFrames(rawInit.stack.callFrames, 12),
                parent: compactAsyncStack(rawInit.stack.parent, 0)
            } : null
        } : null;

        const win = activeTraceWindows.get(tabId);
        if (win && compactInitiator && !isInternalSourceUrl(url)) {
            const initEntry = {
                requestId,
                sessionId: subSessionId,
                url,
                method: httpMethod,
                resourceType,
                postData: postData ? postData.slice(0, 300) : null,
                timestampMs: now,
                initiator: compactInitiator
            };
            win.networkInitiators.push(initEntry);
            if (currentWs && currentWs.readyState === WebSocket.OPEN) {
                try {
                    currentWs.send(JSON.stringify({
                        type: "SCRIPT_NETWORK_INITIATOR",
                        tabId,
                        payload: initEntry
                    }));
                } catch (_) {}
            }
        } else if (isSourceTarget && compactInitiator && !isInternalSourceUrl(url)) {
            if (currentWs && currentWs.readyState === WebSocket.OPEN) {
                try {
                    currentWs.send(JSON.stringify({
                        type: "SCRIPT_NETWORK_INITIATOR",
                        tabId,
                        payload: {
                            requestId,
                            sessionId: subSessionId,
                            url,
                            method: httpMethod,
                            resourceType,
                            timestampMs: now,
                            initiator: compactInitiator
                        }
                    }));
                } catch (_) {}
            }
        }

        if (!isCurlTarget) {
            return;
        }

        const latestStep = latestStepByTab.get(tabId);
        const isCorrelated = latestStep && now - latestStep.timestamp <= NETWORK_CORRELATION_WINDOW_MS;
        const correlatedRpcId = isCorrelated ? latestStep.rpcId : null;
        const correlatedToolName = isCorrelated ? (latestStep.toolName || null) : null;
        const correlatedIntent = isCorrelated ? (latestStep.intent || null) : null;

        const headers = reqObj.headers || {};
        const curlCommand = buildCurlString(httpMethod, url, headers, postData);

        const captured = {
            requestId,
            tabId,
            rpcId: correlatedRpcId,
            toolName: correlatedToolName,
            intent: correlatedIntent,
            resourceType,
            url,
            method: httpMethod,
            headers,
            postData,
            status: null,
            responseHeaders: null,
            responseBody: null,
            timestamp: now,
            curlCommand
        };
        pendingNetworkRequests.set(requestId, captured);
        if (pendingNetworkRequests.size > 150) {
            const oldestKey = pendingNetworkRequests.keys().next().value;
            pendingNetworkRequests.delete(oldestKey);
        }

        const task = taskStore.get(tabId);
        if (task) {
            task.networkCalls = Array.isArray(task.networkCalls) ? task.networkCalls : [];
            task.networkCalls.push(captured);
            if (task.networkCalls.length > MAX_NETWORK_CALLS_PER_TAB) {
                task.networkCalls.shift();
            }
            taskStore.set(tabId, task);
            broadcastHudStateToAllTabs(tabId);
        }

        if (currentWs && currentWs.readyState === WebSocket.OPEN) {
            try {
                currentWs.send(JSON.stringify({
                    type: "EVENT",
                    event: "NETWORK_CAPTURE",
                    tabId,
                    payload: {
                        requestId,
                        rpc_id: correlatedRpcId,
                        tool_name: correlatedToolName,
                        intent: correlatedIntent,
                        resourceType,
                        url,
                        method: httpMethod,
                        headers,
                        postData,
                        timestamp_ms: now
                    }
                }));
            } catch (_) {}
        }
    } else if (method === "Network.responseReceived") {
        const requestId = params?.requestId;
        const status = params?.response?.status || null;
        const responseHeaders = params?.response?.headers || {};
        if (requestId && pendingNetworkRequests.has(requestId)) {
            const cap = pendingNetworkRequests.get(requestId);
            cap.status = status;
            cap.responseHeaders = responseHeaders;

            // Attempt early response body extraction
            try {
                chrome.debugger.sendCommand({ tabId }, "Network.getResponseBody", { requestId }, (bodyRes) => {
                    if (!chrome.runtime.lastError && bodyRes && bodyRes.body) {
                        const bodyText = bodyRes.base64Encoded ? "[base64 binary]" : bodyRes.body;
                        cap.responseBody = bodyText.length > 102400 ? bodyText.slice(0, 102400) + "\n... (truncated)" : bodyText;
                        broadcastHudStateToAllTabs(tabId);
                    }
                });
            } catch (_) {}

            if (currentWs && currentWs.readyState === WebSocket.OPEN) {
                try {
                    currentWs.send(JSON.stringify({
                        type: "EVENT",
                        event: "Network.responseReceived",
                        tabId,
                        payload: {
                            requestId,
                            resourceType: cap.resourceType,
                            response: {
                                status,
                                headers: responseHeaders
                            }
                        }
                    }));
                } catch (_) {}
            }
            broadcastHudStateToAllTabs(tabId);
        }
    } else if (method === "Network.loadingFinished") {
        const requestId = params?.requestId;
        if (requestId && pendingNetworkRequests.has(requestId)) {
            const cap = pendingNetworkRequests.get(requestId);
            try {
                chrome.debugger.sendCommand({ tabId }, "Network.getResponseBody", { requestId }, (bodyRes) => {
                    if (!chrome.runtime.lastError && bodyRes && bodyRes.body) {
                        const bodyText = bodyRes.base64Encoded ? "[base64 binary]" : bodyRes.body;
                        cap.responseBody = bodyText.length > 102400 ? bodyText.slice(0, 102400) + "\n... (truncated)" : bodyText;

                        if (currentWs && currentWs.readyState === WebSocket.OPEN) {
                            try {
                                currentWs.send(JSON.stringify({
                                    type: "EVENT",
                                    event: "NETWORK_CAPTURE",
                                    tabId,
                                    payload: {
                                        requestId: cap.requestId,
                                        rpc_id: cap.rpcId,
                                        tool_name: cap.toolName,
                                        intent: cap.intent,
                                        resourceType: cap.resourceType,
                                        url: cap.url,
                                        method: cap.method,
                                        headers: cap.headers,
                                        postData: cap.postData,
                                        status: cap.status,
                                        responseHeaders: cap.responseHeaders,
                                        responseBody: cap.responseBody,
                                        timestamp_ms: cap.timestamp
                                    }
                                }));
                            } catch (_) {}
                        }
                        broadcastHudStateToAllTabs(tabId);
                    }
                    pendingNetworkRequests.delete(requestId);
                });
            } catch (_) {
                pendingNetworkRequests.delete(requestId);
            }
        }
    } else if (method === "Network.loadingFailed") {
        const requestId = params?.requestId;
        if (requestId && pendingNetworkRequests.has(requestId)) {
            pendingNetworkRequests.delete(requestId);
        }
    }
});

chrome.tabs.onCreated.addListener((tab) => {
    if (currentWs && currentWs.readyState === WebSocket.OPEN) {
        try {
            currentWs.send(JSON.stringify({
                type: "EVENT",
                event: "Target.targetCreated",
                tabId: tab.id,
                openerTabId: tab.openerTabId || null,
                url: tab.url || tab.pendingUrl || "",
                isPopup: !!tab.openerTabId
            }));
        } catch (_) {}
    }
});

function cleanupSourceStateForTab(tabId) {
    sourceTrackedTabs.delete(tabId);
    activeTraceWindows.delete(tabId);
    const q = sourceBatchQueues.get(tabId);
    if (q?.timer) clearTimeout(q.timer);
    sourceBatchQueues.delete(tabId);
}

chrome.debugger.onDetach.addListener((source) => {
    if (source.tabId) {
        attachedTabs.delete(source.tabId);
        cleanupSourceStateForTab(source.tabId);
        removeTaskForTab(source.tabId);
    }
});

chrome.tabs.onRemoved.addListener((tabId) => {
    attachedTabs.delete(tabId);
    cleanupSourceStateForTab(tabId);
    removeTaskForTab(tabId);
});

chrome.runtime.onMessage.addListener((msg, sender, sendResponse) => {
    if (msg.action === "hud_pin") {
        const tid = Number(msg.tabId || sender?.tab?.id);
        if (tid) {
            if (msg.pinned) {
                pinnedTabs.add(tid);
                if (completionTimers.has(tid)) {
                    clearTimeout(completionTimers.get(tid));
                    completionTimers.delete(tid);
                }
            } else {
                pinnedTabs.delete(tid);
                const task = taskStore.get(tid);
                const isDone = !task || task.status === "completed" || task.status === "error";
                scheduleTaskCompletionCleanup(tid, isDone ? IDLE_COMPLETE_HOLD_MS : IDLE_COMPLETE_HOLD_MS);
            }
        }
        sendResponse({ success: true, pinned: tid ? pinnedTabs.has(tid) : false });
        return true;
    } else if (msg.action === "hud_inspection_state") {
        const tid = Number(msg.tabId || sender?.tab?.id);
        if (tid) {
            if (msg.inspecting) {
                inspectedTabs.add(tid);
                if (completionTimers.has(tid)) {
                    clearTimeout(completionTimers.get(tid));
                    completionTimers.delete(tid);
                }
            } else {
                inspectedTabs.delete(tid);
                const task = taskStore.get(tid);
                if (task && (task.status === "completed" || task.status === "error")) {
                    scheduleTaskCompletionCleanup(tid, IDLE_COMPLETE_HOLD_MS);
                }
            }
        }
        sendResponse({ success: true });
        return true;
    } else if (msg.action === "hud_dismiss") {
        const tid = Number(msg.tabId || sender?.tab?.id);
        if (tid) {
            pinnedTabs.delete(tid);
            inspectedTabs.delete(tid);
            removeTaskForTab(tid);
        }
        sendResponse({ success: true });
        return true;
    } else if (msg.action === "hud_focus_tab" && msg.tabId) {
        chrome.tabs.update(Number(msg.tabId), { active: true }).then(() => {
            sendResponse({ success: true });
        }).catch((e) => sendResponse({ success: false, error: e.message }));
        return true;
    } else if (msg.action === "hud_replay_curl") {
        if (currentWs && currentWs.readyState === WebSocket.OPEN) {
            const id = `replay_${Date.now()}`;
            currentWs.send(JSON.stringify({
                type: "REPLAY_CURL",
                id,
                tabId: msg.tabId,
                request_id: msg.requestId,
                curl: msg.curl
            }));
            sendResponse({ success: true, result: { status: "Dispatched" } });
        } else {
            sendResponse({ success: false, error: "Daemon disconnected" });
        }
        return true;
    } else if (msg.action === "attach" && msg.tabId) {
        (async () => {
            const tabId = Number(msg.tabId);
            if (!tabId || isNaN(tabId)) {
                sendResponse({ success: false, error: "Invalid tab ID" });
                return;
            }
            try {
                await resolveTargetTab(tabId);
                await chrome.storage.session.set({ activeSession: tabId });
                await upsertAgentTaskState({
                    tabId,
                    intent: `Attached to Tab #${tabId}`,
                    executingCmd: `Executing :: attach(#${tabId}) on Tab :: #${tabId} (Active Tab)`,
                    status: "completed"
                });
                sendResponse({ success: true });
            } catch (err) {
                sendResponse({ success: false, error: err.message });
            }
        })();
        return true;
    } else if (msg.action === "disconnect" || msg.action === "detach_all") {
        (async () => {
            try {
                await clearAllBanners();
                const count = attachedTabs.size;
                for (const tabId of Array.from(attachedTabs)) {
                    try { await chrome.debugger.detach({ tabId }); } catch (_) {}
                    attachedTabs.delete(tabId);
                }
                await chrome.storage.session.set({ activeSession: null });
                sendResponse({ success: true, detachedCount: count });
            } catch (err) {
                sendResponse({ success: false, error: err.message });
            }
        })();
        return true;
    } else if (msg.action === "get_sessions") {
        (async () => {
            try {
                const sessionRes = await chrome.storage.session.get(["activePort"]);
                const isConnected = !!currentWs && currentWs.readyState === WebSocket.OPEN;
                const port = sessionRes?.activePort || 9222;

                const sessions = [];
                for (const tabId of attachedTabs) {
                    try {
                        const tab = await chrome.tabs.get(tabId);
                        sessions.push({
                            id: tab.id,
                            title: tab.title || `Tab #${tab.id}`,
                            url: tab.url || ""
                        });
                    } catch (_) {
                        sessions.push({
                            id: tabId,
                            title: `Tab #${tabId}`,
                            url: ""
                        });
                    }
                }
                sendResponse({
                    connected: isConnected,
                    activePort: port,
                    sessions
                });
            } catch (_) {
                sendResponse({ connected: false, activePort: 9222, sessions: [] });
            }
        })();
        return true;
    } else if (msg.action === "detach_tab") {
        (async () => {
            try {
                const tabId = Number(msg.tabId);
                if (tabId && attachedTabs.has(tabId)) {
                    try { await chrome.debugger.detach({ tabId }); } catch (_) {}
                    attachedTabs.delete(tabId);
                }
                removeTaskForTab(tabId);
                sendResponse({ success: true });
            } catch (err) {
                sendResponse({ success: false, error: err.message });
            }
        })();
        return true;
    } else if (msg.action === "status") {
        chrome.storage.session.get(["connected", "activeSession", "activePort"], (res) => {
            sendResponse({ connected: !!res.connected, activeSession: res.activeSession, activePort: res.activePort });
        });
        return true;
    } else if (msg.action === "set_port") {
        const port = Number(msg.port);
        chrome.storage.session.set({ preferredPort: port }, () => {
            sendResponse({ success: true });
            if (currentWs) {
                try { currentWs.close(); } catch (_) {}
            }
            reconnectDelayMs = 500;
            connect(port);
        });
        return true;
    }
});

try {
    chrome.alarms.create("onlydoms-ws-keepalive", { periodInMinutes: 0.5 });
} catch (_) {
    try { chrome.alarms.create("onlydoms-ws-keepalive", { periodInMinutes: 1 }); } catch (_) {}
}

chrome.alarms.onAlarm.addListener((alarm) => {
    if (alarm.name === "onlydoms-ws-keepalive") {
        if (!currentWs || currentWs.readyState !== WebSocket.OPEN) {
            connect();
        }
    }
});

connect();
