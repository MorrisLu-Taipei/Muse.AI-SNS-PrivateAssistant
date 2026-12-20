//! PII Guardrail module — pure std, linear-time, fail-closed, zero external crates.
//! Masks sensitive info locally before writing any message event into inbox/events/
//! or outbox preview files. Never logs or stores the removed original substring.

#[derive(Debug, Clone, Copy)]
pub struct PiiPolicy {
    pub enabled: bool,
    pub mask_otp: bool,
    pub mask_secrets: bool,
    pub mask_id: bool,
    pub mask_card: bool,
    pub mask_phone: bool,
    pub mask_email: bool,
}

impl Default for PiiPolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            mask_otp: true,
            mask_secrets: true,
            mask_id: true,
            mask_card: true,
            mask_phone: false,
            mask_email: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedactResult {
    pub text: String,
    pub pii_redacted: bool,
    pub redacted_types: Vec<&'static str>,
}

/// Apply configured PII masking rules in safe priority order.
/// Always preserves surrounding sentence context so Muse AI can still triage replies.
pub fn redact(input: &str, policy: &PiiPolicy) -> RedactResult {
    if !policy.enabled || input.is_empty() {
        return RedactResult {
            text: input.to_string(),
            pii_redacted: false,
            redacted_types: Vec::new(),
        };
    }

    let mut text = input.to_string();
    let mut types: Vec<&'static str> = Vec::new();
    let mut add_type = |t: &'static str| {
        if !types.contains(&t) {
            types.push(t);
        }
    };

    if policy.mask_secrets {
        let (next, hit) = mask_known_tokens(&text);
        if hit {
            text = next;
            add_type("secret");
        }
        let (next, hit) = mask_secret_assignments(&text);
        if hit {
            text = next;
            add_type("secret");
        }
    }

    if policy.mask_otp {
        let (next, hit) = mask_otp_codes(&text);
        if hit {
            text = next;
            add_type("otp");
        }
    }

    if policy.mask_card {
        let (next, hit) = mask_credit_cards(&text);
        if hit {
            text = next;
            add_type("card");
        }
    }

    if policy.mask_id {
        let (next, hit) = mask_taiwan_ids(&text);
        if hit {
            text = next;
            add_type("id");
        }
    }

    if policy.mask_email {
        let (next, hit) = mask_emails(&text);
        if hit {
            text = next;
            add_type("email");
        }
    }

    if policy.mask_phone {
        let (next, hit) = mask_taiwan_phones(&text);
        if hit {
            text = next;
            add_type("phone");
        }
    }

    let pii_redacted = !types.is_empty();
    RedactResult {
        text,
        pii_redacted,
        redacted_types: types,
    }
}

fn is_token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')
}

