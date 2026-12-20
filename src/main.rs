//! Muse.AI SNS PrivateAssistant daemon v0.1 — POC 盤點版
//!
//! 方向：自己寫、Rust、.env 參數設定、直接裝 User 本機、不用 Docker、
//! 不用 LineBridge、不開後門（不用 SSH / Tunnel）、不用 GitHub 當中繼、
//! 不用雲端儲存。Daemon 在 User PC、LINE/WeChat 登入狀態下唯讀白名單，
//! 寫入本機 Muse 程式的 inbox/events/（daemon 唯寫），Muse 每 5 分鐘批次讀（可調 10 分鐘；無新訊息不呼叫 AI），
//! 狀態寫 state/（Muse 唯寫），提醒 User 回復並記錄回復，讀訊息帶上下文。
//! 不用地端 AI：分析統一使用 Muse AI（雲端），所以進 inbox 前
//! 必做敏感資訊遮罩（OTP / 密碼 / 卡號）；v0.1 還不讀內容，先不涉及。
//!
//! v0.1 只做 POC 第一步：盤點本機資料檔（相對路徑/大小/修改時間），
//! 不輸出任何訊息內容、不輸出本機帳號路徑。原因：Windows LINE 本機資料
//! 是加密 .edb，WeChat 本機資料也加密，能不能在登入狀態下讀、怎麼讀，
//! 必須先用 User 指定的測試聊天室驗證，不能先承諾讀全部歷史。
//!
//! 安全邊界（寫死在程式裡，不是靠自律）：
//! - 沒有任何發送功能，沒有網路連線程式碼，不需要任何 token。
//! - 白名單為空 = 不收集任何聊天室；黑名單永不收集。
//! - DRY_RUN 預設 true：只寫 outbox/ 本機預覽，確認後盤點寫 inbox/status/（事件才寫 inbox/events/）。
//! - 設定只有 .env 一套；找不到設定檔或設定值錯誤 = fail-closed 直接退出。
//! - 盤點只輸出相對路徑並遮罩帳號資料夾名；不跟隨 symlink / Junction。
//! - 寫檔 atomic（先 .tmp 再 rename），固定檔名不無限堆積，內容無變化不重寫。

use std::collections::HashSet;
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

mod mcp;
mod permissions;
mod pii;
mod rules;
mod sender;
mod tray;
mod uia;
mod web;

const MAX_SEEN_IDS: usize = 50_000;
const INVENTORY_INTERVAL_SECS: u64 = 3_600;
const DAEMON_VERSION: &str = env!("CARGO_PKG_VERSION");

static STARTED_UNIX: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Default)]
struct InventoryCache {
    last_scan_unix: u64,
    line_file_count: usize,
    wechat_file_count: usize,
    read_errors: usize,
    truncated: bool,
}

static INV_CACHE: Mutex<Option<InventoryCache>> = Mutex::new(None);
static ACCOUNT_GUARD: Mutex<Option<permissions::AccountGuard>> = Mutex::new(None);

pub fn account_guard_snapshot() -> (bool, bool, &'static str) {
    if let Ok(g) = ACCOUNT_GUARD.lock() {
        if let Some(ref ag) = *g {
            return (
                ag.can_send(),
                ag.mismatch_detected(),
                ag.last_error_code().unwrap_or(""),
            );
        }
    }
    (false, false, "account_mismatch")
}

pub fn confirm_account_fingerprint(line_dir: Option<&str>, wechat_dir: Option<&str>) -> bool {
    let fp = permissions::compute_account_fingerprint(line_dir, wechat_dir);
    if fp.is_empty() {
        return false;
    }
    if let Ok(mut g) = ACCOUNT_GUARD.lock() {
        if let Some(ref mut ag) = *g {
            ag.confirm_new_account(fp);
            return ag.can_send();
        }
        let ag = permissions::AccountGuard::new(fp);
        let ok = ag.can_send();
        *g = Some(ag);
        return ok;
    }
    false
}

const MAX_FILES: usize = 10_000;
// FileStorage: 一般 PC WeChat DB 在 Msg/，故跳過以省掃描；若 POC 實測特定版本 DB 在 FileStorage/ 再調整。
// login: 明確排除 WeChat 4.x 登入／金鑰目錄（含 key_info.db），絕不列出或讀取。
// Sticker/Sticon/plugin/ChatEffect/resource: LINE 大量快取／元件目錄，非聊天 DB，跳過大幅降 CPU。
const SKIP_DIRS: [&str; 12] = [
    "Image", "Video", "Cache", "MsgAttach", "FileStorage", "Temp", "login",
    "Sticker", "Sticon", "plugin", "ChatEffect", "resource",
];

#[derive(Debug)]
struct Config {
    inbox_dir: String,
    read_interval_secs: u64,
    dry_run: bool,
    line_whitelist: Vec<String>,
    wechat_whitelist: Vec<String>,
    blacklist: Vec<String>,
    context_before: u64,
    context_after: u64,
    line_data_dir: String,
    wechat_data_dir: String,
    muse_analyze_interval_secs: u64,
    retention_days: u64,
    pii_guardrail_enabled: bool,
    pii_mask_otp: bool,
    pii_mask_secrets: bool,
    pii_mask_id: bool,
    pii_mask_card: bool,
    pii_mask_phone: bool,
    pii_mask_email: bool,
    send_enabled: bool,
    send_dry_run: bool,
    send_allow_scam_warning_rule: bool,
    line_send_key: String,
    send_max_per_min: usize,
    send_chat_cooldown_sec: u64,
    mcp_enabled: bool,
    mcp_port: u16,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            inbox_dir: "inbox".to_string(),
            read_interval_secs: 60,
            dry_run: true,
            line_whitelist: Vec::new(),
            wechat_whitelist: Vec::new(),
            blacklist: Vec::new(),
            context_before: 10,
            context_after: 0,
            line_data_dir: String::new(),
            wechat_data_dir: String::new(),
            muse_analyze_interval_secs: 300,
            retention_days: 90,
            pii_guardrail_enabled: true,
            pii_mask_otp: true,
            pii_mask_secrets: true,
            pii_mask_id: true,
            pii_mask_card: true,
            pii_mask_phone: false,
            pii_mask_email: false,
            send_enabled: false,
            send_dry_run: true,
            send_allow_scam_warning_rule: false,
            line_send_key: "enter".to_string(),
            send_max_per_min: 5,
            send_chat_cooldown_sec: 3,
            mcp_enabled: false,
            mcp_port: mcp::DEFAULT_MCP_PORT,
        }
    }
}

