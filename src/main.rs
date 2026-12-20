//! Private SNS daemon v0.1 — POC 盤點版
//!
//! Morris 2026-12-20 定的方向：自己寫、Rust、參數設定、直接裝本機、
//! 不用 Docker、不用 LineBridge、不開後門（不用 SSH / Tunnel）。
//! Daemon 在 Morris PC、LINE/WeChat 登入狀態下唯讀白名單，
//! 上傳到私人 repo MorrisLu-Taipei/Private-SNS-Morris，Muse 每 5 分鐘讀，
//! 提醒 Morris 回復並記錄他回復什麼，讀訊息要帶上下文。
//!
//! v0.1 只做 POC 第一步：盤點本機資料檔（路徑/大小/修改時間），
//! 不輸出任何訊息內容。原因：Windows LINE 本機資料是加密 .edb，
//! WeChat 本機資料也加密，能不能在登入狀態下讀、怎麼讀，
//! 必須先用 Morris 指定的測試聊天室驗證，不能先承諾讀全部歷史。
//!
//! 安全邊界（寫死在程式裡，不是靠自律）：
//! - 沒有任何發送功能，沒有網路連線程式碼。
//! - 白名單為空 = 不收集任何聊天室。
//! - dry_run 預設 true：只寫 outbox，不 git push。
//! - 設定檔不放 token / 密碼；git push 用本機既有 git 登入。

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug)]
struct Config {
    repo_dir: String,
    interval_secs: u64,
    dry_run: bool,
    line_whitelist: Vec<String>,
    wechat_whitelist: Vec<String>,
    context_before: u64,
    line_data_dir: String,
    wechat_data_dir: String,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            repo_dir: String::new(),
            interval_secs: 300,
            dry_run: true,
            line_whitelist: Vec::new(),
            wechat_whitelist: Vec::new(),
            context_before: 10,
            line_data_dir: String::new(),
            wechat_data_dir: String::new(),
        }
    }
}

/// 極簡 key = value 解析（std only，不引外部 crate）。
/// 支援字串、數字、true/false、字串陣列 ["a", "b"]。
fn parse_config(text: &str) -> Config {
    let mut cfg = Config::default();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        let unquote = |s: &str| s.trim().trim_matches('"').to_string();
        let parse_list = |s: &str| -> Vec<String> {
            s.trim()
                .trim_start_matches('[')
                .trim_end_matches(']')
                .split(',')
                .map(|item| unquote(item))
                .filter(|item| !item.is_empty())
                .collect()
        };
        match key {
            "repo_dir" => cfg.repo_dir = unquote(value),
            "interval_secs" => cfg.interval_secs = value.parse().unwrap_or(300),
            "dry_run" => cfg.dry_run = value != "false",
            "line_whitelist" => cfg.line_whitelist = parse_list(value),
            "wechat_whitelist" => cfg.wechat_whitelist = parse_list(value),
            "context_before" => cfg.context_before = value.parse().unwrap_or(10),
            "line_data_dir" => cfg.line_data_dir = unquote(value),
            "wechat_data_dir" => cfg.wechat_data_dir = unquote(value),
            _ => eprintln!("未知設定項，略過: {key}"),
        }
    }
    cfg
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

#[derive(Debug)]
struct FileInfo {
    path: String,
    size: u64,
    modified_unix: u64,
}

