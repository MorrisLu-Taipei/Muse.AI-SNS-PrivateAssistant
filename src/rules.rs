//! Data-driven multi-language UIA parsing rules loader.
//!
//! Pure `std` implementation (no `serde_json`, no panics, no external crates).
//! Loads `config/uia-rules.json` at runtime and falls back to `UiaRules::default()`
//! if the file is missing or malformed.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

pub const DEFAULT_SCHEMA: &str = "private-sns/uia-rules/v1";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatKindRule {
    pub member_first: bool,
    pub member_style: String,
    pub trailing_title: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatKindHints {
    pub personal: ChatKindRule,
    pub group: ChatKindRule,
    pub community: ChatKindRule,
}

impl Default for ChatKindHints {
    fn default() -> Self {
        Self {
            personal: ChatKindRule {
                member_first: false,
                member_style: "none".to_string(),
                trailing_title: false,
            },
            group: ChatKindRule {
                member_first: true,
                member_style: "suffixed".to_string(),
                trailing_title: false,
            },
            community: ChatKindRule {
                member_first: true,
                member_style: "bare_or_comma".to_string(),
                trailing_title: true,
            },
        }
    }
}

#[derive(Debug, Clone)]
pub struct UiaRules {
    pub schema: String,
    pub separator: String,
    pub mention_markers: Vec<String>,
    pub read_prefixes: Vec<String>,
    pub time_prefixes: Vec<String>,
    pub time_suffixes: Vec<String>,
    pub yesterday_markers: Vec<String>,
    pub member_suffixes: Vec<String>,
    pub reply_menu_labels: Vec<String>,
    pub line_input_classes: Vec<String>,
    pub line_header_classes: Vec<String>,
    pub wechat_input_ids: Vec<String>,
    pub wechat_input_classes: Vec<String>,
    pub wechat_send_labels: Vec<String>,
    pub max_scan_elements: usize,
    pub chat_kinds: ChatKindHints,
}

impl Default for UiaRules {
    fn default() -> Self {
        Self {
            schema: DEFAULT_SCHEMA.to_string(),
            separator: ", ".to_string(),
            mention_markers: vec_of(&[
                "您已被標註。",
                "您已被標註",
                "You were mentioned",
                "メンションされました",
                "멘션됨",
            ]),
            read_prefixes: vec_of(&["已讀", "Read", "既読", "읽음"]),
            time_prefixes: vec_of(&["上午 ", "下午 ", "午前 ", "午後 ", "오전 ", "오후 "]),
            time_suffixes: vec_of(&[" AM", " PM"]),
            yesterday_markers: vec_of(&["昨天", "Yesterday", "昨日", "어제"]),
            member_suffixes: vec_of(&["人", " people", "名", "명"]),
            reply_menu_labels: vec_of(&["回覆", "引用", "Reply", "Quote", "リプライ", "답장"]),
            line_input_classes: vec_of(&["AutoSuggestTextArea"]),
            line_header_classes: vec_of(&["LcButton"]),
            wechat_input_ids: vec_of(&["chat_input_field"]),
            wechat_input_classes: vec_of(&["mmui::ChatInputField"]),
            wechat_send_labels: vec_of(&["傳送", "发送", "Send"]),
            max_scan_elements: 10_000,
            chat_kinds: ChatKindHints::default(),
        }
    }
}

fn vec_of(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

/// Load UIA parsing rules from a JSON file, falling back to `UiaRules::default()`
/// on missing file, I/O failure, or parse error. Never panics.
pub fn load_rules(path: &Path) -> UiaRules {
    let raw = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(err) => {
            eprintln!(
                "[rules] failed to read '{}': {err}; using built-in defaults",
                path.display()
            );
            return UiaRules::default();
        }
    };

    let mut parser = JsonParser::new(&raw);
    let root = match parser.parse_document() {
        Ok(JsonValue::Object(map)) => map,
        Ok(_) => {
            eprintln!(
                "[rules] root value in '{}' is not a JSON object; using built-in defaults",
                path.display()
            );
            return UiaRules::default();
        }
        Err(err) => {
            eprintln!(
                "[rules] failed to parse '{}': {err}; using built-in defaults",
                path.display()
            );
            return UiaRules::default();
        }
    };

    let mut rules = UiaRules::default();
    if let Some(s) = get_string(&root, "schema", path) {
        if !s.is_empty() {
            rules.schema = s;
        }
    }
    if let Some(s) = get_string(&root, "separator", path) {
        if !s.is_empty() {
            rules.separator = s;
        }
    }
    if let Some(v) = get_string_array(&root, "mention_markers", path) {
        rules.mention_markers = v;
    }
    if let Some(v) = get_string_array(&root, "read_prefixes", path) {
        rules.read_prefixes = v;
    }
    if let Some(v) = get_string_array(&root, "time_prefixes", path) {
        rules.time_prefixes = v;
    }
    if let Some(v) = get_string_array(&root, "time_suffixes", path) {
        rules.time_suffixes = v;
    }
    if let Some(v) = get_string_array(&root, "yesterday_markers", path) {
        rules.yesterday_markers = v;
    }
    if let Some(v) = get_string_array(&root, "member_suffixes", path) {
        rules.member_suffixes = v;
    }
    if let Some(v) = get_string_array(&root, "reply_menu_labels", path) {
        rules.reply_menu_labels = v;
    }
    if let Some(v) = get_string_array(&root, "line_input_classes", path) {
        rules.line_input_classes = v;
    }
    if let Some(v) = get_string_array(&root, "line_header_classes", path) {
        rules.line_header_classes = v;
    }
    if let Some(v) = get_string_array(&root, "wechat_input_ids", path) {
        rules.wechat_input_ids = v;
    }
    if let Some(v) = get_string_array(&root, "wechat_input_classes", path) {
        rules.wechat_input_classes = v;
    }
    if let Some(v) = get_string_array(&root, "wechat_send_labels", path) {
        rules.wechat_send_labels = v;
    }
    if let Some(n) = get_usize(&root, "max_scan_elements", path) {
        if n > 0 {
            rules.max_scan_elements = n;
        } else {
            eprintln!(
                "[rules] 'max_scan_elements' in '{}' must be > 0; keeping default {}",
                path.display(),
                rules.max_scan_elements
            );
        }
    }
    if let Some(JsonValue::Object(kinds)) = root.get("chat_kinds") {
        apply_chat_kind(&mut rules.chat_kinds.personal, kinds.get("personal"));
        apply_chat_kind(&mut rules.chat_kinds.group, kinds.get("group"));
        apply_chat_kind(&mut rules.chat_kinds.community, kinds.get("community"));
    }

    rules
}

fn apply_chat_kind(target: &mut ChatKindRule, val: Option<&JsonValue>) {
    let Some(JsonValue::Object(map)) = val else {
        return;
    };
    if let Some(JsonValue::Bool(b)) = map.get("member_first") {
        target.member_first = *b;
    }
    if let Some(JsonValue::String(s)) = map.get("member_style") {
        target.member_style = s.clone();
    }
    if let Some(JsonValue::Bool(b)) = map.get("trailing_title") {
        target.trailing_title = *b;
    }
}

fn get_string(map: &HashMap<String, JsonValue>, key: &str, path: &Path) -> Option<String> {
    match map.get(key) {
        Some(JsonValue::String(s)) => Some(s.clone()),
        Some(_) => {
            eprintln!(
                "[rules] field '{key}' in '{}' is not a string; keeping default",
                path.display()
            );
            None
        }
        None => None,
    }
}

fn get_string_array(
    map: &HashMap<String, JsonValue>,
    key: &str,
    path: &Path,
) -> Option<Vec<String>> {
    match map.get(key) {
        Some(JsonValue::Array(items)) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                match item {
                    JsonValue::String(s) => out.push(s.clone()),
                    _ => {
                        eprintln!(
                            "[rules] field '{key}' in '{}' contains non-string element; keeping default",
                            path.display()
                        );
                        return None;
                    }
                }
            }
            Some(out)
        }
        Some(_) => {
            eprintln!(
                "[rules] field '{key}' in '{}' is not an array; keeping default",
                path.display()
            );
            None
        }
        None => None,
    }
}