/// 去掉引號。雙引號內單趟反跳脫 \ 與 \"；單引號為字面字串不反跳脫。
fn unquote(s: &str) -> String {
    let s = s.trim();
    if s.len() >= 2 && s.starts_with('\'') && s.ends_with('\'') {
        return s[1..s.len() - 1].to_string();
    }
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        let inner = &s[1..s.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('\\') => out.push('\\'),
                    Some('"') => out.push('"'),
                    Some(other) => { out.push('\\'); out.push(other); }
                    None => out.push('\\'),
                }
            } else { out.push(c); }
        }
        return out;
    }
    s.to_string()
}

/// 剝除引號外的行內註解（空白 + #），引號內 # 保留。支援 "abc" # comment。
fn strip_inline_comment(value: &str) -> &str {
    let bytes = value.as_bytes();
    let (mut in_dq, mut in_sq, mut esc) = (false, false, false);
    for i in 0..bytes.len() {
        let b = bytes[i];
        if esc { esc = false; continue; }
        if in_dq && b == b'\\' { esc = true; continue; }
        match b {
            b'"' if !in_sq => in_dq = !in_dq,
            b'\'' if !in_dq => in_sq = !in_sq,
            b'#' if !in_dq && !in_sq && i > 0 && bytes[i - 1].is_ascii_whitespace() => {
                return value[..i].trim_end();
            }
            _ => {}
        }
    }
    value
}

/// 引號感知逗號分割："張三, 業務",李四 不會切壞。
fn split_list(v: &str) -> Vec<String> {
    let (mut out, mut cur) = (Vec::new(), String::new());
    let (mut in_dq, mut in_sq, mut esc) = (false, false, false);
    for c in v.chars() {
        if esc { cur.push(c); esc = false; continue; }
        if in_dq && c == '\\' { cur.push(c); esc = true; continue; }
        match c {
            '"' if !in_sq => { in_dq = !in_dq; cur.push(c); }
            '\'' if !in_dq => { in_sq = !in_sq; cur.push(c); }
            ',' if !in_dq && !in_sq => { out.push(unquote(&cur)); cur.clear(); }
            _ => cur.push(c),
        }
    }
    out.push(unquote(&cur));
    out.into_iter().filter(|x| !x.is_empty()).collect()
}

/// .env 解析：KEY=VALUE，一行一項。fail-closed：未知鍵、數值錯誤、
/// DRY_RUN 不是嚴格 true/false，一律回 Err 讓程式退出，不靜默用預設值。
fn parse_config(text: &str) -> Result<Config, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text); // UTF-8 BOM
    let mut cfg = Config::default();
    for (lineno, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = line
            .split_once('=')
            .ok_or_else(|| format!("第 {} 行不是 KEY=VALUE: {line}", lineno + 1))?;
        let key = key.trim();
        // 行內註解：未加引號時，空白後的 # 視為註解起點
        let value = strip_inline_comment(value.trim());
        let parse_num = |v: &str| -> Result<u64, String> {
            v.parse::<u64>()
                .map_err(|_| format!("{key} 必須是非負整數，收到: {v}"))
        };
        let parse_list = |v: &str| -> Vec<String> { split_list(v) };
        let parse_bool = |v: &str| -> Result<bool, String> {
            match v { "true" => Ok(true), "false" => Ok(false),
                other => Err(format!("{key} 只能是 true 或 false，收到: {other}")) }
        };
        match key {
            "INBOX_DIR" => cfg.inbox_dir = unquote(value),
            "READ_INTERVAL_SEC" => cfg.read_interval_secs = parse_num(value)?,
            "DRY_RUN" => {
                cfg.dry_run = match value {
                    "true" => true,
                    "false" => false,
                    other => return Err(format!("DRY_RUN 只能是 true 或 false，收到: {other}")),
                }
            }
            "LINE_WHITELIST" => cfg.line_whitelist = parse_list(value),
            "WECHAT_WHITELIST" => cfg.wechat_whitelist = parse_list(value),
            "BLACKLIST" => cfg.blacklist = parse_list(value),
            "CONTEXT_BEFORE" => cfg.context_before = parse_num(value)?,
            "CONTEXT_AFTER" => cfg.context_after = parse_num(value)?,
            "LINE_DATA_DIR" => cfg.line_data_dir = unquote(value),
            "WECHAT_DATA_DIR" => cfg.wechat_data_dir = unquote(value),
            "MUSE_ANALYZE_INTERVAL_SEC" => cfg.muse_analyze_interval_secs = parse_num(value)?,
            "RETENTION_DAYS" => cfg.retention_days = parse_num(value)?,
            "PII_GUARDRAIL_ENABLED" => cfg.pii_guardrail_enabled = parse_bool(value)?,
            "PII_MASK_OTP" => cfg.pii_mask_otp = parse_bool(value)?,
            "PII_MASK_SECRETS" => cfg.pii_mask_secrets = parse_bool(value)?,
            "PII_MASK_ID" => cfg.pii_mask_id = parse_bool(value)?,
            "PII_MASK_CARD" => cfg.pii_mask_card = parse_bool(value)?,
            "PII_MASK_PHONE" => cfg.pii_mask_phone = parse_bool(value)?,
            "PII_MASK_EMAIL" => cfg.pii_mask_email = parse_bool(value)?,
            "SEND_ENABLED" => cfg.send_enabled = parse_bool(value)?,
            "SEND_DRY_RUN" => cfg.send_dry_run = parse_bool(value)?,
            "SEND_ALLOW_SCAM_WARNING_RULE" => cfg.send_allow_scam_warning_rule = parse_bool(value)?,
            "LINE_SEND_KEY" => {
                let k = unquote(value).to_ascii_lowercase();
                if k != "enter" && k != "ctrl_enter" {
                    return Err(format!("LINE_SEND_KEY 只能是 enter 或 ctrl_enter，收到: {k}"));
                }
                cfg.line_send_key = k;
            }
            "SEND_MAX_PER_MIN" => {
                let n = parse_num(value)? as usize;
                cfg.send_max_per_min = n.clamp(1, 5);
            }
            "SEND_CHAT_COOLDOWN_SEC" => {
                let n = parse_num(value)?;
                cfg.send_chat_cooldown_sec = n.max(3);
            }
            "MCP_ENABLED" => cfg.mcp_enabled = parse_bool(value)?,
            "MCP_PORT" => {
                let n = parse_num(value)?;
                if !(1..=65535).contains(&n) {
                    return Err(format!("MCP_PORT 必須介於 1..=65535，收到: {n}"));
                }
                cfg.mcp_port = n as u16;
            }
            other => return Err(format!("未知設定項: {other}（第 {} 行）", lineno + 1)),
        }
    }
    if cfg.muse_analyze_interval_secs == 0 {
        return Err("MUSE_ANALYZE_INTERVAL_SEC 必須大於 0（預設 300，可調 600）".to_string());
    }
    // RETENTION_DAYS: 正整數 = 自動清除天數；0 = 手動清（F6 明確定義）
    if !cfg.dry_run && cfg.inbox_dir.trim().is_empty() {
        return Err("DRY_RUN=false 時 INBOX_DIR 不可為空".to_string());
    }
    Ok(cfg)
}

