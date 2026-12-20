//! 4-tier chat permissions & Account Guard module.
//!
//! Pure Rust `std` only (zero external crates, zero `unsafe`, zero secrets).
//! Compiles standalone with `rustc --edition 2021 --test src/permissions.rs`.
//!
//! Security invariants:
//! - Default permission for new/unlisted chats is [`ChatPermission::Read`].
//! - Blacklisted chats ALWAYS resolve to [`ChatPermission::Hidden`].
//! - AI/MCP layers must NEVER expose a setter for [`PermissionStore`]; only the
//!   human-facing Web Dashboard (`POST /api/permission`) may call `set()` + `save()`.
//! - [`AccountGuard`] fails closed on empty fingerprint and latches mismatches
//!   until explicit human confirmation via `confirm_new_account()`.
//! - [`compute_account_fingerprint`] returns only a 16-hex FNV-1a 64-bit digest
//!   (or empty string when no account directories exist), never raw paths or `wxid_`.

use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const SCHEMA: &str = "private-sns/chat-permissions/v1";
const FILE_NAME: &str = "chat-permissions.json";
const MAX_CHAT_ID_LEN: usize = 128;
const ACCOUNT_MISMATCH_CODE: &str = "account_mismatch";

const FNV1A_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV1A_PRIME: u64 = 0x0000_0100_0000_01b3;

const EXCLUDED_ACCOUNT_DIRS: &[&str] = &[
    "cache",
    "caches",
    "temp",
    "tmp",
    "login",
    "log",
    "logs",
    "backup",
    "backups",
    "all users",
    "applet",
    "crash",
    "update",
    "updates",
];

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// 4-tier per-chat access level controlling reading, UI/MCP visibility, and sending.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ChatPermission {
    /// Excluded from reading, UI list, MCP, and sending.
    Hidden,
    /// Default for all new/unlisted chats; can read & appear in UI/MCP, CANNOT send.
    #[default]
    Read,
    /// Can read; send requires `approved_by == "user_click"` (or explicit human opt-in rule).
    Confirm,
    /// Can read and send automatically when authorized by user-level rule or click.
    Auto,
}

impl ChatPermission {
    /// Return the canonical lowercase wire representation.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Hidden => "hidden",
            Self::Read => "read",
            Self::Confirm => "confirm",
            Self::Auto => "auto",
        }
    }

    /// Parse a permission string (trimmed, ASCII case-insensitive).
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "hidden" => Some(Self::Hidden),
            "read" => Some(Self::Read),
            "confirm" => Some(Self::Confirm),
            "auto" => Some(Self::Auto),
            _ => None,
        }
    }

    /// Whether the chat may be read and listed in UI/MCP.
    pub fn can_read(&self) -> bool {
        !matches!(self, Self::Hidden)
    }

    /// Whether the chat is eligible to send messages (subject to `Confirm` approval rules).
    #[allow(dead_code)]
    pub fn can_send(&self) -> bool {
        matches!(self, Self::Confirm | Self::Auto)
    }

    fn rank(self) -> u8 {
        match self {
            Self::Hidden => 0,
            Self::Read => 1,
            Self::Confirm => 2,
            Self::Auto => 3,
        }
    }
}

impl fmt::Display for ChatPermission {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Persistent per-chat permission store backed by `<state_dir>/chat-permissions.json`.
///
/// NOTE: Only the human-facing Web Dashboard (`POST /api/permission`) may call
/// [`PermissionStore::set`] and [`PermissionStore::save`]. AI/MCP MUST NEVER have a setter.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PermissionStore {
    permissions: BTreeMap<String, ChatPermission>,
}

impl PermissionStore {
    /// Create an empty permission store (all unlisted chats default to `Read`).
    pub fn new() -> Self {
        Self::default()
    }

    /// Load permissions from `<state_dir>/chat-permissions.json`.
    /// Missing or corrupt files safely default to an empty map with a warning on stderr.
    pub fn load(state_dir: &Path) -> Self {
        let path = state_dir.join(FILE_NAME);
        let content = match fs::read_to_string(&path) {
            Ok(c) => c,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Self::default(),
            Err(e) => {
                eprintln!(
                    "permissions: failed to read '{}' ({e}); defaulting to empty store",
                    path.display()
                );
                return Self::default();
            }
        };
        let content = content.strip_prefix('\u{feff}').unwrap_or(&content);

        match Self::from_json(content) {
            Ok(store) => store,
            Err(msg) => {
                eprintln!(
                    "permissions: invalid '{}' ({msg}); defaulting to empty store",
                    path.display()
                );
                Self::default()
            }
        }
    }