fn get_usize(map: &HashMap<String, JsonValue>, key: &str, path: &Path) -> Option<usize> {
    match map.get(key) {
        Some(JsonValue::Number(n)) if *n >= 0 => usize::try_from(*n).ok(),
        Some(_) => {
            eprintln!(
                "[rules] field '{key}' in '{}' is not a non-negative integer; keeping default",
                path.display()
            );
            None
        }
        None => None,
    }
}

impl UiaRules {
    pub fn is_mention_marker(&self, s: &str) -> bool {
        let t = s.trim();
        if t.is_empty() {
            return false;
        }
        let t_stripped = t.trim_end_matches(['.', '。']);
        self.mention_markers.iter().any(|m| {
            let m = m.trim();
            if m.is_empty() {
                return false;
            }
            let m_stripped = m.trim_end_matches(['.', '。']);
            t.eq_ignore_ascii_case(m) || t_stripped.eq_ignore_ascii_case(m_stripped)
        })
    }

    #[allow(dead_code)]
    pub fn is_read_label(&self, s: &str) -> bool {
        let t = s.trim();
        if t.is_empty() {
            return false;
        }
        self.read_prefixes.iter().any(|prefix| {
            if prefix.is_empty() {
                return false;
            }
            let Some(rest) = strip_prefix_ascii_ci(t, prefix) else {
                return false;
            };
            let rest = rest.trim();
            rest.is_empty() || is_formatted_or_plain_digits(rest)
        })
    }

