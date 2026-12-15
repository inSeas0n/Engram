use crate::types::{parse_rfc3339_utc, NoteMeta};
use std::borrow::Cow;
use std::collections::HashSet;
use std::fmt::Write as _;

/// Normalize `\r\n` and standalone `\r` line endings to `\n`, borrowing with zero
/// heap allocations when the input is already pure LF (no `\r` bytes).
pub(crate) fn normalize_line_endings(s: &str) -> Cow<'_, str> {
    let bytes = s.as_bytes();
    let Some(first_cr) = bytes.iter().position(|&b| b == b'\r') else {
        return Cow::Borrowed(s);
    };
    let mut out = String::with_capacity(s.len());
    let mut start = 0usize;
    let mut i = first_cr;
    while i < bytes.len() {
        if bytes[i] == b'\r' {
            out.push_str(&s[start..i]);
            out.push('\n');
            if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                i += 2;
            } else {
                i += 1;
            }
            start = i;
        } else {
            i += 1;
        }
    }
    if start < bytes.len() {
        out.push_str(&s[start..]);
    }
    Cow::Owned(out)
}

/// Parse a normalized YAML frontmatter header slice (between opening and closing `---`).
/// Fails CLOSED (`live: false`, `live_until: None`) on duplicate keys or malformed lines.
pub(crate) fn parse_frontmatter_header(
    header: &str,
    fallback_id: &str,
    fallback_ts: &str,
) -> NoteMeta {
    let mut id = fallback_id.to_string();
    let mut live = false;
    let mut live_until: Option<String> = None;
    let mut workspace: Option<String> = None;
    let mut pinned = false;
    let mut created = fallback_ts.to_string();
    let mut updated = fallback_ts.to_string();
    let mut malformed = false;
    let mut seen_keys: HashSet<&str> = HashSet::new();

    for line in header.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        // Indented lines belong to nested YAML maps, sequences, or block scalars (`|` / `>`).
        // Never strip indentation and treat them as top-level keys (`live`, `live_until`, `id`).
        if line.starts_with(' ') || line.starts_with('\t') {
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim();
            if key.is_empty() {
                malformed = true;
                continue;
            }
            let canonical_key = match key {
                "liveUntil" => "live_until",
                other => other,
            };
            if !seen_keys.insert(canonical_key) {
                // Duplicate top-level key (or live_until/liveUntil alias pair) -> fail closed.
                malformed = true;
                continue;
            }
            let raw_val = v.trim();
            let Some(val) = unquote_yaml_checked(raw_val) else {
                malformed = true;
                continue;
            };
            match canonical_key {
                "id" if !val.is_empty() => id = val,
                "live" => match parse_bool_checked(&val) {
                    Some(b) => live = b,
                    None => malformed = true,
                },
                "live_until" => {
                    if !val.is_empty() && val != "null" && val != "~" {
                        if parse_rfc3339_utc(&val).is_some() {
                            live_until = Some(val);
                        } else {
                            live_until = None;
                        }
                    } else {
                        live_until = None;
                    }
                }
                "pinned" => pinned = parse_bool(&val, false),
                "workspace" => {
                    if !val.is_empty() && val != "null" && val != "~" {
                        workspace = Some(val);
                    }
                }
                "created" if !val.is_empty() => created = val,
                "updated" if !val.is_empty() => updated = val,
                _ => {}
            }
        } else {
            // Non-indented line without key:value separator means corrupted frontmatter -> fail closed.
            malformed = true;
        }
    }

    if malformed {
        live = false;
        live_until = None;
    }

    NoteMeta {
        id,
        live,
        live_until,
        workspace,
        pinned,
        created,
        updated,
    }
}