    /// Atomically persist permissions to `<state_dir>/chat-permissions.json` via temp file + rename.
    ///
    /// Only the human-facing Web Dashboard (`POST /api/permission`) should call this.
    pub fn save(&self, state_dir: &Path) -> Result<(), String> {
        fs::create_dir_all(state_dir)
            .map_err(|e| format!("failed to create state dir '{}': {e}", state_dir.display()))?;

        let target = state_dir.join(FILE_NAME);
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let tmp = state_dir.join(format!(".{FILE_NAME}.tmp.{}.{nanos}.{seq}", std::process::id()));

        let json = self.to_json();
        let write_result = (|| -> Result<(), std::io::Error> {
            let mut file = File::create(&tmp)?;
            file.write_all(json.as_bytes())?;
            file.flush()?;
            file.sync_all()?;
            Ok(())
        })();

        if let Err(e) = write_result {
            let _ = fs::remove_file(&tmp);
            return Err(format!(
                "failed to write temp permissions file '{}': {e}",
                tmp.display()
            ));
        }

        if let Err(e) = fs::rename(&tmp, &target) {
            let _ = fs::remove_file(&tmp);
            return Err(format!(
                "failed to atomically replace '{}': {e}",
                target.display()
            ));
        }

        Ok(())
    }

    /// Resolve the effective permission for `(platform, chat_id)`.
    ///
    /// - If `blacklisted` is `true`, ALWAYS returns [`ChatPermission::Hidden`].
    /// - Invalid `platform` or `chat_id` fails closed to [`ChatPermission::Hidden`].
    /// - Valid unlisted chats default to [`ChatPermission::Read`].
    pub fn get(&self, platform: &str, chat_id: &str, blacklisted: bool) -> ChatPermission {
        if blacklisted {
            return ChatPermission::Hidden;
        }
        let Ok(key) = make_key(platform, chat_id) else {
            return ChatPermission::Hidden;
        };
        self.permissions
            .get(&key)
            .copied()
            .unwrap_or(ChatPermission::Read)
    }

    /// Set the permission for `(platform, chat_id)` with strict key validation.
    ///
    /// NOTE: Only the human-facing Web Dashboard (`POST /api/permission`) may call this.
    /// AI/MCP MUST NEVER expose a setter.
    pub fn set(
        &mut self,
        platform: &str,
        chat_id: &str,
        perm: ChatPermission,
    ) -> Result<(), String> {
        let key = make_key(platform, chat_id)?;
        self.permissions.insert(key, perm);
        Ok(())
    }

    /// Serialize to compact valid JSON:
    /// `{"schema":"private-sns/chat-permissions/v1","permissions":{"line:abc":"read"}}`
    pub fn to_json(&self) -> String {
        let mut out = String::from("{\"schema\":\"");
        out.push_str(&json_esc(SCHEMA));
        out.push_str("\",\"permissions\":{");

        for (i, (key, perm)) in self.permissions.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push('"');
            out.push_str(&json_esc(key));
            out.push_str("\":\"");
            out.push_str(perm.as_str());
            out.push('"');
        }