fn mask_known_tokens(s: &str) -> (String, bool) {
    const PREFIXES: [(&str, usize); 7] = [
        ("github_pat_", 20),
        ("ghp_", 16),
        ("gho_", 16),
        ("xoxb-", 16),
        ("xoxp-", 16),
        ("AIza", 20),
        ("sk-", 16),
    ];
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let mut hit = false;
    while i < s.len() {
        let rest = &s[i..];
        let mut matched = false;
        // Boundary check: previous char must not be ASCII alphanumeric
        let prev_ok = s[..i]
            .chars()
            .next_back()
            .map(|c| !c.is_ascii_alphanumeric() && c != '_')
            != Some(false);
        if prev_ok {
            for (prefix, min_total_len) in PREFIXES {
                if rest.starts_with(prefix) {
                    let end_off = rest
                        .char_indices()
                        .take_while(|&(_, c)| is_token_char(c))
                        .map(|(idx, c)| idx + c.len_utf8())
                        .last()
                        .unwrap_or(0);
                    if end_off >= min_total_len {
                        out.push_str("[REDACTED_SECRET]");
                        i += end_off;
                        hit = true;
                        matched = true;
                        break;
                    }
                }
            }
        }
        if !matched {
            let ch = rest.chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    (out, hit)
}

fn mask_secret_assignments(s: &str) -> (String, bool) {
    // Keyword followed by separator (: = ： 是 為) and a non-whitespace value
    const KEYWORDS: [&str; 6] = ["password", "passwd", "passphrase", "api_key", "apikey", "密碼"];
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let mut hit = false;
    while i < s.len() {
        let rest = &s[i..];
        let mut matched = false;
        for kw in KEYWORDS {
            if starts_with_ignore_ascii_case(rest, kw) {
                let kw_len = kw.len();
                let after_kw = &rest[kw_len..];
                let mut ws_sep_len = 0;
                let mut saw_sep = false;
                for (idx, c) in after_kw.char_indices() {
                    if c.is_whitespace() {
                        ws_sep_len = idx + c.len_utf8();
                    } else if !saw_sep && matches!(c, ':' | '=' | '：' | '是' | '為') {
                        saw_sep = true;
                        ws_sep_len = idx + c.len_utf8();
                    } else {
                        break;
                    }
                }
                if saw_sep {
                    let val_start = kw_len + ws_sep_len;
                    let val_rest = &rest[val_start..];
                    // Do not double-redact an already masked placeholder
                    if val_rest.starts_with("[REDACTED_") {
                        break;
                    }
                    let val_len = val_rest
                        .char_indices()
                        .take_while(|&(_, c)| {
                            !c.is_whitespace() && !matches!(c, ',' | '，' | ';' | '；' | '。' | ')' | '）')
                        })
                        .map(|(idx, c)| idx + c.len_utf8())
                        .last()
                        .unwrap_or(0);
                    if val_len >= 3 {
                        out.push_str(&rest[..val_start]);
                        out.push_str("[REDACTED_SECRET]");
                        i += val_start + val_len;
                        hit = true;
                        matched = true;
                        break;
                    }
                }
            }
        }
        if !matched {
            let ch = rest.chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    (out, hit)
}

fn mask_otp_codes(s: &str) -> (String, bool) {
    const KEYWORDS: [&str; 6] = ["驗證碼", "動態密碼", "認證碼", "一次性密碼", "verification code", "otp"];
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let mut hit = false;
    while i < s.len() {
        let rest = &s[i..];
        let mut matched = false;
        for kw in KEYWORDS {
            if starts_with_ignore_ascii_case(rest, kw) {
                let kw_len = kw.len();
                let after_kw = &rest[kw_len..];
                // Skip up to 12 chars of separators/words (e.g. "： ", " is ", "為 ")
                let mut scan = 0usize;
                let mut chars_scanned = 0usize;
                let mut digit_start = None;
                for (idx, c) in after_kw.char_indices() {
                    if chars_scanned > 12 {
                        break;
                    }
                    if c.is_ascii_digit() {
                        digit_start = Some(idx);
                        break;
                    }
                    if c.is_whitespace()
                        || matches!(c, ':' | '=' | '：' | '是' | '為' | '[' | '(' | '「')
                        || c.is_ascii_alphabetic()
                    {
                        scan = idx + c.len_utf8();
                        chars_scanned += 1;
                    } else {
                        break;
                    }
                }
                let _ = scan;
                if let Some(d_off) = digit_start {
                    let digits_rest = &after_kw[d_off..];
                    let d_len = digits_rest
                        .bytes()
                        .take_while(|b| b.is_ascii_digit())
                        .count();
                    let next_ok = digits_rest[d_len..]
                        .chars()
                        .next()
                        .map(|c| !c.is_ascii_alphanumeric())
                        != Some(false);
                    if (4..=8).contains(&d_len) && next_ok {
                        out.push_str(&rest[..kw_len + d_off]);
                        out.push_str("[REDACTED_OTP]");
                        i += kw_len + d_off + d_len;
                        hit = true;
                        matched = true;
                        break;
                    }
                }
            }
        }
        if !matched {
            let ch = rest.chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    (out, hit)
}

#[allow(clippy::manual_is_multiple_of)]
fn luhn_valid(digits: &[u8]) -> bool {
    if !(13..=19).contains(&digits.len()) {
        return false;
    }
    let mut sum = 0u32;
    let mut double = false;
    for &b in digits.iter().rev() {
        let mut d = (b - b'0') as u32;
        if double {
            d *= 2;
            if d > 9 {
                d -= 9;
            }
        }
        sum += d;
        double = !double;
    }
    sum % 10 == 0
}

fn mask_credit_cards(s: &str) -> (String, bool) {
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let mut hit = false;
    while i < bytes.len() {
        let prev_ok = if i == 0 {
            true
        } else {
            !bytes[i - 1].is_ascii_digit()
        };
        if prev_ok && bytes[i].is_ascii_digit() {
            let mut j = i;
            let mut digits = Vec::with_capacity(19);
            let mut last_digit_end = i;
            while j < bytes.len() && digits.len() <= 20 {
                let b = bytes[j];
                if b.is_ascii_digit() {
                    digits.push(b);
                    j += 1;
                    last_digit_end = j;
                } else if b == b'-' || b == b' ' {
                    // Only allow single separator followed by a digit
                    if j + 1 < bytes.len() && bytes[j + 1].is_ascii_digit() {
                        j += 1;
                    } else {
                        break;
                    }
                } else {
                    break;
                }
            }
            let next_ok = last_digit_end >= bytes.len() || !bytes[last_digit_end].is_ascii_digit();
            if next_ok && luhn_valid(&digits) {
                out.push_str("[REDACTED_CARD]");
                i = last_digit_end;
                hit = true;
                continue;
            }
        }
        let ch = s[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    (out, hit)
}

fn tw_id_letter_code(c: u8) -> Option<u32> {
    match c.to_ascii_uppercase() {
        b'A' => Some(10), b'B' => Some(11), b'C' => Some(12), b'D' => Some(13),
        b'E' => Some(14), b'F' => Some(15), b'G' => Some(16), b'H' => Some(17),
        b'I' => Some(34), b'J' => Some(18), b'K' => Some(19), b'L' => Some(20),
        b'M' => Some(21), b'N' => Some(22), b'O' => Some(35), b'P' => Some(23),
        b'Q' => Some(24), b'R' => Some(25), b'S' => Some(26), b'T' => Some(27),
        b'U' => Some(28), b'V' => Some(29), b'W' => Some(32), b'X' => Some(30),
        b'Y' => Some(31), b'Z' => Some(33),
        _ => None,
    }
}

#[allow(clippy::manual_is_multiple_of)]
fn is_valid_taiwan_id(tok: &[u8]) -> bool {
    if tok.len() != 10 {
        return false;
    }
    let Some(code) = tw_id_letter_code(tok[0]) else {
        return false;
    };
    if !matches!(tok[1], b'1' | b'2' | b'8' | b'9') {
        return false;
    }
    if !tok[2..].iter().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let weights: [u32; 8] = [8, 7, 6, 5, 4, 3, 2, 1];
    let mut sum = (code / 10) + (code % 10) * 9 + ((tok[1] - b'0') as u32) * 8;
    for k in 0..8 {
        let w = if k == 7 { 1 } else { weights[k + 1] };
        sum += ((tok[2 + k] - b'0') as u32) * w;
    }
    sum % 10 == 0
}

fn mask_taiwan_ids(s: &str) -> (String, bool) {
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let mut hit = false;
    while i < bytes.len() {
        let prev_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        if prev_ok && i + 10 <= bytes.len() {
            let next_ok = i + 10 == bytes.len() || !bytes[i + 10].is_ascii_alphanumeric();
            if next_ok && is_valid_taiwan_id(&bytes[i..i + 10]) {
                out.push_str("[REDACTED_ID]");
                i += 10;
                hit = true;
                continue;
            }
        }
        let ch = s[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    (out, hit)
}

fn mask_taiwan_phones(s: &str) -> (String, bool) {
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let mut hit = false;
    while i < bytes.len() {
        let prev_ok = i == 0 || !bytes[i - 1].is_ascii_digit();
        if prev_ok && i + 10 <= bytes.len() && bytes[i] == b'0' && bytes[i + 1] == b'9' {
            let mut j = i;
            let mut digits = 0;
            while j < bytes.len() && digits < 10 {
                let b = bytes[j];
                if b.is_ascii_digit() {
                    digits += 1;
                    j += 1;
                } else if (b == b'-' || b == b' ')
                    && (digits == 4 || digits == 7)
                    && j + 1 < bytes.len()
                    && bytes[j + 1].is_ascii_digit()
                {
                    j += 1;
                } else {
                    break;
                }
            }
            let next_ok = j == bytes.len() || !bytes[j].is_ascii_digit();
            if digits == 10 && next_ok {
                out.push_str("[REDACTED_PHONE]");
                i = j;
                hit = true;
                continue;
            }
        }
        let ch = s[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    (out, hit)
}

fn is_email_local(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'%' | b'+' | b'-')
}

fn is_email_domain(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-')
}

fn mask_emails(s: &str) -> (String, bool) {
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let mut hit = false;
    while i < bytes.len() {
        if is_email_local(bytes[i]) {
            let prev_ok = i == 0 || !is_email_local(bytes[i - 1]);
            if prev_ok {
                let mut j = i;
                while j < bytes.len() && is_email_local(bytes[j]) {
                    j += 1;
                }
                if j > i && j < bytes.len() && bytes[j] == b'@' {
                    let dom_start = j + 1;
                    let mut k = dom_start;
                    while k < bytes.len() && is_email_domain(bytes[k]) {
                        k += 1;
                    }
                    let domain = &s[dom_start..k];
                    if let Some(dot) = domain.rfind('.') {
                        let tld = &domain[dot + 1..];
                        if dot >= 1 && tld.len() >= 2 && tld.bytes().all(|b| b.is_ascii_alphabetic())
                        {
                            out.push_str("[REDACTED_EMAIL]");
                            i = k;
                            hit = true;
                            continue;
                        }
                    }
                }
            }
        }
        let ch = s[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    (out, hit)
}

fn starts_with_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    if haystack.len() < needle.len() {
        return false;
    }
    haystack.as_bytes()[..needle.len()].eq_ignore_ascii_case(needle.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_otp_without_false_positive_on_date_or_price() {
        let p = PiiPolicy::default();
        let r = redact("你的驗證碼是 482910，請於 2026-12-20 前使用，金額 12500 元", &p);
        assert!(r.pii_redacted);
        assert!(r.redacted_types.contains(&"otp"));
        assert!(r.text.contains("[REDACTED_OTP]"));
        assert!(!r.text.contains("482910"));
        assert!(r.text.contains("2026-12-20"));
        assert!(r.text.contains("12500"));
    }

    #[test]
    fn masks_secrets_and_tokens() {
        let p = PiiPolicy::default();
        let r = redact("密碼: MySecret99 和 token sk-1234567890abcdef1234", &p);
        assert!(r.pii_redacted);
        assert!(r.redacted_types.contains(&"secret"));
        assert!(!r.text.contains("MySecret99"));
        assert!(!r.text.contains("sk-1234567890"));
        assert_eq!(r.text.matches("[REDACTED_SECRET]").count(), 2);
    }

    #[test]
    fn masks_valid_luhn_card_only() {
        let p = PiiPolicy::default();
        let r = redact("卡號 4111-1111-1111-1111 錯號 4111-1111-1111-1112", &p);
        assert!(r.text.contains("[REDACTED_CARD]"));
        assert!(!r.text.contains("4111-1111-1111-1111"));
        assert!(r.text.contains("4111-1111-1111-1112"));
    }

    #[test]
    fn masks_valid_taiwan_id_only() {
        let p = PiiPolicy::default();
        // A123456789 passes TW ID checksum; A123456780 does not.
        let r = redact("證號 A123456789 訂單 A123456780", &p);
        assert!(r.redacted_types.contains(&"id"));
        assert!(r.text.contains("[REDACTED_ID]"));
        assert!(!r.text.contains("A123456789"));
        assert!(r.text.contains("A123456780"));
    }

    #[test]
    fn optional_phone_and_email_toggles() {
        let def = PiiPolicy::default();
        let raw = "聯絡 0912-345-678 或 test@example.com";
        let r1 = redact(raw, &def);
        assert!(!r1.pii_redacted);
        assert_eq!(r1.text, raw);

        let strict = PiiPolicy {
            mask_phone: true,
            mask_email: true,
            ..def
        };
        let r2 = redact(raw, &strict);
        assert!(r2.pii_redacted);
        assert!(r2.text.contains("[REDACTED_PHONE]"));
        assert!(r2.text.contains("[REDACTED_EMAIL]"));
        assert!(!r2.text.contains("0912-345-678"));
        assert!(!r2.text.contains("test@example.com"));
    }

    #[test]
    fn guardrail_disabled_passes_through() {
        let off = PiiPolicy {
            enabled: false,
            ..PiiPolicy::default()
        };
        let r = redact("OTP: 123456", &off);
        assert!(!r.pii_redacted);
        assert_eq!(r.text, "OTP: 123456");
    }
}
