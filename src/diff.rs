//! Lightweight mixed CJK/Latin token-level diff with line-level fallback for large texts.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffOp {
    Equal(String),
    Delete(String),
    Insert(String),
}

const MAX_LCS_CELLS: usize = 250_000;

/// Computes a coalesced diff between `old` and `new`.
pub fn compute_diff(old: &str, new: &str) -> Vec<DiffOp> {
    if old == new {
        return if old.is_empty() {
            Vec::new()
        } else {
            vec![DiffOp::Equal(old.to_owned())]
        };
    }

    let old_tokens = tokenize(old);
    let new_tokens = tokenize(new);
    if old_tokens.len().saturating_mul(new_tokens.len()) <= MAX_LCS_CELLS {
        return coalesce(lcs_diff(&old_tokens, &new_tokens));
    }

    // Fallback to line-level LCS for very large inputs so UI never stalls.
    let old_lines = split_lines_keep_newline(old);
    let new_lines = split_lines_keep_newline(new);
    if old_lines.len().saturating_mul(new_lines.len()) <= MAX_LCS_CELLS {
        return coalesce(lcs_diff(&old_lines, &new_lines));
    }

    let mut ops = Vec::new();
    if !old.is_empty() {
        ops.push(DiffOp::Delete(old.to_owned()));
    }
    if !new.is_empty() {
        ops.push(DiffOp::Insert(new.to_owned()));
    }
    ops
}

fn tokenize(s: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut chars = s.char_indices().peekable();
    while let Some((start, ch)) = chars.next() {
        if is_cjk(ch) {
            tokens.push(&s[start..start + ch.len_utf8()]);
        } else if ch.is_ascii_alphanumeric() || ch == '_' {
            let mut end = start + ch.len_utf8();
            while let Some(&(_, nc)) = chars.peek() {
                if nc.is_ascii_alphanumeric() || nc == '_' {
                    end += nc.len_utf8();
                    chars.next();
                } else {
                    break;
                }
            }
            tokens.push(&s[start..end]);
        } else if ch == ' ' || ch == '\t' {
            let mut end = start + ch.len_utf8();
            while let Some(&(_, nc)) = chars.peek() {
                if nc == ' ' || nc == '\t' {
                    end += nc.len_utf8();
                    chars.next();
                } else {
                    break;
                }
            }
            tokens.push(&s[start..end]);
        } else {
            tokens.push(&s[start..start + ch.len_utf8()]);
        }
    }
    tokens
}

fn split_lines_keep_newline(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    for (idx, b) in s.bytes().enumerate() {
        if b == b'\n' {
            out.push(&s[start..=idx]);
            start = idx + 1;
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

fn is_cjk(ch: char) -> bool {
    let u = ch as u32;
    (0x4E00..=0x9FFF).contains(&u)
        || (0x3400..=0x4DBF).contains(&u)
        || (0x3040..=0x30FF).contains(&u)
        || (0xAC00..=0xD7AF).contains(&u)
}

fn lcs_diff(a: &[&str], b: &[&str]) -> Vec<DiffOp> {
    let n = a.len();
    let m = b.len();
    let cols = m + 1;
    let mut dp = vec![0u32; (n + 1) * cols];

    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i * cols + j] = if a[i] == b[j] {
                dp[(i + 1) * cols + (j + 1)] + 1
            } else {
                dp[(i + 1) * cols + j].max(dp[i * cols + (j + 1)])
            };
        }
    }

    let mut out = Vec::with_capacity(n + m);
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if a[i] == b[j] {
            out.push(DiffOp::Equal(a[i].to_owned()));
            i += 1;
            j += 1;
        } else if dp[(i + 1) * cols + j] >= dp[i * cols + (j + 1)] {
            out.push(DiffOp::Delete(a[i].to_owned()));
            i += 1;
        } else {
            out.push(DiffOp::Insert(b[j].to_owned()));
            j += 1;
        }
    }
    while i < n {
        out.push(DiffOp::Delete(a[i].to_owned()));
        i += 1;
    }
    while j < m {
        out.push(DiffOp::Insert(b[j].to_owned()));
        j += 1;
    }
    out
}

fn coalesce(ops: Vec<DiffOp>) -> Vec<DiffOp> {
    let mut merged: Vec<DiffOp> = Vec::with_capacity(ops.len());
    for op in ops {
        match (merged.last_mut(), op) {
            (Some(DiffOp::Equal(prev)), DiffOp::Equal(cur)) => prev.push_str(&cur),
            (Some(DiffOp::Delete(prev)), DiffOp::Delete(cur)) => prev.push_str(&cur),
            (Some(DiffOp::Insert(prev)), DiffOp::Insert(cur)) => prev.push_str(&cur),
            (_, next) => merged.push(next),
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_reconstructs_both_sides_for_cjk_and_latin() {
        let old = "请帮我优化这段 Rust 代码，要求更简洁。";
        let new = "请帮我重构这段 Rust 异步代码，要求高性能且简洁。";
        let ops = compute_diff(old, new);

        let mut rebuilt_old = String::new();
        let mut rebuilt_new = String::new();
        for op in &ops {
            match op {
                DiffOp::Equal(s) => {
                    rebuilt_old.push_str(s);
                    rebuilt_new.push_str(s);
                }
                DiffOp::Delete(s) => rebuilt_old.push_str(s),
                DiffOp::Insert(s) => rebuilt_new.push_str(s),
            }
        }
        assert_eq!(rebuilt_old, old);
        assert_eq!(rebuilt_new, new);
        assert!(ops.iter().any(|op| matches!(op, DiffOp::Delete(_))));
        assert!(ops.iter().any(|op| matches!(op, DiffOp::Insert(_))));
    }
}