        out.push_str("}}");
        out
    }

    fn from_json(input: &str) -> Result<Self, String> {
        let mut parser = JsonParser::new(input);
        let root = parser.parse_object()?;
        parser.skip_ws();
        if !parser.is_eof() {
            return Err("trailing characters after JSON object".to_string());
        }

        let schema = match root.get("schema") {
            Some(JsonValue::Str(s)) => s.as_str(),
            Some(_) => return Err("'schema' must be a string".to_string()),
            None => return Err("missing 'schema' field".to_string()),
        };
        if schema != SCHEMA {
            return Err(format!("unsupported schema '{schema}'"));
        }

        let entries = match root.get("permissions") {
            Some(JsonValue::Obj(map)) => map,
            Some(_) => return Err("'permissions' must be an object".to_string()),
            None => return Err("missing 'permissions' field".to_string()),
        };

        let mut permissions = BTreeMap::new();
        for (key, value) in entries {
            if let Err(err) = validate_key(key) {
                eprintln!("permissions: skipping invalid key '{key}' ({err})");
                continue;
            }
            let Some(raw_perm) = (match value {
                JsonValue::Str(s) => Some(s.as_str()),
                _ => None,
            }) else {
                eprintln!("permissions: skipping non-string value for key '{key}'");
                continue;
            };
            let Some(perm) = ChatPermission::parse(raw_perm) else {
                eprintln!("permissions: skipping unknown permission '{raw_perm}' for key '{key}'");
                continue;
            };

            // If duplicate keys somehow survived, keep the more restrictive level.
            permissions
                .entry(key.clone())
                .and_modify(|existing: &mut ChatPermission| {
                    if perm.rank() < existing.rank() {
                        *existing = perm;
                    }
                })
                .or_insert(perm);
        }

        Ok(Self { permissions })
    }
}

/// Guards message sending against silent account switches on LINE / WeChat desktop.
///
/// Inspired by LineBridge's `send-guard.ts`:
/// - Empty fingerprint fails closed without latching a permanent mismatch.
/// - Any non-empty mismatch latches `mismatch_detected = true` until a human
///   explicitly calls [`AccountGuard::confirm_new_account`] from the Dashboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountGuard {
    expected_fingerprint: Option<String>,
    verified: bool,
    mismatch_detected: bool,
    last_error_code: Option<&'static str>,
}

impl AccountGuard {
    /// Create a new guard anchored to `initial_fingerprint`.
    /// An empty initial fingerprint fails closed (`verified = false`).
    pub fn new(initial_fingerprint: String) -> Self {
        if initial_fingerprint.is_empty() {
            return Self {
                expected_fingerprint: None,
                verified: false,
                mismatch_detected: false,
                last_error_code: Some(ACCOUNT_MISMATCH_CODE),
            };
        }
        Self {
            expected_fingerprint: Some(initial_fingerprint),
            verified: true,
            mismatch_detected: false,
            last_error_code: None,
        }
    }

    /// Verify `current_fingerprint` against the expected account fingerprint.
    pub fn check(&mut self, current_fingerprint: &str) -> bool {
        if current_fingerprint.is_empty() {
            self.verified = false;
            self.last_error_code = Some(ACCOUNT_MISMATCH_CODE);
            return false;
        }

        if let Some(expected) = self.expected_fingerprint.as_deref() {
            if expected == current_fingerprint {
                if self.mismatch_detected {
                    return false;
                }
                self.verified = true;
                self.last_error_code = None;
                return true;
            }
        }

        self.mismatch_detected = true;
        self.verified = false;
        self.last_error_code = Some(ACCOUNT_MISMATCH_CODE);
        false
    }

    /// Human-only Dashboard confirmation adopting a new expected account fingerprint.
    /// Clears any latched mismatch. Passing an empty fingerprint fails closed.
    pub fn confirm_new_account(&mut self, new_fingerprint: String) {
        self.mismatch_detected = false;
        if new_fingerprint.is_empty() {
            self.expected_fingerprint = None;
            self.verified = false;
            self.last_error_code = Some(ACCOUNT_MISMATCH_CODE);
        } else {
            self.expected_fingerprint = Some(new_fingerprint);
            self.verified = true;
            self.last_error_code = None;
        }
    }

    /// Whether sending is currently allowed by the account guard.
    #[allow(dead_code)]
    pub fn can_send(&self) -> bool {
        self.verified && !self.mismatch_detected
    }

    /// Read-only access to the currently expected fingerprint hash.
    #[allow(dead_code)]
    pub fn expected_fingerprint(&self) -> Option<&str> {
        self.expected_fingerprint.as_deref()
    }

    /// Whether the most recent account check succeeded with no latched mismatch.
    #[allow(dead_code)]
    pub fn is_verified(&self) -> bool {
        self.verified
    }

    /// Whether a fingerprint mismatch has been latched and awaits human confirmation.
    pub fn mismatch_detected(&self) -> bool {
        self.mismatch_detected
    }

