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

use std::env;
use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAX_FILES: usize = 10_000;
// FileStorage: 一般 PC WeChat DB 在 Msg/，故跳過以省掃描；若 POC 實測特定版本 DB 在 FileStorage/ 再調整。
// login: 明確排除 WeChat 4.x 登入／金鑰目錄（含 key_info.db），絕不列出或讀取。
const SKIP_DIRS: [&str; 7] = ["Image", "Video", "Cache", "MsgAttach", "FileStorage", "Temp", "login"];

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

fn json_escape(s: &str) -> String {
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

/// Atomic write：PID 暫存檔 + sync_all + rename；失敗清 .tmp；無變化不重寫。
fn write_atomic(path: &Path, content: &str) -> Result<bool, String> {
    if let Ok(existing) = fs::read_to_string(path) {
        let strip = |s: &str| s.lines()
            .filter(|l| !l.trim_start().starts_with("\"generated_unix\":"))
            .collect::<Vec<_>>().join("\n");
        if strip(&existing) == strip(content) { return Ok(false); }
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

fn run_once(cfg: &Config) -> Result<PathBuf, String> {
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

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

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

    // 報告不含本機完整路徑（避免外洩 Windows 帳號名），只記相對路徑。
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

    // R4: 盤點是狀態檔不是事件，正式模式寫 inbox/status/，不混 inbox/events/。
    // DRY_RUN=false 前 inbox_dir 必須已存在（User 確認過路徑），不靜默建錯目錄。
    let out_dir = if cfg.dry_run {
        PathBuf::from("outbox")
    } else {
        PathBuf::from(&cfg.inbox_dir).join("status")
    };
    fs::create_dir_all(&out_dir).map_err(|e| format!("無法建立 {}: {e}", out_dir.display()))?;
    let out_path = out_dir.join("inventory-latest.json");
    let written = write_atomic(&out_path, &report)?;

    println!("LINE 資料檔 .edb {} 個（讀取錯誤 {}）", line_files.len(), line_errors);
    println!(
        "WeChat 資料檔 db {} 個（讀取錯誤 {}）",
        wechat_files.len(),
        wechat_errors
    );
    println!(
        "白名單 LINE {} / WeChat {}；黑名單 {}；上下文前 {} 後 {}；間隔 {} 秒；dry_run={}",
        cfg.line_whitelist.len(),
        cfg.wechat_whitelist.len(),
        cfg.blacklist.len(),
        cfg.context_before,
        cfg.context_after,
        cfg.read_interval_secs,
        cfg.dry_run
    );
    if written {
        println!("盤點報告已寫入: {}", out_path.display());
    } else {
        println!("盤點無變化，未重寫: {}", out_path.display());
    }
    if cfg.line_whitelist.is_empty() && cfg.wechat_whitelist.is_empty() {
        println!("提醒: 白名單是空的，目前不會收集任何聊天室。先填一個測試聊天室做 POC。");
    }
    Ok(out_path)
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    let mut config_path = ".env".to_string();
    let mut once = false;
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
            "--help" | "-h" => {
                println!("用法: private-sns-daemon [--config .env] [--once]");
                println!("  --once   只跑一次盤點就結束（POC 用）");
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

    // S3: DRY_RUN=false 且 INBOX_DIR 不存在是設定錯誤，啟動即 fail-closed，不進重試迴圈。
    if !cfg.dry_run && !Path::new(&cfg.inbox_dir).is_dir() {
        eprintln!("設定錯誤: INBOX_DIR 不存在或不是目錄: {}（請先建立並確認路徑）", cfg.inbox_dir);
        return ExitCode::FAILURE;
    }
    let mut backoff_secs: u64 = 30;
    loop {
        match run_once(&cfg) {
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
        std::thread::sleep(Duration::from_secs(cfg.read_interval_secs.max(30)));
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
