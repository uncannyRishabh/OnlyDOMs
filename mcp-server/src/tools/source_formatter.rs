use serde::{Deserialize, Serialize};

/// Maximum bytes sampled when classifying minification/obfuscation characteristics.
const ANALYZE_SAMPLE_BYTES: usize = 65_536;

/// Maximum lookback bytes when extracting enclosing blocks from huge (>256 KB) bundles.
const LARGE_BUNDLE_LOOKBACK_BYTES: usize = 24_576;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SourceCharacteristics {
    pub line_count: usize,
    pub avg_line_len: usize,
    pub max_line_len: usize,
    pub is_minified: bool,
    pub is_obfuscated: bool,
    pub obfuscation_signals: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CodeSlice {
    pub start_byte: usize,
    pub end_byte: usize,
    pub start_line: usize,
    pub end_line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_line_in_slice: Option<usize>,
    pub raw_snippet: String,
    pub formatted_snippet: String,
    pub truncated: bool,
}

/// Clamps `idx` down to a valid UTF-8 character boundary within `s`.
pub fn floor_char_boundary(s: &str, mut idx: usize) -> usize {
    if idx >= s.len() {
        return s.len();
    }
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

/// Clamps `idx` up to a valid UTF-8 character boundary within `s`.
pub fn ceil_char_boundary(s: &str, mut idx: usize) -> usize {
    if idx >= s.len() {
        return s.len();
    }
    while idx < s.len() && !s.is_char_boundary(idx) {
        idx += 1;
    }
    idx
}

/// Converts a 0-based UTF-16 code-unit offset (used by V8 `Profiler.CoverageRange`) into a UTF-8 byte offset.
pub fn utf16_offset_to_byte_offset(src: &str, utf16_offset: u32) -> usize {
    let target = utf16_offset as usize;
    let mut utf16_acc = 0usize;
    for (byte_idx, ch) in src.char_indices() {
        if utf16_acc >= target {
            return byte_idx;
        }
        utf16_acc += ch.len_utf16();
    }
    src.len()
}

/// Converts CDP 0-based `(lineNumber, columnNumber)` (where `columnNumber` is UTF-16 code units)
/// into an exact UTF-8 byte offset within `src`.
pub fn line_col_to_byte_offset(src: &str, target_line: u32, target_col_utf16: u32) -> usize {
    let mut cur_line = 0u32;
    let mut line_start = 0usize;

    if target_line > 0 {
        let bytes = src.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            if bytes[i] == b'\n' {
                cur_line += 1;
                i += 1;
                if cur_line == target_line {
                    line_start = i;
                    break;
                }
            } else {
                i += 1;
            }
        }
        if cur_line < target_line {
            return src.len();
        }
    }

    let rest = &src[line_start..];
    let mut utf16_col = 0u32;
    for (rel_byte, ch) in rest.char_indices() {
        if ch == '\n' || ch == '\r' {
            return line_start + rel_byte;
        }
        if utf16_col >= target_col_utf16 {
            return line_start + rel_byte;
        }
        utf16_col += ch.len_utf16() as u32;
    }
    src.len()
}

/// Computes 1-based line number for a byte offset inside `src`.
pub fn byte_offset_to_line_1based(src: &str, byte_offset: usize) -> usize {
    let clamped = floor_char_boundary(src, byte_offset);
    src[..clamped].bytes().filter(|&b| b == b'\n').count() + 1
}

/// Classifies minification and common JS obfuscation patterns in a single fast pass.
pub fn analyze_source_characteristics(src: &str) -> SourceCharacteristics {
    if src.is_empty() {
        return SourceCharacteristics::default();
    }

    let sample_end = floor_char_boundary(src, ANALYZE_SAMPLE_BYTES);
    let sample = &src[..sample_end];

    let mut line_count = 1usize;
    let mut cur_line_len = 0usize;
    let mut max_line_len = 0usize;
    for b in sample.bytes() {
        if b == b'\n' {
            max_line_len = max_line_len.max(cur_line_len);
            cur_line_len = 0;
            line_count += 1;
        } else if b != b'\r' {
            cur_line_len += 1;
        }
    }
    max_line_len = max_line_len.max(cur_line_len);
    let avg_line_len = sample.len() / line_count.max(1);
    let is_minified = (avg_line_len > 240 && sample.len() > 400)
        || (max_line_len > 1200 && line_count <= 20 && sample.len() > 800);

    let mut signals = Vec::new();
    let hex_ident_count = count_hex_identifiers(sample);
    if hex_ident_count >= 4 {
        signals.push("hex_identifiers".to_string());
    }

    let escape_count = count_escape_sequences(sample);
    if escape_count >= 6 {
        signals.push("hex_or_unicode_escapes".to_string());
    }

    let unpacker_count = count_substrings(sample, "eval(")
        + count_substrings(sample, "new Function")
        + count_substrings(sample, "String.fromCharCode")
        + count_substrings(sample, "atob(");
    if unpacker_count >= 2 {
        signals.push("dynamic_unpacker".to_string());
    }

    let has_cff = sample.contains("while(!![])")
        || sample.contains("while (!![])")
        || (sample.contains("while(true)") && sample.contains("switch("))
        || (sample.contains(".shift()") && sample.contains(".push(") && hex_ident_count >= 2);
    if has_cff {
        signals.push("control_flow_flattening".to_string());
    }

    let is_obfuscated =
        signals.len() >= 2 || (signals.iter().any(|s| s == "hex_identifiers") && is_minified);

    SourceCharacteristics {
        line_count,
        avg_line_len,
        max_line_len,
        is_minified,
        is_obfuscated,
        obfuscation_signals: signals,
    }
}

fn count_substrings(haystack: &str, needle: &str) -> usize {
    if needle.is_empty() {
        return 0;
    }
    let mut count = 0usize;
    let mut offset = 0usize;
    while let Some(pos) = haystack[offset..].find(needle) {
        count += 1;
        offset += pos + needle.len();
    }
    count
}

fn count_hex_identifiers(sample: &str) -> usize {
    let bytes = sample.as_bytes();
    let mut count = 0usize;
    let mut i = 0usize;
    while i + 5 < bytes.len() {
        if bytes[i] == b'_' && bytes[i + 1] == b'0' && (bytes[i + 2] == b'x' || bytes[i + 2] == b'X') {
            let mut j = i + 3;
            while j < bytes.len() && bytes[j].is_ascii_hexdigit() {
                j += 1;
            }
            if j - (i + 3) >= 1 {
                count += 1;
                i = j;
                continue;
            }
        }
        i += 1;
    }
    count
}

fn count_escape_sequences(sample: &str) -> usize {
    let bytes = sample.as_bytes();
    let mut count = 0usize;
    let mut i = 0usize;
    while i + 3 < bytes.len() {
        if bytes[i] == b'\\' {
            if bytes[i + 1] == b'x'
                && bytes[i + 2].is_ascii_hexdigit()
                && bytes[i + 3].is_ascii_hexdigit()
            {
                count += 1;
                i += 4;
                continue;
            }
            if bytes[i + 1] == b'u'
                && i + 5 < bytes.len()
                && bytes[i + 2..i + 6].iter().all(|b| b.is_ascii_hexdigit())
            {
                count += 1;
                i += 6;
                continue;
            }
        }
        i += 1;
    }
    count
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LexState {
    Normal,
    SingleQuote,
    DoubleQuote,
    Template(usize),
    LineComment,
    BlockComment,
    Regex,
}

fn regex_can_follow(prev_non_ws: Option<u8>, prev_ident: &str) -> bool {
    if matches!(
        prev_ident,
        "return" | "case" | "throw" | "else" | "typeof" | "void" | "delete" | "await" | "yield" | "in" | "of"
    ) {
        return true;
    }
    match prev_non_ws {
        None => true,
        Some(b) => matches!(
            b,
            b'(' | b'[' | b'{' | b',' | b';' | b':' | b'=' | b'!' | b'&' | b'|' | b'?' | b'+' | b'-' | b'*' | b'%' | b'^' | b'~' | b'<' | b'>' | b'\n'
        ),
    }
}

/// Scans `src[scan_start..scan_end]` to find the tightest enclosing `{ ... }` block around `target_offset`
/// that fits within `max_chars`, falling back to a balanced statement-aligned window when minified/huge.
pub fn extract_slice_around_offset(
    src: &str,
    target_offset: usize,
    max_chars: usize,
    marker_label: Option<&str>,
    format_minified: bool,
    decode_escapes: bool,
) -> CodeSlice {
    if src.is_empty() {
        return CodeSlice {
            start_byte: 0,
            end_byte: 0,
            start_line: 1,
            end_line: 1,
            target_line_in_slice: None,
            raw_snippet: String::new(),
            formatted_snippet: String::new(),
            truncated: false,
        };
    }

    let safe_max = max_chars.max(256);
    let target = floor_char_boundary(src, target_offset.min(src.len()));
    let chars = analyze_source_characteristics(src);

    // For compact files that already fit inside max_chars, return full content cleanly.
    if src.len() <= safe_max {
        let target_line = byte_offset_to_line_1based(src, target);
        let (formatted, target_in_fmt) = if format_minified && chars.is_minified {
            format_js_slice(src, Some(target), marker_label, decode_escapes || chars.is_obfuscated)
        } else if let Some(lbl) = marker_label {
            annotate_raw_line(src, target, lbl, decode_escapes || chars.is_obfuscated)
        } else if decode_escapes || chars.is_obfuscated {
            (decode_escaped_literals_in_preview(src), Some(target_line))
        } else {
            (src.to_string(), Some(target_line))
        };

        return CodeSlice {
            start_byte: 0,
            end_byte: src.len(),
            start_line: 1,
            end_line: byte_offset_to_line_1based(src, src.len()),
            target_line_in_slice: target_in_fmt,
            raw_snippet: src.to_string(),
            formatted_snippet: formatted,
            truncated: false,
        };
    }

    let scan_start = if src.len() <= 262_144 {
        0
    } else {
        floor_char_boundary(src, target.saturating_sub(LARGE_BUNDLE_LOOKBACK_BYTES))
    };
    let scan_end = ceil_char_boundary(src, (target + safe_max * 2).min(src.len()));

    let enclosing = find_enclosing_brace_pair(src, scan_start, scan_end, target, safe_max);

    let (slice_start, slice_end, truncated) = if let Some((b_start, b_end)) = enclosing {
        // Expand backward slightly to capture function signature (e.g. `function foo(...)` or `const fn = (...) =>`)
        let sig_start = find_signature_prefix_start(src, scan_start, b_start, 180);
        if b_end - sig_start <= safe_max {
            (sig_start, b_end, sig_start > 0 || b_end < src.len())
        } else {
            (b_start, b_end, b_start > 0 || b_end < src.len())
        }
    } else {
        let half = safe_max / 2;
        let mut w_start = floor_char_boundary(src, target.saturating_sub(half));
        let mut w_end = ceil_char_boundary(src, (w_start + safe_max).min(src.len()));
        if w_end - w_start < safe_max && w_start > 0 {
            w_start = floor_char_boundary(src, w_end.saturating_sub(safe_max));
        }
        w_start = snap_window_start(src, w_start, target);
        w_end = snap_window_end(src, w_end, target);
        (w_start, w_end, w_start > 0 || w_end < src.len())
    };

    let raw_snippet = src[slice_start..slice_end].to_string();
    let rel_target = target.saturating_sub(slice_start).min(raw_snippet.len());
    let should_decode = decode_escapes || chars.is_obfuscated;
    let should_format = format_minified && (chars.is_minified || is_dense_slice(&raw_snippet));

    let (formatted_snippet, target_line_in_slice) = if should_format {
        format_js_slice(&raw_snippet, Some(rel_target), marker_label, should_decode)
    } else if let Some(lbl) = marker_label {
        annotate_raw_line(&raw_snippet, rel_target, lbl, should_decode)
    } else {
        let preview = if should_decode {
            decode_escaped_literals_in_preview(&raw_snippet)
        } else {
            raw_snippet.clone()
        };
        (preview, Some(byte_offset_to_line_1based(&raw_snippet, rel_target)))
    };

    CodeSlice {
        start_byte: slice_start,
        end_byte: slice_end,
        start_line: byte_offset_to_line_1based(src, slice_start),
        end_line: byte_offset_to_line_1based(src, slice_end),
        target_line_in_slice,
        raw_snippet,
        formatted_snippet,
        truncated,
    }
}

/// Extracts a slice for a V8 `Profiler.CoverageRange` (`start_utf16..end_utf16`).
pub fn extract_slice_for_range(
    src: &str,
    start_utf16: u32,
    end_utf16: u32,
    max_chars: usize,
    marker_label: Option<&str>,
    format_minified: bool,
    decode_escapes: bool,
) -> CodeSlice {
    let start_b = utf16_offset_to_byte_offset(src, start_utf16);
    let end_b = utf16_offset_to_byte_offset(src, end_utf16).max(start_b);
    let range_len = end_b.saturating_sub(start_b);
    let chars = analyze_source_characteristics(src);

    if range_len > 0 && range_len <= max_chars.max(256) && start_b < src.len() {
        let safe_start = floor_char_boundary(src, start_b);
        let safe_end = ceil_char_boundary(src, end_b.min(src.len()));
        let raw_snippet = src[safe_start..safe_end].to_string();
        let should_decode = decode_escapes || chars.is_obfuscated;
        let should_format = format_minified && (chars.is_minified || is_dense_slice(&raw_snippet));
        let (formatted_snippet, target_line_in_slice) = if should_format {
            format_js_slice(&raw_snippet, Some(0), marker_label, should_decode)
        } else if let Some(lbl) = marker_label {
            annotate_raw_line(&raw_snippet, 0, lbl, should_decode)
        } else {
            (
                if should_decode {
                    decode_escaped_literals_in_preview(&raw_snippet)
                } else {
                    raw_snippet.clone()
                },
                Some(1),
            )
        };
        return CodeSlice {
            start_byte: safe_start,
            end_byte: safe_end,
            start_line: byte_offset_to_line_1based(src, safe_start),
            end_line: byte_offset_to_line_1based(src, safe_end),
            target_line_in_slice,
            raw_snippet,
            formatted_snippet,
            truncated: safe_start > 0 || safe_end < src.len(),
        };
    }

    extract_slice_around_offset(
        src,
        start_b,
        max_chars,
        marker_label,
        format_minified,
        decode_escapes,
    )
}

fn is_dense_slice(slice: &str) -> bool {
    let lines = slice.bytes().filter(|&b| b == b'\n').count() + 1;
    slice.len() / lines.max(1) > 200
}

fn find_signature_prefix_start(src: &str, floor: usize, brace_pos: usize, max_lookback: usize) -> usize {
    let start_limit = floor_char_boundary(src, brace_pos.saturating_sub(max_lookback).max(floor));
    let bytes = src.as_bytes();
    let mut i = brace_pos;
    while i > start_limit {
        i -= 1;
        let b = bytes[i];
        if b == b';' || b == b'\n' || b == b'{' || b == b'}' {
            let candidate = ceil_char_boundary(src, i + 1);
            return skip_ascii_ws(src, candidate, brace_pos);
        }
    }
    skip_ascii_ws(src, start_limit, brace_pos)
}

fn skip_ascii_ws(src: &str, mut idx: usize, limit: usize) -> usize {
    let bytes = src.as_bytes();
    while idx < limit && bytes[idx].is_ascii_whitespace() {
        idx += 1;
    }
    ceil_char_boundary(src, idx)
}

fn snap_window_start(src: &str, start: usize, target: usize) -> usize {
    if start == 0 {
        return 0;
    }
    let bytes = src.as_bytes();
    let limit = target.min(start + 120);
    for i in start..limit {
        if bytes[i] == b'\n' || bytes[i] == b';' {
            return ceil_char_boundary(src, i + 1);
        }
    }
    start
}

fn snap_window_end(src: &str, end: usize, target: usize) -> usize {
    if end >= src.len() {
        return src.len();
    }
    let bytes = src.as_bytes();
    let lower = target.max(end.saturating_sub(120));
    for i in (lower..end).rev() {
        if bytes[i] == b'\n' || bytes[i] == b';' || bytes[i] == b'}' {
            return ceil_char_boundary(src, i + 1);
        }
    }
    end
}

fn find_enclosing_brace_pair(
    src: &str,
    scan_start: usize,
    scan_end: usize,
    target: usize,
    max_chars: usize,
) -> Option<(usize, usize)> {
    let bytes = src.as_bytes();
    let mut state = LexState::Normal;
    let mut template_brace_stack: Vec<usize> = Vec::new();
    let mut brace_stack: Vec<usize> = Vec::new();
    let mut best_pair: Option<(usize, usize)> = None;
    let mut prev_non_ws: Option<u8> = None;
    let mut ident_buf = String::new();
    let mut last_ident = String::new();

    let mut i = scan_start;
    while i < scan_end {
        let b = bytes[i];
        match state {
            LexState::Normal => {
                if b.is_ascii_alphanumeric() || b == b'_' || b == b'$' {
                    if ident_buf.len() < 24 {
                        ident_buf.push(b as char);
                    }
                    prev_non_ws = Some(b);
                    i += 1;
                    continue;
                } else if !ident_buf.is_empty() {
                    last_ident = std::mem::take(&mut ident_buf);
                }

                if b == b'\'' {
                    state = LexState::SingleQuote;
                } else if b == b'"' {
                    state = LexState::DoubleQuote;
                } else if b == b'`' {
                    state = LexState::Template(0);
                } else if b == b'/' && i + 1 < scan_end {
                    if bytes[i + 1] == b'/' {
                        state = LexState::LineComment;
                        i += 2;
                        continue;
                    } else if bytes[i + 1] == b'*' {
                        state = LexState::BlockComment;
                        i += 2;
                        continue;
                    } else if regex_can_follow(prev_non_ws, &last_ident) {
                        state = LexState::Regex;
                    }
                } else if b == b'{' {
                    brace_stack.push(i);
                } else if b == b'}' {
                    if let Some(open_pos) = brace_stack.pop() {
                        if let Some(&depth) = template_brace_stack.last() {
                            if brace_stack.len() == depth {
                                template_brace_stack.pop();
                                state = LexState::Template(depth);
                                prev_non_ws = Some(b);
                                i += 1;
                                continue;
                            }
                        }
                        let close_pos = i + 1;
                        if open_pos <= target && target <= close_pos {
                            let span = close_pos - open_pos;
                            if span <= max_chars {
                                match best_pair {
                                    None => best_pair = Some((open_pos, close_pos)),
                                    Some((bs, be)) if span > (be - bs) => {
                                        best_pair = Some((open_pos, close_pos));
                                    }
                                    _ => {}
                                }
                            } else if best_pair.is_some() {
                                break;
                            }
                        }
                    }
                }

                if !b.is_ascii_whitespace() {
                    prev_non_ws = Some(b);
                    last_ident.clear();
                } else if b == b'\n' {
                    prev_non_ws = Some(b'\n');
                }
            }
            LexState::SingleQuote => {
                if b == b'\\' {
                    i += 2;
                    continue;
                }
                if b == b'\'' {
                    state = LexState::Normal;
                    prev_non_ws = Some(b'\'');
                }
            }
            LexState::DoubleQuote => {
                if b == b'\\' {
                    i += 2;
                    continue;
                }
                if b == b'"' {
                    state = LexState::Normal;
                    prev_non_ws = Some(b'"');
                }
            }
            LexState::Template(depth) => {
                if b == b'\\' {
                    i += 2;
                    continue;
                }
                if b == b'$' && i + 1 < scan_end && bytes[i + 1] == b'{' {
                    template_brace_stack.push(brace_stack.len());
                    brace_stack.push(i + 1);
                    state = LexState::Normal;
                    i += 2;
                    continue;
                }
                if b == b'`' {
                    let _ = depth;
                    state = LexState::Normal;
                    prev_non_ws = Some(b'`');
                }
            }
            LexState::LineComment => {
                if b == b'\n' {
                    state = LexState::Normal;
                    prev_non_ws = Some(b'\n');
                }
            }
            LexState::BlockComment => {
                if b == b'*' && i + 1 < scan_end && bytes[i + 1] == b'/' {
                    state = LexState::Normal;
                    i += 2;
                    continue;
                }
            }
            LexState::Regex => {
                if b == b'\\' {
                    i += 2;
                    continue;
                }
                if b == b'/' {
                    state = LexState::Normal;
                    prev_non_ws = Some(b'/');
                } else if b == b'\n' {
                    state = LexState::Normal;
                    prev_non_ws = Some(b'\n');
                }
            }
        }
        i += 1;
    }

    best_pair.map(|(s, e)| (floor_char_boundary(src, s), ceil_char_boundary(src, e)))
}

fn annotate_raw_line(
    raw: &str,
    rel_target: usize,
    label: &str,
    decode_escapes: bool,
) -> (String, Option<usize>) {
    let target_line = byte_offset_to_line_1based(raw, rel_target);
    let processed = if decode_escapes {
        decode_escaped_literals_in_preview(raw)
    } else {
        raw.to_string()
    };

    let mut out = String::with_capacity(processed.len() + label.len() + 32);
    for (idx, line) in processed.split('\n').enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        out.push_str(line);
        if idx + 1 == target_line {
            out.push_str(&format!("  /* >>> HIT: {} <<< */", label));
        }
    }
    (out, Some(target_line))
}

/// Fast single-pass JS micro-pretty-printer for minified/obfuscated slices.
pub fn format_js_slice(
    slice: &str,
    target_rel_offset: Option<usize>,
    marker_label: Option<&str>,
    decode_escapes: bool,
) -> (String, Option<usize>) {
    let source = if decode_escapes {
        decode_escaped_literals_in_preview(slice)
    } else {
        slice.to_string()
    };

    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len + len / 4 + 64);
    let mut indent: usize = 0;
    let mut paren_depth: usize = 0;
    let mut state = LexState::Normal;
    let mut template_brace_stack: Vec<usize> = Vec::new();
    let mut brace_depth: usize = 0;
    let mut prev_non_ws: Option<u8> = None;
    let mut ident_buf = String::new();
    let mut last_ident = String::new();
    let mut at_line_start = true;
    let mut cur_line: usize = 1;
    let mut target_out_line: Option<usize> = None;
    let target_off = target_rel_offset.map(|o| o.min(len));
    let mut marked_target_line = false;

    let push_indent = |out: &mut String, indent: usize| {
        for _ in 0..indent.min(8) {
            out.push_str("  ");
        }
    };

    let mut i = 0usize;
    while i < len {
        if let Some(t) = target_off {
            if target_out_line.is_none() && i >= t {
                target_out_line = Some(cur_line);
            }
        }

        let b = bytes[i];
        match state {
            LexState::Normal => {
                if b == b'\r' {
                    i += 1;
                    continue;
                }
                if b == b'\n' {
                    if !at_line_start {
                        if !marked_target_line && target_out_line == Some(cur_line) {
                            if let Some(lbl) = marker_label {
                                out.push_str(&format!("  /* >>> HIT: {} <<< */", lbl));
                                marked_target_line = true;
                            }
                        }
                        out.push('\n');
                        cur_line += 1;
                        at_line_start = true;
                    }
                    prev_non_ws = Some(b'\n');
                    i += 1;
                    continue;
                }
                if b == b' ' || b == b'\t' {
                    if !at_line_start && !out.ends_with(' ') {
                        out.push(' ');
                    }
                    i += 1;
                    continue;
                }

                if b.is_ascii_alphanumeric() || b == b'_' || b == b'$' {
                    if ident_buf.len() < 24 {
                        ident_buf.push(b as char);
                    }
                    if at_line_start {
                        push_indent(&mut out, indent);
                        at_line_start = false;
                    }
                    let ch = source[i..].chars().next().unwrap();
                    out.push(ch);
                    prev_non_ws = Some(b);
                    i += ch.len_utf8();
                    continue;
                } else if !ident_buf.is_empty() {
                    last_ident = std::mem::take(&mut ident_buf);
                }

                if b == b'\'' {
                    if at_line_start {
                        push_indent(&mut out, indent);
                        at_line_start = false;
                    }
                    state = LexState::SingleQuote;
                    out.push('\'');
                    i += 1;
                    continue;
                }
                if b == b'"' {
                    if at_line_start {
                        push_indent(&mut out, indent);
                        at_line_start = false;
                    }
                    state = LexState::DoubleQuote;
                    out.push('"');
                    i += 1;
                    continue;
                }
                if b == b'`' {
                    if at_line_start {
                        push_indent(&mut out, indent);
                        at_line_start = false;
                    }
                    state = LexState::Template(0);
                    out.push('`');
                    i += 1;
                    continue;
                }
                if b == b'/' && i + 1 < len {
                    if bytes[i + 1] == b'/' {
                        if at_line_start {
                            push_indent(&mut out, indent);
                            at_line_start = false;
                        }
                        state = LexState::LineComment;
                        out.push_str("//");
                        i += 2;
                        continue;
                    }
                    if bytes[i + 1] == b'*' {
                        if at_line_start {
                            push_indent(&mut out, indent);
                            at_line_start = false;
                        }
                        state = LexState::BlockComment;
                        out.push_str("/*");
                        i += 2;
                        continue;
                    }
                    if regex_can_follow(prev_non_ws, &last_ident) {
                        if at_line_start {
                            push_indent(&mut out, indent);
                            at_line_start = false;
                        }
                        state = LexState::Regex;
                        out.push('/');
                        i += 1;
                        continue;
                    }
                }

                match b {
                    b'(' => {
                        paren_depth += 1;
                        if at_line_start {
                            push_indent(&mut out, indent);
                            at_line_start = false;
                        }
                        out.push('(');
                    }
                    b')' => {
                        paren_depth = paren_depth.saturating_sub(1);
                        if at_line_start {
                            push_indent(&mut out, indent);
                            at_line_start = false;
                        }
                        out.push(')');
                    }
                    b'{' => {
                        brace_depth += 1;
                        if at_line_start {
                            push_indent(&mut out, indent);
                        } else if !out.ends_with(' ') {
                            out.push(' ');
                        }
                        out.push('{');
                        indent += 1;
                        if !marked_target_line && target_out_line == Some(cur_line) {
                            if let Some(lbl) = marker_label {
                                out.push_str(&format!("  /* >>> HIT: {} <<< */", lbl));
                                marked_target_line = true;
                            }
                        }
                        out.push('\n');
                        cur_line += 1;
                        at_line_start = true;
                    }
                    b'}' => {
                        indent = indent.saturating_sub(1);
                        if let Some(&depth) = template_brace_stack.last() {
                            if brace_depth == depth {
                                template_brace_stack.pop();
                                brace_depth = brace_depth.saturating_sub(1);
                                out.push('}');
                                state = LexState::Template(depth);
                                prev_non_ws = Some(b'}');
                                i += 1;
                                continue;
                            }
                        }
                        brace_depth = brace_depth.saturating_sub(1);
                        if !at_line_start {
                            if !marked_target_line && target_out_line == Some(cur_line) {
                                if let Some(lbl) = marker_label {
                                    out.push_str(&format!("  /* >>> HIT: {} <<< */", lbl));
                                    marked_target_line = true;
                                }
                            }
                            out.push('\n');
                            cur_line += 1;
                        }
                        push_indent(&mut out, indent);
                        out.push('}');
                        at_line_start = false;

                        let next_non_ws = peek_next_non_ws(bytes, i + 1);
                        if !matches!(next_non_ws, Some(b';' | b',' | b')' | b'.' | b']')) {
                            out.push('\n');
                            cur_line += 1;
                            at_line_start = true;
                        }
                    }
                    b';' => {
                        if at_line_start {
                            push_indent(&mut out, indent);
                            at_line_start = false;
                        }
                        out.push(';');
                        if paren_depth == 0 {
                            if !marked_target_line && target_out_line == Some(cur_line) {
                                if let Some(lbl) = marker_label {
                                    out.push_str(&format!("  /* >>> HIT: {} <<< */", lbl));
                                    marked_target_line = true;
                                }
                            }
                            out.push('\n');
                            cur_line += 1;
                            at_line_start = true;
                        }
                    }
                    _ => {
                        if at_line_start {
                            push_indent(&mut out, indent);
                            at_line_start = false;
                        }
                        let ch = source[i..].chars().next().unwrap();
                        out.push(ch);
                        prev_non_ws = Some(b);
                        last_ident.clear();
                        i += ch.len_utf8();
                        continue;
                    }
                }
                prev_non_ws = Some(b);
                last_ident.clear();
                i += 1;
            }
            LexState::SingleQuote => {
                let ch = source[i..].chars().next().unwrap();
                out.push(ch);
                if b == b'\\' && i + 1 < len {
                    let next_ch = source[i + 1..].chars().next().unwrap();
                    out.push(next_ch);
                    i += 1 + next_ch.len_utf8();
                    continue;
                }
                if b == b'\'' {
                    state = LexState::Normal;
                    prev_non_ws = Some(b'\'');
                }
                i += ch.len_utf8();
            }
            LexState::DoubleQuote => {
                let ch = source[i..].chars().next().unwrap();
                out.push(ch);
                if b == b'\\' && i + 1 < len {
                    let next_ch = source[i + 1..].chars().next().unwrap();
                    out.push(next_ch);
                    i += 1 + next_ch.len_utf8();
                    continue;
                }
                if b == b'"' {
                    state = LexState::Normal;
                    prev_non_ws = Some(b'"');
                }
                i += ch.len_utf8();
            }
            LexState::Template(depth) => {
                if b == b'\\' && i + 1 < len {
                    let next_ch = source[i + 1..].chars().next().unwrap();
                    out.push('\\');
                    out.push(next_ch);
                    i += 1 + next_ch.len_utf8();
                    continue;
                }
                if b == b'$' && i + 1 < len && bytes[i + 1] == b'{' {
                    brace_depth += 1;
                    template_brace_stack.push(brace_depth);
                    out.push_str("${");
                    state = LexState::Normal;
                    i += 2;
                    continue;
                }
                let ch = source[i..].chars().next().unwrap();
                out.push(ch);
                if ch == '\n' {
                    cur_line += 1;
                }
                if b == b'`' {
                    let _ = depth;
                    state = LexState::Normal;
                    prev_non_ws = Some(b'`');
                }
                i += ch.len_utf8();
            }
            LexState::LineComment => {
                let ch = source[i..].chars().next().unwrap();
                out.push(ch);
                if b == b'\n' {
                    cur_line += 1;
                    at_line_start = true;
                    state = LexState::Normal;
                    prev_non_ws = Some(b'\n');
                }
                i += ch.len_utf8();
            }
            LexState::BlockComment => {
                if b == b'*' && i + 1 < len && bytes[i + 1] == b'/' {
                    out.push_str("*/");
                    state = LexState::Normal;
                    i += 2;
                    continue;
                }
                let ch = source[i..].chars().next().unwrap();
                out.push(ch);
                if ch == '\n' {
                    cur_line += 1;
                }
                i += ch.len_utf8();
            }
            LexState::Regex => {
                let ch = source[i..].chars().next().unwrap();
                out.push(ch);
                if b == b'\\' && i + 1 < len {
                    let next_ch = source[i + 1..].chars().next().unwrap();
                    out.push(next_ch);
                    i += 1 + next_ch.len_utf8();
                    continue;
                }
                if b == b'/' || b == b'\n' {
                    if b == b'\n' {
                        cur_line += 1;
                        at_line_start = true;
                    }
                    state = LexState::Normal;
                    prev_non_ws = Some(b);
                }
                i += ch.len_utf8();
            }
        }
    }

    if !marked_target_line && target_out_line == Some(cur_line) {
        if let Some(lbl) = marker_label {
            out.push_str(&format!("  /* >>> HIT: {} <<< */", lbl));
        }
    }

    (out.trim_end().to_string(), target_out_line)
}