    pub fn is_time_label(&self, s: &str) -> bool {
        let t = s.trim();
        if t.is_empty() {
            return false;
        }
        for prefix in &self.time_prefixes {
            if !prefix.is_empty() {
                if let Some(rest) = strip_prefix_ascii_ci(t, prefix) {
                    if is_hh_mm(rest.trim()) {
                        return true;
                    }
                }
            }
        }
        for suffix in &self.time_suffixes {
            if !suffix.is_empty() {
                if let Some(rest) = strip_suffix_ascii_ci(t, suffix) {
                    if is_hh_mm(rest.trim()) {
                        return true;
                    }
                }
            }
        }
        is_hh_mm(t)
    }

    pub fn is_date_token(&self, s: &str) -> bool {
        let t = s.trim();
        if t.is_empty() {
            return false;
        }
        if self
            .yesterday_markers
            .iter()
            .any(|m| !m.is_empty() && t.eq_ignore_ascii_case(m.trim()))
        {
            return true;
        }
        if self.is_time_label(t) {
            return true;
        }
        if is_cjk_date(t) || is_korean_date(t) || is_english_date(t) || is_numeric_full_date(t) {
            return true;
        }
        false
    }

    pub fn is_member_count(&self, s: &str) -> bool {
        let t = s.trim();
        if t.is_empty() {
            return false;
        }
        if self.has_member_suffix(t) {
            return true;
        }
        is_comma_grouped_number(t)
    }

    pub fn is_unread_count(&self, s: &str) -> bool {
        let t = s.trim();
        !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit())
    }

    #[allow(dead_code)]
    pub fn is_reply_menu_label(&self, s: &str) -> bool {
        let t = s.trim();
        !t.is_empty()
            && self
                .reply_menu_labels
                .iter()
                .any(|l| !l.is_empty() && t.eq_ignore_ascii_case(l.trim()))
    }

    #[allow(dead_code)]
    pub fn is_wechat_send_label(&self, s: &str) -> bool {
        let t = s.trim();
        !t.is_empty()
            && self
                .wechat_send_labels
                .iter()
                .any(|l| !l.is_empty() && t.eq_ignore_ascii_case(l.trim()))
    }

    /// Classify a split LINE preview into `"community"`, `"group"`, or `"personal"`.
    #[allow(dead_code)]
    pub fn classify_chat_kind(&self, parts: &[&str]) -> &'static str {
        let trimmed: Vec<&str> = parts
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .collect();
        if trimmed.is_empty() {
            return "personal";
        }

        let norm_first = normalize_title(trimmed[0], &self.member_suffixes);
        let mut end = trimmed.len();
        while end > 0 && self.is_mention_marker(trimmed[end - 1]) {
            end -= 1;
        }
        let has_trailing_title = end >= 3
            && !norm_first.is_empty()
            && normalize_title(trimmed[end - 1], &self.member_suffixes)
                .eq_ignore_ascii_case(&norm_first);

        if trimmed.len() >= 2 && self.is_member_count(trimmed[1]) {
            if is_comma_grouped_number(trimmed[1]) || has_trailing_title {
                return "community";
            }
            return "group";
        }

        if self.is_member_count(trimmed[0]) {
            if is_comma_grouped_number(trimmed[0]) {
                return "community";
            }
            return "group";
        }

        if has_trailing_title {
            return "community";
        }

        "personal"
    }

    /// Clean a LINE sidebar preview string into `(clean_text, time_label, was_mentioned)`.
    pub fn clean_line_preview(&self, chat_name: &str, raw: &str) -> (String, String, bool) {
        let sep = if self.separator.is_empty() {
            ", "
        } else {
            self.separator.as_str()
        };
        let norm_chat = normalize_title(chat_name, &self.member_suffixes);
        let mut parts: Vec<&str> = raw
            .split(sep)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if parts.is_empty() {
            return (raw.trim().to_string(), String::new(), false);
        }

        // Drop leading chat title if duplicated (or truncated with "...").
        if let Some(&first) = parts.first() {
            if is_same_or_prefix_title(first, &norm_chat, &self.member_suffixes) {
                parts.remove(0);
            }
        }

        // Drop trailing mention markers and duplicated chat title.
        let mut was_mentioned = false;
        while let Some(&last) = parts.last() {
            if self.is_mention_marker(last) {
                was_mentioned = true;
                parts.pop();
            } else if !norm_chat.is_empty()
                && normalize_title(last, &self.member_suffixes).eq_ignore_ascii_case(&norm_chat)
            {
                parts.pop();
            } else {
                break;
            }
        }

        // Extract trailing date / time token (including English dates split across separator,
        // e.g. "December 8" + "2026" -> "December 8, 2026").
        let mut time_label = String::new();
        if parts.len() >= 2 {
            let tail = parts[parts.len() - 1];
            let prev = parts[parts.len() - 2];
            if is_four_digit_year(tail) {
                let combined = format!("{prev}{sep}{tail}");
                if self.is_date_token(&combined) {
                    time_label = combined;
                    parts.pop();
                    parts.pop();
                }
            }
        }
        if time_label.is_empty() {
            if let Some(&last) = parts.last() {
                if self.is_date_token(last) {
                    time_label = last.to_string();
                    parts.pop();
                }
            }
        }

        // Drop leading member count and unread count while keeping at least one body segment.
        while parts.len() > 1 {
            let first = parts[0];
            if self.is_member_count(first) || self.is_unread_count(first) {
                parts.remove(0);
            } else {
                break;
            }
        }

        let clean = parts.join(sep).trim().to_string();
        if clean.is_empty() {
            (raw.trim().to_string(), time_label, was_mentioned)
        } else {
            (clean, time_label, was_mentioned)
        }
    }

    fn has_member_suffix(&self, s: &str) -> bool {
        self.member_suffixes.iter().any(|suffix| {
            if suffix.is_empty() {
                return false;
            }
            let Some(num) = strip_suffix_ascii_ci(s, suffix) else {
                return false;
            };
            is_formatted_or_plain_digits(num.trim())
        })
    }
}