/// Parse a Markdown document with optional minimal YAML frontmatter.
/// Fails CLOSED (`live: false`, `live_until: None`) on missing, unclosed, or malformed frontmatter.
pub fn parse_markdown(raw: &str, fallback_id: &str, fallback_ts: &str) -> (NoteMeta, String) {
    let without_bom = raw.trim_start_matches('\u{FEFF}');
    let normalized = normalize_line_endings(without_bom);

    if let Some((header, body_raw)) = split_frontmatter(normalized.as_ref()) {
        let body = body_raw.trim_start_matches('\n').to_string();
        let meta = parse_frontmatter_header(header, fallback_id, fallback_ts);
        return (meta, body);
    }

    (
        NoteMeta {
            id: fallback_id.to_string(),
            live: false,
            live_until: None,
            workspace: None,
            pinned: false,
            created: fallback_ts.to_string(),
            updated: fallback_ts.to_string(),
        },
        normalized.into_owned(),
    )
}

pub(crate) fn split_frontmatter(normalized: &str) -> Option<(&str, &str)> {
    let (first_line, after_first) = normalized.split_once('\n')?;
    if first_line.trim_end_matches([' ', '\t']) != "---" {
        return None;
    }

    let mut offset = 0usize;
    while offset <= after_first.len() {
        let rem = &after_first[offset..];
        let (line, next_offset) = match rem.find('\n') {
            Some(rel) => (&rem[..rel], offset + rel + 1),
            None => (rem, after_first.len() + 1),
        };
        if line.trim_end_matches([' ', '\t']) == "---" {
            let header = &after_first[..offset];
            let body = if next_offset <= after_first.len() {
                &after_first[next_offset..]
            } else {
                ""
            };
            return Some((header, body));
        }
        if next_offset > after_first.len() {
            break;
        }
        offset = next_offset;
    }

    None
}

/// Like `split_frontmatter`, but for a non-EOF prefix buffer: only matches a closing `---`
/// line that is definitively terminated by `\n` inside the prefix (so a partial line at the
/// end of the peek window can never falsely close frontmatter).
pub(crate) fn split_closed_frontmatter_prefix(normalized: &str) -> Option<&str> {
    let (first_line, after_first) = normalized.split_once('\n')?;
    if first_line.trim_end_matches([' ', '\t']) != "---" {
        return None;
    }

    let mut offset = 0usize;
    while offset < after_first.len() {
        let rem = &after_first[offset..];
        let rel = rem.find('\n')?;
        let line = &rem[..rel];
        if line.trim_end_matches([' ', '\t']) == "---" {
            return Some(&after_first[..offset]);
        }
        offset += rel + 1;
    }

    None
}

/// Serialize metadata + Markdown body cleanly with stable YAML frontmatter.
pub fn serialize_markdown(meta: &NoteMeta, body: &str) -> String {
    let mut out = String::with_capacity(body.len() + 224);
    out.push_str("---\n");
    let _ = writeln!(out, "id: {}", quote_yaml(&meta.id));
    let _ = writeln!(out, "live: {}", meta.live);
    if let Some(until) = meta
        .live_until
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && parse_rfc3339_utc(s).is_some())
    {
        let _ = writeln!(out, "live_until: {}", quote_yaml(until));
    }
    if let Some(ws) = meta
        .workspace
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let _ = writeln!(out, "workspace: {}", quote_yaml(ws));
    }
    let _ = writeln!(out, "pinned: {}", meta.pinned);
    let _ = writeln!(out, "created: {}", quote_yaml(&meta.created));
    let _ = writeln!(out, "updated: {}", quote_yaml(&meta.updated));
    out.push_str("---\n\n");
    let clean_body = normalize_line_endings(body);
    out.push_str(clean_body.trim_start_matches('\n'));
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

const MAX_TITLE_CHARS: usize = 36;
const MIN_CLAUSE_BREAK_CHARS: usize = 10;
const MIN_WORD_BOUNDARY_CHARS: usize = 14;
const TRAILING_STOPWORDS: &[&str] = &[
    "a", "an", "and", "at", "by", "for", "from", "in", "of", "on", "or", "the", "to", "with",
];

