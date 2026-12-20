//! Muse.AI SNS PrivateAssistant daemon v0.1 — POC 盤點版
//!
//! 方向：自己寫、Rust、.env 參數設定、直接裝 User 本機、不用 Docker、
//! 不用 LineBridge、不開後門（不用 SSH / Tunnel）、不用 GitHub 當中繼、
//! 不用雲端儲存。Daemon 在 User PC、LINE/WeChat 登入狀態下唯讀白名單，
//! 寫入本機 Muse 程式的 inbox/events/（daemon 唯寫），Muse 收到馬上讀，
//! 狀態寫 state/（Muse 唯寫），提醒 User 回復並記錄回復，讀訊息帶上下文。
//! 不用地端 AI：分析時白名單訊息會送往雲端 AI API，所以進 inbox 前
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
//! - DRY_RUN 預設 true：只寫 outbox/ 本機預覽，確認後才寫 inbox/events/。
//! - 設定只有 .env 一套；找不到設定檔或設定值錯誤 = fail-closed 直接退出。
//! - 盤點只輸出相對路徑並遮罩帳號資料夾名；不跟隨 symlink / Junction。
//! - 寫檔 atomic（先 .tmp 再 rename），固定檔名不無限堆積，內容無變化不重寫。

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAX_FILES: usize = 10_000;
const SKIP_DIRS: [&str; 6] = ["Image", "Video", "Cache", "MsgAttach", "FileStorage", "Temp"];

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
        }
    }
}

/// 去掉引號並反跳脫 \\ 與 \"（支援雙引號與單引號）。
fn unquote(s: &str) -> String {
    let s = s.trim();
    let inner = if (s.starts_with('"') && s.ends_with('"') && s.len() >= 2)
        || (s.starts_with('\'') && s.ends_with('\'') && s.len() >= 2)
    {
        &s[1..s.len() - 1]
    } else {
        s
    };
    inner.replace("\\\\", "\\").replace("\\\"", "\"")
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
        let mut value = value.trim();
        if !value.starts_with('"') && !value.starts_with('\'') {
            if let Some(idx) = value.find(" #") {
                value = value[..idx].trim();
            }
        }
        let parse_num = |v: &str| -> Result<u64, String> {
            v.parse::<u64>()
                .map_err(|_| format!("{key} 必須是非負整數，收到: {v}"))
        };
        let parse_list = |v: &str| -> Vec<String> {
            v.split(',')
                .map(|item| unquote(item))
                .filter(|item| !item.is_empty())
                .collect()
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
            other => return Err(format!("未知設定項: {other}（第 {} 行）", lineno + 1)),
        }
    }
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

/// 遮罩帳號資料夾名（wxid_* 等），避免盤點報告外洩帳號識別。
fn mask_component(name: &str) -> String {
    if name.to_ascii_lowercase().starts_with("wxid_") {
        "wxid_***".to_string()
    } else {
        name.to_string()
    }
}

#[derive(Debug)]
struct FileInfo {
    rel_path: String,
    size: u64,
    modified_unix: u64,
}