    /// Last machine-readable guard error code, if any (e.g. `"account_mismatch"`).
    pub fn last_error_code(&self) -> Option<&'static str> {
        self.last_error_code
    }
}

/// Compute a deterministic 16-hex FNV-1a 64-bit fingerprint from sorted top-level
/// account subfolder names in the optional LINE and WeChat data directories.
///
/// Non-account directories (`cache`, `temp`, `login`, `logs`, `backup`, etc.) and
/// dot-prefixed entries are ignored. Never returns raw paths or `wxid_` strings.
/// Returns an empty string if no account subfolders are found.
pub fn compute_account_fingerprint(line_dir: Option<&str>, wechat_dir: Option<&str>) -> String {
    let mut hash = FNV1A_OFFSET_BASIS;
    let mut count: usize = 0;

    for (label, dir_opt) in [("line", line_dir), ("wechat", wechat_dir)] {
        let Some(dir_str) = dir_opt.filter(|s| !s.is_empty()) else {
            continue;
        };
        let Ok(read_dir) = fs::read_dir(dir_str) else {
            continue;
        };

        let mut names = Vec::new();
        for entry in read_dir.flatten() {
            let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
            if !is_dir {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.is_empty() || name.starts_with('.') || is_excluded_account_dir(&name) {
                continue;
            }
            names.push(name);
        }

        names.sort();
        for name in names {
            hash = fnv1a_update(hash, label.as_bytes());
            hash = fnv1a_update(hash, b":");
            hash = fnv1a_update(hash, name.as_bytes());
            hash = fnv1a_update(hash, b"\0");
            count += 1;
        }
    }

    if count == 0 {
        return String::new();
    }

    format!("{hash:016x}")
}

fn is_excluded_account_dir(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    EXCLUDED_ACCOUNT_DIRS.iter().any(|ex| *ex == lower)
}

fn fnv1a_update(mut hash: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(FNV1A_PRIME);
    }
    hash
}

fn validate_platform(platform: &str) -> Result<(), String> {
    match platform {
        "line" | "wechat" => Ok(()),
        _ => Err(format!(
            "invalid platform '{platform}' (expected 'line' or 'wechat')"
        )),
    }
}

fn validate_chat_id(chat_id: &str) -> Result<(), String> {
    if chat_id.is_empty() {
        return Err("chat_id must not be empty".to_string());
    }
    if chat_id.len() > MAX_CHAT_ID_LEN {
        return Err(format!("chat_id exceeds max length {MAX_CHAT_ID_LEN}"));
    }
    if !chat_id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err("chat_id must contain only ASCII alphanumeric, '-', or '_'".to_string());
    }
    Ok(())
}

fn make_key(platform: &str, chat_id: &str) -> Result<String, String> {
    validate_platform(platform)?;
    validate_chat_id(chat_id)?;
    Ok(format!("{platform}:{chat_id}"))
}

fn validate_key(key: &str) -> Result<(), String> {
    let Some((platform, chat_id)) = key.split_once(':') else {
        return Err("key must be in 'platform:chat_id' format".to_string());
    };
    validate_platform(platform)?;
    validate_chat_id(chat_id)?;
    Ok(())
}

/// Escape a string for safe inclusion inside JSON double quotes.
fn json_esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out
}

enum JsonValue {
    Str(String),
    Obj(Vec<(String, JsonValue)>),
    Other,
}

impl JsonValue {
    fn get_in_obj<'a>(entries: &'a [(String, JsonValue)], key: &str) -> Option<&'a JsonValue> {
        entries.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v)
    }
}

struct JsonObject(Vec<(String, JsonValue)>);

