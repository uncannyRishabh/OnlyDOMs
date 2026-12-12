/**
 * OnlyDOMs Top-Layer Agent HUD (<mcp-agent-hud>)
 *
 * Architecture & Modern Web Guidance compliance:
 * - Strict per-tab injection & 5s post-task removal lifecycle
 * - CSS-driven pointer-events gating (eliminates stale inline hit-test passthrough)
 * - Closed Shadow DOM with @layer cascade, rem typography, and forced-colors support
 * - Native <details>/<summary> exclusive accordions with ::details-content transitions
 * - Accessible role="tablist"/role="tab"/role="tabpanel" with border-underline indicator
 * - Pointer-capture + keyboard arrow-key draggable handle with live-region announcements
 * - Top-layer [popover="manual"] with @starting-style and transition-behavior: allow-discrete
 */

(() => {
    if (window !== window.top) return;

    const removeLegacyBanners = () => {
        const legacy = document.getElementById("onlydoms-banner-host");
        if (legacy && legacy.parentNode) {
            legacy.parentNode.removeChild(legacy);
        }
    };
    removeLegacyBanners();

    if (window.__mcpAgentHudInitialized) {
        return;
    }
    window.__mcpAgentHudInitialized = true;

    const HUD_TAG = "mcp-agent-hud";
    const HUD_ID = "__mcp_agent_hud_host__";
    const HUD_ATTR = "data-mcp-internal-ignore";
    const AUTO_HIDE_DELAY_MS = 5000;
    const UNMOUNT_ANIM_MS = 180;
    const STORAGE_KEY_POS = "__onlydoms_hud_pos__";

    try {
        if (typeof customElements !== "undefined" && !customElements.get(HUD_TAG)) {
            class McpAgentHudElement extends HTMLElement {}
            customElements.define(HUD_TAG, McpAgentHudElement);
        }
    } catch (_) {}

    const existingHost = document.getElementById(HUD_ID);
    if (existingHost && existingHost.parentNode) {
        existingHost.parentNode.removeChild(existingHost);
    }

    const host = document.createElement(HUD_TAG);
    host.id = HUD_ID;
    host.setAttribute(HUD_ATTR, "true");
    host.setAttribute("popover", "manual");

    host.style.setProperty("all", "initial", "important");
    host.style.setProperty("position", "fixed", "important");
    host.style.setProperty("inset", "0", "important");
    host.style.setProperty("width", "0", "important");
    host.style.setProperty("height", "0", "important");
    host.style.setProperty("margin", "0", "important");
    host.style.setProperty("padding", "0", "important");
    host.style.setProperty("border", "none", "important");
    host.style.setProperty("background", "transparent", "important");
    host.style.setProperty("overflow", "visible", "important");
    host.style.setProperty("z-index", "2147483647", "important");
    host.style.setProperty("pointer-events", "none", "important");
    host.style.setProperty("display", "none", "important");

    const shadow = host.attachShadow({ mode: "closed" });

    // Monochrome 1.5px-stroke SVG icons (decorative, marked aria-hidden)
    const ICONS = {
        grip: `<svg viewBox="0 0 16 16" width="12" height="12" fill="currentColor" aria-hidden="true"><circle cx="5.5" cy="3.5" r="1.15"/><circle cx="10.5" cy="3.5" r="1.15"/><circle cx="5.5" cy="8" r="1.15"/><circle cx="10.5" cy="8" r="1.15"/><circle cx="5.5" cy="12.5" r="1.15"/><circle cx="10.5" cy="12.5" r="1.15"/></svg>`,
        telemetry: `<svg viewBox="0 0 16 16" width="13" height="13" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M2.5 4.5 6 8l-3.5 3.5M7.5 11.5h6"/></svg>`,
        network: `<svg viewBox="0 0 16 16" width="13" height="13" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 5h10M10.5 2.5 13 5l-2.5 2.5M13 11H3M5.5 13.5 3 11l2.5-2.5"/></svg>`,
        copy: `<svg viewBox="0 0 16 16" width="12" height="12" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="5.5" y="5.5" width="8" height="8" rx="1.5"/><path d="M3 10.5v-7A1.5 1.5 0 0 1 4.5 2h7"/></svg>`,
        detach: `<svg viewBox="0 0 16 16" width="12" height="12" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M9 2.5H4.5a2 2 0 0 0-2 2v7a2 2 0 0 0 2 2H9M11 11l3-3-3-3M6 8h8"/></svg>`,
        pin: `<svg viewBox="0 0 24 24" width="12" height="12" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><g transform="rotate(40 12 12)"><line x1="12" y1="17" x2="12" y2="22"/><path d="M5 17h14v-1.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V6h1a2 2 0 0 0 0-4H8a2 2 0 0 0 0 4h1v4.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24Z"/></g></svg>`,
        chevron: `<svg viewBox="0 0 16 16" width="12" height="12" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4 6l4 4 4-4"/></svg>`,
        close: `<svg viewBox="0 0 16 16" width="12" height="12" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4 4l8 8M12 4l-8 8"/></svg>`,
        check: `<svg viewBox="0 0 16 16" width="12" height="12" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3.5 8.5l3 3 6-7"/></svg>`,
        alert: `<svg viewBox="0 0 16 16" width="12" height="12" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="8" cy="8" r="6"/><path d="M8 5.2v3.3M8 11h.01"/></svg>`,
        pulse: `<svg viewBox="0 0 16 16" width="12" height="12" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M1.5 8h2.8l1.7-4.5 3.2 9L11.2 8h3.3"/></svg>`,
        info: `<svg viewBox="0 0 16 16" width="11" height="11" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="8" cy="8" r="6"/><path d="M8 7v4M8 5h.01"/></svg>`,
        arrowRight: `<svg viewBox="0 0 16 16" width="11" height="11" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M6 3.5 10.5 8 6 12.5"/></svg>`
    };

    const styleEl = document.createElement("style");
    styleEl.textContent = `
        @layer reset, base, components;

        @layer reset {
            :host {
                all: initial !important;
                position: fixed !important;
                inset: 0 !important;
                width: 0 !important;
                height: 0 !important;
                margin: 0 !important;
                padding: 0 !important;
                border: none !important;
                background: transparent !important;
                overflow: visible !important;
                z-index: 2147483647 !important;
                pointer-events: none !important;
                font-size: 16px !important;
                font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Inter, Roboto, sans-serif !important;
                line-height: 1.45 !important;
                color-scheme: dark !important;
                -webkit-font-smoothing: antialiased !important;

                /* Neutral Graphite Semantic Tokens (no neon-indigo/cyan cliches) */
                --hud-bg-base: #141518;
                --hud-bg-surface: #1b1d22;
                --hud-bg-elevated: #23262d;
                --hud-bg-inset: #0e0f12;
                --hud-border: rgba(255, 255, 255, 0.11);
                --hud-border-strong: rgba(255, 255, 255, 0.22);
                --hud-text-primary: #f4f4f5;
                --hud-text-secondary: #b4b8c0;
                --hud-text-muted: #7c828d;
                --hud-accent: #60a5fa;
                --hud-accent-bg: rgba(96, 165, 250, 0.14);
                --hud-success: #34d399;
                --hud-success-bg: rgba(52, 211, 153, 0.14);
                --hud-danger: #f87171;
                --hud-danger-bg: rgba(248, 113, 113, 0.14);
                --hud-warn: #fbbf24;
                --hud-font-mono: ui-monospace, "SF Mono", Menlo, Consolas, monospace;
                --hud-shadow: 0 12px 32px -4px rgba(0, 0, 0, 0.56), 0 2px 6px rgba(0, 0, 0, 0.35);
            }

            button, summary, details, div, span, pre, code {
                box-sizing: border-box;
            }
        }

        @layer base {
            :host([popover]:popover-open) {
                display: block !important;
            }

            :host(:not(:popover-open)),
            :host([data-hidden="true"]),
            :host([data-mcp-cloaked="true"]),
            :host(.cloaked) {
                display: none !important;
                visibility: hidden !important;
                pointer-events: none !important;
            }

            .visually-hidden {
                position: absolute;
                width: 1px;
                height: 1px;
                padding: 0;
                margin: -1px;
                overflow: hidden;
                clip-path: inset(50%);
                white-space: nowrap;
                border: 0;
            }
        }

        @layer components {
            .hud-root {
                position: fixed;
                z-index: 2147483647;
                pointer-events: none;
                display: flex;
                flex-direction: column;
                align-items: flex-end;
                gap: 0.5rem;
                margin: 0;
                padding: 0;
                color: var(--hud-text-primary);
                opacity: 0;
                transition-property: opacity, transform, display, overlay;
                transition-duration: 180ms;
                transition-timing-function: cubic-bezier(0.16, 1, 0.3, 1);
                transition-behavior: allow-discrete;
            }

            @media (prefers-reduced-motion: no-preference) {
                .hud-root {
                    transform: translate3d(0, 6px, 0) scale(0.985);
                }
            }

            .hud-root.flip-down {
                flex-direction: column-reverse;
            }

            .hud-root.mounted:not(.unmounting):not(.cloaked) {
                opacity: 1;
                transform: translate3d(0, 0, 0) scale(1);

                @starting-style {
                    opacity: 0;
                    transform: translate3d(0, 6px, 0) scale(0.985);
                }
            }

            .hud-root:not(.mounted),
            .hud-root.unmounting,
            .hud-root.cloaked {
                opacity: 0;
                pointer-events: none !important;
            }

            .hud-root.cloaked,
            .hud-root.cloaked * {
                display: none !important;
                visibility: hidden !important;
                pointer-events: none !important;
            }

            /* -------------------------------------------------------------
               Hit-Test Safety: ONLY visible mounted surfaces capture events
            ------------------------------------------------------------- */
            .hud-root.mounted:not(.unmounting):not(.cloaked) .pill-shell {
                pointer-events: auto;
            }

            .hud-root.mounted:not(.unmounting):not(.cloaked) .hud-drawer.open {
                pointer-events: auto;
            }

            /* -------------------------------------------------------------
               Expandable Telemetry & Network Drawer
            ------------------------------------------------------------- */
            .hud-drawer {
                pointer-events: none;
                width: 27.5rem;
                max-width: calc(100vw - 1.5rem);
                height: 24rem;
                max-height: calc(100vh - 6rem);
                background: var(--hud-bg-base);
                border: 1px solid var(--hud-border);
                border-radius: 0.75rem;
                box-shadow: var(--hud-shadow);
                display: none;
                flex-direction: column;
                overflow: hidden;
                transform-origin: bottom right;
                opacity: 0;
                transition-property: display, opacity, transform;
                transition-duration: 180ms;
                transition-timing-function: cubic-bezier(0.16, 1, 0.3, 1);
                transition-behavior: allow-discrete;
            }

            .hud-root.flip-down .hud-drawer {
                transform-origin: top right;
            }

            .hud-drawer.open {
                display: flex;
                opacity: 1;
                transform: translate3d(0, 0, 0) scale(1);

                @starting-style {
                    opacity: 0;
                    transform: translate3d(0, 6px, 0) scale(0.985);
                }
            }

            /* Drawer Header */
            .drawer-header {
                display: flex;
                align-items: center;
                justify-content: space-between;
                min-block-size: 2.375rem;
                padding: 0.25rem 0.625rem;
                border-bottom: 1px solid var(--hud-border);
                background: var(--hud-bg-surface);
                gap: 0.5rem;
                flex-shrink: 0;
            }

            .drawer-header-left {
                display: flex;
                align-items: center;
                gap: 0.5rem;
                min-width: 0;
            }

            .drawer-tabs {
                display: flex;
                align-items: center;
                gap: 0.125rem;
            }

            .drawer-tab-btn {
                appearance: none;
                background: transparent;
                border: 0;
                position: relative;
                cursor: pointer;
                font-family: inherit;
                font-size: 0.75rem;
                font-weight: 500;
                padding: 0.375rem 0.625rem;
                border-radius: 0.375rem;
                color: var(--hud-text-muted);
                display: inline-flex;
                align-items: center;
                gap: 0.375rem;
                transition: color 140ms ease-out, background-color 140ms ease-out, scale 120ms ease-out;
            }

            .drawer-tab-btn:hover {
                color: var(--hud-text-primary);
                background: rgba(255, 255, 255, 0.05);
            }

            .drawer-tab-btn:active {
                scale: 0.97;
            }

            .drawer-tab-btn:focus-visible {
                outline: 2px solid var(--hud-accent);
                outline-offset: -2px;
            }

            .drawer-tab-btn[aria-selected="true"] {
                color: var(--hud-text-primary);
                font-weight: 600;
            }

            /* WCAG 1.4.1 & Forced Colors: underline via border-block-end, not color alone */
            .drawer-tab-btn[aria-selected="true"]::after {
                content: "";
                position: absolute;
                inset-inline: 0.5rem;
                inset-block-end: -0.25rem;
                border-block-end: 2px solid var(--hud-accent);
            }

            .tab-count-badge {
                font-family: var(--hud-font-mono);
                font-variant-numeric: tabular-nums;
                font-size: 0.6875rem;
                color: var(--hud-text-muted);
                background: rgba(255, 255, 255, 0.06);
                padding: 0.0625rem 0.375rem;
                border-radius: 999px;
            }

            .drawer-tab-btn[aria-selected="true"] .tab-count-badge {
                color: var(--hud-text-secondary);
                background: rgba(255, 255, 255, 0.10);
            }

            .drawer-header-right {
                display: flex;
                align-items: center;
                gap: 0.25rem;
                flex-shrink: 0;
            }

            .icon-action-btn,
            .icon-btn {
                appearance: none;
                background: transparent;
                border: 1px solid transparent;
                cursor: pointer;
                min-inline-size: 1.625rem;
                min-block-size: 1.625rem;
                padding: 0.25rem;
                display: inline-flex;
                align-items: center;
                justify-content: center;
                border-radius: 0.375rem;
                color: var(--hud-text-muted);
                transition: color 140ms ease-out, background-color 140ms ease-out, border-color 140ms ease-out, scale 120ms ease-out;
            }

            .icon-action-btn:hover,
            .icon-btn:hover {
                color: var(--hud-text-primary);
                background: rgba(255, 255, 255, 0.07);
            }

            .icon-action-btn:active,
            .icon-btn:active {
                scale: 0.96;
            }

            .icon-action-btn:focus-visible,
            .icon-btn:focus-visible {
                outline: 2px solid var(--hud-accent);
                outline-offset: 1px;
            }

            .icon-action-btn.danger:hover {
                color: var(--hud-danger);
                background: var(--hud-danger-bg);
            }

            .icon-btn.pinned,
            .icon-action-btn.pinned {
                color: var(--hud-accent);
                background: var(--hud-accent-bg);
                border-color: rgba(96, 165, 250, 0.35);
            }

            .icon-btn.pinned svg path,
            .icon-action-btn.pinned svg path {
                fill: currentColor;
                fill-opacity: 0.28;
            }

            /* Sub-bar: Tab Context + Explicit Icon+Text Status */
            .drawer-sub-bar {
                display: flex;
                align-items: center;
                justify-content: space-between;
                gap: 0.5rem;
                padding: 0.375rem 0.75rem;
                border-bottom: 1px solid var(--hud-border);
                background: var(--hud-bg-inset);
                font-size: 0.75rem;
                color: var(--hud-text-secondary);
                flex-shrink: 0;
            }

            .sub-bar-tab-title {
                color: var(--hud-text-secondary);
                font-weight: 500;
                white-space: nowrap;
                overflow: hidden;
                text-overflow: ellipsis;
                min-width: 0;
                font-variant-numeric: tabular-nums;
            }

            .sub-bar-status {
                display: inline-flex;
                align-items: center;
                gap: 0.3125rem;
                font-size: 0.6875rem;
                font-weight: 600;
                letter-spacing: 0.02em;
                color: var(--hud-accent);
                flex-shrink: 0;
            }

            .sub-bar-status.completed {
                color: var(--hud-success);
            }

            .sub-bar-status.error {
                color: var(--hud-danger);
            }

            /* Scrollable Telemetry Body */
            .drawer-body {
                flex: 1 1 auto;
                min-height: 0;
                overflow-y: auto;
                overscroll-behavior: contain;
                padding: 0.5rem 0.625rem;
                display: flex;
                flex-direction: column;
                gap: 0.375rem;
                font-size: 0.75rem;
                scrollbar-width: thin;
                scrollbar-color: rgba(255, 255, 255, 0.18) transparent;
            }

            @supports not (scrollbar-color: auto) {
                .drawer-body {
                    scrollbar-width: auto;
                }
                .drawer-body::-webkit-scrollbar {
                    width: 6px;
                }
                .drawer-body::-webkit-scrollbar-thumb {
                    background: rgba(255, 255, 255, 0.18);
                    border-radius: 999px;
                }
            }

            /* -------------------------------------------------------------
               Native <details>/<summary> Exclusive Accordion Items
            ------------------------------------------------------------- */
            .accordion-item {
                flex-shrink: 0;
                border-radius: 0.5rem;
                background: var(--hud-bg-surface);
                border: 1px solid var(--hud-border);
                overflow: hidden;
                transition: border-color 140ms ease-out, background-color 140ms ease-out;
            }

            .accordion-item:hover {
                border-color: var(--hud-border-strong);
            }

            .accordion-item[open] {
                border-color: rgba(96, 165, 250, 0.38);
                background: var(--hud-bg-elevated);
            }

            .accordion-header {
                list-style: none;
                display: flex;
                align-items: center;
                justify-content: space-between;
                padding: 0.4375rem 0.5625rem;
                cursor: pointer;
                user-select: none;
                gap: 0.5rem;
                min-block-size: 2rem;
            }

            .accordion-header::-webkit-details-marker {
                display: none;
            }

            .accordion-header:focus-visible {
                outline: 2px solid var(--hud-accent);
                outline-offset: -2px;
                border-radius: 0.375rem;
            }

            .accordion-title-group {
                display: flex;
                align-items: center;
                gap: 0.4375rem;
                overflow: hidden;
                min-width: 0;
                flex: 1;
            }

            .accordion-chevron {
                color: var(--hud-text-muted);
                transition: transform 180ms ease-out, color 140ms ease-out;
                display: inline-flex;
                align-items: center;
                justify-content: center;
                flex-shrink: 0;
            }

            .accordion-item[open] .accordion-chevron {
                transform: rotate(90deg);
                color: var(--hud-accent);
            }

            .step-index-label {
                font-size: 0.6875rem;
                font-family: var(--hud-font-mono);
                font-variant-numeric: tabular-nums;
                color: var(--hud-text-muted);
                flex-shrink: 0;
            }

            .tool-name-label {
                font-family: var(--hud-font-mono);
                font-size: 0.75rem;
                font-weight: 600;
                color: var(--hud-text-primary);
                white-space: nowrap;
                overflow: hidden;
                text-overflow: ellipsis;
                flex-shrink: 0;
                max-width: 10rem;
            }

            .cmd-preview-label {
                font-size: 0.75rem;
                color: var(--hud-text-muted);
                white-space: nowrap;
                overflow: hidden;
                text-overflow: ellipsis;
                flex: 1;
                min-width: 0;
            }

            .accordion-meta {
                display: flex;
                align-items: center;
                gap: 0.375rem;
                font-size: 0.6875rem;
                color: var(--hud-text-muted);
                flex-shrink: 0;
            }

            .latency-tag {
                font-family: var(--hud-font-mono);
                font-variant-numeric: tabular-nums;
                font-size: 0.6875rem;
                color: var(--hud-text-muted);
            }

            .accordion-item::details-content {
                interpolate-size: allow-keywords;
                overflow: clip;
                contain: layout;
            }

            .accordion-item:not([open])::details-content {
                block-size: 0;
            }

            @media (prefers-reduced-motion: no-preference) {
                .accordion-item::details-content {
                    transition: block-size 200ms ease-out, content-visibility 200ms allow-discrete;
                }
            }

            .accordion-content {
                padding: 0.5rem 0.625rem 0.625rem;
                border-top: 1px solid var(--hud-border);
                background: var(--hud-bg-inset);
                display: flex;
                flex-direction: column;
                gap: 0.5rem;
                font-size: 0.75rem;
                max-height: 17rem;
                overflow-y: auto;
                overscroll-behavior: contain;
                scrollbar-width: thin;
                scrollbar-color: rgba(255, 255, 255, 0.18) transparent;
            }

            .detail-section {
                display: flex;
                flex-direction: column;
                gap: 0.25rem;
            }

            .detail-heading {
                font-size: 0.6875rem;
                font-weight: 600;
                letter-spacing: 0.02em;
                color: var(--hud-text-secondary);
                display: flex;
                align-items: center;
                justify-content: space-between;
                gap: 0.5rem;
            }

            .detail-copy-wrap {
                display: inline-flex;
                align-items: center;
                gap: 0.375rem;
            }

            .detail-copy-btn {
                appearance: none;
                background: transparent;
                border: 1px solid var(--hud-border);
                cursor: pointer;
                font-family: inherit;
                font-size: 0.6875rem;
                font-weight: 500;
                color: var(--hud-text-secondary);
                min-inline-size: 1.5rem;
                min-block-size: 1.5rem;
                padding: 0.125rem 0.4375rem;
                border-radius: 0.25rem;
                display: inline-flex;
                align-items: center;
                gap: 0.25rem;
                transition: background-color 140ms ease-out, color 140ms ease-out, border-color 140ms ease-out;
            }

            .detail-copy-btn:hover {
                background: rgba(255, 255, 255, 0.08);
                color: var(--hud-text-primary);
                border-color: var(--hud-border-strong);
            }

            .detail-copy-btn:focus-visible {
                outline: 2px solid var(--hud-accent);
                outline-offset: 1px;
            }

            .detail-copy-btn[data-copied] {
                color: var(--hud-success);
                border-color: rgba(52, 211, 153, 0.4);
            }

            .copy-live-status {
                font-size: 0.6875rem;
                color: var(--hud-success);
            }

            .code-block {
                font-family: var(--hud-font-mono);
                font-size: 0.6875rem;
                line-height: 1.45;
                color: var(--hud-text-secondary);
                background: var(--hud-bg-base);
                border: 1px solid var(--hud-border);
                padding: 0.4375rem 0.5625rem;
                border-radius: 0.375rem;
                white-space: pre-wrap;
                word-break: break-word;
                overflow-wrap: anywhere;
                max-height: 9rem;
                overflow: auto;
                overscroll-behavior: contain;
                margin: 0;
                scrollbar-width: thin;
                scrollbar-color: rgba(255, 255, 255, 0.18) transparent;
            }

            .code-block.response-block {
                max-height: 11rem;
                border-color: rgba(96, 165, 250, 0.22);
            }

            .code-block:focus-visible {
                outline: 2px solid var(--hud-accent);
                outline-offset: 1px;
            }

            .rust-sanitization-note {
                display: flex;
                align-items: flex-start;
                gap: 0.375rem;
                font-size: 0.6875rem;
                color: var(--hud-text-muted);
                line-height: 1.35;
                margin-top: 0.125rem;
                padding-top: 0.375rem;
                border-top: 1px solid var(--hud-border);
            }

            .rust-sanitization-note svg {
                flex-shrink: 0;
                margin-top: 0.125rem;
                color: var(--hud-text-muted);
            }

            /* Network Rows */
            .method-label {
                font-family: var(--hud-font-mono);
                font-size: 0.6875rem;
                font-weight: 700;
                color: var(--hud-success);
                flex-shrink: 0;
            }

            .method-label.post {
                color: var(--hud-accent);
            }

            .method-label.other {
                color: var(--hud-warn);
            }

            .status-pill {
                font-family: var(--hud-font-mono);
                font-variant-numeric: tabular-nums;
                font-size: 0.6875rem;
                font-weight: 600;
                padding: 0.0625rem 0.375rem;
                border-radius: 0.25rem;
                flex-shrink: 0;
                border: 1px solid var(--hud-border);
                color: var(--hud-text-secondary);
            }

            .status-pill.ok {
                color: var(--hud-success);
                background: var(--hud-success-bg);
                border-color: rgba(52, 211, 153, 0.3);
            }

            .status-pill.err {
                color: var(--hud-danger);
                background: var(--hud-danger-bg);
                border-color: rgba(248, 113, 113, 0.3);
            }

            .network-action-badge {
                font-family: var(--hud-font-mono);
                font-size: 0.6875rem;
                color: var(--hud-text-secondary);
                background: rgba(255, 255, 255, 0.06);
                border: 1px solid var(--hud-border);
                padding: 0.0625rem 0.375rem;
                border-radius: 0.25rem;
                white-space: nowrap;
                flex-shrink: 0;
            }

            .curl-url {
                font-family: var(--hud-font-mono);
                font-size: 0.6875rem;
                color: var(--hud-text-secondary);
                white-space: nowrap;
                overflow: hidden;
                text-overflow: ellipsis;
                flex: 1;
                min-width: 0;
            }

            .curl-actions {
                display: flex;
                gap: 0.25rem;
                flex-shrink: 0;
            }

            .mini-btn {
                appearance: none;
                border: 1px solid var(--hud-border);
                cursor: pointer;
                font-family: inherit;
                font-size: 0.6875rem;
                font-weight: 500;
                min-block-size: 1.5rem;
                padding: 0.125rem 0.4375rem;
                border-radius: 0.25rem;
                background: rgba(255, 255, 255, 0.05);
                color: var(--hud-text-secondary);
                transition: background-color 140ms ease-out, color 140ms ease-out, border-color 140ms ease-out;
            }

            .mini-btn:hover {
                background: rgba(255, 255, 255, 0.11);
                color: var(--hud-text-primary);
                border-color: var(--hud-border-strong);
            }

            .mini-btn:focus-visible {
                outline: 2px solid var(--hud-accent);
                outline-offset: 1px;
            }

            .empty-placeholder {
                padding: 1.25rem 0.875rem;
                text-align: center;
                color: var(--hud-text-muted);
                font-size: 0.75rem;
                line-height: 1.45;
                border: 1px dashed var(--hud-border);
                border-radius: 0.5rem;
            }

            /* -------------------------------------------------------------
               Compact Floating Pill Shell (Restrained Graphite Surface)
            ------------------------------------------------------------- */
            .pill-shell {
                pointer-events: none;
                position: relative;
                width: 21.5rem;
                max-width: calc(100vw - 1.5rem);
                border-radius: 0.6875rem;
                background: var(--hud-bg-base);
                border: 1px solid var(--hud-border);
                box-shadow: var(--hud-shadow), inset 0 1px 0 rgba(255, 255, 255, 0.06);
                overflow: hidden;
                transition: border-color 160ms ease-out, box-shadow 160ms ease-out;
            }

            .pill-shell.running {
                border-color: rgba(96, 165, 250, 0.35);
            }

            .pill-shell.error {
                border-color: rgba(248, 113, 113, 0.4);
            }

            .pill-inner {
                position: relative;
                padding: 0.4375rem 0.625rem;
                display: flex;
                flex-direction: column;
                gap: 0.3125rem;
            }

            .pill-header-row {
                display: flex;
                align-items: center;
                justify-content: space-between;
                gap: 0.375rem;
                min-block-size: 1.375rem;
            }

            .header-left {
                display: flex;
                align-items: center;
                gap: 0.375rem;
                min-width: 0;
                flex: 1;
            }

            .hud-drag-handle {
                appearance: none;
                background: transparent;
                border: 0;
                cursor: grab;
                display: inline-flex;
                align-items: center;
                justify-content: center;
                color: var(--hud-text-muted);
                min-inline-size: 1.375rem;
                min-block-size: 1.375rem;
                padding: 0.125rem;
                border-radius: 0.25rem;
                touch-action: none;
                -webkit-user-select: none;
                user-select: none;
                flex-shrink: 0;
                transition: color 140ms ease-out, background-color 140ms ease-out;
            }

            .hud-drag-handle:hover {
                color: var(--hud-text-primary);
                background: rgba(255, 255, 255, 0.08);
            }

            .hud-drag-handle:focus-visible {
                outline: 2px solid var(--hud-accent);
                outline-offset: 1px;
            }

            .hud-drag-handle.dragging {
                cursor: grabbing;
                color: var(--hud-accent);
            }

            .status-indicator {
                display: inline-flex;
                align-items: center;
                justify-content: center;
                width: 0.625rem;
                height: 0.625rem;
                flex-shrink: 0;
            }

            .status-dot {
                width: 0.4375rem;
                height: 0.4375rem;
                border-radius: 999px;
                background: var(--hud-accent);
            }

            .pill-shell.running .status-dot {
                animation: statusPulse 1.6s ease-in-out infinite;
            }

            @keyframes statusPulse {
                0%, 100% { opacity: 1; }
                50% { opacity: 0.4; }
            }

            .pill-shell.completed .status-dot {
                background: var(--hud-success);
                animation: none;
            }

            .pill-shell.error .status-dot {
                background: var(--hud-danger);
                animation: none;
            }

            .pill-title-trigger {
                appearance: none;
                background: transparent;
                border: 0;
                padding: 0.125rem 0.25rem;
                margin: -0.125rem 0;
                border-radius: 0.25rem;
                cursor: pointer;
                text-align: start;
                font-family: inherit;
                font-size: 0.75rem;
                font-weight: 600;
                color: var(--hud-text-primary);
                white-space: nowrap;
                overflow: hidden;
                text-overflow: ellipsis;
                min-width: 0;
                flex: 1;
            }

            .pill-title-trigger:hover {
                background: rgba(255, 255, 255, 0.05);
            }

            .pill-title-trigger:focus-visible {
                outline: 2px solid var(--hud-accent);
                outline-offset: 1px;
            }

            .pill-tab-id {
                color: var(--hud-text-muted);
                font-family: var(--hud-font-mono);
                font-variant-numeric: tabular-nums;
                font-weight: 500;
                font-size: 0.6875rem;
                margin-inline-end: 0.3125rem;
            }

            .header-right {
                display: flex;
                align-items: center;
                gap: 0.125rem;
                flex-shrink: 0;
            }

            .details-chevron {
                display: inline-flex;
                transition: transform 180ms ease-out;
            }

            .details-chevron.open {
                transform: rotate(180deg);
            }

            /* Command / Intent Ticker */
            .cmd-ticker-viewport {
                position: relative;
                min-block-size: 1.5rem;
                overflow: hidden;
                background: var(--hud-bg-inset);
                border: 1px solid var(--hud-border);
                border-radius: 0.375rem;
                padding: 0.1875rem 0.4375rem;
                display: flex;
                align-items: center;
                gap: 0.375rem;
                cursor: pointer;
            }

            .cmd-prompt {
                color: var(--hud-text-muted);
                font-family: var(--hud-font-mono);
                font-size: 0.6875rem;
                font-weight: 700;
                flex-shrink: 0;
            }

            .cmd-ticker-item {
                width: 100%;
                font-family: var(--hud-font-mono);
                font-size: 0.6875rem;
                color: var(--hud-text-secondary);
                white-space: nowrap;
                overflow: hidden;
                text-overflow: ellipsis;
                transition: transform 130ms ease-out, opacity 130ms ease-out;
            }

            .cmd-ticker-item.slide-out {
                transform: translateY(-60%);
                opacity: 0;
            }

            .cmd-ticker-item.slide-in-start {
                transform: translateY(60%);
                opacity: 0;
                transition: none;
            }

            @media (prefers-reduced-motion: reduce) {
                .hud-root,
                .hud-drawer,
                .pill-shell,
                .cmd-ticker-item,
                .status-dot,
                .details-chevron,
                .accordion-chevron {
                    animation: none !important;
                    transition-duration: 0.01ms !important;
                }
            }

            @media (forced-colors: active) {
                .pill-shell,
                .hud-drawer,
                .accordion-item,
                .code-block,
                .cmd-ticker-viewport {
                    background: Canvas;
                    color: CanvasText;
                    border: 1px solid CanvasText;
                    box-shadow: none;
                }
                .icon-btn,
                .icon-action-btn,
                .mini-btn,
                .detail-copy-btn {
                    border: 1px solid ButtonText;
                    color: ButtonText;
                }
                .drawer-tab-btn[aria-selected="true"]::after {
                    border-block-end-color: Highlight;
                }
            }
        }
    `;

    // Build DOM structure inside Closed Shadow Root
    const root = document.createElement("div");
    root.className = "hud-root";

    const dragLiveRegion = document.createElement("div");
    dragLiveRegion.className = "visually-hidden";
    dragLiveRegion.setAttribute("aria-live", "polite");
    root.appendChild(dragLiveRegion);

    // 1. Expandable Telemetry Drawer
    const drawer = document.createElement("div");
    drawer.className = "hud-drawer";
    drawer.setAttribute("role", "region");
    drawer.setAttribute("aria-label", "OnlyDOMs Agent Telemetry");

    const drawerHeader = document.createElement("div");
    drawerHeader.className = "drawer-header";

    const drawerHeaderLeft = document.createElement("div");
    drawerHeaderLeft.className = "drawer-header-left";

    const drawerDragHandle = document.createElement("button");
    drawerDragHandle.type = "button";
    drawerDragHandle.className = "hud-drag-handle";
    drawerDragHandle.innerHTML = ICONS.grip;
    drawerDragHandle.setAttribute("aria-label", "Move HUD panel. Use arrow keys to reposition.");
    drawerDragHandle.title = "Drag or use arrow keys to move HUD";

    const drawerTabs = document.createElement("div");
    drawerTabs.className = "drawer-tabs";
    drawerTabs.setAttribute("role", "tablist");
    drawerTabs.setAttribute("aria-label", "Agent Telemetry Views");

    const rpcTabBtn = document.createElement("button");
    rpcTabBtn.type = "button";
    rpcTabBtn.id = "__hud_tab_rpc";
    rpcTabBtn.className = "drawer-tab-btn";
    rpcTabBtn.setAttribute("role", "tab");
    rpcTabBtn.setAttribute("aria-selected", "true");
    rpcTabBtn.innerHTML = `${ICONS.telemetry}<span>Telemetry</span><span id="__hud_rpc_count" class="tab-count-badge">0</span>`;

    const curlTabBtn = document.createElement("button");
    curlTabBtn.type = "button";
    curlTabBtn.id = "__hud_tab_curl";
    curlTabBtn.className = "drawer-tab-btn";
    curlTabBtn.setAttribute("role", "tab");
    curlTabBtn.setAttribute("aria-selected", "false");
    curlTabBtn.innerHTML = `${ICONS.network}<span>Network</span><span id="__hud_curl_count" class="tab-count-badge">0</span>`;

    drawerTabs.appendChild(rpcTabBtn);
    drawerTabs.appendChild(curlTabBtn);

    drawerHeaderLeft.appendChild(drawerDragHandle);
    drawerHeaderLeft.appendChild(drawerTabs);

    const drawerHeaderRight = document.createElement("div");
    drawerHeaderRight.className = "drawer-header-right";

    const drawerPinBtn = document.createElement("button");
    drawerPinBtn.type = "button";
    drawerPinBtn.className = "icon-action-btn";
    drawerPinBtn.innerHTML = ICONS.pin;
    drawerPinBtn.setAttribute("aria-label", "Pin HUD to screen");
    drawerPinBtn.setAttribute("aria-pressed", "false");
    drawerPinBtn.title = "Pin HUD to stay on screen";

    const copySummaryBtn = document.createElement("button");
    copySummaryBtn.type = "button";
    copySummaryBtn.className = "icon-action-btn";
    copySummaryBtn.innerHTML = ICONS.copy;
    copySummaryBtn.setAttribute("aria-label", "Copy task summary");
    copySummaryBtn.title = "Copy task summary to clipboard";

    const killBtn = document.createElement("button");
    killBtn.type = "button";
    killBtn.className = "icon-action-btn danger";
    killBtn.innerHTML = ICONS.detach;
    killBtn.setAttribute("aria-label", "Detach agent debugger from this tab");
    killBtn.title = "Detach agent debugger from this tab";

    const drawerCloseBtn = document.createElement("button");
    drawerCloseBtn.type = "button";
    drawerCloseBtn.className = "icon-action-btn";
    drawerCloseBtn.innerHTML = ICONS.close;
    drawerCloseBtn.setAttribute("aria-label", "Collapse telemetry drawer");
    drawerCloseBtn.title = "Collapse drawer";

    drawerHeaderRight.appendChild(drawerPinBtn);
    drawerHeaderRight.appendChild(copySummaryBtn);
    drawerHeaderRight.appendChild(killBtn);
    drawerHeaderRight.appendChild(drawerCloseBtn);

    drawerHeader.appendChild(drawerHeaderLeft);
    drawerHeader.appendChild(drawerHeaderRight);

    const drawerSubBar = document.createElement("div");
    drawerSubBar.className = "drawer-sub-bar";

    const subBarTitle = document.createElement("span");
    subBarTitle.className = "sub-bar-tab-title";
    subBarTitle.textContent = "Tab #1 · Active Tab";

    const subBarStatus = document.createElement("span");
    subBarStatus.className = "sub-bar-status";
    subBarStatus.innerHTML = `${ICONS.pulse}<span>Running</span>`;

    drawerSubBar.appendChild(subBarTitle);
    drawerSubBar.appendChild(subBarStatus);

    const drawerBody = document.createElement("div");
    drawerBody.className = "drawer-body";
    drawerBody.setAttribute("role", "tabpanel");
    drawerBody.setAttribute("aria-labelledby", "__hud_tab_rpc");
    drawerBody.tabIndex = 0;

    drawer.appendChild(drawerHeader);
    drawer.appendChild(drawerSubBar);
    drawer.appendChild(drawerBody);

    // 2. Compact Floating Pill Shell
    const pillShell = document.createElement("div");
    pillShell.className = "pill-shell running";

    const pillInner = document.createElement("div");
    pillInner.className = "pill-inner";

    const headerRow = document.createElement("div");
    headerRow.className = "pill-header-row";

    const headerLeft = document.createElement("div");
    headerLeft.className = "header-left";

    const pillDragHandle = document.createElement("button");
    pillDragHandle.type = "button";
    pillDragHandle.className = "hud-drag-handle";
    pillDragHandle.innerHTML = ICONS.grip;
    pillDragHandle.setAttribute("aria-label", "Move HUD pill. Use arrow keys to reposition.");
    pillDragHandle.title = "Drag or use arrow keys to move HUD";

    const statusIndicator = document.createElement("span");
    statusIndicator.className = "status-indicator";
    statusIndicator.setAttribute("aria-hidden", "true");
    const statusDot = document.createElement("span");
    statusDot.className = "status-dot";
    statusIndicator.appendChild(statusDot);

    const pillTitle = document.createElement("button");
    pillTitle.type = "button";
    pillTitle.className = "pill-title-trigger";
    pillTitle.setAttribute("aria-expanded", "false");
    pillTitle.innerHTML = `<span class="pill-tab-id">#1</span>Active Tab`;

    headerLeft.appendChild(pillDragHandle);
    headerLeft.appendChild(statusIndicator);
    headerLeft.appendChild(pillTitle);

    const headerRight = document.createElement("div");
    headerRight.className = "header-right";

    const detailsBtn = document.createElement("button");
    detailsBtn.type = "button";
    detailsBtn.className = "icon-btn";
    detailsBtn.setAttribute("aria-label", "Toggle telemetry drawer");
    detailsBtn.setAttribute("aria-expanded", "false");
    detailsBtn.innerHTML = `<span class="details-chevron">${ICONS.chevron}</span>`;
    detailsBtn.title = "Toggle telemetry drawer";

    const pinBtn = document.createElement("button");
    pinBtn.type = "button";
    pinBtn.className = "icon-btn";
    pinBtn.innerHTML = ICONS.pin;
    pinBtn.setAttribute("aria-label", "Pin HUD to screen");
    pinBtn.setAttribute("aria-pressed", "false");
    pinBtn.title = "Pin HUD to stay on screen";

    const closeBtn = document.createElement("button");
    closeBtn.type = "button";
    closeBtn.className = "icon-btn";
    closeBtn.innerHTML = ICONS.close;
    closeBtn.setAttribute("aria-label", "Dismiss HUD");
    closeBtn.title = "Dismiss HUD";

    headerRight.appendChild(detailsBtn);
    headerRight.appendChild(pinBtn);
    headerRight.appendChild(closeBtn);

    headerRow.appendChild(headerLeft);
    headerRow.appendChild(headerRight);

    const cmdViewport = document.createElement("div");
    cmdViewport.className = "cmd-ticker-viewport";
    const cmdPrompt = document.createElement("span");
    cmdPrompt.className = "cmd-prompt";
    cmdPrompt.setAttribute("aria-hidden", "true");
    cmdPrompt.textContent = ">";
    const cmdItem = document.createElement("div");
    cmdItem.className = "cmd-ticker-item";
    cmdViewport.appendChild(cmdPrompt);
    cmdViewport.appendChild(cmdItem);

    pillInner.appendChild(headerRow);
    pillInner.appendChild(cmdViewport);
    pillShell.appendChild(pillInner);

    root.appendChild(drawer);
    root.appendChild(pillShell);

    shadow.appendChild(styleEl);
    shadow.appendChild(root);

    const mountHostToDom = () => {
        removeLegacyBanners();
        const targetParent = document.documentElement || document.body;
        if (targetParent && host.parentNode !== targetParent) {
            targetParent.appendChild(host);
        }
    };

    if (document.documentElement || document.body) {
        mountHostToDom();
    } else {
        window.addEventListener("DOMContentLoaded", mountHostToDom, { once: true });
    }

    // -------------------------------------------------------------
    // Event Isolation: prevent clicks/scrolls inside HUD from leaking to page
    // -------------------------------------------------------------
    const stopPageLeak = (e) => {
        const path = e.composedPath ? e.composedPath() : [];
        if (path.includes(pillShell) || (isDrawerOpen && path.includes(drawer))) {
            e.stopPropagation();
        }
    };
    ["pointerdown", "mousedown", "mouseup", "click", "dblclick", "contextmenu", "wheel"].forEach((evt) => {
        root.addEventListener(evt, stopPageLeak);
    });

    // -------------------------------------------------------------
    // Draggable Repositioning (Pointer Capture + Keyboard Arrow Keys)
    // -------------------------------------------------------------
    let posX = null;
    let posY = null;
    let isDragging = false;
    let justDragged = false;
    let offsetX = 0;
    let offsetY = 0;
    let announceTimer = null;

    try {
        const rawPos = sessionStorage.getItem(STORAGE_KEY_POS);
        if (rawPos) {
            const parsed = JSON.parse(rawPos);
            if (typeof parsed.x === "number" && typeof parsed.y === "number") {
                posX = parsed.x;
                posY = parsed.y;
            }
        }
    } catch (_) {}

    function applyPosition(x, y) {
        const winW = window.innerWidth;
        const winH = window.innerHeight;
        const rootW = root.offsetWidth || 344;
        const rootH = root.offsetHeight || 64;

        const clampX = Math.max(10, Math.min(x, Math.max(10, winW - rootW - 10)));
        const clampY = Math.max(10, Math.min(y, Math.max(10, winH - rootH - 10)));

        root.style.setProperty("left", `${clampX}px`, "important");
        root.style.setProperty("top", `${clampY}px`, "important");
        root.style.setProperty("right", "auto", "important");
        root.style.setProperty("bottom", "auto", "important");

        if (clampY < winH * 0.45) {
            root.classList.add("flip-down");
        } else {
            root.classList.remove("flip-down");
        }

        posX = clampX;
        posY = clampY;

        try {
            sessionStorage.setItem(STORAGE_KEY_POS, JSON.stringify({ x: clampX, y: clampY }));
        } catch (_) {}
    }

    function announceMove(directionText) {
        dragLiveRegion.textContent = directionText;
        if (announceTimer) clearTimeout(announceTimer);
        announceTimer = setTimeout(() => {
            dragLiveRegion.textContent = "";
        }, 1000);
    }

    function initDrag(handleEl) {
        handleEl.addEventListener("pointerdown", (e) => {
            if (e.button !== 0) return;
            e.stopPropagation();
            e.preventDefault();

            const rect = root.getBoundingClientRect();
            offsetX = e.clientX - rect.left;
            offsetY = e.clientY - rect.top;
            isDragging = true;
            justDragged = false;

            handleEl.classList.add("dragging");
            try {
                handleEl.setPointerCapture(e.pointerId);
            } catch (_) {}
        });

        handleEl.addEventListener("pointermove", (e) => {
            if (!isDragging) return;
            if (typeof handleEl.hasPointerCapture === "function" && !handleEl.hasPointerCapture(e.pointerId)) {
                return;
            }
            justDragged = true;
            applyPosition(e.clientX - offsetX, e.clientY - offsetY);
        });

        const endDrag = () => {
            if (!isDragging) return;
            isDragging = false;
            handleEl.classList.remove("dragging");
            if (justDragged) {
                setTimeout(() => { justDragged = false; }, 80);
            }
        };

        handleEl.addEventListener("lostpointercapture", endDrag);
        handleEl.addEventListener("pointercancel", endDrag);

        // Keyboard positioning (Modern Web Guidance: Drag guide)
        handleEl.addEventListener("keydown", (e) => {
            const step = e.shiftKey ? 48 : 16;
            const rect = root.getBoundingClientRect();
            const curX = posX != null ? posX : rect.left;
            const curY = posY != null ? posY : rect.top;

            if (e.key === "ArrowLeft") {
                e.preventDefault();
                applyPosition(curX - step, curY);
                announceMove("HUD moved left");
            } else if (e.key === "ArrowRight") {
                e.preventDefault();
                applyPosition(curX + step, curY);
                announceMove("HUD moved right");
            } else if (e.key === "ArrowUp") {
                e.preventDefault();
                applyPosition(curX, curY - step);
                announceMove("HUD moved up");
            } else if (e.key === "ArrowDown") {
                e.preventDefault();
                applyPosition(curX, curY + step);
                announceMove("HUD moved down");
            }
        });
    }

    initDrag(pillDragHandle);
    initDrag(drawerDragHandle);

    const onWindowResize = () => {
        if (posX != null && posY != null) {
            applyPosition(posX, posY);
        }
    };
    window.addEventListener("resize", onWindowResize, { passive: true });

    // -------------------------------------------------------------
    // Internal State & Lifecycle Management
    // -------------------------------------------------------------
    let activeTasks = [];
    let selectedTaskIdx = 0;
    let viewerTabId = null;
    let isMounted = false;
    let isDrawerOpen = false;
    let isHovered = false;
    let isPinned = false;
    let isDestroyed = false;
    let pendingRemoval = false;
    let activeDrawerTab = "rpc"; // "rpc" | "curl"
    let lastRenderedCmd = "";
    let autoHideTimer = null;
    let unmountTimer = null;
    let hoverLeaveTimer = null;
    let hudPort = null;
    let openTelemetryRpcId = null;
    let openNetworkRequestId = null;

    function clearTimers() {
        if (autoHideTimer) {
            clearTimeout(autoHideTimer);
            autoHideTimer = null;
        }
        if (unmountTimer) {
            clearTimeout(unmountTimer);
            unmountTimer = null;
        }
        if (hoverLeaveTimer) {
            clearTimeout(hoverLeaveTimer);
            hoverLeaveTimer = null;
        }
    }

    function notifyInspectionState() {
        const inspecting = !!(isDrawerOpen || isHovered);
        const currentTask = activeTasks[selectedTaskIdx] || activeTasks[0];
        if (typeof chrome !== "undefined" && chrome.runtime?.sendMessage) {
            try {
                chrome.runtime.sendMessage({
                    action: "hud_inspection_state",
                    tabId: currentTask?.tabId || viewerTabId,
                    inspecting
                });
            } catch (_) {}
        }
    }

    function toggleDrawer(forceState) {
        const target = forceState !== undefined ? !!forceState : !isDrawerOpen;
        if (target === isDrawerOpen) return;
        isDrawerOpen = target;

        pillTitle.setAttribute("aria-expanded", String(isDrawerOpen));
        detailsBtn.setAttribute("aria-expanded", String(isDrawerOpen));

        const chevron = shadow.querySelector(".details-chevron");
        if (chevron) {
            chevron.classList.toggle("open", isDrawerOpen);
        }

        if (isDrawerOpen) {
            drawer.classList.add("open");
            renderDrawer(activeTasks[selectedTaskIdx] || activeTasks[0]);
        } else {
            drawer.classList.remove("open");
            if (pendingRemoval && !isPinned && !isHovered) {
                teardownAndRemoveHud();
                return;
            }
        }
        notifyInspectionState();
    }

    function setPinnedState(pinned) {
        isPinned = !!pinned;
        pinBtn.classList.toggle("pinned", isPinned);
        pinBtn.setAttribute("aria-pressed", String(isPinned));
        pinBtn.title = isPinned ? "HUD is pinned. Click to unpin." : "Pin HUD to screen";

        drawerPinBtn.classList.toggle("pinned", isPinned);
        drawerPinBtn.setAttribute("aria-pressed", String(isPinned));
        drawerPinBtn.title = isPinned ? "HUD is pinned. Click to unpin." : "Pin HUD to screen";

        if (isPinned) {
            clearTimers();
        } else if (pendingRemoval && !isDrawerOpen && !isHovered) {
            teardownAndRemoveHud();
            return;
        }

        const currentTask = activeTasks[selectedTaskIdx] || activeTasks[0];
        if (currentTask && currentTask.tabId && typeof chrome !== "undefined" && chrome.runtime?.sendMessage) {
            try {
                chrome.runtime.sendMessage({ action: "hud_pin", tabId: currentTask.tabId, pinned: isPinned });
            } catch (_) {}
        }
    }

    function showPopoverTopLayer() {
        if (isDestroyed) return;
        pendingRemoval = false;
        mountHostToDom();
        clearTimers();

        host.removeAttribute("data-hidden");
        host.style.setProperty("display", "block", "important");

        try {
            if (typeof host.showPopover === "function" && !host.matches(":popover-open")) {
                host.showPopover();
            }
        } catch (_) {}

        requestAnimationFrame(() => {
            root.classList.remove("unmounting");
            root.classList.add("mounted");
            isMounted = true;

            if (posX != null && posY != null) {
                applyPosition(posX, posY);
            } else {
                const defaultX = window.innerWidth - (root.offsetWidth || 344) - 20;
                const defaultY = window.innerHeight - (root.offsetHeight || 64) - 20;
                applyPosition(defaultX, defaultY);
            }
        });
    }

    function setCloakState(cloaked) {
        if (cloaked) {
            host.setAttribute("data-mcp-cloaked", "true");
            host.classList.add("cloaked");
            host.style.setProperty("display", "none", "important");
            root.classList.add("cloaked");
        } else {
            host.removeAttribute("data-mcp-cloaked");
            host.classList.remove("cloaked");
            root.classList.remove("cloaked");
            if (isMounted) {
                host.style.setProperty("display", "block", "important");
            } else {
                host.style.setProperty("display", "none", "important");
            }
        }
    }

    function hidePopoverTopLayer() {
        if (isDrawerOpen || isPinned || isHovered) {
            return;
        }
        forceHidePopoverTopLayer();
    }

    function forceHidePopoverTopLayer() {
        clearTimers();
        isPinned = false;
        isHovered = false;
        isDrawerOpen = false;
        drawer.classList.remove("open");
        pillTitle.setAttribute("aria-expanded", "false");
        detailsBtn.setAttribute("aria-expanded", "false");
        const chevron = shadow.querySelector(".details-chevron");
        if (chevron) chevron.classList.remove("open");

        pinBtn.classList.remove("pinned");
        pinBtn.setAttribute("aria-pressed", "false");
        drawerPinBtn.classList.remove("pinned");
        drawerPinBtn.setAttribute("aria-pressed", "false");

        host.setAttribute("data-hidden", "true");
        root.classList.remove("mounted");
        root.classList.add("unmounting");
        isMounted = false;

        unmountTimer = setTimeout(() => {
            try {
                if (typeof host.hidePopover === "function" && host.matches(":popover-open")) {
                    host.hidePopover();
                }
            } catch (_) {}
            host.style.setProperty("display", "none", "important");
            root.classList.remove("unmounting");
        }, UNMOUNT_ANIM_MS);
    }

    function teardownAndRemoveHud() {
        if (isDestroyed) return;
        isDestroyed = true;
        clearTimers();

        if (typeof chrome !== "undefined" && chrome.runtime?.onMessage) {
            try { chrome.runtime.onMessage.removeListener(onDirectMessage); } catch (_) {}
        }
        window.removeEventListener("resize", onWindowResize);
        if (hudPort) {
            try { hudPort.disconnect(); } catch (_) {}
            hudPort = null;
        }

        host.setAttribute("data-hidden", "true");
        root.classList.remove("mounted");
        root.classList.add("unmounting");
        isMounted = false;

        setTimeout(() => {
            try {
                if (typeof host.hidePopover === "function" && host.matches(":popover-open")) {
                    host.hidePopover();
                }
            } catch (_) {}
            if (host.parentNode) {
                host.parentNode.removeChild(host);
            }
            window.__mcpAgentHudInitialized = false;
        }, UNMOUNT_ANIM_MS);
    }

    function scheduleIdleAutoHide(delayMs = AUTO_HIDE_DELAY_MS) {
        if (autoHideTimer) clearTimeout(autoHideTimer);
        if (isDrawerOpen || isHovered || isPinned) return;
        autoHideTimer = setTimeout(() => {
            if (!isDrawerOpen && !isHovered && !isPinned) {
                teardownAndRemoveHud();
            }
        }, delayMs);
    }

    function animateCmdTicker(newCmdText) {
        const clean = (newCmdText || "").trim();
        if (!clean || clean === lastRenderedCmd) {
            if (!cmdItem.textContent) cmdItem.textContent = clean;
            return;
        }
        if (!lastRenderedCmd) {
            lastRenderedCmd = clean;
            cmdItem.textContent = clean;
            return;
        }
        lastRenderedCmd = clean;
        requestAnimationFrame(() => {
            cmdItem.classList.add("slide-out");
            setTimeout(() => {
                cmdItem.classList.remove("slide-out");
                cmdItem.classList.add("slide-in-start");
                cmdItem.textContent = clean;
                requestAnimationFrame(() => {
                    requestAnimationFrame(() => {
                        cmdItem.classList.remove("slide-in-start");
                    });
                });
            }, 75);
        });
    }

    function formatJsonSafely(val, maxChars = 8000) {
        if (val === undefined || val === null) return "None";
        try {
            let target = val;
            if (typeof target === "string") {
                const trimmed = target.trim();
                if ((trimmed.startsWith("{") && trimmed.endsWith("}")) || (trimmed.startsWith("[") && trimmed.endsWith("]"))) {
                    try {
                        target = JSON.parse(trimmed);
                    } catch (_) {}
                }
            }
            const str = typeof target === "string" ? target : JSON.stringify(target, null, 2);
            if (str.length > maxChars) {
                return str.slice(0, maxChars) + "\n... (truncated for display)";
            }
            return str;
        } catch (_) {
            return String(val);
        }
    }

    function createCopyControl(textProvider, ariaLabel) {
        const wrap = document.createElement("span");
        wrap.className = "detail-copy-wrap";

        const btn = document.createElement("button");
        btn.type = "button";
        btn.className = "detail-copy-btn";
        btn.setAttribute("aria-label", ariaLabel);
        btn.innerHTML = `${ICONS.copy}<span>Copy</span>`;

        const live = document.createElement("span");
        live.className = "copy-live-status visually-hidden";
        live.setAttribute("role", "status");

        let copyTimer = null;
        btn.addEventListener("click", async (e) => {
            e.stopPropagation();
            const text = textProvider();
            try {
                await navigator.clipboard.writeText(text);
                clearTimeout(copyTimer);
                btn.setAttribute("data-copied", "");
                btn.innerHTML = `${ICONS.check}<span>Copied</span>`;
                live.textContent = "Copied";
                copyTimer = setTimeout(() => {
                    btn.removeAttribute("data-copied");
                    btn.innerHTML = `${ICONS.copy}<span>Copy</span>`;
                    live.textContent = "";
                }, 1800);
            } catch (_) {
                live.textContent = "Copy failed";
            }
        });

        wrap.appendChild(btn);
        wrap.appendChild(live);
        return wrap;
    }

    function renderDrawer(currentTask) {
        if (!currentTask) return;

        const task = currentTask;
        const status = task.status || "running";

        subBarTitle.textContent = `Tab #${task.tabId} · ${task.tabTitle || "Active Tab"}`;
        subBarStatus.className = "sub-bar-status";
        if (status === "completed") {
            subBarStatus.classList.add("completed");
            subBarStatus.innerHTML = `${ICONS.check}<span>Completed</span>`;
        } else if (status === "error") {
            subBarStatus.classList.add("error");
            subBarStatus.innerHTML = `${ICONS.alert}<span>Error</span>`;
        } else {
            subBarStatus.innerHTML = `${ICONS.pulse}<span>Running</span>`;
        }

        const logs = Array.isArray(task.logs) ? task.logs : [];
        const calls = Array.isArray(task.networkCalls) ? task.networkCalls : [];

        const rpcBadge = shadow.getElementById("__hud_rpc_count");
        if (rpcBadge) rpcBadge.textContent = String(logs.length);

        const curlBadge = shadow.getElementById("__hud_curl_count");
        if (curlBadge) curlBadge.textContent = String(calls.length);

        drawerBody.setAttribute("aria-labelledby", activeDrawerTab === "rpc" ? "__hud_tab_rpc" : "__hud_tab_curl");
        drawerBody.innerHTML = "";

        if (activeDrawerTab === "rpc") {
            if (logs.length === 0) {
                const empty = document.createElement("div");
                empty.className = "empty-placeholder";
                empty.textContent = `Awaiting tool invocations · ${task.executingCmd || "Idle"}`;
                drawerBody.appendChild(empty);
                return;
            }

            logs.slice().reverse().forEach((entry, idx) => {
                const entryId = entry.rpcId || (entry.timestamp ? `log_ts_${entry.timestamp}` : `log_orig_${logs.indexOf(entry)}`);
                const isExpanded = openTelemetryRpcId === entryId;

                const item = document.createElement("details");
                item.className = "accordion-item";
                item.setAttribute("name", "hud-telemetry-items");
                if (isExpanded) item.open = true;

                const hdr = document.createElement("summary");
                hdr.className = "accordion-header";

                const titleGroup = document.createElement("div");
                titleGroup.className = "accordion-title-group";

                const chevron = document.createElement("span");
                chevron.className = "accordion-chevron";
                chevron.innerHTML = ICONS.arrowRight;

                const stepIdx = document.createElement("span");
                stepIdx.className = "step-index-label";
                stepIdx.textContent = `#${logs.length - idx}`;

                const toolName = document.createElement("span");
                toolName.className = "tool-name-label";
                toolName.textContent = entry.toolName || entry.tool_name || "mcp_tool";

                const cmdPreview = document.createElement("span");
                cmdPreview.className = "cmd-preview-label";
                cmdPreview.textContent = entry.intent || entry.executingCmd || "";

                titleGroup.appendChild(chevron);
                titleGroup.appendChild(stepIdx);
                titleGroup.appendChild(toolName);
                titleGroup.appendChild(cmdPreview);

                const meta = document.createElement("div");
                meta.className = "accordion-meta";
                if (entry.latencyMs != null) {
                    const lat = document.createElement("span");
                    lat.className = "latency-tag";
                    lat.textContent = `${entry.latencyMs}ms`;
                    meta.appendChild(lat);
                }

                hdr.appendChild(titleGroup);
                hdr.appendChild(meta);

                const content = document.createElement("div");
                content.className = "accordion-content";

                if (entry.intent) {
                    const intentSec = document.createElement("div");
                    intentSec.className = "detail-section";
                    const intentHdr = document.createElement("div");
                    intentHdr.className = "detail-heading";
                    intentHdr.textContent = "Step Intent";
                    const intentBox = document.createElement("pre");
                    intentBox.className = "code-block";
                    intentBox.tabIndex = 0;
                    const intentCode = document.createElement("code");
                    intentCode.textContent = entry.intent;
                    intentBox.appendChild(intentCode);
                    intentSec.appendChild(intentHdr);
                    intentSec.appendChild(intentBox);
                    content.appendChild(intentSec);
                }

                const reqSec = document.createElement("div");
                reqSec.className = "detail-section";
                const reqFormatted = formatJsonSafely(entry.requestData || entry.executingCmd || { status: entry.status });
                const reqHdr = document.createElement("div");
                reqHdr.className = "detail-heading";
                const reqLabel = document.createElement("span");
                reqLabel.textContent = "Agent Request";
                reqHdr.appendChild(reqLabel);
                reqHdr.appendChild(createCopyControl(() => reqFormatted, "Copy agent request JSON"));
                const reqBox = document.createElement("pre");
                reqBox.className = "code-block";
                reqBox.tabIndex = 0;
                const reqCode = document.createElement("code");
                reqCode.textContent = reqFormatted;
                reqBox.appendChild(reqCode);
                reqSec.appendChild(reqHdr);
                reqSec.appendChild(reqBox);
                content.appendChild(reqSec);

                const respSec = document.createElement("div");
                respSec.className = "detail-section";
                const respFormatted = formatJsonSafely(entry.responseData || { status: entry.status, latency_ms: entry.latencyMs });
                const respHdr = document.createElement("div");
                respHdr.className = "detail-heading";
                const respLabel = document.createElement("span");
                respLabel.textContent = "Browser Response";
                respHdr.appendChild(respLabel);
                reqHdr.style.margin = "0";
                respHdr.appendChild(createCopyControl(() => respFormatted, "Copy browser response JSON"));
                const respBox = document.createElement("pre");
                respBox.className = "code-block response-block";
                respBox.tabIndex = 0;
                respBox.setAttribute("role", "region");
                respBox.setAttribute("aria-label", "Browser Generated Response");
                const respCode = document.createElement("code");
                respCode.textContent = respFormatted;
                respBox.appendChild(respCode);
                respSec.appendChild(respHdr);
                respSec.appendChild(respBox);

                const rustNote = document.createElement("div");
                rustNote.className = "rust-sanitization-note";
                rustNote.innerHTML = `${ICONS.info}<span>Scrubbed by OnlyDOMs Rust sanitizer before entering LLM context.</span>`;
                respSec.appendChild(rustNote);
                content.appendChild(respSec);

                item.addEventListener("toggle", () => {
                    if (item.open) {
                        openTelemetryRpcId = entryId;
                        drawerBody.querySelectorAll("details.accordion-item[open]").forEach((other) => {
                            if (other !== item) other.open = false;
                        });
                    } else if (openTelemetryRpcId === entryId) {
                        openTelemetryRpcId = null;
                    }
                });

                item.appendChild(hdr);
                item.appendChild(content);
                drawerBody.appendChild(item);
            });
        } else {
            if (calls.length === 0) {
                const empty = document.createElement("div");
                empty.className = "empty-placeholder";
                empty.textContent = "No network XHR/Fetch calls intercepted in this window.";
                drawerBody.appendChild(empty);
                return;
            }

            calls.slice().reverse().forEach((net) => {
                const reqId = net.requestId || (net.timestamp ? `net_ts_${net.timestamp}` : `net_orig_${calls.indexOf(net)}`);
                const isExpanded = openNetworkRequestId === reqId;

                const item = document.createElement("details");
                item.className = "accordion-item";
                item.setAttribute("name", "hud-network-items");
                if (isExpanded) item.open = true;

                const hdr = document.createElement("summary");
                hdr.className = "accordion-header";

                const titleGroup = document.createElement("div");
                titleGroup.className = "accordion-title-group";

                const chevron = document.createElement("span");
                chevron.className = "accordion-chevron";
                chevron.innerHTML = ICONS.arrowRight;

                const method = (net.method || "GET").toUpperCase();
                const methodLabel = document.createElement("span");
                methodLabel.className = `method-label ${method === "GET" ? "get" : method === "POST" ? "post" : "other"}`;
                methodLabel.textContent = method;

                const statusLabel = document.createElement("span");
                const st = net.status;
                const isSuccess = st && st >= 200 && st < 300;
                const isErr = st && st >= 400;
                statusLabel.className = `status-pill ${isSuccess ? "ok" : isErr ? "err" : ""}`;
                statusLabel.textContent = st ? String(st) : "...";

                const actionLabel = net.toolName || (net.rpcId ? `#${net.rpcId}` : null);
                let actionBadge = null;
                if (actionLabel) {
                    actionBadge = document.createElement("span");
                    actionBadge.className = "network-action-badge";
                    actionBadge.textContent = actionLabel;
                    if (net.intent) actionBadge.title = `Triggering intent: ${net.intent}`;
                }

                const urlSpan = document.createElement("span");
                urlSpan.className = "curl-url";
                urlSpan.textContent = net.url || "";
                urlSpan.title = net.url || "";

                titleGroup.appendChild(chevron);
                titleGroup.appendChild(methodLabel);
                titleGroup.appendChild(statusLabel);
                if (actionBadge) titleGroup.appendChild(actionBadge);
                titleGroup.appendChild(urlSpan);

                const actGroup = document.createElement("div");
                actGroup.className = "curl-actions";

                const copyBtn = document.createElement("button");
                copyBtn.type = "button";
                copyBtn.className = "mini-btn";
                copyBtn.textContent = "cURL";
                copyBtn.title = "Copy shell-safe cURL command";
                copyBtn.addEventListener("click", (e) => {
                    e.preventDefault();
                    e.stopPropagation();
                    if (navigator.clipboard && net.curlCommand) {
                        navigator.clipboard.writeText(net.curlCommand);
                        copyBtn.textContent = "Copied";
                        setTimeout(() => { copyBtn.textContent = "cURL"; }, 1200);
                    }
                });

                const replayBtn = document.createElement("button");
                replayBtn.type = "button";
                replayBtn.className = "mini-btn";
                replayBtn.textContent = "Replay";
                replayBtn.title = "Replay cURL via native engine";
                replayBtn.addEventListener("click", (e) => {
                    e.preventDefault();
                    e.stopPropagation();
                    replayBtn.textContent = "...";
                    chrome.runtime.sendMessage(
                        {
                            action: "hud_replay_curl",
                            tabId: task.tabId,
                            requestId: net.requestId,
                            curl: net.curlCommand
                        },
                        (resp) => {
                            const code = resp?.result?.status_code || resp?.result?.status || "OK";
                            replayBtn.textContent = `${code}`;
                            setTimeout(() => { replayBtn.textContent = "Replay"; }, 1600);
                        }
                    );
                });

                actGroup.appendChild(copyBtn);
                actGroup.appendChild(replayBtn);

                hdr.appendChild(titleGroup);
                hdr.appendChild(actGroup);

                const content = document.createElement("div");
                content.className = "accordion-content";

                if (net.rpcId || net.toolName || net.intent) {
                    const actSec = document.createElement("div");
                    actSec.className = "detail-section";
                    const actHdr = document.createElement("div");
                    actHdr.className = "detail-heading";
                    actHdr.textContent = "Triggering Action";
                    const actBox = document.createElement("pre");
                    actBox.className = "code-block";
                    actBox.tabIndex = 0;
                    const actCode = document.createElement("code");
                    actCode.textContent = `${net.toolName || "Agent Action"} (${net.rpcId || "untracked"})\n${net.intent || "No intent recorded"}`;
                    actBox.appendChild(actCode);
                    actSec.appendChild(actHdr);
                    actSec.appendChild(actBox);
                    content.appendChild(actSec);
                }

                const reqSec = document.createElement("div");
                reqSec.className = "detail-section";
                const reqFormatted = formatJsonSafely({
                    method,
                    url: net.url,
                    headers: net.headers || {},
                    body: net.postData || null
                });
                const reqHdr = document.createElement("div");
                reqHdr.className = "detail-heading";
                const reqLbl = document.createElement("span");
                reqLbl.textContent = `Request (${method})`;
                reqHdr.appendChild(reqLbl);
                reqHdr.appendChild(createCopyControl(() => reqFormatted, "Copy request details"));
                const reqBox = document.createElement("pre");
                reqBox.className = "code-block";
                reqBox.tabIndex = 0;
                const reqCode = document.createElement("code");
                reqCode.textContent = reqFormatted;
                reqBox.appendChild(reqCode);
                reqSec.appendChild(reqHdr);
                reqSec.appendChild(reqBox);
                content.appendChild(reqSec);

                const respSec = document.createElement("div");
                respSec.className = "detail-section";
                const respFormatted = typeof net.responseBody === "string" && !net.responseHeaders
                    ? net.responseBody
                    : formatJsonSafely({
                        status: net.status || "Pending",
                        headers: net.responseHeaders || {},
                        body: net.responseBody || "(No response body captured)"
                    });
                const respHdr = document.createElement("div");
                respHdr.className = "detail-heading";
                const respLbl = document.createElement("span");
                respLbl.textContent = `Response [${net.status || "Pending"}]`;
                respHdr.appendChild(respLbl);
                respHdr.appendChild(createCopyControl(() => respFormatted, "Copy response details"));
                const respBox = document.createElement("pre");
                respBox.className = "code-block response-block";
                respBox.tabIndex = 0;
                respBox.setAttribute("role", "region");
                respBox.setAttribute("aria-label", "Network Response Details");
                const respCode = document.createElement("code");
                respCode.textContent = respFormatted;
                respBox.appendChild(respCode);
                respSec.appendChild(respHdr);
                respSec.appendChild(respBox);
                content.appendChild(respSec);

                item.addEventListener("toggle", () => {
                    if (item.open) {
                        openNetworkRequestId = reqId;
                        drawerBody.querySelectorAll("details.accordion-item[open]").forEach((other) => {
                            if (other !== item) other.open = false;
                        });
                    } else if (openNetworkRequestId === reqId) {
                        openNetworkRequestId = null;
                    }
                });

                item.appendChild(hdr);
                item.appendChild(content);
                drawerBody.appendChild(item);
            });
        }
    }

    function renderTasks(tasks, currentTabId) {
        if (isDestroyed) return;
        if (currentTabId != null) {
            viewerTabId = currentTabId;
        }

        const scopedTasks = Array.isArray(tasks)
            ? (viewerTabId != null ? tasks.filter((t) => Number(t.tabId) === Number(viewerTabId)) : tasks)
            : [];

        if (scopedTasks.length > 0) {
            activeTasks = scopedTasks;
            pendingRemoval = false;
        } else if (isDrawerOpen || isPinned || isHovered) {
            // Retain while user is actively inspecting
        } else {
            activeTasks = [];
        }

        if (activeTasks.length === 0) {
            if (isMounted && !isDrawerOpen && !isPinned && !isHovered) {
                teardownAndRemoveHud();
            }
            return;
        }

        if (selectedTaskIdx >= activeTasks.length) {
            selectedTaskIdx = 0;
        }

        const task = activeTasks[selectedTaskIdx] || activeTasks[0];
        const status = task.status || "running";

        pillShell.classList.remove("running", "completed", "error");
        if (status === "completed") {
            pillShell.classList.add("completed");
        } else if (status === "error") {
            pillShell.classList.add("error");
        } else {
            pillShell.classList.add("running");
        }

        const cleanTitle = (task.tabTitle || "Active Tab").trim();
        pillTitle.innerHTML = "";
        const idSpan = document.createElement("span");
        idSpan.className = "pill-tab-id";
        idSpan.textContent = `#${task.tabId}`;
        pillTitle.appendChild(idSpan);
        pillTitle.appendChild(document.createTextNode(cleanTitle));
        pillTitle.title = `Tab #${task.tabId} — ${cleanTitle}`;

        const execStr = task.intent || task.executingCmd || `Tab #${task.tabId} active`;
        animateCmdTicker(execStr);

        if (!isMounted) {
            showPopoverTopLayer();
        }

        if (isDrawerOpen) {
            renderDrawer(task);
        }

        const allDone = activeTasks.every((t) => t.status === "completed" || t.status === "error");
        if (allDone && !isPinned && !isDrawerOpen && !isHovered) {
            scheduleIdleAutoHide(AUTO_HIDE_DELAY_MS);
        } else if (!allDone) {
            if (autoHideTimer) {
                clearTimeout(autoHideTimer);
                autoHideTimer = null;
            }
        }
    }

    // Hover tracking
    const handlePointerEnter = () => {
        if (hoverLeaveTimer) {
            clearTimeout(hoverLeaveTimer);
            hoverLeaveTimer = null;
        }
        isHovered = true;
        if (autoHideTimer) {
            clearTimeout(autoHideTimer);
            autoHideTimer = null;
        }
        notifyInspectionState();
    };

    const handlePointerLeave = () => {
        if (hoverLeaveTimer) clearTimeout(hoverLeaveTimer);
        hoverLeaveTimer = setTimeout(() => {
            hoverLeaveTimer = null;
            isHovered = false;
            notifyInspectionState();
            if (!isDrawerOpen && !isPinned) {
                if (pendingRemoval) {
                    teardownAndRemoveHud();
                    return;
                }
                const allDone = activeTasks.every((t) => t.status === "completed" || t.status === "error");
                if (allDone) {
                    scheduleIdleAutoHide(AUTO_HIDE_DELAY_MS);
                }
            }
        }, 400);
    };

    pillShell.addEventListener("mouseenter", handlePointerEnter);
    pillShell.addEventListener("mouseleave", handlePointerLeave);
    drawer.addEventListener("mouseenter", handlePointerEnter);
    drawer.addEventListener("mouseleave", handlePointerLeave);

    pillTitle.addEventListener("click", (e) => {
        e.stopPropagation();
        if (justDragged) return;
        toggleDrawer();
    });

    cmdViewport.addEventListener("click", (e) => {
        e.stopPropagation();
        if (justDragged) return;
        toggleDrawer();
    });

    detailsBtn.addEventListener("click", (e) => {
        e.stopPropagation();
        toggleDrawer();
    });

    drawerCloseBtn.addEventListener("click", (e) => {
        e.stopPropagation();
        toggleDrawer(false);
    });

    pinBtn.addEventListener("click", (e) => {
        e.stopPropagation();
        setPinnedState(!isPinned);
    });

    drawerPinBtn.addEventListener("click", (e) => {
        e.stopPropagation();
        setPinnedState(!isPinned);
    });

    closeBtn.addEventListener("click", (e) => {
        e.stopPropagation();
        const currentTask = activeTasks[selectedTaskIdx] || activeTasks[0];
        if (currentTask && currentTask.tabId && typeof chrome !== "undefined" && chrome.runtime?.sendMessage) {
            chrome.runtime.sendMessage({ action: "hud_dismiss", tabId: currentTask.tabId });
        }
        teardownAndRemoveHud();
    });

    const switchDrawerTab = (tabName) => {
        activeDrawerTab = tabName;
        rpcTabBtn.setAttribute("aria-selected", String(tabName === "rpc"));
        curlTabBtn.setAttribute("aria-selected", String(tabName === "curl"));
        renderDrawer(activeTasks[selectedTaskIdx] || activeTasks[0]);
    };

    rpcTabBtn.addEventListener("click", (e) => {
        e.stopPropagation();
        switchDrawerTab("rpc");
    });

    curlTabBtn.addEventListener("click", (e) => {
        e.stopPropagation();
        switchDrawerTab("curl");
    });

    // Keyboard Left/Right between tabs
    drawerTabs.addEventListener("keydown", (e) => {
        if (e.key === "ArrowRight" || e.key === "ArrowLeft") {
            e.preventDefault();
            const next = activeDrawerTab === "rpc" ? "curl" : "rpc";
            switchDrawerTab(next);
            (next === "rpc" ? rpcTabBtn : curlTabBtn).focus();
        }
    });

    copySummaryBtn.addEventListener("click", (e) => {
        e.stopPropagation();
        const currentTask = activeTasks[selectedTaskIdx] || activeTasks[0];
        if (!currentTask) return;
        const lines = [
            `[OnlyDOMs Task Summary]`,
            `Tab: #${currentTask.tabId} (${currentTask.tabTitle || "Untitled"})`,
            `Status: ${currentTask.status}`,
            `Intent: ${currentTask.intent}`,
            `Command: ${currentTask.executingCmd}`
        ];
        if (Array.isArray(currentTask.logs) && currentTask.logs.length > 0) {
            lines.push(`\nTelemetry Log (${currentTask.logs.length}):`);
            currentTask.logs.forEach((l, i) => {
                lines.push(`  ${i + 1}. [${l.toolName || "tool"}] ${l.intent || l.executingCmd || ""}`);
            });
        }
        if (navigator.clipboard) {
            navigator.clipboard.writeText(lines.join("\n"));
            copySummaryBtn.innerHTML = ICONS.check;
            copySummaryBtn.style.color = "var(--hud-success)";
            setTimeout(() => {
                copySummaryBtn.innerHTML = ICONS.copy;
                copySummaryBtn.style.removeProperty("color");
            }, 1400);
        }
    });

    killBtn.addEventListener("click", (e) => {
        e.stopPropagation();
        const currentTask = activeTasks[selectedTaskIdx] || activeTasks[0];
        if (currentTask && currentTask.tabId && typeof chrome !== "undefined" && chrome.runtime?.sendMessage) {
            chrome.runtime.sendMessage({ action: "detach_tab", tabId: currentTask.tabId }, () => {
                teardownAndRemoveHud();
            });
        } else {
            teardownAndRemoveHud();
        }
    });

    // Handle removal request respecting active inspection/pin
    function handleRemoveRequest() {
        if (isPinned || isDrawerOpen || isHovered) {
            pendingRemoval = true;
            return;
        }
        teardownAndRemoveHud();
    }

    // 1. Persistent Port Connection (`mcp-hud-port`)
    function connectHudPort() {
        if (isDestroyed || typeof chrome === "undefined" || !chrome.runtime?.connect) return;
        try {
            hudPort = chrome.runtime.connect({ name: "mcp-hud-port" });
            hudPort.onMessage.addListener((msg) => {
                if (!msg || typeof msg !== "object") return;
                if (msg.type === "HUD_SYNC") {
                    renderTasks(msg.tasks || [], msg.viewerTabId);
                } else if (msg.type === "CLOAK_HUD") {
                    setCloakState(msg.cloak !== false);
                } else if (msg.type === "REMOVE_HUD" || msg.type === "CLEAR_BANNER") {
                    handleRemoveRequest();
                }
            });
            hudPort.onDisconnect.addListener(() => {
                hudPort = null;
                if (!isDestroyed && isMounted) {
                    setTimeout(connectHudPort, 1500);
                }
            });
        } catch (_) {}
    }
    connectHudPort();

    // 2. Direct Message Listener
    function onDirectMessage(message, _sender, sendResponse) {
        if (!message || typeof message !== "object") return false;

        if (message.type === "HUD_PING") {
            sendResponse({ alive: !isDestroyed, mounted: isMounted });
            return true;
        }
        if (message.type === "CLOAK_HUD") {
            setCloakState(true);
            requestAnimationFrame(() => {
                sendResponse({ success: true, cloaked: true });
            });
            return true;
        }
        if (message.type === "UNCLOAK_HUD") {
            setCloakState(false);
            sendResponse({ success: true, cloaked: false });
            return true;
        }
        if (message.type === "HUD_SYNC") {
            renderTasks(message.tasks || [], message.viewerTabId);
            sendResponse({ success: true });
            return true;
        }
        if (message.type === "REMOVE_HUD" || message.type === "CLEAR_BANNER") {
            handleRemoveRequest();
            sendResponse({ success: true });
            return true;
        }
        if (message.type === "UPDATE_BANNER") {
            const syntheticTask = {
                tabId: message.activeTabId || 1,
                tabTitle: message.activeTabTitle || document.title || "Active Tab",
                intent: message.intent || `Agent active on Tab #${message.activeTabId || 1}`,
                executingCmd: message.executingCmd || `Executing :: action on Tab #${message.activeTabId || 1}`,
                status: message.status || "running",
                updatedAt: Date.now(),
                logs: [],
                networkCalls: []
            };
            renderTasks([syntheticTask], message.activeTabId || viewerTabId);
            sendResponse({ success: true });
            return true;
        }
        return false;
    }

    if (typeof chrome !== "undefined" && chrome.runtime?.onMessage) {
        chrome.runtime.onMessage.addListener(onDirectMessage);
    }

    // Backwards-compatible controller handle
    window.__onlydomsBanner = {
        update(tabId, title, intent, executingCmd, status = "running") {
            renderTasks([{
                tabId,
                tabTitle: title || "Untitled Tab",
                intent: intent || `Inspecting Tab #${tabId}`,
                executingCmd: executingCmd || `Executing :: command on Tab #${tabId}`,
                status,
                updatedAt: Date.now(),
                logs: [],
                networkCalls: []
            }], tabId);
        },
        hide() {
            teardownAndRemoveHud();
        }
    };
})();