pub fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn short_hash(name: &str) -> String {
    // FNV-1a 短雜湊，僅去識別化顯示用，非安全用途。
    let mut h: u64 = 0xcbf29ce484222325;
    for b in name.bytes() { h ^= b as u64; h = h.wrapping_mul(0x100000001b3); }
    format!("<acct-{:08x}>", (h & 0xffff_ffff) as u32)
}
/// 遮罩帳號資料夾名。WeChat 第一層非系統目錄一律遮罩（含自訂 ID，非只 wxid_）。
fn mask_component(platform: &str, index: usize, name: &str) -> String {
    const WECHAT_SYSTEM: [&str; 5] = ["All Users", "Applet", "WMPF", "config", "log"];
    if name.to_ascii_lowercase().starts_with("wxid_") {
        return "wxid_***".to_string();
    }
    if platform == "wechat" && index == 0
        && !WECHAT_SYSTEM.iter().any(|x| name.eq_ignore_ascii_case(x)) {
        return short_hash(name);
    }
    name.to_string()
}
#[cfg(windows)]
fn is_reparse_point(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    fs::symlink_metadata(path)
        .map(|m| m.file_attributes() & 0x0400 != 0) // FILE_ATTRIBUTE_REPARSE_POINT
        .unwrap_or(false)
}
#[cfg(not(windows))]
fn is_reparse_point(_path: &Path) -> bool { false }

#[derive(Debug)]
struct FileInfo {
    rel_path: String,
    size: u64,
    modified_unix: u64,
}

/// 遞迴盤點資料檔，只記錄相對路徑/大小/時間，不讀內容。
/// 不跟隨 symlink（file_type 判斷，Windows Junction 同為 reparse point，
/// 以 is_symlink 一併排除）；跳過媒體快取目錄；錯誤計數回報不靜默吞掉。
#[allow(clippy::too_many_arguments)]
fn inventory(
    platform: &str,
    base: &Path,
    dir: &Path,
    extensions: &[&str],
    out: &mut Vec<FileInfo>,
    errors: &mut usize,
    truncated: &mut bool,
    depth: usize,
) {
    if depth > 6 || out.len() >= MAX_FILES {
        if !*truncated {
            eprintln!("警告: {platform} 盤點截斷（{}）", if depth > 6 { "depth > 6" } else { "已達 MAX_FILES" });
        }
        *truncated = true;
        return;
    }
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) => {
            *errors += 1;
            let rel = if dir == base {
                "<data_dir>".to_string()
            } else {
                let rel_raw = dir.strip_prefix(base).map(|r| r.display().to_string())
                    .unwrap_or_else(|_| dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
                rel_raw.split(['/', '\\']).enumerate()
                    .map(|(i, c)| mask_component(platform, i, c)).collect::<Vec<_>>().join("/")
            };
            eprintln!("警告: {platform} 無法讀取 {rel}: {:?}", e.kind());
            return;
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                *errors += 1;
                eprintln!("警告: {platform} entry 讀取失敗: {:?}", e.kind());
                continue;
            }
        };
        let ft = match entry.file_type() {
            Ok(f) => f,
            Err(_) => {
                *errors += 1;
                continue;
            }
        };
        let path = entry.path();
        if ft.is_symlink() || is_reparse_point(&path) {
            continue;
        }
        if ft.is_dir() {
            let name = entry.file_name().to_string_lossy().to_string();
            if SKIP_DIRS.iter().any(|skip| name.eq_ignore_ascii_case(skip)) {
                continue;
            }
            inventory(platform, base, &path, extensions, out, errors, truncated, depth + 1);
        } else if ft.is_file() {
            if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                // 明確排除 WeChat 4.x 金鑰檔 key_info.db
                if let Some(fname) = path.file_name().and_then(|n| n.to_str()) {
                    if fname.eq_ignore_ascii_case("key_info.db") {
                        continue;
                    }
                }
                if extensions.iter().any(|wanted| ext.eq_ignore_ascii_case(wanted)) {
                    // 只有副檔名符合才呼 metadata，減少 syscall
                    let meta = entry.metadata().ok();
                    let modified_unix = meta
                        .as_ref()
                        .and_then(|m| m.modified().ok())
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    // R1: strip 失敗絕不退回絕對路徑，只留檔名並計錯誤。
                    let rel_path = match path.strip_prefix(base) {
                        Ok(rel) => rel.components().enumerate()
                            .map(|(i, c)| mask_component(platform, i, &c.as_os_str().to_string_lossy()))
                            .collect::<Vec<_>>().join("/"),
                        Err(_) => {
                            *errors += 1;
                            eprintln!("警告: {platform} 路徑無法相對化，僅記錄檔名");
                            format!("unstripped/{}", mask_component(platform, 0,
                                &path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()))
                        }
                    };
                    out.push(FileInfo {
                        rel_path,
                        size: meta.map(|m| m.len()).unwrap_or(0),
                        modified_unix,
                    });
                    if out.len() >= MAX_FILES {
                        *truncated = true;
                        eprintln!("警告: {platform} 已達 MAX_FILES={MAX_FILES}，盤點截斷");
                        return;
                    }
                }
            }
        }
    }
}

fn default_line_dir() -> PathBuf {
    if let Ok(local) = env::var("LOCALAPPDATA") {
        return PathBuf::from(local).join("LINE").join("Data");
    }
    PathBuf::from("LINE/Data")
}

/// 解析 WeChat 設定 .ini 內的根路徑文字（僅接受合法絕對路徑或 MyDocument:）。
fn parse_wechat_ini_root(raw: &str, user_profile: Option<&str>) -> Option<PathBuf> {
    let v = raw.trim().trim_start_matches('\u{feff}');
    if v.is_empty() {
        return None;
    }
    if v.eq_ignore_ascii_case("MyDocument:") {
        return user_profile.map(|p| PathBuf::from(p).join("Documents"));
    }
    let bytes = v.as_bytes();
    let is_win_abs = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/');
    if is_win_abs || v.starts_with('/') {
        return Some(PathBuf::from(v));
    }
    None
}

