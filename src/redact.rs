//! Pure-Rust local secret masking before sending prompts or clipboard snippets to cloud LLMs.

#[derive(Debug, Clone, Default)]
pub struct RedactionMap {
    entries: Vec<(String, String)>,
}

impl RedactionMap {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Restores all `{{SECRET_N}}` placeholders in `text` back to their original secrets.
    pub fn restore(&self, text: &str) -> String {
        let mut out = text.to_owned();
        for (placeholder, original) in &self.entries {
            out = out.replace(placeholder, original);
        }
        out
    }

    fn intern(&mut self, secret: &str) -> String {
        if let Some((ph, _)) = self.entries.iter().find(|(_, s)| s == secret) {
            return ph.clone();
        }
        let ph = format!("{{{{SECRET_{}}}}}", self.entries.len() + 1);
        self.entries.push((ph.clone(), secret.to_owned()));
        ph
    }
}

/// Scans `text` for credentials, API tokens, JWTs, PEM private keys, and `.env` secrets,
/// replacing them with deterministic `{{SECRET_N}}` placeholders.
pub fn redact_sensitive(text: &str) -> (String, RedactionMap) {
    let mut map = RedactionMap::default();
    let mut ranges: Vec<(usize, usize)> = Vec::new();

    // 1. PEM private key blocks
    let mut search_from = 0;
    while let Some(rel_start) = text[search_from..].find("-----BEGIN ") {
        let start = search_from + rel_start;
        let line_end = text[start..].find('\n').map(|o| start + o).unwrap_or(text.len());
        let header = &text[start..line_end];
        if header.contains("PRIVATE KEY-----") {
            let after_hdr = line_end;
            if let Some(end_rel) = text[after_hdr..].find("-----END ") {
                let end_start = after_hdr + end_rel;
                let end_line_end = text[end_start..]
                    .find("-----")
                    .and_then(|o| text[end_start + o + 5..].find("-----").map(|o2| end_start + o + 5 + o2 + 5))
                    .unwrap_or(text.len());
                ranges.push((start, end_line_end));
                search_from = end_line_end;
                continue;
            }
        }
        search_from = line_end.saturating_add(1).min(text.len());
    }

    // 2. Bearer <token>
    let lower = text.to_ascii_lowercase();
    let mut pos = 0;
    while let Some(rel) = lower[pos..].find("bearer ") {
        let start = pos + rel + 7;
        // Ensure word boundary before "bearer"
        let prefix_ok = pos + rel == 0
            || !text[..pos + rel]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        if prefix_ok {
            let tok_start = start + text[start..].bytes().take_while(|b| *b == b' ' || *b == b'\t').count();
            let tok_len = text[tok_start..]
                .bytes()
                .take_while(|b| is_token_char(*b) || *b == b'.')
                .count();
            if tok_len >= 20 && !is_placeholder(&text[tok_start..tok_start + tok_len]) {
                ranges.push((tok_start, tok_start + tok_len));
            }
            pos = tok_start + tok_len;
        } else {
            pos = start;
        }
    }

    // 3. Token prefixes: JWT, sk-, ghp_/gho_/ghu_/ghs_/ghr_/github_pat_, AIza, AKIA, xox[baprs]-
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let at_boundary = i == 0 || !is_word_char(bytes[i - 1]);
        if at_boundary {
            if let Some(end) = match_jwt(bytes, i)
                .or_else(|| match_prefixed_token(bytes, i, b"sk-", 16, true))
                .or_else(|| match_prefixed_token(bytes, i, b"github_pat_", 16, true))
                .or_else(|| match_prefixed_token(bytes, i, b"ghp_", 16, false))
                .or_else(|| match_prefixed_token(bytes, i, b"gho_", 16, false))
                .or_else(|| match_prefixed_token(bytes, i, b"ghu_", 16, false))
                .or_else(|| match_prefixed_token(bytes, i, b"ghs_", 16, false))
                .or_else(|| match_prefixed_token(bytes, i, b"ghr_", 16, false))
                .or_else(|| match_prefixed_token(bytes, i, b"AIza", 30, true))
                .or_else(|| match_aws_key(bytes, i))
                .or_else(|| match_slack_token(bytes, i))
            {
                let candidate = &text[i..end];
                if !is_placeholder(candidate) {
                    ranges.push((i, end));
                    i = end;
                    continue;
                }
            }
        }
        i += 1;
    }

    // 4. .env-style secret assignments: API_KEY=..., SECRET=..., TOKEN=..., PASSWORD=..., PASSWD=..., PRIVATE_KEY=...
    let mut line_start = 0;
    for line in text.split('\n') {
        let line_end = line_start + line.len();
        if let Some((val_rel_s, val_rel_e)) = find_env_secret_value(line) {
            let val = &line[val_rel_s..val_rel_e];
            if val.len() >= 8 && !is_placeholder(val) {
                ranges.push((line_start + val_rel_s, line_start + val_rel_e));
            }
        }
        line_start = (line_end + 1).min(text.len());
    }

    if ranges.is_empty() {
        return (text.to_owned(), map);
    }

    // Sort and merge overlapping spans, preserving outer span when one encompasses another.
    ranges.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)));
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (s, e) in ranges {
        if let Some(last) = merged.last_mut()
            && s <= last.1
        {
            if e > last.1 {
                last.1 = e;
            }
            continue;
        }
        merged.push((s, e));
    }

    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for (s, e) in merged {
        if s < cursor || e > text.len() || !text.is_char_boundary(s) || !text.is_char_boundary(e) {
            continue;
        }
        out.push_str(&text[cursor..s]);
        let ph = map.intern(&text[s..e]);
        out.push_str(&ph);
        cursor = e;
    }
    out.push_str(&text[cursor..]);
    (out, map)
}