/// Derive a concise, word-boundary display title from the first non-empty line of Markdown.
pub fn derive_title(body: &str) -> String {
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut s = trimmed;
        s = s.trim_start_matches('#').trim_start();
        for prefix in ["- [ ] ", "- [x] ", "- [X] ", "* [ ] ", "* [x] ", "- ", "* ", "> "] {
            if let Some(rest) = s.strip_prefix(prefix) {
                s = rest.trim_start();
                break;
            }
        }
        let stripped: String = s
            .replace("**", "")
            .replace("__", "")
            .replace('`', "")
            .replace("~~", "");
        let cleaned = stripped.split_whitespace().collect::<Vec<_>>().join(" ");

        if !cleaned.is_empty() {
            return compact_title(&cleaned, MAX_TITLE_CHARS);
        }
    }
    "Untitled".to_string()
}

/// Shorten long first-line prose into a slim, natural title at a clause or word boundary.
pub fn compact_title(input: &str, max_chars: usize) -> String {
    let chars: Vec<char> = input.chars().collect();
    if chars.len() <= max_chars {
        return input.to_string();
    }

    let window: String = chars[..max_chars].iter().collect();

    // 1. Prefer a natural clause delimiter (em-dash, colon, pipe, sentence end) inside the budget
    let delimiters = [" — ", " – ", " - ", " | ", ": ", ". ", "? ", "! "];
    let mut best_clause_end: Option<usize> = None;
    for delim in delimiters {
        if let Some(byte_idx) = window.find(delim) {
            let char_idx = window[..byte_idx].chars().count();
            if char_idx >= MIN_CLAUSE_BREAK_CHARS {
                best_clause_end = Some(match best_clause_end {
                    Some(prev) => prev.min(char_idx),
                    None => char_idx,
                });
            }
        }
    }
    if let Some(end_chars) = best_clause_end {
        let candidate: String = chars[..end_chars].iter().collect();
        let trimmed = trim_trailing_title_punct(&candidate);
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }

    // 2. Otherwise break cleanly at the last word boundary within (max_chars - 1) + ellipsis
    let budget = max_chars.saturating_sub(1);
    let mut cut = budget;
    if let Some(last_space) = chars[..=budget.min(chars.len() - 1)]
        .iter()
        .rposition(|c| c.is_whitespace())
    {
        if last_space >= MIN_WORD_BOUNDARY_CHARS {
            cut = last_space;
        }
    }

    let mut phrase: String = chars[..cut].iter().collect();
    phrase = trim_trailing_title_punct(&phrase).to_string();

    // Strip a dangling connector word (e.g. "... optimize and" -> "... optimize") if plenty remains
    while let Some((head, tail)) = phrase.rsplit_once(' ') {
        let lower_tail = tail.to_ascii_lowercase();
        if TRAILING_STOPWORDS.contains(&lower_tail.as_str())
            && head.chars().count() >= MIN_WORD_BOUNDARY_CHARS
        {
            phrase = trim_trailing_title_punct(head).to_string();
        } else {
            break;
        }
    }

    format!("{phrase}…")
}

fn trim_trailing_title_punct(s: &str) -> &str {
    s.trim_end_matches(|c: char| {
        c.is_whitespace() || matches!(c, ',' | ';' | ':' | '-' | '—' | '–' | '/' | '|' | '(' | '[')
    })
}

/// Extract a compact single-line preview from body text after the title line.
pub fn derive_preview(body: &str) -> String {
    let mut skipped_first = false;
    let mut pieces = Vec::new();
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !skipped_first {
            skipped_first = true;
            continue;
        }
        let cleaned = trimmed
            .trim_start_matches('#')
            .trim_start_matches('>')
            .trim()
            .replace("**", "")
            .replace('`', "");
        if !cleaned.is_empty() {
            pieces.push(cleaned);
            if pieces.join(" ").chars().count() >= 140 {
                break;
            }
        }
    }
    truncate_chars(&pieces.join(" · "), 140)
}

fn truncate_chars(input: &str, max_chars: usize) -> String {
    let count = input.chars().count();
    if count <= max_chars {
        input.to_string()
    } else {
        let prefix: String = input.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{}…", prefix.trim_end())
    }
}