fn peek_next_non_ws(bytes: &[u8], mut idx: usize) -> Option<u8> {
    while idx < bytes.len() {
        if !bytes[idx].is_ascii_whitespace() {
            return Some(bytes[idx]);
        }
        idx += 1;
    }
    None
}

/// Decodes static `\xNN` and `\uNNNN` escapes inside quoted string literals for obfuscated-code readability.
pub fn decode_escaped_literals_in_preview(input: &str) -> String {
    if !input.contains("\\x") && !input.contains("\\u") {
        return input.to_string();
    }

    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut active_quote: Option<u8> = None;
    let mut i = 0usize;

    while i < len {
        let b = bytes[i];
        match active_quote {
            None => {
                let ch = input[i..].chars().next().unwrap();
                out.push(ch);
                if b == b'\'' || b == b'"' {
                    active_quote = Some(b);
                }
                i += ch.len_utf8();
            }
            Some(q) => {
                if b == b'\\' && i + 1 < len {
                    if bytes[i + 1] == b'x'
                        && i + 3 < len
                        && bytes[i + 2].is_ascii_hexdigit()
                        && bytes[i + 3].is_ascii_hexdigit()
                    {
                        if let Ok(code) = u8::from_str_radix(&input[i + 2..i + 4], 16) {
                            if (0x20..=0x7e).contains(&code) && code != q && code != b'\\' {
                                out.push(code as char);
                                i += 4;
                                continue;
                            }
                        }
                    } else if bytes[i + 1] == b'u'
                        && i + 5 < len
                        && bytes[i + 2..i + 6].iter().all(|c| c.is_ascii_hexdigit())
                    {
                        if let Ok(code) = u32::from_str_radix(&input[i + 2..i + 6], 16) {
                            if let Some(decoded) = char::from_u32(code) {
                                if !decoded.is_control()
                                    && decoded != q as char
                                    && decoded != '\\'
                                {
                                    out.push(decoded);
                                    i += 6;
                                    continue;
                                }
                            }
                        }
                    }
                    // Preserve any other escape sequence intact (e.g. \', \", \\, \n)
                    let next_ch = input[i + 1..].chars().next().unwrap();
                    out.push('\\');
                    out.push(next_ch);
                    i += 1 + next_ch.len_utf8();
                    continue;
                }

                let ch = input[i..].chars().next().unwrap();
                out.push(ch);
                if b == q {
                    active_quote = None;
                }
                i += ch.len_utf8();
            }
        }
    }

    out
}