fn is_same_or_prefix_title(candidate: &str, norm_chat: &str, member_suffixes: &[String]) -> bool {
    if norm_chat.is_empty() {
        return false;
    }
    let norm_cand = normalize_title(candidate, member_suffixes);
    if norm_cand.eq_ignore_ascii_case(norm_chat) {
        return true;
    }
    if norm_chat.chars().count() >= 6 && norm_cand.starts_with(norm_chat) {
        return true;
    }
    if let Some(prefix) = norm_cand.strip_suffix("...") {
        if prefix.chars().count() >= 4 && norm_chat.starts_with(prefix) {
            return true;
        }
    }
    false
}

fn normalize_title(raw: &str, member_suffixes: &[String]) -> String {
    let mut s = raw.trim();
    if let Some(comma) = s.rfind(',') {
        let tail = s[comma + 1..].trim();
        let is_suffixed_count = member_suffixes.iter().any(|suffix| {
            !suffix.is_empty()
                && strip_suffix_ascii_ci(tail, suffix)
                    .map(|num| is_formatted_or_plain_digits(num.trim()))
                    .unwrap_or(false)
        });
        if is_suffixed_count {
            s = s[..comma].trim();
        }
    }
    if let Some(open) = s.rfind('(') {
        if s.ends_with(')') {
            let inside = &s[open + 1..s.len() - 1];
            if is_formatted_or_plain_digits(inside.trim()) {
                return s[..open].trim().to_string();
            }
        }
    }
    s.to_string()
}

fn strip_prefix_ascii_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let plen = prefix.len();
    if s.len() < plen || !s.is_char_boundary(plen) {
        return None;
    }
    if s[..plen].eq_ignore_ascii_case(prefix) {
        Some(&s[plen..])
    } else {
        None
    }
}

fn strip_suffix_ascii_ci<'a>(s: &'a str, suffix: &str) -> Option<&'a str> {
    let slen = suffix.len();
    if s.len() < slen {
        return None;
    }
    let split = s.len() - slen;
    if !s.is_char_boundary(split) {
        return None;
    }
    if s[split..].eq_ignore_ascii_case(suffix) {
        Some(&s[..split])
    } else {
        None
    }
}

fn is_formatted_or_plain_digits(s: &str) -> bool {
    !s.is_empty() && (s.bytes().all(|b| b.is_ascii_digit()) || is_comma_grouped_number(s))
}

fn is_comma_grouped_number(s: &str) -> bool {
    if !s.contains(',') {
        return false;
    }
    let mut parts = s.split(',');
    let Some(first) = parts.next() else {
        return false;
    };
    if first.is_empty() || first.len() > 3 || !first.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    parts.all(|g| g.len() == 3 && g.bytes().all(|b| b.is_ascii_digit()))
}

fn is_four_digit_year(s: &str) -> bool {
    let t = s.trim();
    t.len() == 4 && t.bytes().all(|b| b.is_ascii_digit())
}