fn is_word_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

fn match_prefixed_token(
    bytes: &[u8],
    start: usize,
    prefix: &[u8],
    min_suffix: usize,
    allow_dash: bool,
) -> Option<usize> {
    if !bytes[start..].starts_with(prefix) {
        return None;
    }
    let mut cur = start + prefix.len();
    let suffix_start = cur;
    while cur < bytes.len()
        && (bytes[cur].is_ascii_alphanumeric()
            || bytes[cur] == b'_'
            || (allow_dash && bytes[cur] == b'-'))
    {
        cur += 1;
    }
    if cur - suffix_start >= min_suffix {
        Some(cur)
    } else {
        None
    }
}

fn match_aws_key(bytes: &[u8], start: usize) -> Option<usize> {
    if !bytes[start..].starts_with(b"AKIA") || start + 20 > bytes.len() {
        return None;
    }
    if bytes[start + 4..start + 20]
        .iter()
        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    {
        let end = start + 20;
        if end == bytes.len() || !is_word_char(bytes[end]) {
            return Some(end);
        }
    }
    None
}

fn match_slack_token(bytes: &[u8], start: usize) -> Option<usize> {
    if start + 5 >= bytes.len() || !bytes[start..].starts_with(b"xox") {
        return None;
    }
    if !matches!(bytes[start + 3], b'b' | b'a' | b'p' | b'r' | b's') || bytes[start + 4] != b'-' {
        return None;
    }
    let mut cur = start + 5;
    while cur < bytes.len() && is_token_char(bytes[cur]) {
        cur += 1;
    }
    if cur - (start + 5) >= 10 {
        Some(cur)
    } else {
        None
    }
}

fn match_jwt(bytes: &[u8], start: usize) -> Option<usize> {
    if !bytes[start..].starts_with(b"eyJ") {
        return None;
    }
    let is_b64u = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'-';
    let mut cur = start;
    while cur < bytes.len() && is_b64u(bytes[cur]) {
        cur += 1;
    }
    if cur - start < 10 || cur >= bytes.len() || bytes[cur] != b'.' {
        return None;
    }
    cur += 1;
    if !bytes[cur..].starts_with(b"eyJ") {
        return None;
    }
    let p2_start = cur;
    while cur < bytes.len() && is_b64u(bytes[cur]) {
        cur += 1;
    }
    if cur - p2_start < 10 || cur >= bytes.len() || bytes[cur] != b'.' {
        return None;
    }
    cur += 1;
    let p3_start = cur;
    while cur < bytes.len() && is_b64u(bytes[cur]) {
        cur += 1;
    }
    if cur - p3_start >= 10 {
        Some(cur)
    } else {
        None
    }
}