impl JsonObject {
    fn get(&self, key: &str) -> Option<&JsonValue> {
        JsonValue::get_in_obj(&self.0, key)
    }
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            bytes: input.as_bytes(),
            pos: 0,
        }
    }

    fn is_eof(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.pos += 1;
        Some(b)
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.pos += 1;
        }
    }

    fn expect_byte(&mut self, expected: u8) -> Result<(), String> {
        match self.bump() {
            Some(b) if b == expected => Ok(()),
            Some(b) => Err(format!(
                "expected '{}' at byte {}, found '{}'",
                expected as char, self.pos, b as char
            )),
            None => Err(format!(
                "unexpected EOF waiting for '{}'",
                expected as char
            )),
        }
    }

    fn parse_object(&mut self) -> Result<JsonObject, String> {
        self.skip_ws();
        self.expect_byte(b'{')?;
        self.skip_ws();

        let mut entries = Vec::new();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JsonObject(entries));
        }

        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            self.expect_byte(b':')?;
            self.skip_ws();
            let val = self.parse_value()?;
            entries.push((key, val));

            self.skip_ws();
            match self.bump() {
                Some(b',') => continue,
                Some(b'}') => return Ok(JsonObject(entries)),
                Some(b) => {
                    return Err(format!(
                        "expected ',' or '}}' at byte {}, found '{}'",
                        self.pos, b as char
                    ))
                }
                None => return Err("unexpected EOF inside JSON object".to_string()),
            }
        }
    }

    fn parse_value(&mut self) -> Result<JsonValue, String> {
        self.skip_ws();
        match self.peek() {
            Some(b'"') => Ok(JsonValue::Str(self.parse_string()?)),
            Some(b'{') => Ok(JsonValue::Obj(self.parse_object()?.0)),
            Some(b'[') => {
                self.skip_array()?;
                Ok(JsonValue::Other)
            }
            Some(b't') => {
                self.expect_literal(b"true")?;
                Ok(JsonValue::Other)
            }
            Some(b'f') => {
                self.expect_literal(b"false")?;
                Ok(JsonValue::Other)
            }
            Some(b'n') => {
                self.expect_literal(b"null")?;
                Ok(JsonValue::Other)
            }
            Some(b'-' | b'0'..=b'9') => {
                self.skip_number()?;
                Ok(JsonValue::Other)
            }
            Some(b) => Err(format!(
                "unexpected byte '{}' at position {}",
                b as char, self.pos
            )),
            None => Err("unexpected EOF while parsing JSON value".to_string()),
        }
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.expect_byte(b'"')?;
        let mut out = String::new();

        while let Some(b) = self.bump() {
            match b {
                b'"' => return Ok(out),
                b'\\' => {
                    let esc = self
                        .bump()
                        .ok_or_else(|| "unexpected EOF in string escape".to_string())?;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{08}'),
                        b'f' => out.push('\u{0C}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let code = self.parse_hex4()?;
                            let ch = char::from_u32(u32::from(code))
                                .ok_or_else(|| format!("invalid unicode scalar \\u{code:04x}"))?;
                            out.push(ch);
                        }
                        other => return Err(format!("invalid escape '\\{}'", other as char)),
                    }
                }
                b if b < 0x20 => {
                    return Err("unescaped control character in JSON string".to_string())
                }
                b if b < 0x80 => out.push(b as char),
                _ => {
                    // Rewind one byte and read full UTF-8 char.
                    self.pos -= 1;
                    let rest = std::str::from_utf8(&self.bytes[self.pos..])
                        .map_err(|_| "invalid UTF-8 in JSON string".to_string())?;
                    let ch = rest
                        .chars()
                        .next()
                        .ok_or_else(|| "unexpected EOF in UTF-8 char".to_string())?;
                    out.push(ch);
                    self.pos += ch.len_utf8();
                }
            }
        }

        Err("unterminated JSON string".to_string())
    }

    fn parse_hex4(&mut self) -> Result<u16, String> {
        let mut value: u16 = 0;
        for _ in 0..4 {
            let b = self
                .bump()
                .ok_or_else(|| "unexpected EOF in \\u escape".to_string())?;
            let digit = match b {
                b'0'..=b'9' => u16::from(b - b'0'),
                b'a'..=b'f' => u16::from(b - b'a' + 10),
                b'A'..=b'F' => u16::from(b - b'A' + 10),
                _ => return Err(format!("invalid hex digit '{}' in \\u escape", b as char)),
            };
            value = (value << 4) | digit;
        }
        Ok(value)
    }

    fn expect_literal(&mut self, lit: &[u8]) -> Result<(), String> {
        if self.bytes[self.pos..].starts_with(lit) {
            self.pos += lit.len();
            Ok(())
        } else {
            Err(format!("invalid JSON literal at byte {}", self.pos))
        }
    }

    fn skip_array(&mut self) -> Result<(), String> {
        self.expect_byte(b'[')?;
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(());
        }
        loop {
            let _ = self.parse_value()?;
            self.skip_ws();
            match self.bump() {
                Some(b',') => continue,
                Some(b']') => return Ok(()),
                Some(_) => return Err(format!("expected ',' or ']' at byte {}", self.pos)),
                None => return Err("unexpected EOF in JSON array".to_string()),
            }
        }
    }

    fn skip_number(&mut self) -> Result<(), String> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        let mut has_digits = false;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.pos += 1;
            has_digits = true;
        }
        if !has_digits {
            return Err(format!("invalid number at byte {start}"));
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            let mut frac_digits = false;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
                frac_digits = true;
            }
            if !frac_digits {
                return Err(format!("invalid fractional number at byte {start}"));
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            let mut exp_digits = false;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
                exp_digits = true;
            }
            if !exp_digits {
                return Err(format!("invalid exponent at byte {start}"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn make_temp_dir(label: &str) -> PathBuf {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "private_sns_perm_test_{label}_{}_{nanos}_{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }

    #[test]
    fn permission_enum_basics() {
        let cases = [
            (ChatPermission::Hidden, "hidden", false, false),
            (ChatPermission::Read, "read", true, false),
            (ChatPermission::Confirm, "confirm", true, true),
            (ChatPermission::Auto, "auto", true, true),
        ];

        for (perm, wire, can_read, can_send) in cases {
            assert_eq!(perm.as_str(), wire);
            assert_eq!(ChatPermission::parse(wire), Some(perm));
            assert_eq!(ChatPermission::parse(&wire.to_ascii_uppercase()), Some(perm));
            assert_eq!(ChatPermission::parse(&format!("  {wire}  ")), Some(perm));
            assert_eq!(perm.can_read(), can_read);
            assert_eq!(perm.can_send(), can_send);
        }

        assert_eq!(ChatPermission::default(), ChatPermission::Read);
        assert_eq!(ChatPermission::parse(""), None);
        assert_eq!(ChatPermission::parse("admin"), None);
        assert_eq!(ChatPermission::parse("write"), None);
    }

    #[test]
    fn store_defaults_and_blacklist_override() {
        let mut store = PermissionStore::new();
        assert_eq!(store.get("line", "chat_01", false), ChatPermission::Read);
        assert_eq!(store.get("line", "chat_01", true), ChatPermission::Hidden);

        store.set("line", "chat_01", ChatPermission::Auto).unwrap();
        assert_eq!(store.get("line", "chat_01", false), ChatPermission::Auto);
        // Blacklist MUST always override even Auto.
        assert_eq!(store.get("line", "chat_01", true), ChatPermission::Hidden);

        // Invalid platform or chat_id fails closed to Hidden.
        assert_eq!(store.get("telegram", "chat_01", false), ChatPermission::Hidden);
        assert_eq!(store.get("line", "../evil", false), ChatPermission::Hidden);
    }

    #[test]
    fn store_validation_is_strict() {
        let mut store = PermissionStore::new();
        assert!(store.set("line", "abc-123_XYZ", ChatPermission::Confirm).is_ok());
        assert!(store.set("wechat", "w_1", ChatPermission::Hidden).is_ok());

        let max_id = "a".repeat(MAX_CHAT_ID_LEN);
        assert!(store.set("line", &max_id, ChatPermission::Read).is_ok());

        let too_long = "a".repeat(MAX_CHAT_ID_LEN + 1);
        assert!(store.set("line", &too_long, ChatPermission::Read).is_err());

        assert!(store.set("LINE", "abc", ChatPermission::Read).is_err());
        assert!(store.set("slack", "abc", ChatPermission::Read).is_err());
        assert!(store.set("line", "", ChatPermission::Read).is_err());
        assert!(store.set("line", "abc:def", ChatPermission::Read).is_err());
        assert!(store.set("line", "abc/def", ChatPermission::Read).is_err());
        assert!(store.set("line", "abc def", ChatPermission::Read).is_err());
        assert!(store.set("line", "聊天室", ChatPermission::Read).is_err());
    }

    #[test]
    fn store_save_load_roundtrip_and_json_shape() {
        let dir = make_temp_dir("roundtrip");

        let mut store = PermissionStore::new();
        store.set("line", "abc", ChatPermission::Read).unwrap();
        assert_eq!(
            store.to_json(),
            r#"{"schema":"private-sns/chat-permissions/v1","permissions":{"line:abc":"read"}}"#
        );

        store.set("wechat", "room-2", ChatPermission::Confirm).unwrap();
        store.set("line", "vip_3", ChatPermission::Auto).unwrap();
        store.set("line", "muted_4", ChatPermission::Hidden).unwrap();
        store.save(&dir).unwrap();

        let loaded = PermissionStore::load(&dir);
        assert_eq!(loaded, store);
        assert_eq!(loaded.get("line", "abc", false), ChatPermission::Read);
        assert_eq!(loaded.get("wechat", "room-2", false), ChatPermission::Confirm);
        assert_eq!(loaded.get("line", "vip_3", false), ChatPermission::Auto);
        assert_eq!(loaded.get("line", "muted_4", false), ChatPermission::Hidden);

        // Overwrite existing file atomically (no leftover .tmp files).
        let mut updated = loaded.clone();
        updated.set("line", "vip_3", ChatPermission::Read).unwrap();
        updated.save(&dir).unwrap();
        assert_eq!(
            PermissionStore::load(&dir).get("line", "vip_3", false),
            ChatPermission::Read
        );
        let leftovers: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
            .collect();
        assert!(leftovers.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn store_missing_and_corrupt_files_default_cleanly() {
        let dir = make_temp_dir("corrupt");

        // Missing file -> empty store.
        let missing = PermissionStore::load(&dir);
        assert_eq!(missing, PermissionStore::new());

        let file = dir.join(FILE_NAME);
        // Invalid JSON syntax.
        fs::write(&file, "{not json").unwrap();
        assert_eq!(PermissionStore::load(&dir), PermissionStore::new());

        // Wrong schema.
        fs::write(&file, r#"{"schema":"wrong/v99","permissions":{"line:a":"auto"}}"#).unwrap();
        assert_eq!(PermissionStore::load(&dir), PermissionStore::new());

        // Trailing garbage.
        fs::write(
            &file,
            r#"{"schema":"private-sns/chat-permissions/v1","permissions":{}} trailing"#,
        )
        .unwrap();
        assert_eq!(PermissionStore::load(&dir), PermissionStore::new());

        // Invalid single entry is skipped while valid Hidden entry is preserved.
        fs::write(
            &file,
            r#"{"schema":"private-sns/chat-permissions/v1","permissions":{"bad:key":"auto","line:ok":"hidden","line:badval":"root","line:num":123}}"#,
        )
        .unwrap();
        let partial = PermissionStore::load(&dir);
        assert_eq!(partial.get("line", "ok", false), ChatPermission::Hidden);
        assert_eq!(partial.get("line", "badval", false), ChatPermission::Read);
        assert_eq!(partial.get("line", "num", false), ChatPermission::Read);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn store_duplicate_key_keeps_stricter_permission() {
        let json = r#"{"schema":"private-sns/chat-permissions/v1","permissions":{"line:dup":"hidden","line:dup":"auto"}}"#;
        let parsed = PermissionStore::from_json(json).unwrap();
        assert_eq!(parsed.get("line", "dup", false), ChatPermission::Hidden);
    }

    #[test]
    fn json_esc_escapes_special_and_control_chars() {
        assert_eq!(json_esc("a\"b\\c\n\r\t\u{0001}"), r#"a\"b\\c\n\r\t\u0001"#);
    }

    #[test]
    fn account_guard_state_machine() {
        let mut guard = AccountGuard::new("0123456789abcdef".to_string());
        assert!(guard.can_send());
        assert!(guard.is_verified());
        assert!(!guard.mismatch_detected());
        assert_eq!(guard.last_error_code(), None);
        assert_eq!(guard.expected_fingerprint(), Some("0123456789abcdef"));

        // Matching check passes.
        assert!(guard.check("0123456789abcdef"));
        assert!(guard.can_send());

        // Empty fingerprint fails closed WITHOUT latching permanent mismatch.
        assert!(!guard.check(""));
        assert!(!guard.can_send());
        assert!(!guard.is_verified());
        assert!(!guard.mismatch_detected());
        assert_eq!(guard.last_error_code(), Some("account_mismatch"));

        // Returning expected fingerprint recovers from transient empty read.
        assert!(guard.check("0123456789abcdef"));
        assert!(guard.can_send());
        assert_eq!(guard.last_error_code(), None);

        // Non-empty mismatch latches until human confirmation.
        assert!(!guard.check("fedcba9876543210"));
        assert!(!guard.can_send());
        assert!(!guard.is_verified());
        assert!(guard.mismatch_detected());
        assert_eq!(guard.last_error_code(), Some("account_mismatch"));

        // Even original fingerprint stays blocked while latched.
        assert!(!guard.check("0123456789abcdef"));
        assert!(!guard.can_send());
        assert!(guard.mismatch_detected());

        // Human confirmation clears latch and updates expected fingerprint.
        guard.confirm_new_account("fedcba9876543210".to_string());
        assert!(guard.can_send());
        assert!(guard.is_verified());
        assert!(!guard.mismatch_detected());
        assert_eq!(guard.last_error_code(), None);
        assert_eq!(guard.expected_fingerprint(), Some("fedcba9876543210"));
        assert!(guard.check("fedcba9876543210"));

        // Empty initial / confirmation fails closed.
        let mut empty_guard = AccountGuard::new(String::new());
        assert!(!empty_guard.can_send());
        assert!(!empty_guard.check("0123456789abcdef"));
        assert!(empty_guard.mismatch_detected());
        empty_guard.confirm_new_account(String::new());
        assert!(!empty_guard.can_send());
    }

    #[test]
    fn account_fingerprint_is_deterministic_filtered_and_redacted() {
        let base = make_temp_dir("fp");
        let line_dir = base.join("line");
        let wechat_dir = base.join("wechat");
        fs::create_dir_all(&line_dir).unwrap();
        fs::create_dir_all(&wechat_dir).unwrap();

        // Only excluded dirs + a file -> empty fingerprint.
        for ignored in ["cache", "Temp", "LOGIN", "logs", "backup", ".hidden"] {
            fs::create_dir_all(line_dir.join(ignored)).unwrap();
        }
        fs::write(wechat_dir.join("wxid_file_not_dir"), b"x").unwrap();
        assert_eq!(
            compute_account_fingerprint(line_dir.to_str(), wechat_dir.to_str()),
            ""
        );

        // Add real account folders; result must be 16 lowercase hex chars and hide raw names.
        fs::create_dir_all(line_dir.join("acct_alpha")).unwrap();
        fs::create_dir_all(wechat_dir.join("wxid_secret123")).unwrap();

        let fp1 = compute_account_fingerprint(line_dir.to_str(), wechat_dir.to_str());
        let fp2 = compute_account_fingerprint(line_dir.to_str(), wechat_dir.to_str());
        assert_eq!(fp1, fp2);
        assert_eq!(fp1.len(), 16);
        assert!(fp1.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
        assert!(!fp1.contains("wxid_"));
        assert!(!fp1.contains("acct_alpha"));

        // Adding another excluded dir does not change the fingerprint.
        fs::create_dir_all(wechat_dir.join("Logs")).unwrap();
        assert_eq!(
            compute_account_fingerprint(line_dir.to_str(), wechat_dir.to_str()),
            fp1
        );

        // Adding a new account dir changes the fingerprint.
        fs::create_dir_all(wechat_dir.join("wxid_second456")).unwrap();
        let fp3 = compute_account_fingerprint(line_dir.to_str(), wechat_dir.to_str());
        assert_ne!(fp3, fp1);
        assert_eq!(fp3.len(), 16);

        // Missing/None dirs produce empty string safely.
        assert_eq!(compute_account_fingerprint(None, None), "");
        assert_eq!(
            compute_account_fingerprint(Some(base.join("nonexistent").to_str().unwrap()), None),
            ""
        );

        let _ = fs::remove_dir_all(&base);
    }
}