fn is_hh_mm(s: &str) -> bool {
    let mut it = s.split(':');
    let (Some(h), Some(m), None) = (it.next(), it.next(), it.next()) else {
        return false;
    };
    if h.is_empty()
        || h.len() > 2
        || m.len() != 2
        || !h.bytes().all(|b| b.is_ascii_digit())
        || !m.bytes().all(|b| b.is_ascii_digit())
    {
        return false;
    }
    let (Ok(hour), Ok(min)) = (h.parse::<u8>(), m.parse::<u8>()) else {
        return false;
    };
    hour <= 23 && min <= 59
}

fn is_valid_month_day(month: u32, day: u32) -> bool {
    (1..=12).contains(&month) && (1..=31).contains(&day)
}

fn is_cjk_date(s: &str) -> bool {
    let Some(rest) = s.strip_suffix('日') else {
        return false;
    };
    let (year_opt, md) = match rest.split_once('年') {
        Some((y, r)) => (Some(y.trim()), r.trim()),
        None => (None, rest.trim()),
    };
    if let Some(y) = year_opt {
        if !is_four_digit_year(y) {
            return false;
        }
    }
    let Some((m, d)) = md.split_once('月') else {
        return false;
    };
    let (m, d) = (m.trim(), d.trim());
    if m.is_empty()
        || m.len() > 2
        || d.is_empty()
        || d.len() > 2
        || !m.bytes().all(|b| b.is_ascii_digit())
        || !d.bytes().all(|b| b.is_ascii_digit())
    {
        return false;
    }
    matches!((m.parse::<u32>(), d.parse::<u32>()), (Ok(mv), Ok(dv)) if is_valid_month_day(mv, dv))
}

fn is_korean_date(s: &str) -> bool {
    let Some(rest) = s.strip_suffix('일') else {
        return false;
    };
    let (year_opt, md) = match rest.split_once('년') {
        Some((y, r)) => (Some(y.trim()), r.trim()),
        None => (None, rest.trim()),
    };
    if let Some(y) = year_opt {
        if !is_four_digit_year(y) {
            return false;
        }
    }
    let Some((m, d)) = md.split_once('월') else {
        return false;
    };
    let (m, d) = (m.trim(), d.trim());
    if m.is_empty()
        || m.len() > 2
        || d.is_empty()
        || d.len() > 2
        || !m.bytes().all(|b| b.is_ascii_digit())
        || !d.bytes().all(|b| b.is_ascii_digit())
    {
        return false;
    }
    matches!((m.parse::<u32>(), d.parse::<u32>()), (Ok(mv), Ok(dv)) if is_valid_month_day(mv, dv))
}

fn is_english_month(word: &str) -> bool {
    matches!(
        word.to_ascii_lowercase().as_str(),
        "january"
            | "jan"
            | "february"
            | "feb"
            | "march"
            | "mar"
            | "april"
            | "apr"
            | "may"
            | "june"
            | "jun"
            | "july"
            | "jul"
            | "august"
            | "aug"
            | "september"
            | "sep"
            | "sept"
            | "october"
            | "oct"
            | "november"
            | "nov"
            | "december"
            | "dec"
    )
}

fn is_day_number(s: &str) -> bool {
    let t = s.trim_end_matches(',');
    if t.is_empty() || t.len() > 2 || !t.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    matches!(t.parse::<u32>(), Ok(d) if (1..=31).contains(&d))
}

fn is_english_date(s: &str) -> bool {
    let tokens: Vec<&str> = s.split_whitespace().collect();
    match tokens.as_slice() {
        [first, second] => {
            (is_english_month(first) && is_day_number(second))
                || (is_day_number(first) && is_english_month(second))
        }
        [first, second, third] => {
            if !is_four_digit_year(third) {
                return false;
            }
            (is_english_month(first) && is_day_number(second))
                || (is_day_number(first) && is_english_month(second.trim_end_matches(',')))
        }
        _ => false,
    }
}