/// 遞迴盤點資料檔，只記錄相對路徑/大小/時間，不讀內容。
/// 不跟隨 symlink（file_type 判斷，Windows Junction 同為 reparse point，
/// 以 is_symlink 一併排除）；跳過媒體快取目錄；錯誤計數回報不靜默吞掉。
fn inventory(
    base: &Path,
    dir: &Path,
    extensions: &[&str],
    out: &mut Vec<FileInfo>,
    errors: &mut usize,
    depth: usize,
) {
    if depth > 6 || out.len() >= MAX_FILES {
        return;
    }
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => {
            *errors += 1;
            return;
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(e) => e,
            Err(_) => {
                *errors += 1;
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
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        if ft.is_dir() {
            let name = entry.file_name().to_string_lossy().to_string();
            if SKIP_DIRS.iter().any(|skip| name.eq_ignore_ascii_case(skip)) {
                continue;
            }
            inventory(base, &path, extensions, out, errors, depth + 1);
        } else if ft.is_file() {
            if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                if extensions.iter().any(|wanted| ext.eq_ignore_ascii_case(wanted)) {
                    // 只有副檔名符合才呼 metadata，減少 syscall
                    let meta = entry.metadata().ok();
                    let modified_unix = meta
                        .as_ref()
                        .and_then(|m| m.modified().ok())
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    let rel = path.strip_prefix(base).unwrap_or(&path);
                    let rel_path = rel
                        .components()
                        .map(|c| mask_component(&c.as_os_str().to_string_lossy()))
                        .collect::<Vec<_>>()
                        .join("/");
                    out.push(FileInfo {
                        rel_path,
                        size: meta.map(|m| m.len()).unwrap_or(0),
                        modified_unix,
                    });
                    if out.len() >= MAX_FILES {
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

fn default_wechat_dir() -> PathBuf {
    if let Ok(profile) = env::var("USERPROFILE") {
        return PathBuf::from(profile).join("Documents").join("WeChat Files");
    }
    PathBuf::from("WeChat Files")
}

/// Atomic write：先寫 .tmp 再 rename；內容無變化不重寫。
fn write_atomic(path: &Path, content: &str) -> Result<bool, String> {
    if let Ok(existing) = fs::read_to_string(path) {
        // generated_unix 每輪不同，比對時忽略該行
        let strip = |s: &str| {
            s.lines()
                .filter(|l| !l.contains("generated_unix"))
                .collect::<Vec<_>>()
                .join("\n")
        };
        if strip(&existing) == strip(content) {
            return Ok(false);
        }
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, content).map_err(|e| format!("無法寫入 {}: {e}", tmp.display()))?;
    fs::rename(&tmp, path).map_err(|e| format!("無法 rename 到 {}: {e}", path.display()))?;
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
    inventory(&line_dir, &line_dir, &["edb"], &mut line_files, &mut line_errors, 0);
    let mut wechat_files = Vec::new();
    let mut wechat_errors = 0usize;
    inventory(
        &wechat_dir,
        &wechat_dir,
        &["db", "sqlite", "sqlite3"],
        &mut wechat_files,
        &mut wechat_errors,
        0,
    );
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
            buf.push_str(&format!(
                "    {{\"path\": \"{}\", \"size\": {}, \"modified_unix\": {}}}",
                json_escape(&f.rel_path),
                f.size,
                f.modified_unix
            ));
        }
        buf
    };

    // 報告不含本機完整路徑（避免外洩 Windows 帳號名），只記相對路徑。
    let report = format!(
        "{{\n  \"schema\": \"private-sns/inventory/v1\",\n  \"generated_unix\": {now},\n  \"dry_run\": {},\n  \"line\": {{\"whitelist_count\": {}, \"read_errors\": {}, \"files\": [\n{}\n  ]}},\n  \"wechat\": {{\"whitelist_count\": {}, \"read_errors\": {}, \"files\": [\n{}\n  ]}},\n  \"note\": \"POC inventory only: relative paths, no message content was read.\"\n}}\n",
        cfg.dry_run,
        cfg.line_whitelist.len(),
        line_errors,
        render(&line_files),
        cfg.wechat_whitelist.len(),
        wechat_errors,
        render(&wechat_files),
    );

    // DRY_RUN 只寫 outbox/ 預覽；正式寫 inbox/events/（daemon 唯寫區）。
    let out_dir = if cfg.dry_run {
        PathBuf::from("outbox")
    } else {
        PathBuf::from(&cfg.inbox_dir).join("events")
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

    loop {
        match run_once(&cfg) {
            Ok(_) => {}
            Err(e) => {
                eprintln!("錯誤: {e}");
                return ExitCode::FAILURE;
            }
        }
        if once {
            return ExitCode::SUCCESS;
        }
        std::thread::sleep(Duration::from_secs(cfg.read_interval_secs.max(30)));
    }
}
