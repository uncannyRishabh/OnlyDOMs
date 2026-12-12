/**
 * OnlyDOMs Popup Control Center & Site Policy Manager
 */

const STORAGE_KEY_BLACKLIST = "blockedDomains";

const connectionPill = document.getElementById("connectionPill");
const connectionText = document.getElementById("connectionText");
const activePortNumber = document.getElementById("activePortNumber");
const sessionCountBadge = document.getElementById("sessionCountBadge");
const sessionsList = document.getElementById("sessionsList");
const emergencyDetachBtn = document.getElementById("emergencyDetachBtn");
const blockedCountBadge = document.getElementById("blockedCountBadge");
const clearAllBtn = document.getElementById("clearAllBtn");
const addPatternForm = document.getElementById("addPatternForm");
const patternInput = document.getElementById("patternInput");
const inputError = document.getElementById("inputError");
const blacklistContainer = document.getElementById("blacklistContainer");
const settingsDisclosure = document.getElementById("settingsDisclosure");
const customPortInput = document.getElementById("customPortInput");
const savePortBtn = document.getElementById("savePortBtn");
const statusToast = document.getElementById("statusToast");
const confirmClearDialog = document.getElementById("confirmClearDialog");
const confirmClearDesc = document.getElementById("confirmClearDesc");

let toastTimer = null;
let currentBlockedDomains = [];
let activeSessionsCache = [];

// ---------------------------------------------------------------------------
// Feedback Toast (Top-Layer Popover)
// ---------------------------------------------------------------------------
function showToast(message, durationMs = 2400) {
  if (toastTimer) clearTimeout(toastTimer);
  statusToast.textContent = message;
  try {
    if (!statusToast.matches(":popover-open")) {
      statusToast.showPopover();
    }
  } catch (_) {
    statusToast.style.display = "block";
  }
  toastTimer = setTimeout(() => {
    try {
      if (statusToast.matches(":popover-open")) {
        statusToast.hidePopover();
      }
    } catch (_) {
      statusToast.style.display = "none";
    }
  }, durationMs);
}

// ---------------------------------------------------------------------------
// Validation & Error Display
// ---------------------------------------------------------------------------
function showInputError(msg) {
  inputError.textContent = msg;
  inputError.hidden = false;
}

function clearInputError() {
  inputError.textContent = "";
  inputError.hidden = true;
}

// ---------------------------------------------------------------------------
// Site Blacklist Management (chrome.storage.local)
// ---------------------------------------------------------------------------
function normalizePattern(raw) {
  const trimmed = raw.trim();
  if (!trimmed) {
    throw new Error("Pattern cannot be empty.");
  }

  const lower = trimmed.toLowerCase();
  if (
    lower === "about:blank" ||
    lower.startsWith("chrome://") ||
    lower.startsWith("chrome-extension://") ||
    lower.startsWith("devtools://") ||
    lower.startsWith("edge://")
  ) {
    throw new Error("Internal browser URLs cannot be blocked.");
  }

  if (trimmed.startsWith("*.")) {
    const root = trimmed.slice(2).trim();
    if (!root || root.includes("*") || root.includes("/")) {
      throw new Error("Invalid wildcard format. Expected: *.example.com");
    }
    return `*.${root.toLowerCase()}`;
  }

  if (trimmed.includes("://")) {
    try {
      const parsed = new URL(trimmed);
      return parsed.href.toLowerCase();
    } catch (_) {
      return trimmed.toLowerCase();
    }
  }

  return trimmed.toLowerCase();
}

async function loadBlacklist() {
  try {
    const data = await chrome.storage.local.get(STORAGE_KEY_BLACKLIST);
    currentBlockedDomains = Array.isArray(data[STORAGE_KEY_BLACKLIST])
      ? data[STORAGE_KEY_BLACKLIST]
      : [];
    renderBlacklist(currentBlockedDomains);
  } catch (err) {
    console.error("[OnlyDOMs] Failed to load blacklist:", err);
  }
}

async function saveBlacklist(domains) {
  currentBlockedDomains = domains;
  await chrome.storage.local.set({ [STORAGE_KEY_BLACKLIST]: domains });
  renderBlacklist(domains);
}