/// 遞迴盤點資料檔，只記錄路徑/大小/時間，不讀內容。
fn inventory(dir: &Path, extensions: &[&str], out: &mut Vec<FileInfo>, depth: usize) {
    if depth > 6 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            inventory(&path, extensions, out, depth + 1);
        } else if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            if extensions.iter().any(|wanted| ext.eq_ignore_ascii_case(wanted)) {
                let meta = entry.metadata().ok();
                let modified_unix = meta
                    .as_ref()
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                out.push(FileInfo {
                    path: path.display().to_string(),
                    size: meta.map(|m| m.len()).unwrap_or(0),
                    modified_unix,
                });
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
    inventory(&line_dir, &["edb"], &mut line_files, 0);
    let mut wechat_files = Vec::new();
    inventory(&wechat_dir, &["db", "sqlite", "sqlite3"], &mut wechat_files, 0);

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let render = |files: &[FileInfo]| -> String {
        files
            .iter()
            .map(|f| {
                format!(
                    "    {{\"path\": \"{}\", \"size\": {}, \"modified_unix\": {}}}",
                    json_escape(&f.path),
                    f.size,
                    f.modified_unix
                )
            })
            .collect::<Vec<_>>()
            .join(",\n")
    };

    let report = format!(
        "{{\n  \"schema\": \"private-sns/inventory/v1\",\n  \"generated_unix\": {now},\n  \"dry_run\": {},\n  \"line\": {{\"data_dir\": \"{}\", \"whitelist_count\": {}, \"files\": [\n{}\n  ]}},\n  \"wechat\": {{\"data_dir\": \"{}\", \"whitelist_count\": {}, \"files\": [\n{}\n  ]}},\n  \"note\": \"POC inventory only: no message content was read or uploaded.\"\n}}\n",
        cfg.dry_run,
        json_escape(&line_dir.display().to_string()),
        cfg.line_whitelist.len(),
        render(&line_files),
        json_escape(&wechat_dir.display().to_string()),
        cfg.wechat_whitelist.len(),
        render(&wechat_files),
    );

    // dry_run 時寫本機 outbox；正式上傳（寫進 repo clone）等 Morris 確認格式後才開。
    let out_dir = if cfg.dry_run || cfg.repo_dir.is_empty() {
        PathBuf::from("outbox")
    } else {
        PathBuf::from(&cfg.repo_dir).join("inbox")
    };
    fs::create_dir_all(&out_dir).map_err(|e| format!("無法建立 {}: {e}", out_dir.display()))?;
    let out_path = out_dir.join(format!("inventory-{now}.json"));
    fs::write(&out_path, &report).map_err(|e| format!("無法寫入 {}: {e}", out_path.display()))?;

    println!("LINE 資料夾: {}（.edb {} 個）", line_dir.display(), line_files.len());
    println!(
        "WeChat 資料夾: {}（db {} 個）",
        wechat_dir.display(),
        wechat_files.len()
    );
    println!(
        "白名單: LINE {} 個 / WeChat {} 個；上下文前 {} 則；間隔 {} 秒；dry_run={}",
        cfg.line_whitelist.len(),
        cfg.wechat_whitelist.len(),
        cfg.context_before,
        cfg.interval_secs,
        cfg.dry_run
    );
    println!("盤點報告已寫入: {}", out_path.display());
    if cfg.line_whitelist.is_empty() && cfg.wechat_whitelist.is_empty() {
        println!("提醒: 白名單是空的，目前不會收集任何聊天室。先填一個測試聊天室做 POC。");
    }
    Ok(out_path)
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    let mut config_path = "config.toml".to_string();
    let mut once = false;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--config" if i + 1 < args.len() => {
                config_path = args[i + 1].clone();
                i += 2;
            }
            "--once" => {
                once = true;
                i += 1;
            }
            "--help" | "-h" => {
                println!("用法: private-sns-daemon [--config config.toml] [--once]");
                println!("  --once   只跑一次盤點就結束（POC 用）");
                println!("  不加     每 interval_secs 秒跑一次，Ctrl+C 停止");
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("未知參數: {other}（--help 看用法）");
                return ExitCode::FAILURE;
            }
        }
    }

    let cfg = match fs::read_to_string(&config_path) {
        Ok(text) => parse_config(&text),
        Err(_) => {
            eprintln!("找不到 {config_path}，用預設值（dry_run、白名單空）。");
            eprintln!("請複製 config.example.toml 成 config.toml 再改。");
            Config::default()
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
        std::thread::sleep(Duration::from_secs(cfg.interval_secs.max(30)));
    }
}