/// 自動偵測 WeChat 資料夾（支援 4.x xwechat_files、3.9 WeChat Files、搬移路徑與 OneDrive）。
fn default_wechat_dir() -> PathBuf {
    let appdata = env::var("APPDATA").ok();
    let profile = env::var("USERPROFILE").ok();
    let onedrive = env::var("OneDrive").ok();

    let mut candidates: Vec<PathBuf> = Vec::new();
    // 1. WeChat 4.x (xwechat) 設定檔指向的 <root>\xwechat_files
    if let Some(ad) = appdata.as_deref() {
        let cfg_dir = PathBuf::from(ad).join("Tencent").join("xwechat").join("config");
        if let Ok(entries) = fs::read_dir(&cfg_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                let is_ini = p
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("ini"))
                    == Some(true);
                if is_ini {
                    if let Ok(raw) = fs::read_to_string(&p) {
                        if let Some(root) = parse_wechat_ini_root(&raw, profile.as_deref()) {
                            candidates.push(root.join("xwechat_files"));
                        }
                    }
                }
            }
        }
        // 2. WeChat 3.9 設定檔指向的 <root>\WeChat Files
        let ini39 = PathBuf::from(ad)
            .join("Tencent")
            .join("WeChat")
            .join("All Users")
            .join("config")
            .join("3ebffe94.ini");
        if let Ok(raw) = fs::read_to_string(&ini39) {
            if let Some(root) = parse_wechat_ini_root(&raw, profile.as_deref()) {
                candidates.push(root.join("WeChat Files"));
            }
        }
    }
    // 3. 常見預設位置（Documents / OneDrive）
    if let Some(p) = profile.as_deref() {
        candidates.push(PathBuf::from(p).join("Documents").join("xwechat_files"));
        candidates.push(PathBuf::from(p).join("Documents").join("WeChat Files"));
    }
    if let Some(od) = onedrive.as_deref() {
        candidates.push(PathBuf::from(od).join("xwechat_files"));
        candidates.push(PathBuf::from(od).join("Documents").join("xwechat_files"));
        candidates.push(PathBuf::from(od).join("Documents").join("WeChat Files"));
    }
    for c in candidates {
        if c.is_dir() {
            return c;
        }
    }
    if let Some(p) = profile {
        return PathBuf::from(p).join("Documents").join("WeChat Files");
    }
    PathBuf::from("WeChat Files")
}

/// Atomic write：PID 暫存檔 + sync_all + rename；失敗清 .tmp；若 ignore_ts 為 true 則內容無變化不重寫。
fn write_atomic_inner(path: &Path, content: &str, ignore_ts: bool) -> Result<bool, String> {
    if ignore_ts {
        if let Ok(existing) = fs::read_to_string(path) {
            let strip = |s: &str| s.lines()
                .filter(|l| !l.trim_start().starts_with("\"generated_unix\":"))
                .collect::<Vec<_>>().join("\n");
            if strip(&existing) == strip(content) { return Ok(false); }
        }
    }
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let write_tmp = (|| -> std::io::Result<()> {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(content.as_bytes())?;
        f.sync_all()
    })();
    if let Err(e) = write_tmp {
        let _ = fs::remove_file(&tmp);
        return Err(format!("無法寫入暫存檔: {e}"));
    }
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("無法 rename 到 {}: {e}", path.display()));
    }
    Ok(true)
}

fn write_atomic(path: &Path, content: &str) -> Result<bool, String> {
    write_atomic_inner(path, content, true)
}

/// Convert UNIX seconds to UTC YYYY-MM-DD (Howard Hinnant civil_from_days, std only).
fn format_utc_date(unix_secs: u64) -> String {
    let z = (unix_secs / 86_400) as i64 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

fn parse_ymd_days(name: &str) -> Option<i64> {
    let stem = name.strip_suffix(".jsonl")?;
    if stem.len() != 10 {
        return None;
    }
    let y: i64 = stem[0..4].parse().ok()?;
    if &stem[4..5] != "-" || &stem[7..8] != "-" {
        return None;
    }
    let m: u32 = stem[5..7].parse().ok()?;
    let d: u32 = stem[8..10].parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let mp = if m > 2 { m - 3 } else { m + 9 } as u64;
    let doy = (153 * mp + 2) / 5 + d as u64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe as i64 - 719_468)
}

/// 清理 events_dir 中超過 retention_days 的 YYYY-MM-DD.jsonl（絕不碰 state/）。
fn cleanup_expired_events(events_dir: &Path, retention_days: u64, now_unix: u64) -> usize {
    if retention_days == 0 || !events_dir.is_dir() {
        return 0;
    }
    let today_days = (now_unix / 86_400) as i64;
    let cutoff = today_days - retention_days as i64;
    let mut removed = 0usize;
    let Ok(entries) = fs::read_dir(events_dir) else {
        return 0;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if let Some(file_days) = parse_ymd_days(&name) {
            if file_days < cutoff && fs::remove_file(entry.path()).is_ok() {
                removed += 1;
            }
        }
    }
    removed
}

fn load_seen(path: &Path) -> (Vec<String>, HashSet<String>) {
    let mut order = Vec::new();
    let mut set = HashSet::new();
    if let Ok(text) = fs::read_to_string(path) {
        for line in text.lines() {
            let k = line.trim();
            if !k.is_empty() && set.insert(k.to_string()) {
                order.push(k.to_string());
            }
        }
    }
    (order, set)
}

fn save_seen(path: &Path, order: &[String]) -> Result<(), String> {
    let start = order.len().saturating_sub(MAX_SEEN_IDS);
    let mut buf = String::new();
    for k in &order[start..] {
        buf.push_str(k);
        buf.push('\n');
    }
    let _ = write_atomic_inner(path, &buf, false)?;
    Ok(())
}

fn append_jsonl_lines(path: &Path, lines: &[String]) -> Result<(), String> {
    if lines.is_empty() {
        return Ok(());
    }
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| format!("無法開啟 {}: {e}", path.display()))?;
    for line in lines {
        f.write_all(line.as_bytes())
            .and_then(|_| f.write_all(b"\n"))
            .map_err(|e| format!("無法寫入 {}: {e}", path.display()))?;
    }
    f.sync_all()
        .map_err(|e| format!("無法 sync {}: {e}", path.display()))?;
    Ok(())
}