function renderBlacklist(domains) {
  blacklistContainer.innerHTML = "";
  blockedCountBadge.textContent = `${domains.length} blocked`;

  if (domains.length === 0) {
    clearAllBtn.hidden = true;
    blacklistContainer.innerHTML = `
      <div class="empty-state">
        <p class="empty-title">All sites permitted</p>
        <p class="empty-desc">No blocked domains. Agents can inspect all non-internal browser tabs.</p>
      </div>
    `;
    return;
  }

  clearAllBtn.hidden = false;

  domains.forEach((pattern) => {
    const item = document.createElement("div");
    item.className = "blacklist-item";

    const meta = document.createElement("div");
    meta.className = "pattern-meta";

    const tag = document.createElement("span");
    tag.className = "pattern-type-tag";
    if (pattern.startsWith("*.")) {
      tag.textContent = "Wildcard";
    } else if (pattern.includes("://") || pattern.includes("/")) {
      tag.textContent = "Prefix";
    } else {
      tag.textContent = "Exact";
    }

    const text = document.createElement("span");
    text.className = "pattern-text-label";
    text.textContent = pattern;
    text.title = pattern;

    meta.appendChild(tag);
    meta.appendChild(text);

    const deleteBtn = document.createElement("button");
    deleteBtn.className = "pattern-delete-btn";
    deleteBtn.type = "button";
    deleteBtn.innerHTML = `<svg viewBox="0 0 16 16" width="12" height="12" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" aria-hidden="true"><path d="M4 4l8 8M12 4l-8 8"/></svg>`;
    deleteBtn.title = `Remove ${pattern}`;
    deleteBtn.setAttribute("aria-label", `Remove ${pattern}`);
    deleteBtn.addEventListener("click", () => handleRemovePattern(pattern));

    item.appendChild(meta);
    item.appendChild(deleteBtn);
    blacklistContainer.appendChild(item);
  });
}

async function handleAddPattern(e) {
  e.preventDefault();
  clearInputError();

  const raw = patternInput.value;
  let normalized;
  try {
    normalized = normalizePattern(raw);
  } catch (err) {
    showInputError(err.message);
    patternInput.focus();
    return;
  }

  const exists = currentBlockedDomains.some(
    (p) => p.toLowerCase() === normalized.toLowerCase()
  );
  if (exists) {
    showInputError(`"${normalized}" is already blocked.`);
    patternInput.focus();
    return;
  }

  const updated = [normalized, ...currentBlockedDomains];
  await saveBlacklist(updated);
  patternInput.value = "";
  showToast(`Blocked ${normalized}`);
}

async function handleRemovePattern(patternToRemove) {
  const updated = currentBlockedDomains.filter((p) => p !== patternToRemove);
  await saveBlacklist(updated);
  showToast(`Removed ${patternToRemove}`);
}

function handleClearAll() {
  if (currentBlockedDomains.length === 0) return;
  confirmClearDesc.textContent = `Remove all ${currentBlockedDomains.length} blocked site pattern(s)? Agents will regain access to those domains.`;
  confirmClearDialog.showModal();
}

// ---------------------------------------------------------------------------
// Connection & Active Session Monitor
// ---------------------------------------------------------------------------
function updateConnectionUI(connected, port) {
  const displayPort = port || 9222;
  activePortNumber.textContent = `Port ${displayPort}`;
  if (customPortInput && document.activeElement !== customPortInput) {
    customPortInput.value = displayPort;
  }

  connectionPill.className = "connection-badge";
  if (connected) {
    connectionPill.classList.add("status-connected");
    connectionText.textContent = `Connected :${displayPort}`;
    connectionPill.title = `Connected to daemon hub on ws://127.0.0.1:${displayPort}/mcp-relay`;
  } else {
    connectionPill.classList.add("status-disconnected");
    connectionText.textContent = "Daemon Offline";
    connectionPill.title = "No active connection to MCP daemon";
  }
}

async function refreshSessionsAndStatus() {
  chrome.runtime.sendMessage({ action: "get_sessions" }, async (res) => {
    if (chrome.runtime.lastError || !res) {
      chrome.runtime.sendMessage({ action: "status" }, async (statusRes) => {
        if (!statusRes) return;
        updateConnectionUI(statusRes.connected, statusRes.activePort);
        await renderSingleOrEmptySession(statusRes.activeSession);
      });
      return;
    }

    updateConnectionUI(res.connected, res.activePort);
    renderActiveSessions(res.sessions || []);
  });
}

async function renderSingleOrEmptySession(singleTabId) {
  if (!singleTabId) {
    renderActiveSessions([]);
    return;
  }
  try {
    const tab = await chrome.tabs.get(singleTabId);
    renderActiveSessions([
      {
        id: tab.id,
        title: tab.title || "Untitled Tab",
        url: tab.url || "",
      },
    ]);
  } catch (_) {
    renderActiveSessions([
      {
        id: singleTabId,
        title: `Tab #${singleTabId}`,
        url: "",
      },
    ]);
  }
}