fn find_env_secret_value(line: &str) -> Option<(usize, usize)> {
    let trimmed = line.trim_end_matches('\r');
    let eq_pos = trimmed.find('=')?;
    let key = trimmed[..eq_pos].trim().trim_start_matches("export ").trim().to_ascii_uppercase();
    let is_secret_key = key.ends_with("API_KEY")
        || key.ends_with("SECRET")
        || key.ends_with("SECRET_KEY")
        || key.ends_with("ACCESS_TOKEN")
        || key.ends_with("AUTH_TOKEN")
        || key == "TOKEN"
        || key.ends_with("PASSWORD")
        || key.ends_with("PASSWD")
        || key.ends_with("PRIVATE_KEY");
    if !is_secret_key {
        return None;
    }
    let after_eq = eq_pos + 1;
    let ws = trimmed[after_eq..]
        .bytes()
        .take_while(|b| *b == b' ' || *b == b'\t')
        .count();
    let mut val_s = after_eq + ws;
    if val_s >= trimmed.len() {
        return None;
    }
    let rest = &trimmed[val_s..];
    let val_e = if let Some(quote @ (b'"' | b'\'')) = rest.as_bytes().first().copied() {
        val_s += 1;
        let inner = &trimmed[val_s..];
        let close = inner.find(quote as char)?;
        val_s + close
    } else {
        let end = rest
            .find([' ', '\t', ';', '#'])
            .unwrap_or(rest.len());
        val_s + end
    };
    if val_e > val_s {
        Some((val_s, val_e))
    } else {
        None
    }
}

fn is_placeholder(val: &str) -> bool {
    let lower = val.to_ascii_lowercase();
    lower.starts_with("your_")
        || lower.starts_with("your-")
        || lower.starts_with("<")
        || lower.starts_with("{{")
        || lower.starts_with("example")
        || lower.contains("placeholder")
        || val.bytes().all(|b| b == b'*' || b == b'x' || b == b'X' || b == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_common_secrets_and_restores_verbatim() {
        let input = "\
Check https://127.0.0.1:11434/v1 and localhost.
OPENAI_API_KEY=sk-proj-1234567890abcdefghijklmnop
GITHUB=ghp_1234567890ABCDEFGHIJ
Repeat key: sk-proj-1234567890abcdefghijklmnop
Auth: Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U
DB_PASSWORD=\"super_secret_pw_99\"
Fake: API_KEY=your_api_key_here
";
        let (masked, map) = redact_sensitive(input);
        assert!(!masked.contains("sk-proj-1234567890abcdefghijklmnop"));
        assert!(!masked.contains("ghp_1234567890ABCDEFGHIJ"));
        assert!(!masked.contains("eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9"));
        assert!(!masked.contains("super_secret_pw_99"));
        assert!(masked.contains("127.0.0.1:11434"));
        assert!(masked.contains("localhost"));
        assert!(masked.contains("your_api_key_here"));
        // Deduplicated secret reuses the same placeholder.
        assert_eq!(masked.matches("{{SECRET_1}}").count(), 2);
        assert_eq!(map.restore(&masked), input);
    }

    #[test]
    fn redacts_pem_block_aws_google_and_slack() {
        let pem = "-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEA\n-----END RSA PRIVATE KEY-----";
        let input = format!(
            "key:\n{pem}\naws=AKIAIOSFODNN7EXAMPLE\ng=AIzaSyD-123456789012345678901234567890\ns=xoxb-1234567890-abcdef"
        );
        let (masked, map) = redact_sensitive(&input);
        assert!(!masked.contains("MIIEowIBAAKCAQEA"));
        assert!(!masked.contains("AKIAIOSFODNN7EXAMPLE"));
        assert!(!masked.contains("AIzaSyD-"));
        assert!(!masked.contains("xoxb-1234567890"));
        assert_eq!(map.restore(&masked), input);
    }
}