fn parse_bool_checked(val: &str) -> Option<bool> {
    match val.to_ascii_lowercase().as_str() {
        "true" | "yes" | "1" => Some(true),
        "false" | "no" | "0" => Some(false),
        _ => None,
    }
}

fn parse_bool(val: &str, default: bool) -> bool {
    parse_bool_checked(val).unwrap_or(default)
}

/// Single-pass YAML scalar unquoting. Returns `None` on malformed unclosed or unescaped internal quotes.
fn unquote_yaml_checked(raw: &str) -> Option<String> {
    if let Some(rest) = raw.strip_prefix('"') {
        let inner = rest.strip_suffix('"')?;
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('\\') => out.push('\\'),
                    Some('"') => out.push('"'),
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some('t') => out.push('\t'),
                    Some('0') => out.push('\0'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    // Trailing unescaped backslash inside `"..."` means closing quote was escaped -> malformed
                    None => return None,
                }
            } else if c == '"' {
                // Unescaped double quote inside double-quoted scalar (e.g. `"a" "b"`) -> malformed
                return None;
            } else {
                out.push(c);
            }
        }
        return Some(out);
    }

    if let Some(rest) = raw.strip_prefix('\'') {
        let inner = rest.strip_suffix('\'')?;
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\'' {
                if chars.peek() == Some(&'\'') {
                    chars.next();
                    out.push('\'');
                } else {
                    // Lone unescaped single quote inside single-quoted scalar -> malformed
                    return None;
                }
            } else {
                out.push(c);
            }
        }
        return Some(out);
    }

    Some(raw.to_string())
}

#[cfg(test)]
fn unquote_yaml(raw: &str) -> String {
    unquote_yaml_checked(raw).unwrap_or_else(|| raw.to_string())
}