/// Fast Rust in-memory search across a source file, returning deduplicated formatted slices around matches.
pub fn search_in_source(
    src: &str,
    query: &str,
    max_hits: usize,
    max_slice_chars: usize,
    format_minified: bool,
) -> Vec<CodeSlice> {
    let trimmed = query.trim();
    if trimmed.is_empty() || src.is_empty() || max_hits == 0 {
        return Vec::new();
    }

    let lower_src = src.to_ascii_lowercase();
    let lower_q = trimmed.to_ascii_lowercase();

    let mut match_offsets = Vec::new();
    let mut cursor = 0usize;
    while let Some(pos) = lower_src[cursor..].find(&lower_q) {
        let abs = floor_char_boundary(src, cursor + pos);
        match_offsets.push(abs);
        if match_offsets.len() >= max_hits * 4 {
            break;
        }
        cursor += pos + lower_q.len().max(1);
    }

    let mut slices: Vec<CodeSlice> = Vec::new();
    for offset in match_offsets {
        if slices
            .iter()
            .any(|s| offset >= s.start_byte && offset <= s.end_byte)
        {
            continue;
        }
        let slice = extract_slice_around_offset(
            src,
            offset,
            max_slice_chars,
            Some(&format!("match:{}", trimmed)),
            format_minified,
            true,
        );
        slices.push(slice);
        if slices.len() >= max_hits {
            break;
        }
    }

    slices
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_line_col_to_byte_offset_multibyte_and_minified() {
        let src = "const x = '😀';\nfunction onClick(){fetch('/api/buy')}";
        // Line 0 col 11 is inside emoji; col 13 is closing quote
        let off_line1 = line_col_to_byte_offset(src, 1, 19);
        assert!(src[off_line1..].starts_with("fetch('/api/buy')"));
    }

    #[test]
    fn test_minified_slice_extracts_enclosing_function_and_formats() {
        let padding = "function unused0(){return 1;}".repeat(40);
        let target_fn = "function submitOrder(e){const url='/api/v2/checkout';return fetch(url,{method:'POST',body:JSON.stringify({id:42})});}";
        let trailing = "function unused1(){return 2;}".repeat(40);
        let bundle = format!("{}{}{}", padding, target_fn, trailing);

        let fetch_idx = bundle.find("fetch(url").unwrap();
        let slice = extract_slice_around_offset(
            &bundle,
            fetch_idx,
            400,
            Some("stack_frame_0"),
            true,
            true,
        );

        assert!(slice.truncated);
        assert!(slice.raw_snippet.contains("submitOrder"));
        assert!(slice.raw_snippet.contains("/api/v2/checkout"));
        assert!(!slice.raw_snippet.contains("unused0"));
        assert!(slice.formatted_snippet.contains("/* >>> HIT: stack_frame_0 <<< */"));
        assert!(slice.formatted_snippet.contains('\n'));
    }

    #[test]
    fn test_obfuscation_classifier_and_escape_decoding() {
        let obf = "function _0x4a2f(_0x1c){const _0x9='\\x2f\\x61\\x70\\x69\\x2f\\x6c\\x6f\\x67\\x69\\x6e';const _0x8='\\x50\\x4f\\x53\\x54';return fetch(_0x9,{method:_0x8});}";
        let chars = analyze_source_characteristics(obf);
        assert!(chars.obfuscation_signals.contains(&"hex_identifiers".to_string()));
        assert!(chars.obfuscation_signals.contains(&"hex_or_unicode_escapes".to_string()));
        assert!(chars.is_obfuscated);

        let decoded = decode_escaped_literals_in_preview(obf);
        assert!(decoded.contains("'/api/login'"));
        assert!(decoded.contains("'POST'"));
    }

    #[test]
    fn test_format_preserves_regex_and_for_loop() {
        let code = "for(let i=0;i<3;i++){const re=/a\\/b;c/gi;if(re.test(x)){doWork();}}";
        let (fmt, _) = format_js_slice(code, Some(code.find("doWork").unwrap()), Some("hit"), false);
        assert!(fmt.contains("for(let i=0;i<3;i++)"));
        assert!(fmt.contains("/a\\/b;c/gi"));
        assert!(fmt.contains("doWork();  /* >>> HIT: hit <<< */"));
    }

    #[test]
    fn test_search_in_source_deduplicates_nearby_hits() {
        let src = "function handleCheckout(){const endpoint='/api/checkout';fetch(endpoint);}function other(){}";
        let hits = search_in_source(src, "checkout", 5, 400, true);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].formatted_snippet.contains("/api/checkout"));
    }
}