fn is_numeric_full_date(s: &str) -> bool {
    let sep = if s.contains('/') {
        '/'
    } else if s.contains('-') {
        '-'
    } else if s.contains('.') {
        '.'
    } else {
        return false;
    };
    let mut parts = s.split(sep);
    let (Some(y), Some(m), Some(d), None) = (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    if !is_four_digit_year(y)
        || m.is_empty()
        || m.len() > 2
        || d.is_empty()
        || d.len() > 2
        || !m.bytes().all(|b| b.is_ascii_digit())
        || !d.bytes().all(|b| b.is_ascii_digit())
    {
        return false;
    }
    matches!((m.parse::<u32>(), d.parse::<u32>()), (Ok(mv), Ok(dv)) if is_valid_month_day(mv, dv))
}

// ---------------------------------------------------------------------------
// Minimal pure-std JSON parser (supports objects, arrays, strings, integers,
// booleans, null, and standard JSON escapes including UTF-16 surrogate pairs).
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum JsonValue {
    Null,
    Bool(bool),
    Number(i64),
    String(String),
    Array(Vec<JsonValue>),
    Object(HashMap<String, JsonValue>),
}

struct JsonParser<'a> {
    src: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            src: input.as_bytes(),
            pos: 0,
        }
    }

    fn parse_document(&mut self) -> Result<JsonValue, String> {
        // Skip optional UTF-8 BOM
        if self.src.starts_with(&[0xEF, 0xBB, 0xBF]) {
            self.pos = 3;
        }
        self.skip_ws();
        let val = self.parse_value()?;
        self.skip_ws();
        if self.pos != self.src.len() {
            return Err(format!("unexpected trailing byte at offset {}", self.pos));
        }
        Ok(val)
    }

    fn skip_ws(&mut self) {
        while let Some(&b) = self.src.get(self.pos) {
            if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.src.get(self.pos).copied()
    }

    fn parse_value(&mut self) -> Result<JsonValue, String> {
        self.skip_ws();
        match self.peek() {
            Some(b'{') => self.parse_object(),
            Some(b'[') => self.parse_array(),
            Some(b'"') => self.parse_string().map(JsonValue::String),
            Some(b't') => self.expect_literal(b"true", JsonValue::Bool(true)),
            Some(b'f') => self.expect_literal(b"false", JsonValue::Bool(false)),
            Some(b'n') => self.expect_literal(b"null", JsonValue::Null),
            Some(b'-') | Some(b'0'..=b'9') => self.parse_int().map(JsonValue::Number),
            Some(_) => Err(format!("unexpected character at offset {}", self.pos)),
            None => Err("unexpected end of JSON input".to_string()),
        }
    }

    fn expect_literal(&mut self, lit: &[u8], value: JsonValue) -> Result<JsonValue, String> {
        if self.src.get(self.pos..self.pos + lit.len()) == Some(lit) {
            self.pos += lit.len();
            Ok(value)
        } else {
            Err(format!("invalid literal at offset {}", self.pos))
        }
    }

    fn parse_object(&mut self) -> Result<JsonValue, String> {
        self.pos += 1; // '{'
        self.skip_ws();
        let mut map = HashMap::new();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JsonValue::Object(map));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err(format!("expected object key string at offset {}", self.pos));
            }
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(format!("expected ':' at offset {}", self.pos));
            }
            self.pos += 1;
            let val = self.parse_value()?;
            map.insert(key, val);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(JsonValue::Object(map));
                }
                _ => return Err(format!("expected ',' or '}}' at offset {}", self.pos)),
            }
        }
    }

    fn parse_array(&mut self) -> Result<JsonValue, String> {
        self.pos += 1; // '['
        self.skip_ws();
        let mut items = Vec::new();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(JsonValue::Array(items));
        }
        loop {
            let val = self.parse_value()?;
            items.push(val);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(JsonValue::Array(items));
                }
                _ => return Err(format!("expected ',' or ']' at offset {}", self.pos)),
            }
        }
    }

    fn parse_int(&mut self) -> Result<i64, String> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        let digit_start = self.pos;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.pos += 1;
        }
        if self.pos == digit_start {
            return Err(format!("invalid number at offset {start}"));
        }
        let slice = std::str::from_utf8(&self.src[start..self.pos])
            .map_err(|_| format!("invalid UTF-8 in number at offset {start}"))?;
        slice
            .parse::<i64>()
            .map_err(|e| format!("invalid integer '{slice}' at offset {start}: {e}"))
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.pos += 1; // opening '"'
        let mut buf: Vec<u8> = Vec::new();
        while let Some(&b) = self.src.get(self.pos) {
            self.pos += 1;
            match b {
                b'"' => {
                    return String::from_utf8(buf)
                        .map_err(|_| "invalid UTF-8 in JSON string".to_string());
                }
                b'\\' => {
                    let Some(&esc) = self.src.get(self.pos) else {
                        return Err("unterminated escape sequence".to_string());
                    };
                    self.pos += 1;
                    match esc {
                        b'"' => buf.push(b'"'),
                        b'\\' => buf.push(b'\\'),
                        b'/' => buf.push(b'/'),
                        b'b' => buf.push(0x08),
                        b'f' => buf.push(0x0C),
                        b'n' => buf.push(b'\n'),
                        b'r' => buf.push(b'\r'),
                        b't' => buf.push(b'\t'),
                        b'u' => {
                            let code = self.parse_hex4()?;
                            let ch = if (0xD800..=0xDBFF).contains(&code) {
                                if self.src.get(self.pos..self.pos + 2) != Some(b"\\u") {
                                    return Err("missing low surrogate in JSON string".to_string());
                                }
                                self.pos += 2;
                                let low = self.parse_hex4()?;
                                if !(0xDC00..=0xDFFF).contains(&low) {
                                    return Err("invalid low surrogate in JSON string".to_string());
                                }
                                let combined = 0x10000
                                    + (((code as u32 - 0xD800) << 10) | (low as u32 - 0xDC00));
                                char::from_u32(combined)
                                    .ok_or_else(|| "invalid unicode scalar value".to_string())?
                            } else {
                                char::from_u32(code as u32)
                                    .ok_or_else(|| "invalid unicode escape".to_string())?
                            };
                            let mut tmp = [0u8; 4];
                            buf.extend_from_slice(ch.encode_utf8(&mut tmp).as_bytes());
                        }
                        _ => return Err(format!("invalid escape '\\{}'", esc as char)),
                    }
                }
                b if b < 0x20 => {
                    return Err("unescaped control character in JSON string".to_string());
                }
                _ => buf.push(b),
            }
        }
        Err("unterminated JSON string".to_string())
    }

    fn parse_hex4(&mut self) -> Result<u16, String> {
        let Some(slice) = self.src.get(self.pos..self.pos + 4) else {
            return Err("incomplete \\u escape".to_string());
        };
        let s = std::str::from_utf8(slice).map_err(|_| "invalid \\u escape".to_string())?;
        self.pos += 4;
        u16::from_str_radix(s, 16).map_err(|_| format!("invalid hex escape '\\u{s}'"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn repo_rules_path() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("config").join("uia-rules.json")
    }

    #[test]
    fn loads_actual_config_file() {
        let rules = load_rules(&repo_rules_path());
        assert_eq!(rules.schema, "private-sns/uia-rules/v1");
        assert_eq!(rules.separator, ", ");
        assert_eq!(rules.max_scan_elements, 10_000);
        assert!(rules.mention_markers.iter().any(|m| m == "您已被標註。"));
        assert!(rules.mention_markers.iter().any(|m| m == "You were mentioned"));
        assert!(rules.read_prefixes.iter().any(|p| p == "已讀"));
        assert!(rules.read_prefixes.iter().any(|p| p == "既読"));
        assert!(rules.time_prefixes.iter().any(|p| p == "오후 "));
        assert!(rules.time_suffixes.iter().any(|s| s == " PM"));
        assert!(rules.member_suffixes.iter().any(|s| s == " people"));
        assert!(rules.member_suffixes.iter().any(|s| s == "명"));
        assert!(rules.line_input_classes.iter().any(|c| c == "AutoSuggestTextArea"));
        assert!(rules.line_header_classes.iter().any(|c| c == "LcButton"));
        assert!(rules.wechat_input_ids.iter().any(|id| id == "chat_input_field"));
        assert!(rules.wechat_input_classes.iter().any(|c| c == "mmui::ChatInputField"));
        assert!(rules.is_wechat_send_label("傳送"));
        assert!(rules.is_wechat_send_label("发送"));
        assert!(rules.is_wechat_send_label("Send"));
        assert!(!rules.chat_kinds.personal.member_first);
        assert!(rules.chat_kinds.group.member_first);
        assert!(rules.chat_kinds.community.trailing_title);
    }

    #[test]
    fn falls_back_to_default_when_missing() {
        let missing = Path::new("nonexistent-dir/missing-uia-rules.json");
        let rules = load_rules(missing);
        let def = UiaRules::default();
        assert_eq!(rules.schema, def.schema);
        assert_eq!(rules.separator, def.separator);
        assert_eq!(rules.mention_markers, def.mention_markers);
        assert_eq!(rules.reply_menu_labels, def.reply_menu_labels);
        assert_eq!(rules.max_scan_elements, def.max_scan_elements);
    }

    #[test]
    fn cleans_zh_tw_community_preview_ignoring_unread_delta() {
        let rules = UiaRules::default();
        let raw1 = "DemoGroup, 1,689, 17, 測試訊息內容, 2026年12月20日, DemoGroup";
        let raw2 = "DemoGroup, 1,689, 18, 測試訊息內容, 2026年12月20日, DemoGroup";
        let (t1, d1, m1) = rules.clean_line_preview("DemoGroup", raw1);
        let (t2, d2, m2) = rules.clean_line_preview("DemoGroup", raw2);
        assert_eq!(t1, "測試訊息內容");
        assert_eq!(d1, "2026年12月20日");
        assert!(!m1);
        assert_eq!((t1, d1, m1), (t2, d2, m2));
    }

    #[test]
    fn cleans_zh_tw_group_preview_with_member_count_and_mention() {
        let rules = UiaRules::default();
        let raw = "RoomA, 5人, 1, @User 明天開會, 2026年12月20日, 您已被標註。";
        let (text, time, mentioned) = rules.clean_line_preview("RoomA", raw);
        assert_eq!(text, "@User 明天開會");
        assert_eq!(time, "2026年12月20日");
        assert!(mentioned);
    }

    #[test]
    fn cleans_english_preview_with_split_date_and_mention() {
        let rules = UiaRules::default();
        let raw = "Team Chat, 12 people, 4, Please check the notes, December 8, 2026, You were mentioned";
        let (text, time, mentioned) = rules.clean_line_preview("Team Chat", raw);
        assert_eq!(text, "Please check the notes");
        assert_eq!(time, "December 8, 2026");
        assert!(mentioned);

        let raw_am = "Alice, 2, See you soon, 9:15 AM";
        let (text2, time2, mentioned2) = rules.clean_line_preview("Alice", raw_am);
        assert_eq!(text2, "See you soon");
        assert_eq!(time2, "9:15 AM");
        assert!(!mentioned2);
    }

    #[test]
    fn cleans_ja_and_ko_previews() {
        let rules = UiaRules::default();
        let raw_ja = "ProjectJA, 8名, 3, 確認しました, 午後 3:10, メンションされました";
        let (t_ja, d_ja, m_ja) = rules.clean_line_preview("ProjectJA", raw_ja);
        assert_eq!(t_ja, "確認しました");
        assert_eq!(d_ja, "午後 3:10");
        assert!(m_ja);

        let raw_ko = "ProjectKO, 3명, 2, 내일 회의 확인, 오후 4:25, 멘션됨";
        let (t_ko, d_ko, m_ko) = rules.clean_line_preview("ProjectKO", raw_ko);
        assert_eq!(t_ko, "내일 회의 확인");
        assert_eq!(d_ko, "오후 4:25");
        assert!(m_ko);

        assert!(rules.is_date_token("2026년 12월 20일"));
        assert!(rules.is_date_token("昨日"));
        assert!(rules.is_date_token("어제"));
        assert!(rules.is_date_token("Yesterday"));
        assert!(rules.is_date_token("17:45"));
        assert!(!rules.is_date_token("25:99"));
    }

    #[test]
    fn classifies_chat_kinds() {
        let rules = UiaRules::default();
        assert_eq!(
            rules.classify_chat_kind(&["DemoGroup", "1,689", "17", "訊息", "2026年12月20日", "DemoGroup"]),
            "community"
        );
        assert_eq!(
            rules.classify_chat_kind(&["OpenRoom", "250", "3", "hi", "2026年12月20日", "OpenRoom"]),
            "community"
        );
        assert_eq!(
            rules.classify_chat_kind(&["RoomA", "5人", "1", "@User hi", "2026年12月20日", "您已被標註。"]),
            "group"
        );
        assert_eq!(
            rules.classify_chat_kind(&["Team Chat", "12 people", "hi", "December 8, 2026"]),
            "group"
        );
        assert_eq!(
            rules.classify_chat_kind(&["Dev", "8名", "了解", "午後 3:10"]),
            "group"
        );
        assert_eq!(
            rules.classify_chat_kind(&["Team", "3명", "네", "오후 3:10"]),
            "group"
        );
        assert_eq!(
            rules.classify_chat_kind(&["Alice", "1", "hi", "下午 5:18"]),
            "personal"
        );
        assert_eq!(
            rules.classify_chat_kind(&["Bob", "ok", "Yesterday"]),
            "personal"
        );
    }

    #[test]
    fn checks_read_member_unread_and_reply_labels() {
        let rules = UiaRules::default();
        assert!(rules.is_read_label("已讀"));
        assert!(rules.is_read_label("已讀 4"));
        assert!(rules.is_read_label("Read 12"));
        assert!(rules.is_read_label("既読 3"));
        assert!(rules.is_read_label("읽음 5"));
        assert!(!rules.is_read_label("Ready"));

        assert!(rules.is_member_count("1,689"));
        assert!(rules.is_member_count("5人"));
        assert!(rules.is_member_count("12 people"));
        assert!(rules.is_member_count("8名"));
        assert!(rules.is_member_count("3명"));
        assert!(!rules.is_member_count("17"));

        assert!(rules.is_unread_count("17"));
        assert!(rules.is_unread_count("0"));
        assert!(!rules.is_unread_count("5人"));
        assert!(!rules.is_unread_count("1,689"));

        assert!(rules.is_reply_menu_label("回覆"));
        assert!(rules.is_reply_menu_label("引用"));
        assert!(rules.is_reply_menu_label("Reply"));
        assert!(rules.is_reply_menu_label("Quote"));
        assert!(rules.is_reply_menu_label("リプライ"));
        assert!(rules.is_reply_menu_label("답장"));
        assert!(!rules.is_reply_menu_label("Delete"));
    }
}