fn quote_yaml(raw: &str) -> String {
    let needs_quotes = raw.is_empty()
        || raw.contains(':')
        || raw.contains('#')
        || raw.contains('"')
        || raw.contains('\'')
        || raw.contains('\\')
        || raw.contains('\n')
        || raw.contains('\r')
        || raw.contains('\t')
        || raw.starts_with(' ')
        || raw.ends_with(' ')
        || matches!(
            raw.chars().next(),
            Some('-' | '?' | '[' | ']' | '{' | '}' | ',' | '&' | '*' | '!' | '|' | '>' | '%' | '@' | '`')
        );
    if needs_quotes {
        let mut out = String::with_capacity(raw.len() + 8);
        out.push('"');
        for c in raw.chars() {
            match c {
                '\\' => out.push_str("\\\\"),
                '"' => out.push_str("\\\""),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                other => out.push(other),
            }
        }
        out.push('"');
        out
    } else {
        raw.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_frontmatter_and_body() {
        let meta = NoteMeta {
            id: "note-1".into(),
            live: true,
            live_until: Some("2026-12-08T12:15:00Z".into()),
            workspace: Some("engram".into()),
            pinned: false,
            created: "2026-12-01T10:00:00Z".into(),
            updated: "2026-12-01T10:05:00Z".into(),
        };
        let body = "# Auth caching\n\n- [ ] Verify 401 lock\n";
        let serialized = serialize_markdown(&meta, body);
        let (parsed_meta, parsed_body) = parse_markdown(&serialized, "fallback", "ts");
        assert_eq!(parsed_meta, meta);
        assert_eq!(parsed_body.trim(), body.trim());
    }

    #[test]
    fn bom_and_trailing_fence_whitespace_fail_closed_privacy() {
        let bom_private = "\u{FEFF}---  \nid: priv-bom\nlive: false\n--- \t\n\n# Secret BOM\n";
        let (meta, body) = parse_markdown(bom_private, "priv-bom", "2026-12-08T00:00:00Z");
        assert_eq!(meta.id, "priv-bom");
        assert!(!meta.live);
        assert!(meta.live_until.is_none());
        assert_eq!(body.trim(), "# Secret BOM");

        // Missing frontmatter MUST fail CLOSED (live: false)
        let raw_no_fm = "# Plain note without frontmatter\nSecret text";
        let (meta_no_fm, _) = parse_markdown(raw_no_fm, "plain", "2026-12-08T00:00:00Z");
        assert!(!meta_no_fm.live);
        assert!(meta_no_fm.live_until.is_none());

        // Unclosed frontmatter MUST fail CLOSED (live: false)
        let unclosed = "---\nid: unclosed\nlive: true\n# Body without closing fence\n";
        let (meta_unclosed, _) = parse_markdown(unclosed, "unclosed", "2026-12-08T00:00:00Z");
        assert!(!meta_unclosed.live);
        assert!(meta_unclosed.live_until.is_none());

        // Frontmatter omitting live MUST fail CLOSED (live: false)
        let missing_live = "---\nid: omit-live\nworkspace: foo\n---\n# Body\n";
        let (meta_missing_live, _) = parse_markdown(missing_live, "omit-live", "2026-12-08T00:00:00Z");
        assert!(!meta_missing_live.live);

        // Unparseable frontmatter line MUST fail CLOSED (live: false)
        let corrupted = "---\nid: bad\nlive: true\nlive_until: \"2099-01-01T00:00:00Z\"\nCORRUPT LINE NO COLON\n---\n# Body\n";
        let (meta_corrupt, _) = parse_markdown(corrupted, "bad", "2026-12-08T00:00:00Z");
        assert!(!meta_corrupt.live);
        assert!(meta_corrupt.live_until.is_none());

        // Unparseable boolean MUST fail CLOSED (live: false)
        let bad_bool = "---\nid: badbool\nlive: maybe\n---\n# Body\n";
        let (meta_bad_bool, _) = parse_markdown(bad_bool, "badbool", "2026-12-08T00:00:00Z");
        assert!(!meta_bad_bool.live);
    }

    #[test]
    fn indented_yaml_lines_and_duplicate_keys_cannot_overwrite_live_false() {
        // Block scalar with indented `live: true` and `live_until:` MUST NOT flip private note to Live.
        let block_scalar = concat!(
            "---\n",
            "id: secret\n",
            "live: false\n",
            "notes: |\n",
            "  live: true\n",
            "  live_until: \"2099-01-01T00:00:00Z\"\n",
            "---\n",
            "\n# Private Secret\n",
        );
        let (meta_bs, body_bs) = parse_markdown(block_scalar, "secret", "2026-12-08T00:00:00Z");
        assert_eq!(meta_bs.id, "secret");
        assert!(!meta_bs.live, "indented block scalar line must not set live=true");
        assert!(
            meta_bs.live_until.is_none(),
            "indented block scalar line must not set live_until"
        );
        assert_eq!(body_bs.trim(), "# Private Secret");

        // Nested YAML mapping and tab-indented lines MUST NOT overwrite top-level keys
        let nested_map = concat!(
            "---\n",
            "id: nested_priv\n",
            "live: false\n",
            "nested:\n",
            "  live: true\n",
            "\tlive_until: \"2099-01-01T00:00:00Z\"\n",
            "  id: hijacked\n",
            "---\n",
            "# Still Private\n",
        );
        let (meta_nested, _) = parse_markdown(nested_map, "nested_priv", "2026-12-08T00:00:00Z");
        assert_eq!(meta_nested.id, "nested_priv");
        assert!(!meta_nested.live);
        assert!(meta_nested.live_until.is_none());

        // Indented `live: true` with no top-level `live` fails CLOSED
        let indented_only = "---\nid: ind_only\n  live: true\n---\n# Body\n";
        let (meta_ind, _) = parse_markdown(indented_only, "ind_only", "2026-12-08T00:00:00Z");
        assert!(!meta_ind.live);

        // Duplicate top-level `live` key fails CLOSED
        let dup_key = "---\nid: dup\nlive: false\nlive: true\n---\n# Body\n";
        let (meta_dup, _) = parse_markdown(dup_key, "dup", "2026-12-08T00:00:00Z");
        assert!(!meta_dup.live);
        assert!(meta_dup.live_until.is_none());
    }

    #[test]
    fn yaml_escape_and_multiline_roundtrip() {
        // Specifically tests `"foo\\"` -> `foo\` (not `foo"`)
        assert_eq!(unquote_yaml("\"foo\\\\\""), "foo\\");
        assert_eq!(unquote_yaml("\"foo\\\\\\\"bar\""), "foo\\\"bar");
        assert_eq!(unquote_yaml("\"line1\\nline2\\r\\ttab\""), "line1\nline2\r\ttab");

        let cases = [
            "foo\\",
            "foo\\\"bar",
            "line1\nline2",
            "multi\r\nline\twith: \"quotes\" and \\backslash\\",
            "  padded  ",
            "plain-workspace",
        ];
        for sample in cases {
            let quoted = quote_yaml(sample);
            assert!(
                !quoted.contains('\n') && !quoted.contains('\r'),
                "quoted YAML must stay single-line for {sample:?}: got {quoted:?}"
            );
            let unquoted = unquote_yaml_checked(&quoted).expect("must unquote cleanly");
            assert_eq!(unquoted, sample, "roundtrip failed for {sample:?}");
        }

        // Full frontmatter roundtrip with multiline + trailing backslash workspace
        let meta = NoteMeta {
            id: "ws-escape".into(),
            live: true,
            live_until: None,
            workspace: Some("path\\tail\\\nline2".into()),
            pinned: true,
            created: "2026-12-01T10:00:00Z".into(),
            updated: "2026-12-01T10:05:00Z".into(),
        };
        let raw = serialize_markdown(&meta, "# Escape check\n");
        let (parsed, _) = parse_markdown(&raw, "ws-escape", "ts");
        assert_eq!(parsed, meta);
    }

    #[test]
    fn derives_clean_title_from_first_line() {
        assert_eq!(derive_title("\n\n# **Auth caching** sketch\nBody"), "Auth caching sketch");
        assert_eq!(derive_title("- [ ] Audit `api_client.py`"), "Audit api_client.py");
        assert_eq!(derive_title("   \n  "), "Untitled");
    }

    #[test]
    fn compacts_long_titles_at_clause_or_word_boundary() {
        assert_eq!(
            derive_title("# Hippo v7 Scale-Up Reserve Note — E8Q-FS 0.5 bpd & Falsified Ideas"),
            "Hippo v7 Scale-Up Reserve Note"
        );
        assert_eq!(
            derive_title("Look for ways to optimize, improve, and implement new breakthrough solutions"),
            "Look for ways to optimize, improve…"
        );
        assert_eq!(
            derive_title("Look for ways to optimize and improve the architecture of everything"),
            "Look for ways to optimize…"
        );
        assert_eq!(
            derive_title("Auth caching: verify 401 refresh lock on concurrent tabs"),
            "Auth caching"
        );
        assert_eq!(
            derive_title("TODO: move Fan 1 off controller hub onto motherboard header"),
            "TODO: move Fan 1 off controller hub…"
        );
    }

    #[test]
    fn wall5_duplicate_live_until_alias_and_malformed_live_bool_fail_closed() {
        // 1. Duplicate live_until + liveUntil alias pair must trigger malformed fail-closed.
        let dup_alias = "---\nid: dup_alias\nlive: false\nlive_until: null\nliveUntil: \"2099-01-01T00:00:00Z\"\n---\n# Secret\n";
        let (meta, _) = parse_markdown(dup_alias, "dup_alias", "2026-12-14T00:00:00Z");
        assert!(!meta.live);
        assert_eq!(meta.live_until, None);
        assert!(!meta.is_live_now());

        // Reverse order (liveUntil before live_until) must also fail closed.
        let dup_alias_rev = "---\nid: dup_alias_rev\nlive: true\nliveUntil: \"2099-01-01T00:00:00Z\"\nlive_until: null\n---\n# Secret\n";
        let (meta_rev, _) = parse_markdown(dup_alias_rev, "dup_alias_rev", "2026-12-14T00:00:00Z");
        assert!(!meta_rev.live);
        assert_eq!(meta_rev.live_until, None);

        // 2. Malformed boolean on `live:` must poison `live_until` (fail closed).
        let bad_bool = "---\nid: bad_bool\nlive: maybe\nlive_until: \"2099-01-01T00:00:00Z\"\n---\n# Secret\n";
        let (meta_bool, _) = parse_markdown(bad_bool, "bad_bool", "2026-12-14T00:00:00Z");
        assert!(!meta_bool.live);
        assert_eq!(meta_bool.live_until, None);
        assert!(!meta_bool.is_live_now());

        // 3. Unescaped internal quotes in double/single quoted scalars must fail closed.
        assert_eq!(unquote_yaml_checked("\"a\" \"b\""), None);
        assert_eq!(unquote_yaml_checked("'a' 'b'"), None);
        assert_eq!(unquote_yaml_checked("'it''s ok'"), Some("it's ok".into()));
        let bad_quotes = "---\nid: bad_q\nlive: true\nworkspace: \"a\" \"b\"\n---\n# Secret\n";
        let (meta_q, _) = parse_markdown(bad_quotes, "bad_q", "2026-12-14T00:00:00Z");
        assert!(!meta_q.live);
        assert_eq!(meta_q.live_until, None);

        // 4. Hard negative: valid single `liveUntil` alias with valid `live: false` stays Live.
        let valid_camel = "---\nid: ok_camel\nlive: false\nliveUntil: \"2099-01-01T00:00:00Z\"\n---\n# Ephemeral\n";
        let (meta_ok, _) = parse_markdown(valid_camel, "ok_camel", "2026-12-14T00:00:00Z");
        assert!(!meta_ok.live);
        assert_eq!(meta_ok.live_until.as_deref(), Some("2099-01-01T00:00:00Z"));
        assert!(meta_ok.is_live_now());
    }

    #[test]
    fn normalize_line_endings_borrows_lf_and_matches_crlf_cr_parity() {
        let lf = "# Title\n\nPure LF UTF-8: café 日本語\nLine 2\n";
        assert!(matches!(normalize_line_endings(lf), Cow::Borrowed(_)));
        assert_eq!(normalize_line_endings(lf).as_ref(), lf);

        for sample in [
            "a\r\nb\r\n",
            "a\rb\rc",
            "a\r\rb\r\n\r\n",
            "héllo\r\n世界\r🚀\r\nend",
            "\r",
            "\r\n",
            "",
        ] {
            let expected = sample.replace("\r\n", "\n").replace('\r', "\n");
            let actual = normalize_line_endings(sample);
            assert_eq!(actual.as_ref(), expected, "mismatch on {sample:?}");
        }

        // LF vs CRLF parse + serialize exact parity
        let doc_lf = "---\nid: \"n1\"\nlive: true\nworkspace: \"Research\"\npinned: false\ncreated: \"2026-12-15T00:00:00Z\"\nupdated: \"2026-12-15T00:00:00Z\"\n---\n\n# Heading\n\nBody café\n";
        let doc_crlf = doc_lf.replace('\n', "\r\n");
        let (m_lf, b_lf) = parse_markdown(doc_lf, "n1", "2026-12-15T00:00:00Z");
        let (m_crlf, b_crlf) = parse_markdown(&doc_crlf, "n1", "2026-12-15T00:00:00Z");
        assert_eq!(m_lf, m_crlf);
        assert_eq!(b_lf, b_crlf);
        assert_eq!(
            serialize_markdown(&m_lf, &b_lf),
            serialize_markdown(&m_crlf, &b_crlf.replace('\n', "\r\n"))
        );

        // split_closed_frontmatter_prefix requires a trailing newline after closing `---`
        assert!(split_closed_frontmatter_prefix("---\nlive: true\n---").is_none());
        assert_eq!(
            split_closed_frontmatter_prefix("---\nlive: true\n---\nbody"),
            Some("live: true\n")
        );
    }
}