fn run_once(
    cfg: &Config,
    limiter: &mut sender::RateLimiter,
    send_paused: bool,
) -> Result<PathBuf, String> {
    let line_dir = if cfg.line_data_dir.is_empty() {
        default_line_dir()
    } else {
        PathBuf::from(&cfg.line_data_dir)
    };
    let wechat_dir = if cfg.wechat_data_dir.is_empty() {
        default_wechat_dir()
    } else {
        PathBuf::from(&cfg.wechat_data_dir)
    };

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let started_unix = STARTED_UNIX.load(Ordering::SeqCst);
    let date_str = format_utc_date(now);

    let status_dir = if cfg.dry_run {
        PathBuf::from("outbox")
    } else {
        PathBuf::from(&cfg.inbox_dir).join("status")
    };
    let events_dir = if cfg.dry_run {
        PathBuf::from("outbox").join("events-preview")
    } else {
        PathBuf::from(&cfg.inbox_dir).join("events")
    };
    fs::create_dir_all(&status_dir).map_err(|e| format!("無法建立 {}: {e}", status_dir.display()))?;
    let out_path = status_dir.join("inventory-latest.json");

    // 效能優化：磁碟 .edb/.db 盤點改為啟動時 + 每 1 小時跑一次，避免每 15 秒掃描上萬快取檔
    let cached_inv = INV_CACHE.lock().ok().and_then(|g| g.clone());
    let need_inv_scan = cached_inv
        .as_ref()
        .map(|c| now.saturating_sub(c.last_scan_unix) >= INVENTORY_INTERVAL_SECS)
        .unwrap_or(true);

    let (line_file_count, wechat_file_count, inv_read_errors, inv_truncated, inv_msg) = if need_inv_scan {
        let mut line_files = Vec::new();
        let mut line_errors = 0usize;
        let mut line_truncated = false;
        inventory("line", &line_dir, &line_dir, &["edb"], &mut line_files, &mut line_errors, &mut line_truncated, 0);
        let mut wechat_files = Vec::new();
        let mut wechat_errors = 0usize;
        let mut wechat_truncated = false;
        inventory("wechat", &wechat_dir, &wechat_dir, &["db", "sqlite", "sqlite3"],
            &mut wechat_files, &mut wechat_errors, &mut wechat_truncated, 0);
        line_files.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
        wechat_files.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));

        let render = |files: &[FileInfo]| -> String {
            let mut buf = String::new();
            for (i, f) in files.iter().enumerate() {
                if i > 0 {
                    buf.push_str(",\n");
                }
                let _ = write!(buf, "    {{\"path\": \"{}\", \"size\": {}, \"modified_unix\": {}}}",
                    json_escape(&f.rel_path), f.size, f.modified_unix);
            }
            buf
        };
        let report = format!(
            "{{\n  \"schema\": \"private-sns/inventory/v1\",\n  \"generated_unix\": {now},\n  \"dry_run\": {},\n  \"line\": {{\"whitelist_count\": {}, \"read_errors\": {}, \"truncated\": {}, \"files\": [\n{}\n  ]}},\n  \"wechat\": {{\"whitelist_count\": {}, \"read_errors\": {}, \"truncated\": {}, \"files\": [\n{}\n  ]}},\n  \"note\": \"POC inventory only: relative paths, no message content was read.\"\n}}\n",
            cfg.dry_run,
            cfg.line_whitelist.len(),
            line_errors,
            line_truncated,
            render(&line_files),
            cfg.wechat_whitelist.len(),
            wechat_errors,
            wechat_truncated,
            render(&wechat_files),
        );
        let written = write_atomic(&out_path, &report)?;
        let c = InventoryCache {
            last_scan_unix: now,
            line_file_count: line_files.len(),
            wechat_file_count: wechat_files.len(),
            read_errors: line_errors + wechat_errors,
            truncated: line_truncated || wechat_truncated,
        };
        if let Ok(mut g) = INV_CACHE.lock() {
            *g = Some(c.clone());
        }
        let msg = if written {
            format!("盤點報告已寫入: {}", out_path.display())
        } else {
            format!("盤點無變化，未重寫: {}", out_path.display())
        };
        (c.line_file_count, c.wechat_file_count, c.read_errors, c.truncated, msg)
    } else {
        let c = cached_inv.unwrap_or_default();
        (c.line_file_count, c.wechat_file_count, c.read_errors, c.truncated, "磁碟盤點沿用快取（每小時更新一次）".to_string())
    };

    // A2: Windows UI Automation 唯讀收集（僅白名單；先過 PII Guardrail 遮罩才落地）
    let pii_policy = pii::PiiPolicy {
        enabled: cfg.pii_guardrail_enabled,
        mask_otp: cfg.pii_mask_otp,
        mask_secrets: cfg.pii_mask_secrets,
        mask_id: cfg.pii_mask_id,
        mask_card: cfg.pii_mask_card,
        mask_phone: cfg.pii_mask_phone,
        mask_email: cfg.pii_mask_email,
    };
    let state_dir_for_send = if cfg.dry_run {
        PathBuf::from("state")
    } else {
        PathBuf::from(&cfg.inbox_dir)
            .parent()
            .map(|p| p.join("state"))
            .unwrap_or_else(|| PathBuf::from("state"))
    };
    let uia_rules = rules::load_rules(Path::new("config").join("uia-rules.json").as_path());
    let (mc_line, mc_wechat) = web::sync_monitored_chats(&state_dir_for_send, now);
    let perm_store = permissions::PermissionStore::load(&state_dir_for_send);
    let (mut eff_line_wl, mut eff_wechat_wl, eff_bl) = web::effective_chat_lists(
        &state_dir_for_send,
        &cfg.line_whitelist,
        &cfg.wechat_whitelist,
        &cfg.blacklist,
    );
    for c in mc_line {
        if !eff_line_wl.iter().any(|x| x.eq_ignore_ascii_case(&c)) {
            eff_line_wl.push(c);
        }
    }
    for c in mc_wechat {
        if !eff_wechat_wl.iter().any(|x| x.eq_ignore_ascii_case(&c)) {
            eff_wechat_wl.push(c);
        }
    }

    // Account Guard check: fail closed if runtime account folder fingerprint changes.
    let line_dir_opt = if cfg.line_data_dir.is_empty() {
        Some(default_line_dir().to_string_lossy().to_string())
    } else {
        Some(cfg.line_data_dir.clone())
    };
    let wechat_dir_opt = if cfg.wechat_data_dir.is_empty() {
        Some(default_wechat_dir().to_string_lossy().to_string())
    } else {
        Some(cfg.wechat_data_dir.clone())
    };
    let cur_fp = permissions::compute_account_fingerprint(
        line_dir_opt.as_deref(),
        wechat_dir_opt.as_deref(),
    );
    let account_ok = if let Ok(mut g) = ACCOUNT_GUARD.lock() {
        if g.is_none() {
            *g = Some(permissions::AccountGuard::new(cur_fp.clone()));
        }
        if let Some(ref mut ag) = *g {
            ag.check(&cur_fp)
        } else {
            false
        }
    } else {
        false
    };

    let (raw_events, uia_errors) = uia::collect_all_with_rules(
        &eff_line_wl,
        &eff_wechat_wl,
        &eff_bl,
        &uia_rules,
        &perm_store,
    )?;
    let seen_path = status_dir.join("seen-ids.txt");
    let (mut seen_order, mut seen_set) = load_seen(&seen_path);
    // Seed stable dedup keys from already-persisted events/*.jsonl so upgrading from
    // old sequence-based IDs never re-emits existing messages on the first scan.
    let mut seen_backfilled = false;
    if let Ok(entries) = fs::read_dir(&events_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                continue;
            }
            let Ok(content) = fs::read_to_string(&p) else {
                continue;
            };
            for line in content.lines() {
                let Some(plat) = web::extract_json_str(line, "platform") else { continue; };
                let Some(chat_name) = web::extract_json_str(line, "chat_name") else { continue; };
                let Some(sender) = web::extract_json_str(line, "sender") else { continue; };
                let sent_at = web::extract_json_str(line, "sent_at").unwrap_or_default();
                let Some(text) = web::extract_json_str(line, "text") else { continue; };
                let norm_chat = uia::normalize_chat_name(&chat_name);
                let norm_time = sent_at.trim().trim_end_matches(',').trim();
                let cid = uia::fnv1a_64_hex(&[&plat, &norm_chat]);
                let mid = uia::fnv1a_64_hex(&[&plat, &norm_chat, sender.trim(), norm_time, text.trim()]);
                let dk = format!("{plat}:{cid}:{mid}");
                if seen_set.insert(dk.clone()) {
                    seen_order.push(dk);
                    seen_backfilled = true;
                }
            }
        }
    }
    if seen_backfilled {
        let _ = save_seen(&seen_path, &seen_order);
    }
    let mut new_lines: Vec<String> = Vec::new();
    let mut new_dedup_keys: HashSet<String> = HashSet::new();
    let mut pii_redacted_count = 0usize;

    for ev in &raw_events {
        let (chat_id, message_id, dedup_key) = uia::make_event_ids(ev);
        if seen_set.contains(&dedup_key) {
            continue;
        }
        let redacted = pii::redact(&ev.text, &pii_policy);
        let sender_redacted = pii::redact(&ev.sender, &pii_policy);
        let mut rtypes = redacted.redacted_types.clone();
        for t in &sender_redacted.redacted_types {
            if !rtypes.contains(t) {
                rtypes.push(t);
            }
        }
        let is_redacted = redacted.pii_redacted || sender_redacted.pii_redacted;
        if is_redacted {
            pii_redacted_count += 1;
        }
        let rtypes_json = rtypes
            .iter()
            .map(|t| format!("\"{t}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let line = format!(
            "{{\"schema\": \"private-sns/message/v1\", \"platform\": \"{}\", \"chat_id\": \"{}\", \"chat_name\": \"{}\", \"message_id\": \"{}\", \"sender\": \"{}\", \"sent_at\": \"{}\", \"sent_unix\": {now}, \"source\": \"{}\", \"text\": \"{}\", \"mentioned\": {}, \"pii_redacted\": {is_redacted}, \"redacted_types\": [{rtypes_json}]}}",
            ev.platform,
            chat_id,
            json_escape(&ev.chat_name),
            message_id,
            json_escape(&sender_redacted.text),
            json_escape(&if ev.time_label.is_empty() { date_str.clone() } else { ev.time_label.clone() }),
            ev.source,
            json_escape(&redacted.text),
            ev.mentioned,
        );
        new_lines.push(line);
        new_dedup_keys.insert(dedup_key.clone());
        seen_set.insert(dedup_key.clone());
        seen_order.push(dedup_key);
    }

    if !new_lines.is_empty() {
        fs::create_dir_all(&events_dir)
            .map_err(|e| format!("無法建立 {}: {e}", events_dir.display()))?;
        let event_path = events_dir.join(format!("{date_str}.jsonl"));
        append_jsonl_lines(&event_path, &new_lines)?;
        save_seen(&seen_path, &seen_order)?;
    }

    let cleaned_files = cleanup_expired_events(&events_dir, cfg.retention_days, now);
    let send_cfg = sender::SendConfig {
        enabled: cfg.send_enabled,
        dry_run: cfg.send_dry_run,
        allow_scam_warning_rule: cfg.send_allow_scam_warning_rule,
        line_send_key: cfg.line_send_key.clone(),
        max_per_min: cfg.send_max_per_min,
        chat_cooldown_sec: cfg.send_chat_cooldown_sec,
    };
    let send_queue_dir = PathBuf::from("outbox").join("send-queue");
    let send_log_dir = state_dir_for_send.join("send-log");

    // 4-tier permission automation for newly collected messages:
    // - confirm: auto-queue suggestion request to bridge/tasks/ (human clicks to send)
    // - auto: auto-queue suggestion request to bridge/tasks/ with auto_send=true (Muse may auto-send)
    // Zero message text ever enters bridge/tasks/.
    if !new_lines.is_empty() {
        let bridge_tasks_dir = state_dir_for_send
            .parent()
            .map(|p| p.join("bridge").join("tasks"))
            .unwrap_or_else(|| PathBuf::from("bridge").join("tasks"));
        for ev in &raw_events {
            if ev.sender == "self" || ev.sender == "preview" {
                continue;
            }
            let (chat_id, message_id, dedup_key) = uia::make_event_ids(ev);
            if !new_dedup_keys.contains(&dedup_key) {
                continue;
            }
            let perm = perm_store.get(ev.platform, &chat_id, false);
            if perm != permissions::ChatPermission::Confirm && perm != permissions::ChatPermission::Auto {
                continue;
            }
            let task_path = bridge_tasks_dir.join(format!("suggest-{}-{chat_id}-{message_id}.json", ev.platform));
            if task_path.exists() {
                continue;
            }
            let auto_send = perm == permissions::ChatPermission::Auto;
            let task_json = format!(
                "{{\n  \"schema\": \"private-sns/suggestion-request/v1\",\n  \"type\": \"suggest_reply\",\n  \"platform\": \"{}\",\n  \"chat_id\": \"{chat_id}\",\n  \"message_id\": \"{message_id}\",\n  \"permission\": \"{}\",\n  \"auto_send\": {auto_send},\n  \"requested_unix\": {now},\n  \"reply_to\": \"state/suggestions.jsonl\"\n}}\n",
                ev.platform,
                perm.as_str(),
            );
            if fs::create_dir_all(&bridge_tasks_dir).is_ok() {
                let _ = write_atomic_inner(&task_path, &task_json, false);
            }
        }
    }

    // Scam Guard local keyword rule (5 safety locks: scam_guard.enabled, send_enabled,
    // send_allow_scam_warning_rule, chat permission == Auto, per-chat 10-min cooldown + dedup).
    let scam_cfg = web::load_scam_guard(&state_dir_for_send);
    if scam_cfg.enabled && cfg.send_enabled && cfg.send_allow_scam_warning_rule && !new_lines.is_empty() {
        let scam_state_path = state_dir_for_send.join("scam-replied.txt");
        let (mut scam_seen_order, mut scam_seen_set) = load_seen(&scam_state_path);
        let cooldown_path = state_dir_for_send.join("scam-cooldown.txt");
        let mut last_chat_ts: std::collections::HashMap<String, u64> = fs::read_to_string(&cooldown_path)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| {
                let (k, v) = l.split_once('=')?;
                Some((k.to_string(), v.trim().parse::<u64>().ok()?))
            })
            .collect();
        let mut scam_dirty = false;
        for ev in &raw_events {
            if ev.source != "window" || ev.sender == "self" || ev.sender == "preview" {
                continue;
            }
            let (chat_id, message_id, dedup_key) = uia::make_event_ids(ev);
            if !new_dedup_keys.contains(&dedup_key) {
                continue; // only check truly newly arrived messages, never old history
            }
            if ev.text.contains("[Auto Reply From Muse AI]")
                || ev.text.contains("這可能是詐騙訊息")
                || ev.text.contains("不要被騙")
                || ev.text.contains("都是假的")
                || ev.text.contains("請勿加入")
            {
                continue; // never trigger on our own auto-reply echo or admin anti-scam warnings
            }
            if !scam_cfg.matches_keyword(&ev.text) {
                continue;
            }
            if scam_seen_set.contains(&dedup_key) {
                continue;
            }
            if perm_store.get(ev.platform, &chat_id, false) != permissions::ChatPermission::Auto {
                continue;
            }
            let chat_key = format!("{}:{chat_id}", ev.platform);
            if let Some(&prev_ts) = last_chat_ts.get(&chat_key) {
                if now.saturating_sub(prev_ts) < 600 {
                    continue; // max 1 scam warning per chat per 10 minutes
                }
            }
            let cmd_id = format!("scam-{}-{message_id}", ev.platform);
            let reply_hash = sender::sha256_hex(scam_cfg.reply_text.as_bytes());
            let created_iso = mcp::format_rfc3339_utc(now);
            let expires_iso = mcp::format_rfc3339_utc(now + 300);
            let quote_snippet: String = ev.text.chars().take(60).collect();
            let req_json = format!(
                "{{\n  \"schema\": \"private-sns/send-request/v1\",\n  \"id\": \"{}\",\n  \"platform\": \"{}\",\n  \"chat_id\": \"{chat_id}\",\n  \"chat_name\": \"{}\",\n  \"quote_text\": \"{}\",\n  \"text\": \"{}\",\n  \"text_sha256\": \"{reply_hash}\",\n  \"approved_by\": \"user_rule_scam_warning\",\n  \"created_at\": \"{created_iso}\",\n  \"expires_at\": \"{expires_iso}\"\n}}\n",
                json_escape(&cmd_id),
                ev.platform,
                json_escape(&ev.chat_name),
                json_escape(&quote_snippet),
                json_escape(&scam_cfg.reply_text),
            );
            if fs::create_dir_all(&send_queue_dir).is_ok()
                && write_atomic_inner(&send_queue_dir.join(format!("{cmd_id}.json")), &req_json, false).is_ok()
            {
                scam_seen_set.insert(dedup_key.clone());
                scam_seen_order.push(dedup_key);
                last_chat_ts.insert(chat_key, now);
                scam_dirty = true;
            }
        }
        if scam_dirty {
            let _ = save_seen(&scam_state_path, &scam_seen_order);
            let cd_text = last_chat_ts
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join("\n");
            let _ = write_atomic_inner(&cooldown_path, &cd_text, false);
        }
    }

    let (send_processed, send_unknown) = sender::process_send_queue(
        &send_cfg,
        send_paused,
        &send_queue_dir,
        &send_log_dir,
        &eff_line_wl,
        &eff_wechat_wl,
        &eff_bl,
        limiter,
        &perm_store,
        account_ok,
    );
    let cleaned_send_logs =
        sender::cleanup_expired_send_logs(&send_log_dir, cfg.retention_days, now);
    let total_read_errors = inv_read_errors + uia_errors;
    let any_truncated = inv_truncated;

    // 輸出非機密設定與健康狀態摘要 config-summary.json，供 Muse SNS 專區唯讀顯示（不碰 .env）。
    let summary = format!(
        "{{\n  \"schema\": \"private-sns/config-summary/v1\",\n  \"daemon_version\": \"{DAEMON_VERSION}\",\n  \"started_unix\": {started_unix},\n  \"last_run_unix\": {now},\n  \"dry_run\": {},\n  \"read_interval_sec\": {},\n  \"muse_analyze_interval_sec\": {},\n  \"retention_days\": {},\n  \"line_whitelist_count\": {},\n  \"wechat_whitelist_count\": {},\n  \"blacklist_count\": {},\n  \"pii_guardrail_enabled\": {},\n  \"pii_mask_otp\": {},\n  \"pii_mask_secrets\": {},\n  \"pii_mask_id\": {},\n  \"pii_mask_card\": {},\n  \"pii_mask_phone\": {},\n  \"pii_mask_email\": {},\n  \"send_enabled\": {},\n  \"send_dry_run\": {},\n  \"send_allow_scam_warning_rule\": {},\n  \"send_paused\": {send_paused},\n  \"account_verified\": {account_ok},\n  \"mcp_enabled\": {},\n  \"mcp_port\": {},\n  \"send_processed_last_run\": {send_processed},\n  \"send_unknown_last_run\": {send_unknown},\n  \"line_file_count\": {line_file_count},\n  \"wechat_file_count\": {wechat_file_count},\n  \"read_errors\": {total_read_errors},\n  \"uia_errors\": {uia_errors},\n  \"truncated\": {any_truncated},\n  \"events_written_last_run\": {},\n  \"events_seen_total\": {},\n  \"pii_redacted_count\": {pii_redacted_count},\n  \"cleaned_expired_files\": {}\n}}\n",
        cfg.dry_run,
        cfg.read_interval_secs,
        cfg.muse_analyze_interval_secs,
        cfg.retention_days,
        eff_line_wl.len(),
        eff_wechat_wl.len(),
        eff_bl.len(),
        cfg.pii_guardrail_enabled,
        cfg.pii_mask_otp,
        cfg.pii_mask_secrets,
        cfg.pii_mask_id,
        cfg.pii_mask_card,
        cfg.pii_mask_phone,
        cfg.pii_mask_email,
        cfg.send_enabled,
        cfg.send_dry_run,
        cfg.send_allow_scam_warning_rule,
        cfg.mcp_enabled,
        cfg.mcp_port,
        new_lines.len(),
        seen_order.len(),
        cleaned_files + cleaned_send_logs,
    );
    let summary_path = status_dir.join("config-summary.json");
    let _ = write_atomic_inner(&summary_path, &summary, false)?;

    println!("資料檔 LINE .edb {line_file_count} 個 / WeChat db {wechat_file_count} 個（讀取錯誤 {inv_read_errors}）");
    println!(
        "A2 UIA 收集: 掃得白名單項目 {} 則、新增寫入 {} 則（PII 遮罩 {} 則、UIA 錯誤 {}、過期清理 {} 檔）",
        raw_events.len(),
        new_lines.len(),
        pii_redacted_count,
        uia_errors,
        cleaned_files
    );
    println!(
        "白名單 LINE {} / WeChat {}；黑名單 {}；上下文前 {} 後 {}；間隔 {} 秒；dry_run={}",
        eff_line_wl.len(),
        eff_wechat_wl.len(),
        eff_bl.len(),
        cfg.context_before,
        cfg.context_after,
        cfg.read_interval_secs,
        cfg.dry_run
    );
    println!("{inv_msg}");
    println!("狀態摘要已更新: {}", summary_path.display());
    if cfg.line_whitelist.is_empty() && cfg.wechat_whitelist.is_empty() {
        println!("提醒: 白名單是空的，目前不會收集任何聊天室。先填一個測試聊天室做 POC。");
    }
    Ok(out_path)
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    let mut config_path = ".env".to_string();
    let mut once = false;
    let mut use_tray = false;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--config" => {
                if i + 1 >= args.len() {
                    eprintln!("--config 需要帶設定檔路徑");
                    return ExitCode::FAILURE;
                }
                config_path = args[i + 1].clone();
                i += 2;
            }
            "--once" => {
                once = true;
                i += 1;
            }
            "--tray" => {
                use_tray = true;
                i += 1;
            }
            "--help" | "-h" => {
                println!("用法: private-sns-daemon [--config .env] [--once | --tray]");
                println!("  --once   只跑一次盤點與 A2 白名單收集就結束");
                println!("  --tray   顯示 Windows 工作列小 icon（啟動 / 停止 / 作者介紹 / 結束）");
                println!("  不加     每 READ_INTERVAL_SEC 秒跑一次，Ctrl+C 停止");
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("未知參數: {other}（--help 看用法）");
                return ExitCode::FAILURE;
            }
        }
    }

    // fail-closed：找不到設定檔或設定錯誤就退出，不靜默用預設值跑。
    let text = match fs::read_to_string(&config_path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("找不到設定檔 {config_path}（{e}）。");
            eprintln!("請複製 .env.example 成 .env 再改，然後重跑。");
            return ExitCode::FAILURE;
        }
    };
    let cfg = match parse_config(&text) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("設定錯誤: {e}");
            return ExitCode::FAILURE;
        }
    };

    // 記錄啟動時間戳（供 Muse 判斷 daemon 重啟／剛上線）
    let boot_now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    STARTED_UNIX.store(boot_now, Ordering::SeqCst);

    // S3: DRY_RUN=false 且 INBOX_DIR 不存在是設定錯誤，啟動即 fail-closed，不進重試迴圈。
    if !cfg.dry_run && !Path::new(&cfg.inbox_dir).is_dir() {
        eprintln!("設定錯誤: INBOX_DIR 不存在或不是目錄: {}（請先建立並確認路徑）", cfg.inbox_dir);
        return ExitCode::FAILURE;
    }
    if cfg.mcp_enabled {
        let ui_tmp = web::UiPaths::from_config(&cfg);
        let mcp_paths = mcp::McpPaths {
            events_dir: ui_tmp.events_dir,
            status_dir: ui_tmp.status_dir,
            state_dir: ui_tmp.state_dir,
            queue_dir: PathBuf::from("outbox").join("send-queue"),
        };
        match mcp::spawn_mcp_server(mcp_paths, cfg.mcp_port) {
            Ok(url) => println!("本機 MCP Server 已啟動: {url}"),
            Err(e) => eprintln!("警告: {e}"),
        }
    }
    if use_tray {
        let ui_paths = web::UiPaths::from_config(&cfg);
        let ui_url = match web::spawn_web_ui(ui_paths, web::DEFAULT_PORT) {
            Ok(u) => {
                println!("本機 SNS 專區 Dashboard 已啟動: {u}");
                Some(u)
            }
            Err(e) => {
                eprintln!("警告: {e}");
                None
            }
        };
        return tray::run_tray(cfg, run_once, ui_url);
    }
    let mut backoff_secs: u64 = 30;
    let mut limiter = sender::RateLimiter::default();
    loop {
        match run_once(&cfg, &mut limiter, false) {
            Ok(_) => backoff_secs = 30,
            Err(e) => {
                if once {
                    eprintln!("錯誤: {e}");
                    return ExitCode::FAILURE;
                }
                // R8: 常駐模式暫時性 I/O 錯誤退避重試，不直接掛掉。
                eprintln!("警告: 本輪失敗（{e}），{backoff_secs} 秒後重試");
                std::thread::sleep(Duration::from_secs(backoff_secs));
                backoff_secs = (backoff_secs * 2).min(300);
                continue;
            }
        }
        if once {
            return ExitCode::SUCCESS;
        }
        std::thread::sleep(Duration::from_secs(cfg.read_interval_secs.max(10)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unquote_escapes() {
        assert_eq!(unquote(r#""a\\b""#), r"a\b");
        assert_eq!(unquote(r#""a\\\"b""#), "a\\\"b");
        assert_eq!(unquote(r"'a\nb'"), r"a\nb"); // 單引號字面
    }
    #[test]
    fn inline_comment_after_quote() {
        assert_eq!(strip_inline_comment(r#""abc" # 註解"#), r#""abc""#);
        assert_eq!(strip_inline_comment("abc # 註解"), "abc");
        assert_eq!(strip_inline_comment(r#""a # b""#), r#""a # b""#);
    }
    #[test]
    fn list_with_comma() {
        assert_eq!(split_list(r#""張三, 業務",李四"#), vec!["張三, 業務", "李四"]);
    }
    #[test]
    fn parse_founder_params() {
        let c = parse_config("MUSE_ANALYZE_INTERVAL_SEC=600\nRETENTION_DAYS=90\nPII_MASK_PHONE=true\n").unwrap();
        assert_eq!(c.muse_analyze_interval_secs, 600);
        assert_eq!(c.retention_days, 90);
        assert!(c.pii_mask_phone && c.pii_mask_otp && !c.pii_mask_email);
        assert!(parse_config("PII_MASK_OTP=yes\n").is_err());
        assert!(parse_config("MUSE_ANALYZE_INTERVAL_SEC=0\n").is_err());
    }
    #[test]
    fn mask_wechat_first_level() {
        assert!(mask_component("wechat", 0, "custom_id").starts_with("<acct-"));
        assert_eq!(mask_component("wechat", 0, "All Users"), "All Users");
        assert_eq!(mask_component("wechat", 1, "Msg"), "Msg");
        assert_eq!(mask_component("line", 0, "wxid_abc"), "wxid_***");
    }
    #[test]
    fn wechat_ini_root_parsing() {
        assert_eq!(
            parse_wechat_ini_root("MyDocument:\r\n", Some(r"C:\Users\demo")),
            Some(PathBuf::from(r"C:\Users\demo\Documents"))
        );
        assert_eq!(
            parse_wechat_ini_root(r"D:\ChatData", None),
            Some(PathBuf::from(r"D:\ChatData"))
        );
        assert_eq!(parse_wechat_ini_root("not-a-path", Some(r"C:\Users\demo")), None);
        assert_eq!(parse_wechat_ini_root("", Some(r"C:\Users\demo")), None);
    }
}
