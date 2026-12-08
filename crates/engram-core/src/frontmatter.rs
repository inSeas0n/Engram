use crate::types::NoteMeta;

/// Parse a Markdown document with optional minimal YAML frontmatter.
pub fn parse_markdown(raw: &str, fallback_id: &str, fallback_ts: &str) -> (NoteMeta, String) {
    let normalized = raw.replace("\r\n", "\n");
    if let Some(rest) = normalized.strip_prefix("---\n") {
        if let Some(end_idx) = rest.find("\n---\n").or_else(|| {
            if rest.ends_with("\n---") {
                Some(rest.len() - 4)
            } else {
                None
            }
        }) {
            let header = &rest[..end_idx];
            let body_start = if rest[end_idx..].starts_with("\n---\n") {
                end_idx + 5
            } else {
                end_idx + 4
            };
            let body = rest[body_start..].trim_start_matches('\n').to_string();

            let mut id = fallback_id.to_string();
            let mut live = true;
            let mut workspace: Option<String> = None;
            let mut pinned = false;
            let mut created = fallback_ts.to_string();
            let mut updated = fallback_ts.to_string();

            for line in header.lines() {
                let trimmed = line.trim();
                if trimmed.is_empty() || trimmed.starts_with('#') {
                    continue;
                }
                if let Some((k, v)) = trimmed.split_once(':') {
                    let key = k.trim();
                    let val = unquote_yaml(v.trim());
                    match key {
                        "id" if !val.is_empty() => id = val,
                        "live" => live = parse_bool(&val, true),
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
                }
            }

            return (
                NoteMeta {
                    id,
                    live,
                    workspace,
                    pinned,
                    created,
                    updated,
                },
                body,
            );
        }
    }

    (
        NoteMeta {
            id: fallback_id.to_string(),
            live: true,
            workspace: None,
            pinned: false,
            created: fallback_ts.to_string(),
            updated: fallback_ts.to_string(),
        },
        normalized,
    )
}

/// Serialize metadata + Markdown body cleanly with stable YAML frontmatter.
pub fn serialize_markdown(meta: &NoteMeta, body: &str) -> String {
    let mut out = String::with_capacity(body.len() + 192);
    out.push_str("---\n");
    out.push_str(&format!("id: {}\n", quote_yaml(&meta.id)));
    out.push_str(&format!("live: {}\n", meta.live));
    if let Some(ws) = meta
        .workspace
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        out.push_str(&format!("workspace: {}\n", quote_yaml(ws)));
    }
    out.push_str(&format!("pinned: {}\n", meta.pinned));
    out.push_str(&format!("created: {}\n", quote_yaml(&meta.created)));
    out.push_str(&format!("updated: {}\n", quote_yaml(&meta.updated)));
    out.push_str("---\n\n");
    let clean_body = body.replace("\r\n", "\n");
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
    loop {
        let Some((head, tail)) = phrase.rsplit_once(' ') else {
            break;
        };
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

fn parse_bool(val: &str, default: bool) -> bool {
    match val.to_ascii_lowercase().as_str() {
        "true" | "yes" | "1" => true,
        "false" | "no" | "0" => false,
        _ => default,
    }
}

fn unquote_yaml(raw: &str) -> String {
    if raw.len() >= 2
        && ((raw.starts_with('"') && raw.ends_with('"'))
            || (raw.starts_with('\'') && raw.ends_with('\'')))
    {
        raw[1..raw.len() - 1]
            .replace("\\\"", "\"")
            .replace("\\\\", "\\")
    } else {
        raw.to_string()
    }
}

fn quote_yaml(raw: &str) -> String {
    let needs_quotes = raw.is_empty()
        || raw.contains(':')
        || raw.contains('#')
        || raw.contains('"')
        || raw.contains('\'')
        || raw.contains('\n')
        || raw.starts_with(' ')
        || raw.ends_with(' ');
    if needs_quotes {
        format!("\"{}\"", raw.replace('\\', "\\\\").replace('"', "\\\""))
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
}