function renderActiveSessions(sessions) {
  activeSessionsCache = sessions;
  sessionsList.innerHTML = "";
  const count = sessions.length;
  sessionCountBadge.textContent = `${count} active`;
  if (count > 0) {
    sessionCountBadge.classList.add("active");
    emergencyDetachBtn.disabled = false;
  } else {
    sessionCountBadge.classList.remove("active");
    emergencyDetachBtn.disabled = true;
  }

  if (count === 0) {
    sessionsList.innerHTML = `
      <div class="empty-state">
        <p class="empty-title">No active tab leases</p>
        <p class="empty-desc">Tabs are leased automatically when an agent executes a browser tool.</p>
      </div>
    `;
    return;
  }

  sessions.forEach((s) => {
    const item = document.createElement("div");
    item.className = "session-item";

    const meta = document.createElement("div");
    meta.className = "session-meta";

    const headingLine = document.createElement("div");
    headingLine.className = "session-heading-line";

    const idBadge = document.createElement("span");
    idBadge.className = "session-id-pill";
    idBadge.textContent = `#${s.id}`;

    const titleSpan = document.createElement("span");
    titleSpan.className = "session-title-text";
    titleSpan.textContent = s.title || `Tab ${s.id}`;
    titleSpan.title = s.title || `Tab ${s.id}`;

    headingLine.appendChild(idBadge);
    headingLine.appendChild(titleSpan);
    meta.appendChild(headingLine);

    if (s.url) {
      const urlSpan = document.createElement("span");
      urlSpan.className = "session-url-preview";
      urlSpan.textContent = s.url;
      urlSpan.title = s.url;
      meta.appendChild(urlSpan);
    }

    const releaseBtn = document.createElement("button");
    releaseBtn.className = "session-detach-btn";
    releaseBtn.type = "button";
    releaseBtn.textContent = "Detach";
    releaseBtn.title = `Detach agent from tab #${s.id}`;
    releaseBtn.addEventListener("click", () => handleDetachSingle(s.id));

    item.appendChild(meta);
    item.appendChild(releaseBtn);
    sessionsList.appendChild(item);
  });
}

function handleDetachSingle(tabId) {
  chrome.runtime.sendMessage({ action: "detach_tab", tabId }, () => {
    showToast(`Detached tab #${tabId}`);
    refreshSessionsAndStatus();
  });
}

function handleEmergencyDetachAll() {
  if (activeSessionsCache.length === 0 && emergencyDetachBtn.disabled) return;

  emergencyDetachBtn.disabled = true;
  const labelSpan = emergencyDetachBtn.querySelector("span");
  if (labelSpan) labelSpan.textContent = "Detaching...";

  chrome.runtime.sendMessage({ action: "detach_all" }, (res) => {
    if (labelSpan) labelSpan.textContent = "Detach All";
    if (chrome.runtime.lastError || (res && !res.success)) {
      chrome.runtime.sendMessage({ action: "disconnect" }, () => {
        showToast("All agent sessions detached");
        refreshSessionsAndStatus();
      });
      return;
    }
    showToast("All agent sessions detached");
    refreshSessionsAndStatus();
  });
}

// ---------------------------------------------------------------------------
// Port Config
// ---------------------------------------------------------------------------
function handleSavePort() {
  const port = parseInt(customPortInput.value, 10);
  if (!port || isNaN(port) || port < 1024 || port > 65535) {
    showToast("Invalid port (1024 - 65535)");
    return;
  }

  chrome.runtime.sendMessage({ action: "set_port", port }, () => {
    showToast(`Connecting to port ${port}...`);
    settingsDisclosure.open = false;
    setTimeout(refreshSessionsAndStatus, 600);
  });
}

function initializeSyntaxChips() {
  document.querySelectorAll(".syntax-chip").forEach((btn) => {
    btn.addEventListener("click", () => {
      const template = btn.getAttribute("data-template");
      if (template) {
        patternInput.value = template;
        patternInput.focus();
        clearInputError();
      }
    });
  });
}

// ---------------------------------------------------------------------------
// Initialization
// ---------------------------------------------------------------------------
function initializeEventListeners() {
  addPatternForm.addEventListener("submit", handleAddPattern);
  patternInput.addEventListener("input", clearInputError);
  clearAllBtn.addEventListener("click", handleClearAll);
  emergencyDetachBtn.addEventListener("click", handleEmergencyDetachAll);
  savePortBtn.addEventListener("click", handleSavePort);

  settingsDisclosure.addEventListener("toggle", () => {
    if (settingsDisclosure.open) {
      customPortInput.focus();
    }
  });

  confirmClearDialog.addEventListener("close", async () => {
    if (confirmClearDialog.returnValue === "confirm") {
      await saveBlacklist([]);
      showToast("Site blacklist cleared");
    }
  });

  initializeSyntaxChips();

  chrome.storage.onChanged.addListener((changes, area) => {
    if (area === "local" && changes[STORAGE_KEY_BLACKLIST]) {
      const newList = changes[STORAGE_KEY_BLACKLIST].newValue || [];
      currentBlockedDomains = newList;
      renderBlacklist(newList);
    }
    if (area === "session" && (changes.connected || changes.activePort || changes.activeSession)) {
      refreshSessionsAndStatus();
    }
  });
}

document.addEventListener("DOMContentLoaded", async () => {
  initializeEventListeners();
  await loadBlacklist();
  await refreshSessionsAndStatus();
  setInterval(refreshSessionsAndStatus, 2000);
});
