//! Local SNS 專區 Web UI (`http://127.0.0.1:8899`) — pure std TcpListener, zero extra crates.
//! Implements `docs/sns-web-ui-plan.md`:
//! - Strictly binds to 127.0.0.1 (loopback only, no external access).
//! - Validates Host & Origin headers on mutating requests (anti-CSRF / anti-DNS-rebinding).
//! - Reads inbox/events/*.jsonl and inbox/status/*.json (read-only, never modifies events/).
//! - Writes state/state.jsonl (pending / done / dismissed + replied_at + note).
//! - Frontend strictly uses textContent / DOM APIs (ZERO innerHTML — anti-XSS).
//! - Retains official TigerAI logo & author link (https://morrislu-ai.tigerai.workers.dev/).

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const LOGO_PNG: &[u8] = include_bytes!("../assets/tigerai-logo.png");
pub const DEFAULT_PORT: u16 = 8899;

#[derive(Clone)]
pub struct UiPaths {
    pub events_dir: PathBuf,
    pub status_dir: PathBuf,
    pub state_dir: PathBuf,
    pub bridge_tasks_dir: PathBuf,
    pub line_data_dir: Option<String>,
    pub wechat_data_dir: Option<String>,
    pub env_line_wl: Vec<String>,
    pub env_wechat_wl: Vec<String>,
    pub env_bl: Vec<String>,
}

impl UiPaths {
    pub fn from_config(cfg: &crate::Config) -> Self {
        let line_data_dir = if cfg.line_data_dir.is_empty() {
            Some(crate::default_line_dir().to_string_lossy().to_string())
        } else {
            Some(cfg.line_data_dir.clone())
        };
        let wechat_data_dir = if cfg.wechat_data_dir.is_empty() {
            Some(crate::default_wechat_dir().to_string_lossy().to_string())
        } else {
            Some(cfg.wechat_data_dir.clone())
        };
        let env_line_wl = cfg.line_whitelist.clone();
        let env_wechat_wl = cfg.wechat_whitelist.clone();
        let env_bl = cfg.blacklist.clone();
        if cfg.dry_run {
            Self {
                events_dir: PathBuf::from("outbox").join("events-preview"),
                status_dir: PathBuf::from("outbox"),
                state_dir: PathBuf::from("state"),
                bridge_tasks_dir: PathBuf::from("bridge").join("tasks"),
                line_data_dir,
                wechat_data_dir,
                env_line_wl,
                env_wechat_wl,
                env_bl,
            }
        } else {
            let inbox = PathBuf::from(&cfg.inbox_dir);
            let root = inbox.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
            Self {
                events_dir: inbox.join("events"),
                status_dir: inbox.join("status"),
                state_dir: root.join("state"),
                bridge_tasks_dir: root.join("bridge").join("tasks"),
                line_data_dir,
                wechat_data_dir,
                env_line_wl,
                env_wechat_wl,
                env_bl,
            }
        }
    }
}

pub fn spawn_web_ui(paths: UiPaths, port: u16) -> Result<String, String> {
    let addr = format!("127.0.0.1:{port}");
    let listener = TcpListener::bind(&addr)
        .map_err(|e| format!("無法綁定本機 Web UI {addr}: {e}"))?;
    let url = format!("http://{addr}/");
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let p = paths.clone();
            std::thread::spawn(move || {
                let _ = handle_conn(stream, &p, port);
            });
        }
    });
    Ok(url)
}

fn handle_conn(mut stream: TcpStream, paths: &UiPaths, port: u16) -> std::io::Result<()> {
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(5)));
    let mut reader = BufReader::new(stream.try_clone()?);

    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }
    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() < 2 {
        return send_resp(&mut stream, "400 Bad Request", "text/plain; charset=utf-8", b"bad request");
    }
    let method = parts[0];
    let target = parts[1].split('?').next().unwrap_or("/");

    let mut headers: HashMap<String, String> = HashMap::new();
    let mut content_len: usize = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            let kl = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            if kl == "content-length" {
                content_len = val.parse().unwrap_or(0).min(64 * 1024);
            }
            headers.insert(kl, val);
        }
    }

    // Strict loopback Host check (anti-DNS-rebinding)
    let ok_host = headers.get("host").map(|h| {
        let hl = h.to_ascii_lowercase();
        hl == format!("127.0.0.1:{port}") || hl == format!("localhost:{port}")
    }) == Some(true);
    if !ok_host {
        return send_resp(&mut stream, "403 Forbidden", "text/plain; charset=utf-8", b"forbidden host");
    }

    // Origin & Content-Type check for POST (anti-CSRF)
    if method == "POST" {
        if let Some(origin) = headers.get("origin") {
            let ol = origin.to_ascii_lowercase();
            if ol != format!("http://127.0.0.1:{port}") && ol != format!("http://localhost:{port}") {
                return send_resp(
                    &mut stream,
                    "403 Forbidden",
                    "text/plain; charset=utf-8",
                    b"forbidden origin",
                );
            }
        }
        let ct_ok = headers
            .get("content-type")
            .map(|v| v.to_ascii_lowercase().starts_with("application/json"))
            == Some(true);
        if !ct_ok {
            return send_resp(
                &mut stream,
                "415 Unsupported Media Type",
                "text/plain; charset=utf-8",
                b"expected application/json",
            );
        }
    }

    let mut body = vec![0u8; content_len];
    if content_len > 0 {
        reader.read_exact(&mut body)?;
    }

    match (method, target) {
        ("GET", "/") | ("GET", "/index.html") => {
            send_resp(&mut stream, "200 OK", "text/html; charset=utf-8", INDEX_HTML.as_bytes())
        }
        ("GET", "/assets/tigerai-logo.png") => {
            send_resp(&mut stream, "200 OK", "image/png", LOGO_PNG)
        }
        ("GET", "/api/status") => {
            let cfg_json = fs::read_to_string(paths.status_dir.join("config-summary.json"))
                .unwrap_or_else(|_| "{}".to_string());
            let inv_json = fs::read_to_string(paths.status_dir.join("inventory-latest.json"))
                .unwrap_or_else(|_| "{}".to_string());
            let resp = format!("{{\"config\":{cfg_json},\"inventory\":{inv_json}}}");
            send_resp(&mut stream, "200 OK", "application/json; charset=utf-8", resp.as_bytes())
        }
        ("GET", "/api/events") => {
            let events_json = collect_events_json(&paths.events_dir);
            let states_json = collect_states_json(&paths.state_dir);
            let sugg_json = collect_map_jsonl(&paths.state_dir.join("suggestions.jsonl"));
            let req_keys_json = collect_requested_suggestion_keys(&paths.bridge_tasks_dir);
            let perms_json = crate::permissions::PermissionStore::load(&paths.state_dir).to_json();
            let (can_send, mismatch, err_code) = crate::account_guard_snapshot();
            let send_logs_json = collect_send_logs_json(&paths.state_dir.join("send-log"));
            let my_names_json = read_my_names_json(&paths.state_dir);
            let chat_cfg_json = read_chat_config_json(
                &paths.state_dir,
                &paths.env_line_wl,
                &paths.env_wechat_wl,
                &paths.env_bl,
            );
            let scam_json = load_scam_guard(&paths.state_dir).to_json();
            let resp = format!(
                "{{\"events\":[{events_json}],\"states\":{states_json},\"suggestions\":{sugg_json},\"requested\":{req_keys_json},\"permissions\":{perms_json},\"account\":{{\"can_send\":{can_send},\"mismatch\":{mismatch},\"error_code\":\"{}\"}},\"send_logs\":[{send_logs_json}],\"my_names\":{my_names_json},\"chat_config\":{chat_cfg_json},\"scam_guard\":{scam_json}}}",
                crate::json_escape(err_code)
            );
            send_resp(&mut stream, "200 OK", "application/json; charset=utf-8", resp.as_bytes())
        }
        ("POST", "/api/scam-guard") => {
            let body_str = String::from_utf8_lossy(&body);
            match update_scam_guard(&paths.state_dir, &body_str) {
                Ok(saved_json) => {
                    let resp = format!("{{\"ok\":true,\"scam_guard\":{saved_json}}}");
                    send_resp(&mut stream, "200 OK", "application/json; charset=utf-8", resp.as_bytes())
                }
                Err(e) => {
                    let msg = format!("{{\"ok\":false,\"error\":\"{}\"}}", crate::json_escape(&e));
                    send_resp(&mut stream, "400 Bad Request", "application/json; charset=utf-8", msg.as_bytes())
                }
            }
        }
        ("POST", "/api/chats") => {
            let body_str = String::from_utf8_lossy(&body);
            match update_chat_config(&paths.state_dir, &body_str) {
                Ok(()) => send_resp(&mut stream, "200 OK", "application/json; charset=utf-8", b"{\"ok\":true}"),
                Err(e) => {
                    let msg = format!("{{\"ok\":false,\"error\":\"{}\"}}", crate::json_escape(&e));
                    send_resp(&mut stream, "400 Bad Request", "application/json; charset=utf-8", msg.as_bytes())
                }
            }
        }
        ("POST", "/api/my-names") => {
            let body_str = String::from_utf8_lossy(&body);
            match save_my_names(&paths.state_dir, &body_str) {
                Ok(saved_json) => {
                    let resp = format!("{{\"ok\":true,\"my_names\":{saved_json}}}");
                    send_resp(&mut stream, "200 OK", "application/json; charset=utf-8", resp.as_bytes())
                }
                Err(e) => {
                    let msg = format!("{{\"ok\":false,\"error\":\"{}\"}}", crate::json_escape(&e));
                    send_resp(&mut stream, "400 Bad Request", "application/json; charset=utf-8", msg.as_bytes())
                }
            }
        }
        ("POST", "/api/permission") => {
            let body_str = String::from_utf8_lossy(&body);
            match update_chat_permission(&paths.state_dir, &body_str) {
                Ok(()) => send_resp(&mut stream, "200 OK", "application/json; charset=utf-8", b"{\"ok\":true}"),
                Err(e) => {
                    let msg = format!("{{\"ok\":false,\"error\":\"{}\"}}", crate::json_escape(&e));
                    send_resp(&mut stream, "400 Bad Request", "application/json; charset=utf-8", msg.as_bytes())
                }
            }
        }
        ("POST", "/api/account/confirm") => {
            let ok = crate::confirm_account_fingerprint(
                paths.line_data_dir.as_deref(),
                paths.wechat_data_dir.as_deref(),
            );
            let resp = format!("{{\"ok\":{ok}}}");
            send_resp(&mut stream, "200 OK", "application/json; charset=utf-8", resp.as_bytes())
        }
        ("POST", "/api/request-suggestion") => {
            let body_str = String::from_utf8_lossy(&body);
            match write_suggestion_request(&paths.bridge_tasks_dir, &body_str) {
                Ok(()) => send_resp(&mut stream, "200 OK", "application/json; charset=utf-8", b"{\"ok\":true}"),
                Err(e) => {
                    let msg = format!("{{\"ok\":false,\"error\":\"{}\"}}", crate::json_escape(&e));
                    send_resp(&mut stream, "400 Bad Request", "application/json; charset=utf-8", msg.as_bytes())
                }
            }
        }
        ("POST", "/api/state") => {
            let body_str = String::from_utf8_lossy(&body);
            match record_state_update(&paths.state_dir, &body_str) {
                Ok(()) => send_resp(&mut stream, "200 OK", "application/json; charset=utf-8", b"{\"ok\":true}"),
                Err(e) => {
                    let msg = format!("{{\"ok\":false,\"error\":\"{}\"}}", crate::json_escape(&e));
                    send_resp(&mut stream, "400 Bad Request", "application/json; charset=utf-8", msg.as_bytes())
                }
            }
        }
        _ => send_resp(&mut stream, "404 Not Found", "text/plain; charset=utf-8", b"not found"),
    }
}

fn send_resp(stream: &mut TcpStream, status: &str, ctype: &str, body: &[u8]) -> std::io::Result<()> {
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nContent-Security-Policy: default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self'; connect-src 'self'; frame-ancestors 'none'\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

fn collect_events_json(events_dir: &Path) -> String {
    let Ok(entries) = fs::read_dir(events_dir) else {
        return String::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("jsonl"))
        .collect();
    files.sort();
    // Read latest up to 30 daily files (matching the Dashboard 1..30 day slider), capped at 1500 lines
    let start = files.len().saturating_sub(30);
    let mut lines: Vec<String> = Vec::new();
    for f in &files[start..] {
        if let Ok(text) = fs::read_to_string(f) {
            for line in text.lines() {
                let t = line.trim();
                if t.starts_with('{') && t.ends_with('}') {
                    lines.push(t.to_string());
                }
            }
        }
    }
    let slice_start = lines.len().saturating_sub(1_500);
    lines[slice_start..].join(",")
}

/// Read state/state.jsonl and return map { "platform:chat_id:message_id": { ...latest } }
fn collect_states_json(state_dir: &Path) -> String {
    collect_map_jsonl(&state_dir.join("state.jsonl"))
}

fn collect_map_jsonl(path: &Path) -> String {
    let Ok(text) = fs::read_to_string(path) else {
        return "{}".to_string();
    };
    let mut latest: HashMap<String, String> = HashMap::new();
    for line in text.lines() {
        let t = line.trim();
        if !t.starts_with('{') || !t.ends_with('}') {
            continue;
        }
        if let (Some(p), Some(c), Some(m)) = (
            extract_json_str(t, "platform"),
            extract_json_str(t, "chat_id"),
            extract_json_str(t, "message_id"),
        ) {
            latest.insert(format!("{p}:{c}:{m}"), t.to_string());
        }
    }
    let mut out = String::from("{");
    for (i, (k, v)) in latest.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('"');
        out.push_str(&crate::json_escape(k));
        out.push_str("\":");
        out.push_str(v);
    }
    out.push('}');
    out
}

fn collect_send_logs_json(log_dir: &Path) -> String {
    let Ok(entries) = fs::read_dir(log_dir) else {
        return String::new();
    };
    let mut items: Vec<(u64, String)> = Vec::new();
    for e in entries.flatten() {
        let p = e.path();
        if p.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        if let Ok(text) = fs::read_to_string(&p) {
            let t = text.trim();
            if t.starts_with('{') && t.ends_with('}') {
                let ts = extract_json_str(t, "processed_at_unix")
                    .and_then(|v| v.parse::<u64>().ok())
                    .or_else(|| {
                        t.lines()
                            .find(|l| l.trim_start().starts_with("\"processed_at_unix\":"))
                            .and_then(|l| l.split(':').nth(1))
                            .and_then(|v| v.trim().trim_end_matches(',').parse::<u64>().ok())
                    })
                    .unwrap_or(0);
                items.push((ts, t.to_string()));
            }
        }
    }
    items.sort_by_key(|a| std::cmp::Reverse(a.0));
    items
        .into_iter()
        .take(30)
        .map(|(_, s)| s)
        .collect::<Vec<_>>()
        .join(",")
}

#[derive(Debug, Clone)]
pub struct ScamGuardConfig {
    pub enabled: bool,
    pub muse_judge: bool,
    pub reply_text: String,
    pub keywords: Vec<String>,
}

impl Default for ScamGuardConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            muse_judge: true,
            reply_text: "這可能是詐騙訊息，請勿加入。由管理者上線後刪除 [Auto Reply From Muse AI]".to_string(),
            keywords: vec![
                "提供 URL 要別人加入".to_string(),
                "投資群".to_string(),
                "飆股".to_string(),
                "換群".to_string(),
                "line.me/ti/g".to_string(),
            ],
        }
    }
}

impl ScamGuardConfig {
    pub fn to_json(&self) -> String {
        let kw_arr = vec_to_json_array(&self.keywords);
        format!(
            "{{\n  \"schema\": \"private-sns/scam-guard/v1\",\n  \"enabled\": {},\n  \"muse_judge\": {},\n  \"reply_text\": \"{}\",\n  \"keywords\": {kw_arr}\n}}",
            self.enabled,
            self.muse_judge,
            crate::json_escape(&self.reply_text),
        )
    }

    pub fn matches_keyword(&self, text: &str) -> bool {
        let t = text.trim();
        if t.is_empty() || t.contains(self.reply_text.as_str()) {
            return false; // never trigger on empty or our own warning text
        }
        let low = t.to_ascii_lowercase();
        self.keywords.iter().any(|k| {
            let kw = k.trim();
            !kw.is_empty() && low.contains(&kw.to_ascii_lowercase())
        })
    }
}

fn extract_json_bool(json: &str, key: &str) -> Option<bool> {
    let pat = format!("\"{key}\"");
    let pos = json.find(&pat)?;
    let after = json[pos + pat.len()..].trim_start().strip_prefix(':')?.trim_start();
    if after.starts_with("true") {
        Some(true)
    } else if after.starts_with("false") {
        Some(false)
    } else {
        None
    }
}

pub fn load_scam_guard(state_dir: &Path) -> ScamGuardConfig {
    let p = state_dir.join("scam-guard.json");
    let Ok(text) = fs::read_to_string(&p) else {
        return ScamGuardConfig::default();
    };
    let mut cfg = ScamGuardConfig::default();
    if let Some(b) = extract_json_bool(&text, "enabled") {
        cfg.enabled = b;
    }
    if let Some(b) = extract_json_bool(&text, "muse_judge") {
        cfg.muse_judge = b;
    }
    if let Some(rt) = extract_json_str(&text, "reply_text") {
        let trimmed = rt.trim();
        if !trimmed.is_empty() && trimmed.chars().count() <= 300 {
            cfg.reply_text = trimmed.to_string();
        }
    }
    if let Some(kw_str) = extract_json_str(&text, "keywords_joined") {
        cfg.keywords = kw_str
            .split('\n')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && s.chars().count() <= 100)
            .take(50)
            .collect();
    } else if let Some(pos) = text.find("\"keywords\"") {
        if let Some(open) = text[pos..].find('[') {
            let sub = &text[pos + open + 1..];
            if let Some(close) = sub.find(']') {
                let inner = &sub[..close];
                let mut kws = Vec::new();
                let mut in_str = false;
                let mut esc = false;
                let mut cur = String::new();
                for c in inner.chars() {
                    if !in_str {
                        if c == '"' {
                            in_str = true;
                            cur.clear();
                        }
                    } else if esc {
                        cur.push(c);
                        esc = false;
                    } else if c == '\\' {
                        esc = true;
                    } else if c == '"' {
                        let t = cur.trim().to_string();
                        if !t.is_empty() && t.chars().count() <= 100 {
                            kws.push(t);
                        }
                        in_str = false;
                    } else {
                        cur.push(c);
                    }
                }
                cfg.keywords = kws.into_iter().take(50).collect();
            }
        }
    }
    cfg
}

fn update_scam_guard(state_dir: &Path, body: &str) -> Result<String, String> {
    let mut cfg = load_scam_guard(state_dir);
    if let Some(b) = extract_json_bool(body, "enabled") {
        cfg.enabled = b;
    }
    if let Some(b) = extract_json_bool(body, "muse_judge") {
        cfg.muse_judge = b;
    }
    if let Some(rt) = extract_json_str(body, "reply_text") {
        let trimmed = rt.trim();
        if trimmed.is_empty() || trimmed.chars().count() > 300 {
            return Err("回覆文字需為 1..=300 字".to_string());
        }
        cfg.reply_text = trimmed.to_string();
    }
    if let Some(kw_joined) = extract_json_str(body, "keywords_joined") {
        cfg.keywords = kw_joined
            .split([',', '，', '\n'])
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && s.chars().count() <= 100)
            .take(50)
            .collect();
    }
    fs::create_dir_all(state_dir).map_err(|e| format!("無法建立 state 目錄: {e}"))?;
    let saved = format!("{}\n", cfg.to_json());
    let _ = crate::write_atomic_inner(&state_dir.join("scam-guard.json"), &saved, false)?;
    Ok(cfg.to_json())
}

/// Sync Cloud Muse's `state/monitored-chats.json` (if present) into local effective
/// chat lists, `state/chat-permissions.json`, `state/my-profile.json`, and write
/// `state/monitored-chats-ack.json`. Returns `(line_chats, wechat_chats)` enabled.
pub fn sync_monitored_chats(state_dir: &Path, now_unix: u64) -> (Vec<String>, Vec<String>) {
    let p = state_dir.join("monitored-chats.json");
    let Ok(raw) = fs::read_to_string(&p) else {
        return (Vec::new(), Vec::new());
    };
    let text = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let updated_at = extract_json_str(text, "updated_at").unwrap_or_default();
    let version = text
        .lines()
        .find(|l| l.trim_start().starts_with("\"version\":"))
        .and_then(|l| l.split(':').nth(1))
        .and_then(|v| v.trim().trim_end_matches(',').parse::<u64>().ok())
        .unwrap_or(0);

    // Extract objects inside "chats": [ { ... }, ... ]
    let mut line_wl = Vec::new();
    let mut wechat_wl = Vec::new();
    let mut merge_names = Vec::new();
    let mut perm_updates: Vec<(String, String, crate::permissions::ChatPermission)> = Vec::new();

    if let Some(pos) = text.find("\"chats\"") {
        if let Some(open_arr) = text[pos..].find('[') {
            let sub = &text[pos + open_arr + 1..];
            let mut depth = 0i32;
            let mut obj_start: Option<usize> = None;
            let mut in_str = false;
            let mut esc = false;
            for (idx, ch) in sub.char_indices() {
                if in_str {
                    if esc { esc = false; }
                    else if ch == '\\' { esc = true; }
                    else if ch == '"' { in_str = false; }
                    continue;
                }
                match ch {
                    '"' => in_str = true,
                    '{' => {
                        if depth == 0 { obj_start = Some(idx); }
                        depth += 1;
                    }
                    '}' => {
                        depth -= 1;
                        if depth == 0 {
                            if let Some(s) = obj_start.take() {
                                let obj = &sub[s..=idx];
                                let enabled = extract_json_bool(obj, "enabled").unwrap_or(true);
                                if !enabled { continue; }
                                let platform = extract_json_str(obj, "platform").unwrap_or_default().to_ascii_lowercase();
                                let chat_name = extract_json_str(obj, "chat_name").unwrap_or_default().trim().to_string();
                                let merge_name = extract_json_str(obj, "merge_name").unwrap_or_default().trim().to_string();
                                let perm_str = extract_json_str(obj, "permission").unwrap_or_else(|| "read".to_string());
                                if chat_name.is_empty() || (platform != "line" && platform != "wechat") {
                                    continue;
                                }
                                let norm = crate::uia::normalize_chat_name(&chat_name);
                                let chat_id = crate::uia::fnv1a_64_hex(&[&platform, &norm]);
                                if platform == "line" {
                                    if !line_wl.contains(&chat_name) { line_wl.push(chat_name.clone()); }
                                } else if !wechat_wl.contains(&chat_name) {
                                    wechat_wl.push(chat_name.clone());
                                }
                                if !merge_name.is_empty() && !merge_names.contains(&merge_name) {
                                    merge_names.push(merge_name);
                                }
                                if let Some(perm) = crate::permissions::ChatPermission::parse(&perm_str) {
                                    perm_updates.push((platform, chat_id, perm));
                                }
                            }
                        }
                    }
                    ']' if depth == 0 => break,
                    _ => {}
                }
            }
        }
    }

    // Only rewrite permissions / my-profile / ack when version or updated_at changed.
    let ack_path = state_dir.join("monitored-chats-ack.json");
    let prev_ack = fs::read_to_string(&ack_path).unwrap_or_default();
    let prev_updated = extract_json_str(&prev_ack, "source_updated_at").unwrap_or_default();
    if prev_updated != updated_at || !ack_path.exists() {
        let mut store = crate::permissions::PermissionStore::load(state_dir);
        for (plat, cid, perm) in &perm_updates {
            let _ = store.set(plat, cid, *perm);
        }
        let _ = store.save(state_dir);

        if !merge_names.is_empty() {
            let existing = fs::read_to_string(state_dir.join("my-profile.json")).unwrap_or_default();
            let mut merged: Vec<String> = extract_json_str(&existing, "names")
                .unwrap_or_default()
                .split([',', '，', '\n'])
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            for mn in &merge_names {
                if !merged.iter().any(|x| x.eq_ignore_ascii_case(mn)) {
                    merged.push(mn.clone());
                }
            }
            let prof_json = format!(
                "{{\n  \"schema\": \"private-sns/my-profile/v1\",\n  \"names\": \"{}\"\n}}\n",
                crate::json_escape(&merged.join(","))
            );
            let _ = crate::write_atomic_inner(&state_dir.join("my-profile.json"), &prof_json, false);
        }

        let ack_json = format!(
            "{{\n  \"schema\": \"private-sns/monitored-chats-ack/v1\",\n  \"version\": {version},\n  \"source_updated_at\": \"{}\",\n  \"synced_unix\": {now_unix},\n  \"count\": {},\n  \"ok\": true\n}}\n",
            crate::json_escape(&updated_at),
            line_wl.len() + wechat_wl.len(),
        );
        let _ = crate::write_atomic_inner(&ack_path, &ack_json, false);
    }

    (line_wl, wechat_wl)
}

fn load_chat_extra(state_dir: &Path) -> (Vec<String>, Vec<String>, Vec<String>) {
    let p = state_dir.join("chat-config.json");
    let Ok(text) = fs::read_to_string(&p) else {
        return (Vec::new(), Vec::new(), Vec::new());
    };
    let split_field = |key: &str| -> Vec<String> {
        extract_json_str(&text, key)
            .unwrap_or_default()
            .split('\n')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && s.chars().count() <= 128)
            .take(100)
            .collect()
    };
    (
        split_field("line_extra"),
        split_field("wechat_extra"),
        split_field("blacklist_extra"),
    )
}

fn save_chat_extra(
    state_dir: &Path,
    line_extra: &[String],
    wechat_extra: &[String],
    bl_extra: &[String],
) -> Result<(), String> {
    fs::create_dir_all(state_dir).map_err(|e| format!("無法建立 state 目錄: {e}"))?;
    let json = format!(
        "{{\n  \"schema\": \"private-sns/chat-config/v1\",\n  \"line_extra\": \"{}\",\n  \"wechat_extra\": \"{}\",\n  \"blacklist_extra\": \"{}\"\n}}\n",
        crate::json_escape(&line_extra.join("\n")),
        crate::json_escape(&wechat_extra.join("\n")),
        crate::json_escape(&bl_extra.join("\n")),
    );
    let _ = crate::write_atomic_inner(&state_dir.join("chat-config.json"), &json, false)?;
    Ok(())
}

/// Merge `.env` chat lists with Dashboard-managed `state/chat-config.json`.
/// Does NOT modify `.env`, and blacklist always wins at collection/send time.
pub fn effective_chat_lists(
    state_dir: &Path,
    env_line: &[String],
    env_wechat: &[String],
    env_bl: &[String],
) -> (Vec<String>, Vec<String>, Vec<String>) {
    let (le, we, be) = load_chat_extra(state_dir);
    let merge = |base: &[String], extra: &[String]| -> Vec<String> {
        let mut out: Vec<String> = base.to_vec();
        for x in extra {
            if !out.iter().any(|b| b.eq_ignore_ascii_case(x)) {
                out.push(x.clone());
            }
        }
        out
    };
    (merge(env_line, &le), merge(env_wechat, &we), merge(env_bl, &be))
}

fn vec_to_json_array(items: &[String]) -> String {
    let parts: Vec<String> = items
        .iter()
        .map(|s| format!("\"{}\"", crate::json_escape(s)))
        .collect();
    format!("[{}]", parts.join(","))
}

fn read_chat_config_json(
    state_dir: &Path,
    env_line: &[String],
    env_wechat: &[String],
    env_bl: &[String],
) -> String {
    let (le, we, be) = load_chat_extra(state_dir);
    format!(
        "{{\"env_line\":{},\"env_wechat\":{},\"env_blacklist\":{},\"line_extra\":{},\"wechat_extra\":{},\"blacklist_extra\":{}}}",
        vec_to_json_array(env_line),
        vec_to_json_array(env_wechat),
        vec_to_json_array(env_bl),
        vec_to_json_array(&le),
        vec_to_json_array(&we),
        vec_to_json_array(&be),
    )
}

fn update_chat_config(state_dir: &Path, body: &str) -> Result<(), String> {
    let action = extract_json_str(body, "action").ok_or("缺少 action")?;
    let list_kind = extract_json_str(body, "list").ok_or("缺少 list")?;
    let name = extract_json_str(body, "name")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s.chars().count() <= 128)
        .ok_or("聊天室名稱不可為空（上限 128 字）")?;
    if !matches!(action.as_str(), "add" | "remove") {
        return Err("action 只能是 add / remove".to_string());
    }
    let (mut le, mut we, mut be) = load_chat_extra(state_dir);
    let target = match list_kind.as_str() {
        "line" => &mut le,
        "wechat" => &mut we,
        "blacklist" => &mut be,
        _ => return Err("list 只能是 line / wechat / blacklist".to_string()),
    };
    if action == "add" {
        if !target.iter().any(|x| x.eq_ignore_ascii_case(&name)) {
            target.push(name);
        }
    } else {
        target.retain(|x| !x.eq_ignore_ascii_case(&name));
    }
    save_chat_extra(state_dir, &le, &we, &be)
}

fn read_my_names_json(state_dir: &Path) -> String {
    let p = state_dir.join("my-profile.json");
    let Ok(text) = fs::read_to_string(&p) else {
        return "[]".to_string();
    };
    let raw = extract_json_str(&text, "names").unwrap_or_default();
    let arr: Vec<String> = raw
        .split([',', '，', '\n'])
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && s.chars().count() <= 64)
        .take(20)
        .map(|s| format!("\"{}\"", crate::json_escape(s)))
        .collect();
    format!("[{}]", arr.join(","))
}

fn save_my_names(state_dir: &Path, body: &str) -> Result<String, String> {
    let raw = extract_json_str(body, "names").ok_or("缺少 names")?;
    let cleaned: Vec<String> = raw
        .split([',', '，', '\n'])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s.chars().count() <= 64)
        .take(20)
        .collect();
    fs::create_dir_all(state_dir).map_err(|e| format!("無法建立 state 目錄: {e}"))?;
    let joined = cleaned.join(",");
    let json = format!(
        "{{\n  \"schema\": \"private-sns/my-profile/v1\",\n  \"names\": \"{}\"\n}}\n",
        crate::json_escape(&joined)
    );
    let _ = crate::write_atomic_inner(&state_dir.join("my-profile.json"), &json, false)?;
    let arr_json: Vec<String> = cleaned
        .iter()
        .map(|s| format!("\"{}\"", crate::json_escape(s)))
        .collect();
    Ok(format!("[{}]", arr_json.join(",")))
}

/// Human-only Dashboard endpoint to change a chat's 4-tier permission.
/// AI / MCP intentionally have NO setter.
fn update_chat_permission(state_dir: &Path, body: &str) -> Result<(), String> {
    let platform = extract_json_str(body, "platform").ok_or("缺少 platform")?;
    let chat_id = extract_json_str(body, "chat_id").ok_or("缺少 chat_id")?;
    let perm_str = extract_json_str(body, "permission").ok_or("缺少 permission")?;
    let perm = crate::permissions::ChatPermission::parse(&perm_str)
        .ok_or("permission 只能是 hidden / read / confirm / auto")?;
    let mut store = crate::permissions::PermissionStore::load(state_dir);
    store.set(&platform, &chat_id, perm)?;
    store.save(state_dir)
}

fn collect_requested_suggestion_keys(bridge_tasks_dir: &Path) -> String {
    let Ok(entries) = fs::read_dir(bridge_tasks_dir) else {
        return "[]".to_string();
    };
    let mut keys: Vec<String> = Vec::new();
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if let Some(stem) = name.strip_prefix("suggest-").and_then(|s| s.strip_suffix(".json")) {
            let parts: Vec<&str> = stem.splitn(3, '-').collect();
            if parts.len() == 3 {
                keys.push(format!("\"{}\"", crate::json_escape(&format!("{}:{}:{}", parts[0], parts[1], parts[2]))));
            }
        }
    }
    format!("[{}]", keys.join(","))
}

/// Write a sanitized (ZERO message text!) suggestion request to `bridge/tasks/`.
fn write_suggestion_request(bridge_tasks_dir: &Path, body: &str) -> Result<(), String> {
    let platform = extract_json_str(body, "platform").ok_or("缺少 platform")?;
    if platform != "line" && platform != "wechat" {
        return Err("platform 僅支援 line / wechat".to_string());
    }
    let chat_id = extract_json_str(body, "chat_id").ok_or("缺少 chat_id")?;
    let message_id = extract_json_str(body, "message_id").ok_or("缺少 message_id")?;
    if !crate::sender::is_safe_id(&chat_id) || !crate::sender::is_safe_id(&message_id) {
        return Err("chat_id 或 message_id 不合法".to_string());
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    fs::create_dir_all(bridge_tasks_dir)
        .map_err(|e| format!("無法建立 bridge/tasks: {e}"))?;
    let path = bridge_tasks_dir.join(format!("suggest-{platform}-{chat_id}-{message_id}.json"));
    let json = format!(
        "{{\n  \"schema\": \"private-sns/suggestion-request/v1\",\n  \"type\": \"suggest_reply\",\n  \"platform\": \"{platform}\",\n  \"chat_id\": \"{chat_id}\",\n  \"message_id\": \"{message_id}\",\n  \"requested_unix\": {now},\n  \"reply_to\": \"state/suggestions.jsonl\"\n}}\n"
    );
    let _ = crate::write_atomic_inner(&path, &json, false)?;
    Ok(())
}

/// Minimal flat JSON string field extractor (avoids pulling serde_json just for 5 fields).
pub fn extract_json_str(json: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\"");
    let pos = json.find(&pat)?;
    let after = json[pos + pat.len()..].trim_start();
    let after = after.strip_prefix(':')?.trim_start();
    if after.starts_with("null") {
        return None;
    }
    let after = after.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = after.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some(other) => out.push(other),
                None => break,
            }
        } else if c == '"' {
            return Some(out);
        } else {
            out.push(c);
        }
    }
    None
}

fn record_state_update(state_dir: &Path, body: &str) -> Result<(), String> {
    let platform = extract_json_str(body, "platform").ok_or("缺少 platform")?;
    let chat_id = extract_json_str(body, "chat_id").ok_or("缺少 chat_id")?;
    let message_id = extract_json_str(body, "message_id").ok_or("缺少 message_id")?;
    let status = extract_json_str(body, "status").ok_or("缺少 status")?;
    if !matches!(status.as_str(), "pending" | "done" | "dismissed") {
        return Err("status 只能是 pending / done / dismissed".to_string());
    }
    let note = extract_json_str(body, "note").unwrap_or_default();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let replied_at = if status == "done" {
        format!("\"{now}\"")
    } else {
        "null".to_string()
    };

    fs::create_dir_all(state_dir)
        .map_err(|e| format!("無法建立 state 目錄: {e}"))?;
    let state_file = state_dir.join("state.jsonl");
    let line = format!(
        "{{\"schema\":\"private-sns/state/v1\",\"platform\":\"{}\",\"chat_id\":\"{}\",\"message_id\":\"{}\",\"status\":\"{status}\",\"replied_at\":{replied_at},\"updated_unix\":{now},\"note\":\"{}\"}}\n",
        crate::json_escape(&platform),
        crate::json_escape(&chat_id),
        crate::json_escape(&message_id),
        crate::json_escape(&note),
    );
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&state_file)
        .map_err(|e| format!("無法寫入 state.jsonl: {e}"))?;
    f.write_all(line.as_bytes())
        .and_then(|_| f.sync_all())
        .map_err(|e| format!("無法 sync state.jsonl: {e}"))?;
    Ok(())
}

const INDEX_HTML: &str = r##"<!doctype html>
<html lang="zh-Hant">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Muse.AI SNS 專區 Dashboard</title>
<style>
  :root { color-scheme: dark; --bg:#0f1117; --card:#171a23; --line:#282d3e; --fg:#e8ecf4; --muted:#9aa3b2; --accent:#e0a43b; --ok:#22c55e; --warn:#f59e0b; --err:#ef4444; }
  * { box-sizing: border-box; }
  body { margin:0; font-family: system-ui, -apple-system, "Microsoft JhengHei", sans-serif; background:var(--bg); color:var(--fg); }
  header { display:flex; align-items:center; justify-content:space-between; padding:14px 20px; border-bottom:1px solid var(--line); background:#12151e; position:sticky; top:0; z-index:10; }
  .brand { display:flex; align-items:center; gap:12px; }
  .brand img { height:34px; width:auto; border-radius:6px; }
  .brand h1 { margin:0; font-size:16px; }
  .brand small { display:block; color:var(--muted); font-size:12px; }
  nav { display:flex; gap:8px; flex-wrap:wrap; align-items:center; }
  button, select, input { background:var(--card); color:var(--fg); border:1px solid var(--line); border-radius:8px; padding:7px 12px; font-size:13px; cursor:pointer; }
  button:hover { border-color:var(--accent); }
  button.primary { background:var(--accent); color:#111; border-color:var(--accent); font-weight:600; }
  button.active { border-color:var(--accent); color:var(--accent); }
  a.author { color:var(--accent); text-decoration:none; font-size:13px; margin-left:8px; }
  main { max-width:1080px; margin:0 auto; padding:20px; }
  .status-bar { display:grid; grid-template-columns:repeat(auto-fit,minmax(120px,1fr)); gap:8px; margin-bottom:14px; }
  .status-item { display:flex; flex-direction:column; gap:2px; padding:8px 12px; background:var(--card); border:1px solid var(--line); border-radius:8px; font-size:11px; color:var(--muted); min-width:0; }
  .status-item .s-label { white-space:nowrap; overflow:hidden; text-overflow:ellipsis; }
  .status-item .s-val { display:inline-flex; align-items:center; gap:5px; font-size:14px; font-weight:700; color:var(--fg); white-space:nowrap; overflow:hidden; text-overflow:ellipsis; }
  .status-item .s-val.ok { color:var(--ok); }
  .status-item .s-val.warn { color:var(--warn); }
  .dot { width:8px; height:8px; border-radius:50%; background:var(--ok); display:inline-block; flex:0 0 auto; }
  .dot.warn { background:var(--warn); }
  .dot.err { background:var(--err); }
  .badge { display:inline-block; padding:2px 8px; border-radius:999px; font-size:11px; font-weight:600; }
  .b-line { background:#06c75522; color:#4ade80; border:1px solid #06c75555; }
  .b-wechat { background:#07c16022; color:#34d399; border:1px solid #07c16055; }
  .b-pii { background:#f59e0b22; color:#fbbf24; border:1px solid #f59e0b55; }
  .b-mention { background:#3b82f622; color:#60a5fa; border:1px solid #3b82f655; }
  .b-merge { background:#a855f722; color:#c084fc; border:1px solid #a855f755; }
  .b-perm { background:#33415555; color:#cbd5e1; border:1px solid #475569; }
  .b-done { background:#22c55e22; color:#86efac; }
  .b-scam { background:#ef444422; color:#f87171; border:1px solid #ef444455; }
  .b-dismiss { background:#64748b22; color:#cbd5e1; }
  label.chk { display:inline-flex; align-items:center; gap:6px; font-size:13px; color:var(--muted); cursor:pointer; padding:4px 8px; }
  .name-tags { display:flex; flex-wrap:wrap; gap:6px; margin-top:10px; }
  .name-tag { display:inline-flex; align-items:center; gap:6px; padding:4px 10px; border-radius:999px; background:#3b82f622; color:#93c5fd; border:1px solid #3b82f655; font-size:12.5px; }
  .name-tag button { padding:0 4px; border:none; background:transparent; color:#cbd5e1; font-size:14px; line-height:1; cursor:pointer; }
  .name-tag button:hover { color:#fff; }
  .date-filter { display:inline-flex; align-items:center; gap:6px; flex-wrap:wrap; }
  .date-filter button { padding:6px 10px; font-size:12px; }
  .date-filter input[type="range"] { width:160px; padding:0; accent-color:var(--accent); cursor:pointer; }
  .days-label { font-size:12px; color:var(--accent); font-weight:600; min-width:52px; }
  .member-filter { position:relative; display:inline-block; }
  .member-panel { position:absolute; top:calc(100% + 4px); left:0; min-width:220px; max-width:300px; max-height:300px; overflow:hidden; display:flex; flex-direction:column; background:#171a23; border:1px solid var(--line); border-radius:10px; padding:8px; z-index:40; box-shadow:0 12px 28px #0008; }
  .member-panel.hidden { display:none; }
  .member-panel input[type="text"] { width:100%; margin-bottom:6px; padding:5px 8px; font-size:12px; }
  .member-list { overflow-y:auto; max-height:200px; display:flex; flex-direction:column; gap:2px; }
  .member-opt { display:flex; align-items:center; gap:6px; padding:4px 6px; border-radius:6px; font-size:12.5px; color:var(--fg); cursor:pointer; }
  .member-opt:hover { background:#ffffff0d; }
  .member-actions { display:flex; justify-content:space-between; gap:6px; margin-bottom:6px; }
  .member-actions button { padding:3px 8px; font-size:11.5px; }
  .toolbar { display:flex; gap:8px; flex-wrap:wrap; margin-bottom:14px; align-items:center; }
  .plat-group { display:inline-flex; gap:6px; align-items:center; }
  .plat-btn { display:inline-flex; align-items:center; gap:6px; padding:6px 12px; border-radius:999px; background:var(--card); border:1px solid var(--line); color:var(--muted); font-size:13px; font-weight:600; cursor:pointer; }
  .plat-btn svg { width:16px; height:16px; flex:0 0 auto; }
  .plat-btn:hover { color:var(--fg); border-color:var(--accent); }
  .plat-btn.active { color:var(--fg); border-color:var(--accent); background:#e0a43b1a; }
  .plat-btn.active[data-platform="line"] { border-color:#06c755; background:#06c75522; color:#4ade80; }
  .plat-btn.active[data-platform="wechat"] { border-color:#07c160; background:#07c16022; color:#34d399; }
  .card { background:var(--card); border:1px solid var(--line); border-radius:12px; padding:14px 16px; margin-bottom:10px; }
  .card-head { display:flex; align-items:center; gap:5px 10px; flex-wrap:wrap; margin-bottom:6px; font-size:10px; color:var(--muted); }
  .meta-group { display:inline-flex; align-items:center; gap:3px; }
  .meta-group .m-val { color:var(--fg); font-weight:600; }
  .msg-block { padding:7px 10px; border-radius:7px; background:#12151e; border:1px solid var(--line); margin-bottom:6px; }
  .msg-block.ai { border-color:#e0a43b55; background:#e0a43b0d; }
  .msg-label { font-size:10px; font-weight:700; letter-spacing:0.03em; color:var(--muted); margin-bottom:3px; }
  .msg-block.ai .msg-label { color:var(--accent); }
  .card-body { white-space:pre-wrap; word-break:break-word; font-size:10.5px; line-height:1.5; margin:0; }
  .quote-box { border-left:3px solid var(--accent); background:#ffffff0c; color:#cbd5e1; padding:4px 8px; border-radius:0 6px 6px 0; font-size:10px; line-height:1.45; margin:0 0 4px 0; }
  .quote-box .q-author { color:var(--accent); font-weight:600; margin-right:4px; }
  .msg-entry { padding:0 0 6px 0; margin:0 0 6px 0; border-bottom:1px dashed var(--line); }
  .msg-entry:last-child { padding-bottom:0; margin-bottom:0; border-bottom:none; }
  .reply-line { margin:0; white-space:pre-wrap; word-break:break-word; font-size:10.5px; line-height:1.55; color:var(--fg); }
  .card-actions { display:flex; gap:8px; flex-wrap:wrap; align-items:center; margin-top:10px; }
  .muted-hint { color:var(--muted); font-size:12px; }
  .kv { width:100%; border-collapse:collapse; }
  .kv td { padding:8px 10px; border-bottom:1px solid var(--line); font-size:13px; }
  .kv td:first-child { color:var(--muted); width:260px; }
  .ok { color:var(--ok); } .warn { color:var(--warn); } .err { color:var(--err); }
  .hidden { display:none; }
  .empty { color:var(--muted); text-align:center; padding:32px; background:var(--card); border:1px dashed var(--line); border-radius:12px; }
</style>
</head>
<body>
<header>
  <div class="brand">
    <img src="/assets/tigerai-logo.png" alt="TigerAI Logo">
    <div>
      <h1>Muse.AI SNS 專區</h1>
      <small>本機唯讀交接 Dashboard（127.0.0.1，資料不離機）</small>
    </div>
  </div>
  <nav>
    <button id="tab-muse" class="active" data-tab="muse">Muse.AI 建議回覆訊息</button>
    <button id="tab-todo" data-tab="todo">全部訊息</button>
    <button id="tab-done" data-tab="done">已回復 / 歷史</button>
    <button id="tab-perm" data-tab="perm">權限與安全</button>
    <button id="tab-cfg" data-tab="cfg">設定與健康狀態</button>
    <button id="btn-refresh">重新整理</button>
    <a class="author" href="https://morrislu-ai.tigerai.workers.dev/" target="_blank" rel="noopener noreferrer">作者介紹</a>
  </nav>
</header>
<main>
  <section class="status-bar" id="summary-bar"></section>

  <section id="panel-muse">
    <div class="toolbar" style="margin-bottom:10px;">
      <button type="button" id="btn-muse-select-all">全選</button>
      <button type="button" id="btn-muse-clear">清除勾選</button>
      <button type="button" id="btn-muse-batch-done" class="primary">Tick 批次送出／標記完成（0）</button>
      <span class="muted-hint">建議回覆預設走 Tick 勾選確認後批次處理；<code>auto</code> 權限新訊息仍自動執行。資料來源：<code>state/suggestions.jsonl</code>。</span>
    </div>
    <div id="muse-list"></div>
  </section>

  <section id="panel-todo" class="hidden">
    <div class="toolbar">
      <div class="plat-group" id="f-platform-btns" role="group" aria-label="平台篩選">
        <button type="button" class="plat-btn active" data-platform="">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><rect x="3" y="3" width="7" height="7" rx="1.5"/><rect x="14" y="3" width="7" height="7" rx="1.5"/><rect x="3" y="14" width="7" height="7" rx="1.5"/><rect x="14" y="14" width="7" height="7" rx="1.5"/></svg>
          <span>全部</span>
        </button>
        <button type="button" class="plat-btn" data-platform="line">
          <svg viewBox="0 0 24 24" aria-hidden="true"><rect width="24" height="24" rx="6" fill="#06C755"/><path fill="#fff" d="M19.3 10.9c0-3.3-3.3-6-7.3-6s-7.3 2.7-7.3 6c0 2.9 2.6 5.4 6.1 5.9.2.1.6.2.6.4.1.2 0 .5 0 .7l-.1.6c0 .2-.2.7.6.4.8-.3 4.2-2.5 5.7-4.2 1.1-1.2 1.6-2.4 1.6-3.8z"/></svg>
          <span>LINE</span>
        </button>
        <button type="button" class="plat-btn" data-platform="wechat">
          <svg viewBox="0 0 24 24" aria-hidden="true"><rect width="24" height="24" rx="6" fill="#07C160"/><path fill="#fff" d="M9.8 6.4c-3.1 0-5.6 2.1-5.6 4.7 0 1.5.8 2.8 2.1 3.7l-.5 1.7 1.9-1c.7.2 1.4.3 2.1.3h.4c-.1-.4-.2-.8-.2-1.2 0-2.4 2.3-4.3 5.1-4.3h.3C14.8 8 12.5 6.4 9.8 6.4zm5.3 4.9c-2.5 0-4.6 1.7-4.6 3.8s2.1 3.8 4.6 3.8c.6 0 1.2-.1 1.7-.2l1.5.8-.4-1.4c1-.7 1.7-1.8 1.7-3 0-2.1-2-3.8-4.5-3.8z"/></svg>
          <span>WeChat</span>
        </button>
      </div>
      <select id="f-chat"><option value="">全部聊天室</option></select>
      <select id="f-pii">
        <option value="">全部訊息</option>
        <option value="mention">@我訊息（被標註／回覆我）</option>
        <option value="1">僅看已遮罩 PII</option>
      </select>
      <label class="chk"><input type="checkbox" id="f-merge" checked>合併同人連續訊息</label>
      <div class="date-filter" role="group" aria-label="日期範圍">
        <button type="button" id="btn-days-1" class="active">今天</button>
        <button type="button" id="btn-days-2">前兩天</button>
        <button type="button" id="btn-days-3">前三天</button>
        <input type="range" id="f-days-range" min="1" max="14" step="1" value="1" aria-label="拉選天數範圍（今天+最多14天）">
        <span class="days-label" id="days-label">近 1 天</span>
      </div>
      <div class="member-filter" id="member-filter">
        <button type="button" id="btn-members">成員：全部</button>
        <div class="member-panel hidden" id="member-panel">
          <input type="text" id="inp-member-search" placeholder="搜尋成員...">
          <div class="member-actions">
            <button type="button" id="btn-members-clear">全部（清除篩選）</button>
          </div>
          <div class="member-list" id="member-list"></div>
        </div>
      </div>
      <span id="count-info" style="color:var(--muted);font-size:13px;margin-left:auto"></span>
    </div>
    <div id="todo-list"></div>
  </section>

  <section id="panel-done" class="hidden">
    <div id="done-list"></div>
  </section>

  <section id="panel-perm" class="hidden">
    <div class="card">
      <div style="display:flex;justify-content:space-between;align-items:center;gap:12px;flex-wrap:wrap;margin-bottom:8px;">
        <strong>帳號守衛（Account Guard）</strong>
        <button id="btn-confirm-acct">重新確認目前帳號</button>
      </div>
      <div id="acct-status" class="muted-hint"></div>
    </div>
    <div class="card">
      <div style="margin-bottom:8px;">
        <strong>聊天室四級權限（僅限本頁人工調整；AI 與 MCP 無任何工具可修改）</strong>
      </div>
      <table class="kv" id="perm-table"></table>
    </div>
    <div class="card">
      <div style="margin-bottom:8px;"><strong>近期送出紀錄與結構化錯誤碼（Send Log）</strong></div>
      <table class="kv" id="sendlog-table"></table>
    </div>
  </section>

  <section id="panel-cfg" class="hidden">
    <div class="card">
      <div style="margin-bottom:8px;"><strong>我的顯示名稱（設定後，@我 與 回覆我的訊息都會自動標記）</strong></div>
      <div style="display:flex;gap:8px;flex-wrap:wrap;align-items:center;">
        <input id="inp-my-names" type="text" placeholder="輸入一個顯示名稱（例如暱稱或社群頭銜）" style="flex:1;min-width:260px;">
        <button id="btn-save-my-names" class="primary">新增名稱</button>
      </div>
      <div class="name-tags" id="my-names-list"></div>
      <div class="muted-hint" style="margin-top:8px;">只存在本機 state/my-profile.json，不會進 git。可新增多個名稱，按 × 即可移除。</div>
    </div>
    <div class="card">
      <div style="margin-bottom:8px;"><strong>聊天室設定（1對1 與群組皆為聊天室；預設權限 read）</strong></div>
      <div style="display:flex;gap:8px;flex-wrap:wrap;align-items:center;margin-bottom:10px;">
        <select id="sel-add-list">
          <option value="line">LINE 白名單</option>
          <option value="wechat">WeChat 白名單</option>
          <option value="blacklist">黑名單（永不收集）</option>
        </select>
        <input id="inp-add-chat" type="text" placeholder="輸入聊天室完整名稱（例如群組或好友名）" style="flex:1;min-width:240px;">
        <button id="btn-add-chat" class="primary">新增聊天室</button>
      </div>
      <div class="muted-hint" style="margin-bottom:8px;">由本頁新增的聊天室會存於本機 state/chat-config.json（不改寫 .env），下一輪 15 秒同步自動生效。</div>
      <table class="kv" id="chat-cfg-table"></table>
    </div>
    <div class="card">
      <div style="margin-bottom:8px;"><strong>詐騙訊息防範（Scam Guard）</strong></div>
      <div style="display:flex;gap:14px;flex-wrap:wrap;margin-bottom:10px;">
        <label class="chk" style="padding:0;"><input type="checkbox" id="chk-scam-enabled">啟用自動警示回覆</label>
        <label class="chk" style="padding:0;"><input type="checkbox" id="chk-scam-muse">由雲端 Muse AI 判斷（如「提供 URL 要別人加入」）</label>
      </div>
      <div style="display:flex;gap:8px;flex-wrap:wrap;align-items:center;margin-bottom:10px;">
        <input id="inp-scam-reply" type="text" placeholder="自動警示回覆文字" style="flex:1;min-width:260px;">
        <button id="btn-save-scam-reply" class="primary">儲存回覆文字</button>
      </div>
      <div style="display:flex;gap:8px;flex-wrap:wrap;align-items:center;">
        <input id="inp-scam-kw" type="text" placeholder="新增關鍵字（例如：提供 URL 要別人加入、投資群、飆股）" style="flex:1;min-width:260px;">
        <button id="btn-add-scam-kw">新增關鍵字</button>
      </div>
      <div class="name-tags" id="scam-kw-list"></div>
      <div class="muted-hint" style="margin-top:8px;">設定存於本機 state/scam-guard.json。安全保護：須同時開啟本開關、將該聊天室權限設為 auto、且 .env 開啟 SEND_ENABLED 與 SEND_ALLOW_SCAM_WARNING_RULE 才會自動引用回覆；同一聊天室 10 分鐘內最多只回一次。</div>
    </div>
    <div class="card"><table class="kv" id="cfg-table"></table><div class="muted-hint" style="margin-top:8px;">保留與匯出規劃：全部訊息 14 天滾動（拉桿 1～14 天）；建議與已回復保留 90 天；CSV 匯出保存規劃由本機 daemon 執行（目前規劃中，暫不實作）。</div></div>
  </section>
</main>
<script>
(() => {
  let state = { config: {}, inventory: {}, events: [], states: {}, suggestions: {}, requested: new Set(), ticked: new Set(), permissions: {}, account: {}, sendLogs: [], myNames: [], chatConfig: {}, scamGuard: { enabled: false, muse_judge: true, reply_text: '', keywords: [] }, tab: 'muse', platform: '', rangeDays: 1, selectedMembers: new Set(), memberQuery: '' };

  function matchesScamKeyword(item) {
    const sg = state.scamGuard || {};
    const kws = Array.isArray(sg.keywords) ? sg.keywords : [];
    const txt = String(item.cleaned.text || item.ev.text || '').trim();
    if (!txt || (sg.reply_text && txt.includes(sg.reply_text))) return false;
    const low = txt.toLowerCase();
    return kws.some(k => {
      const kw = String(k || '').trim().toLowerCase();
      return kw && low.includes(kw);
    });
  }

  function displaySenderOf(item) {
    const { ev, cleaned } = item;
    const rawSender = (cleaned.sender && canMergeSender(cleaned.sender)) ? cleaned.sender : ev.sender;
    let senderLabel = canMergeSender(rawSender) ? rawSender : '';
    if (senderLabel === 'self' || (!senderLabel && ev.platform === 'wechat')) {
      senderLabel = '自己';
    }
    return senderLabel;
  }

  function toLocalDateStr(d) {
    const pad = n => String(n).padStart(2, '0');
    return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
  }

  function eventDateStr(ev) {
    if (ev.sent_unix) {
      return toLocalDateStr(new Date(Number(ev.sent_unix) * 1000));
    }
    const sa = String(ev.sent_at || '');
    const m1 = sa.match(/^(\d{4})-(\d{2})-(\d{2})/);
    if (m1) return `${m1[1]}-${m1[2]}-${m1[3]}`;
    const m2 = sa.match(/^(\d{4})年(\d{1,2})月(\d{1,2})日/);
    if (m2) return `${m2[1]}-${String(m2[2]).padStart(2, '0')}-${String(m2[3]).padStart(2, '0')}`;
    return '';
  }

  function cutoffDateStr(days) {
    const n = Math.max(1, Math.min(14, Number(days) || 1));
    const d = new Date();
    d.setHours(0, 0, 0, 0);
    d.setDate(d.getDate() - (n - 1));
    return toLocalDateStr(d);
  }

  function inDateRange(ev, days) {
    const ds = eventDateStr(ev);
    if (!ds) return true;
    return ds >= cutoffDateStr(days);
  }

  function updateDateFilterUi() {
    const d = Math.max(1, Math.min(14, Number(state.rangeDays) || 1));
    state.rangeDays = d;
    document.getElementById('f-days-range').value = String(d);
    document.getElementById('days-label').textContent = d === 1 ? '今天' : `近 ${d} 天`;
    document.getElementById('btn-days-1').classList.toggle('active', d === 1);
    document.getElementById('btn-days-2').classList.toggle('active', d === 2);
    document.getElementById('btn-days-3').classList.toggle('active', d === 3);
  }

  function permOf(platform, chatId) {
    const map = (state.permissions && state.permissions.permissions) || {};
    return map[`${platform}:${chatId}`] || 'read';
  }

  function normMatchName(s) {
    return String(s || '').replace(/[\u2800\s]+/g, '').toLowerCase();
  }

  function isReplyToMe(item) {
    const raw = String(item.cleaned.text || item.ev.text || '');
    if (raw.includes('回覆你的訊息') || raw.includes('回覆您的訊息') || /replied to your message|replied to you/i.test(raw)) {
      return true;
    }
    const q = parseQuotedReply(raw);
    if (!q || !q.target || !state.myNames.length) return false;
    const nt = normMatchName(q.target);
    return state.myNames.some(n => {
      const nn = normMatchName(n);
      return nn && (nt === nn || nt.includes(nn) || nn.includes(nt));
    });
  }

  function isMentioned(item) {
    const raw = String(item.cleaned.text || item.ev.text || '');
    if (Boolean(item.ev.mentioned || item.cleaned.mentioned || String(item.ev.text || '').includes('您已被標註'))) {
      return true;
    }
    if (state.myNames.length && raw.includes('@')) {
      const low = raw.toLowerCase();
      if (state.myNames.some(n => {
        const clean = String(n || '').trim().toLowerCase();
        return clean && low.includes('@' + clean);
      })) return true;
    }
    return isReplyToMe(item);
  }

  function canMergeSender(sender) {
    return Boolean(sender && sender !== 'preview' && sender !== 'unknown');
  }

  // Merge adjacent messages from the same real sender in the same chat.
  function groupConsecutive(items, enableMerge) {
    if (!enableMerge) return items.map(it => ({ items: [it] }));
    const groups = [];
    for (const it of items) {
      const prev = groups.length ? groups[groups.length - 1] : null;
      const pFirst = prev ? prev.items[0] : null;
      const sameSender = pFirst
        && canMergeSender(it.ev.sender)
        && pFirst.ev.platform === it.ev.platform
        && pFirst.ev.chat_id === it.ev.chat_id
        && pFirst.ev.sender === it.ev.sender;
      if (sameSender) prev.items.push(it);
      else groups.push({ items: [it] });
    }
    return groups;
  }

  function el(tag, cls, text) {
    const n = document.createElement(tag);
    if (cls) n.className = cls;
    if (text !== undefined && text !== null) n.textContent = String(text);
    return n;
  }

  function eventKey(ev) {
    return `${ev.platform}:${ev.chat_id}:${ev.message_id}`;
  }

  function statusOf(ev) {
    const s = state.states[eventKey(ev)];
    return s && s.status ? s.status : 'pending';
  }

  function isDateToken(s) {
    const t = String(s || '').trim();
    return t === '昨天' || t.startsWith('上午 ') || t.startsWith('下午 ') || /^\d{1,2}:\d{2}$/.test(t) || (t.endsWith('日') && t.includes('月'));
  }

  function normChat(s) {
    return String(s || '').trim().replace(/,\s*[\d,]+人$/, '').replace(/\s*\([\d,]+\)$/, '').trim();
  }

  function cleanEvent(ev) {
    if (ev.source === 'list_preview' && ev.platform === 'wechat') {
      const nc = normChat(ev.chat_name);
      const lines = String(ev.text || '').split(/\r?\n/).map(s => s.trim()).filter(Boolean);
      if (lines.length && normChat(lines[0]).toLowerCase() === nc.toLowerCase()) lines.shift();
      let time = ev.sent_at || '';
      if (lines.length) {
        const last = lines[lines.length - 1];
        if (isDateToken(last) || last.startsWith('星期') || /^\d{1,2}\/\d{1,2}$/.test(last)) {
          time = lines.pop();
        }
      }
      if (lines.length && /^\[.+[則条]\]$/.test(lines[0])) lines.shift();
      let sender = ev.sender || '';
      let body = lines.join('\n').trim();
      const idx = body.indexOf(': ');
      if (idx > 0 && idx <= 40) {
        sender = body.slice(0, idx).trim();
        body = body.slice(idx + 2).trim();
      }
      return { text: body || String(ev.text || '').trim(), time, mentioned: body.includes('@'), sender };
    }
    if (ev.source !== 'list_preview' || ev.platform !== 'line') {
      return { text: String(ev.text || '').trim(), time: ev.sent_at || '', mentioned: false };
    }
    const nc = normChat(ev.chat_name);
    const parts = String(ev.text || '').split(', ').map(s => s.trim()).filter(Boolean);
    let mentioned = false;
    if (parts.length && (normChat(parts[0]).toLowerCase() === nc.toLowerCase() || (nc.length >= 6 && parts[0].startsWith(nc)))) {
      parts.shift();
    }
    while (parts.length) {
      const last = parts[parts.length - 1];
      if (last === '您已被標註。' || last === '您已被標註') {
        mentioned = true;
        parts.pop();
      } else if (normChat(last).toLowerCase() === nc.toLowerCase()) {
        parts.pop();
      } else {
        break;
      }
    }
    let time = ev.sent_at || '';
    if (parts.length && isDateToken(parts[parts.length - 1])) {
      time = parts.pop();
    }
    while (parts.length > 1) {
      const first = parts[0].replace(/人$/, '').trim();
      if (first && /^[\d,]+$/.test(first)) parts.shift();
      else break;
    }
    return { text: parts.join(', ').trim() || String(ev.text || '').trim(), time, mentioned };
  }

  function isUiChromeNoise(ev, cleaned) {
    if (ev.platform !== 'wechat' || ev.source !== 'window') return false;
    const t = String(cleaned.text || '').trim();
    return t === '傳送' || t === '发送' || t === 'Send' || /^\([\d,]+\)$/.test(t);
  }

  // Deduplicate repeated list_preview snapshots (e.g. unread 17 -> 18) and prefer window events.
  function dedupEvents(rawEvents) {
    const map = new Map();
    for (const ev of rawEvents) {
      const cleaned = cleanEvent(ev);
      if (isUiChromeNoise(ev, cleaned)) continue;
      const dk = `${ev.platform}:${ev.chat_id}:${cleaned.text}`;
      const existing = map.get(dk);
      if (!existing) {
        map.set(dk, { ev, cleaned });
      } else {
        const curIsWindow = ev.source === 'window';
        const prevIsWindow = existing.ev.source === 'window';
        if (curIsWindow || (!prevIsWindow && (ev.sent_unix || 0) >= (existing.ev.sent_unix || 0))) {
          map.set(dk, { ev, cleaned });
        }
      }
    }
    return [...map.values()];
  }

  function fmtUnix(u) {
    if (!u) return '-';
    return new Date(u * 1000).toLocaleString('zh-TW');
  }

  function fmtCompactTime(u) {
    if (!u) return '-';
    const d = new Date(u * 1000);
    const pad = n => String(n).padStart(2, '0');
    return `${pad(d.getMonth() + 1)}/${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`;
  }

  function renderSummary() {
    const bar = document.getElementById('summary-bar');
    bar.replaceChildren();
    const cfg = state.config || {};
    const deduped = dedupEvents(state.events);
    const lineCnt = Number(cfg.line_whitelist_count || 0);
    const wechatCnt = Number(cfg.wechat_whitelist_count || 0);
    const groupCnt = lineCnt + wechatCnt;
    const pendingSug = deduped.filter(({ ev }) => permOf(ev.platform, ev.chat_id) !== 'hidden' && statusOf(ev) === 'pending' && state.suggestions[eventKey(ev)] && state.suggestions[eventKey(ev)].suggestion).length;
    const totalVisible = deduped.filter(({ ev }) => permOf(ev.platform, ev.chat_id) !== 'hidden').length;
    const done = deduped.filter(({ ev }) => statusOf(ev) === 'done').length;
    const pii = deduped.filter(({ ev }) => ev.pii_redacted).length;
    const ageSec = cfg.last_run_unix ? Math.max(0, Math.floor(Date.now()/1000 - cfg.last_run_unix)) : null;
    const stale = ageSec !== null && cfg.read_interval_sec && ageSec > cfg.read_interval_sec * 2;
    const hasWarn = (cfg.read_errors > 0 || stale);

    const lead = el('div', 'status-item');
    lead.title = hasWarn ? 'Daemon 狀態：注意 / 異常' : 'Daemon 狀態：正常';
    lead.appendChild(el('span', 's-label', '狀態'));
    const leadVal = el('span', hasWarn ? 's-val warn' : 's-val ok');
    leadVal.appendChild(el('span', hasWarn ? 'dot warn' : 'dot'));
    leadVal.appendChild(document.createTextNode(hasWarn ? '注意' : '正常'));
    lead.appendChild(leadVal);
    bar.appendChild(lead);

    const items = [
      ['加入聊天室', `${groupCnt}`, '', `LINE ${lineCnt} / WeChat ${wechatCnt}（含 1對1 與群組）`],
      ['待回覆 / 全部訊息', `${pendingSug}/${totalVisible}`, pendingSug > 0 ? 'warn' : 'ok', '前數：已給建議待回覆；後數：監看聊天室全部訊息'],
      ['已回復', `${done}`, 'ok', ''],
      ['已遮罩 PII', `${pii}`, '', 'daemon 累計遮罩數'],
      ['上次同步', fmtCompactTime(cfg.last_run_unix), '', fmtUnix(cfg.last_run_unix)],
    ];
    for (const [label, val, cls, tip] of items) {
      const item = el('div', 'status-item');
      if (tip) item.title = tip;
      item.appendChild(el('span', 's-label', label));
      item.appendChild(el('span', cls ? `s-val ${cls}` : 's-val', val));
      bar.appendChild(item);
    }
  }

  function renderChatFilter() {
    const sel = document.getElementById('f-chat');
    const prev = sel.value;
    const pf = state.platform;
    const chats = [...new Set(
      state.events
        .filter(e => !pf || e.platform === pf)
        .map(e => normChat(e.chat_name))
        .filter(Boolean)
    )].sort();
    sel.replaceChildren();
    sel.appendChild(el('option', '', '全部聊天室')).value = '';
    for (const c of chats) {
      const o = el('option', '', c);
      o.value = c;
      sel.appendChild(o);
    }
    sel.value = chats.includes(prev) ? prev : '';
  }

  async function setStatus(ev, newStatus) {
    const res = await fetch('/api/state', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        platform: ev.platform,
        chat_id: ev.chat_id,
        message_id: ev.message_id,
        status: newStatus,
        note: ''
      })
    });
    if (res.ok) {
      state.states[eventKey(ev)] = { status: newStatus, updated_unix: Math.floor(Date.now()/1000) };
      renderAll();
    } else {
      alert('更新狀態失敗');
    }
  }

  async function requestSuggestion(ev) {
    const res = await fetch('/api/request-suggestion', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        platform: ev.platform,
        chat_id: ev.chat_id,
        message_id: ev.message_id
      })
    });
    if (res.ok) {
      state.requested.add(eventKey(ev));
      renderAll();
    } else {
      alert('建立建議請求失敗');
    }
  }

  async function setGroupStatus(evs, newStatus) {
    for (const ev of evs) {
      const res = await fetch('/api/state', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          platform: ev.platform,
          chat_id: ev.chat_id,
          message_id: ev.message_id,
          status: newStatus,
          note: ''
        })
      });
      if (res.ok) {
        state.states[eventKey(ev)] = { status: newStatus, updated_unix: Math.floor(Date.now()/1000) };
      }
    }
    renderAll();
  }

  async function setPermission(platform, chatId, perm) {
    const res = await fetch('/api/permission', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ platform, chat_id: chatId, permission: perm })
    });
    if (res.ok) {
      if (!state.permissions.permissions) state.permissions.permissions = {};
      state.permissions.permissions[`${platform}:${chatId}`] = perm;
      renderAll();
    } else {
      alert('更新權限失敗');
    }
  }

  async function confirmAccount() {
    const res = await fetch('/api/account/confirm', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({})
    });
    if (res.ok) await refresh();
    else alert('確認帳號失敗');
  }

  // Parse LINE quoted reply format into { replier, target, quoted, reply } or null.
  function parseQuotedReply(line) {
    const s = String(line || '').trim();
    const m = s.match(/^(.*?)回覆(.+?)的訊息。\s*(.+?)的原始訊息：([\s\S]*?)。\s*回覆內容：([\s\S]*)$/);
    if (!m) return null;
    const cleanName = (n) => String(n || '').replace(/[\u2800\s]+$/g, '').trim();
    return {
      replier: cleanName(m[1]),
      target: cleanName(m[2] || m[3]),
      quoted: String(m[4] || '').trim(),
      reply: String(m[5] || '').trim()
    };
  }

  function appendMessageLines(container, lines) {
    const expanded = lines
      .flatMap(s => String(s || '').split(/\r?\n/))
      .map(s => s.trim())
      .filter(Boolean);
    for (const raw of expanded) {
      const entry = el('div', 'msg-entry');
      const q = parseQuotedReply(raw);
      if (q) {
        const qb = el('div', 'quote-box');
        if (q.target) qb.appendChild(el('span', 'q-author', `↩ ${q.target}：`));
        qb.appendChild(document.createTextNode(`"${q.quoted}"`));
        entry.appendChild(qb);
        const bodyText = q.replier ? `${q.replier}：${q.reply}` : q.reply;
        entry.appendChild(el('div', 'reply-line', bodyText));
      } else {
        entry.appendChild(el('div', 'reply-line', raw));
      }
      container.appendChild(entry);
    }
  }

  function makeCard(group, st, isMonitorView) {
    const list = group.items;
    const primary = list[0];
    const { ev, cleaned } = primary;
    const allEvs = list.map(x => x.ev);
    const anyMention = list.some(x => Boolean(x.ev.mentioned || x.cleaned.mentioned || String(x.ev.text || '').includes('您已被標註')) || (state.myNames.length && String(x.cleaned.text || '').includes('@') && state.myNames.some(n => String(x.cleaned.text || '').toLowerCase().includes('@' + String(n || '').trim().toLowerCase()))));
    const anyReplyToMe = list.some(isReplyToMe);
    const anyPii = list.some(x => x.ev.pii_redacted);
    const perm = permOf(ev.platform, ev.chat_id);

    const card = el('div', 'card');
    const head = el('div', 'card-head');
    const platLabel = ev.platform === 'wechat' ? 'WECHAT' : 'LINE';
    head.appendChild(el('span', `badge ${ev.platform === 'wechat' ? 'b-wechat' : 'b-line'}`, platLabel));
    head.appendChild(el('span', 'badge b-perm', perm));
    if (list.length > 1) head.appendChild(el('span', 'badge b-merge', `合併 ${list.length} 則`));
    if (anyMention) head.appendChild(el('span', 'badge b-mention', '@我'));
    if (anyReplyToMe) head.appendChild(el('span', 'badge b-mention', '回覆我'));
    if (list.some(matchesScamKeyword)) head.appendChild(el('span', 'badge b-scam', '疑似詐騙'));
    if (anyPii) head.appendChild(el('span', 'badge b-pii', 'PII 已遮罩'));
    if (st === 'done') head.appendChild(el('span', 'badge b-done', '已回復'));
    if (st === 'dismissed') head.appendChild(el('span', 'badge b-dismiss', '已略過'));

    const addMeta = (label, value) => {
      if (!value) return;
      const g = el('span', 'meta-group');
      g.appendChild(document.createTextNode(`${label}：`));
      g.appendChild(el('span', 'm-val', value));
      head.appendChild(g);
    };
    const senderLabel = displaySenderOf(primary);
    const times = [...new Set(list.map(x => x.cleaned.time).filter(Boolean))];
    const timeRange = times.length > 1 ? `${times[times.length - 1]} → ${times[0]}` : (times[0] || '');
    addMeta('聊天室名稱', ev.chat_name || '(未命名)');
    addMeta('發文者', senderLabel);
    addMeta('發文時間', timeRange);
    card.appendChild(head);

    const msgBox = el('div', 'msg-block');
    msgBox.appendChild(el('div', 'msg-label', `${platLabel} 訊息`));
    const lineList = list.length > 1
      ? list.slice().reverse().map(x => x.cleaned.text)
      : [cleaned.text];
    appendMessageLines(msgBox, lineList);
    card.appendChild(msgBox);

    const ek = eventKey(ev);
    const sugg = state.suggestions[ek];
    const aiBox = el('div', 'msg-block ai');
    aiBox.appendChild(el('div', 'msg-label', 'Muse AI 建議訊息'));
    if (sugg && sugg.suggestion) {
      if (sugg.reason) {
        aiBox.appendChild(el('div', 'muted-hint', `提醒：${sugg.reason}`));
      }
      aiBox.appendChild(el('div', 'card-body', sugg.suggestion));
      const bCopy = el('button', '', '複製建議');
      bCopy.style.marginTop = '8px';
      bCopy.addEventListener('click', () => navigator.clipboard && navigator.clipboard.writeText(sugg.suggestion));
      aiBox.appendChild(bCopy);
    } else if (state.requested.has(ek)) {
      aiBox.appendChild(el('div', 'muted-hint', '已建立請求給雲端 Muse（bridge/tasks），等待回寫 state/suggestions.jsonl。'));
    } else {
      const bSug = el('button', '', '產生 Muse AI 建議');
      bSug.addEventListener('click', () => requestSuggestion(ev));
      aiBox.appendChild(bSug);
      aiBox.appendChild(el('span', 'muted-hint', ' 透過 bridge 通知雲端 Muse（不含訊息全文）'));
    }
    card.appendChild(aiBox);

    const actions = el('div', 'card-actions');
    if (isMonitorView) {
      const alreadyQueued = state.requested.has(ek) || Boolean(sugg && sugg.suggestion);
      if (alreadyQueued) {
        const bAdded = el('button', '', '✓ 已加入 Muse.AI 建議回覆訊息');
        bAdded.disabled = true;
        bAdded.style.opacity = '0.6';
        bAdded.style.cursor = 'default';
        actions.appendChild(bAdded);
      } else {
        const bAdd = el('button', 'primary', 'Tick：加入 Muse.AI 建議回覆訊息');
        bAdd.addEventListener('click', () => requestSuggestion(ev));
        actions.appendChild(bAdd);
      }
      if (st === 'pending') {
        const bDis = el('button', '', '略過');
        bDis.addEventListener('click', () => setGroupStatus(allEvs, 'dismissed'));
        actions.appendChild(bDis);
      } else {
        const bUndo = el('button', '', '還原為待回覆');
        bUndo.addEventListener('click', () => setGroupStatus(allEvs, 'pending'));
        actions.appendChild(bUndo);
      }
    } else if (st === 'pending') {
      const lblTick = el('label', 'chk');
      const chkTick = document.createElement('input');
      chkTick.type = 'checkbox';
      chkTick.checked = state.ticked.has(ek);
      chkTick.addEventListener('change', () => {
        if (chkTick.checked) state.ticked.add(ek);
        else state.ticked.delete(ek);
        updateMuseBatchBtn();
      });
      lblTick.appendChild(chkTick);
      lblTick.appendChild(document.createTextNode('Tick 勾選（批次送出）'));
      const bDis = el('button', '', '略過');
      bDis.addEventListener('click', () => setGroupStatus(allEvs, 'dismissed'));
      actions.append(lblTick, bDis);
    } else {
      const bUndo = el('button', '', '還原為待回覆');
      bUndo.addEventListener('click', () => setGroupStatus(allEvs, 'pending'));
      actions.append(bUndo);
    }
    card.appendChild(actions);
    return card;
  }

  function updateMuseBatchBtn() {
    const b = document.getElementById('btn-muse-batch-done');
    if (b) b.textContent = `Tick 批次送出／標記完成（${state.ticked.size}）`;
  }

  function renderMemberFilter(scopedItems) {
    const members = [...new Set(scopedItems.map(displaySenderOf).filter(Boolean))].sort((a, b) => a.localeCompare(b, 'zh-Hant'));
    for (const m of [...state.selectedMembers]) {
      if (!members.includes(m)) state.selectedMembers.delete(m);
    }
    const btn = document.getElementById('btn-members');
    const selCount = state.selectedMembers.size;
    if (selCount === 0) btn.textContent = '成員：全部';
    else if (selCount === 1) btn.textContent = `成員：${[...state.selectedMembers][0]}`;
    else btn.textContent = `成員：已選 ${selCount} 人`;
    btn.classList.toggle('active', selCount > 0);

    const listBox = document.getElementById('member-list');
    listBox.replaceChildren();
    const q = (state.memberQuery || '').trim().toLowerCase();
    const shown = q ? members.filter(m => m.toLowerCase().includes(q)) : members;
    if (!shown.length) {
      listBox.appendChild(el('span', 'muted-hint', '無符合成員'));
      return;
    }
    for (const name of shown) {
      const lbl = el('label', 'member-opt');
      const chk = document.createElement('input');
      chk.type = 'checkbox';
      chk.checked = state.selectedMembers.has(name);
      chk.addEventListener('change', () => {
        if (chk.checked) state.selectedMembers.add(name);
        else state.selectedMembers.delete(name);
        renderLists();
      });
      lbl.appendChild(chk);
      lbl.appendChild(document.createTextNode(name));
      listBox.appendChild(lbl);
    }
  }

  function renderLists() {
    const pf = state.platform;
    const cf = document.getElementById('f-chat').value;
    const mode = document.getElementById('f-pii').value;
    const enableMerge = document.getElementById('f-merge').checked;
    const days = state.rangeDays;

    const deduped = dedupEvents(state.events).slice().reverse();
    const baseScoped = deduped.filter((item) => {
      const { ev } = item;
      if (permOf(ev.platform, ev.chat_id) === 'hidden') return false;
      if (pf && ev.platform !== pf) return false;
      if (cf && normChat(ev.chat_name) !== cf) return false;
      if (!inDateRange(ev, days)) return false;
      if (mode === '1' && !ev.pii_redacted) return false;
      if (mode === 'mention' && !isMentioned(item)) return false;
      return true;
    });
    renderMemberFilter(baseScoped);
    const visibleTodos = state.selectedMembers.size
      ? baseScoped.filter(item => state.selectedMembers.has(displaySenderOf(item)))
      : baseScoped;
    const groups = groupConsecutive(visibleTodos, enableMerge);
    document.getElementById('count-info').textContent = enableMerge
      ? `顯示 ${groups.length} 張（共 ${visibleTodos.length} 則）`
      : `顯示 ${visibleTodos.length} 則（已去重）`;
    const tBox = document.getElementById('todo-list');
    tBox.replaceChildren();
    if (!groups.length) tBox.appendChild(el('div', 'empty', '目前沒有符合條件的訊息'));
    else groups.forEach(g => tBox.appendChild(makeCard(g, statusOf(g.items[0].ev), true)));

    const museItems = deduped.filter(({ ev }) => {
      if (permOf(ev.platform, ev.chat_id) === 'hidden') return false;
      if (statusOf(ev) !== 'pending') return false;
      const sg = state.suggestions[eventKey(ev)];
      return Boolean(sg && sg.suggestion);
    });
    const tabMuseBtn = document.getElementById('tab-muse');
    tabMuseBtn.textContent = museItems.length > 0
      ? `Muse.AI 建議回覆訊息 (${museItems.length})`
      : 'Muse.AI 建議回覆訊息';
    const mBox = document.getElementById('muse-list');
    mBox.replaceChildren();
    if (!museItems.length) {
      mBox.appendChild(el('div', 'empty', '目前尚無雲端 Muse 整理出的建議回覆。可先切到「全部訊息」按 Tick 加入建議清單，或等待雲端 Muse 讀完上下文後回寫 state/suggestions.jsonl。'));
    } else {
      museItems.forEach(item => mBox.appendChild(makeCard({ items: [item] }, 'pending', false)));
    }

    const validMuseKeys = new Set(museItems.map(it => eventKey(it.ev)));
    for (const k of [...state.ticked]) {
      if (!validMuseKeys.has(k)) state.ticked.delete(k);
    }
    updateMuseBatchBtn();
    const doneItems = deduped.filter(({ ev }) => statusOf(ev) !== 'pending' && permOf(ev.platform, ev.chat_id) !== 'hidden');
    const doneGroups = groupConsecutive(doneItems, enableMerge);
    const dBox = document.getElementById('done-list');
    dBox.replaceChildren();
    if (!doneGroups.length) dBox.appendChild(el('div', 'empty', '尚無已回復或已略過的紀錄'));
    else doneGroups.forEach(g => dBox.appendChild(makeCard(g, statusOf(g.items[0].ev), false)));
  }

  async function persistMyNames(list) {
    const res = await fetch('/api/my-names', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ names: list.join(',') })
    });
    if (res.ok) {
      const data = await res.json();
      state.myNames = data.my_names || [];
      renderAll();
    } else {
      alert('更新顯示名稱失敗');
    }
  }

  function addMyName() {
    const inp = document.getElementById('inp-my-names');
    const parts = String(inp.value || '').split(/[,，\n]/).map(s => s.trim()).filter(Boolean);
    if (!parts.length) return alert('請輸入顯示名稱');
    const next = [...(state.myNames || [])];
    for (const p of parts) {
      if (!next.some(x => x.toLowerCase() === p.toLowerCase())) next.push(p);
    }
    inp.value = '';
    persistMyNames(next);
  }

  function removeMyName(target) {
    const next = (state.myNames || []).filter(x => x !== target);
    persistMyNames(next);
  }

  function renderMyNames() {
    const box = document.getElementById('my-names-list');
    box.replaceChildren();
    const list = state.myNames || [];
    if (!list.length) {
      box.appendChild(el('span', 'muted-hint', '尚未新增任何顯示名稱'));
      return;
    }
    for (const name of list) {
      const tag = el('span', 'name-tag');
      tag.appendChild(document.createTextNode(name));
      const bDel = el('button', '', '×');
      bDel.type = 'button';
      bDel.title = `移除 ${name}`;
      bDel.addEventListener('click', () => removeMyName(name));
      tag.appendChild(bDel);
      box.appendChild(tag);
    }
  }

  function renderPermissions() {
    const as = document.getElementById('acct-status');
    const ac = state.account || {};
    as.textContent = ac.can_send
      ? '正常（目前帳號指紋已驗證，允許依權限代發）'
      : `已自動停送（${ac.error_code || 'account_mismatch'}）— 請確認目前登入帳號後點「重新確認目前帳號」`;
    as.className = ac.can_send ? 'ok' : 'warn';

    const tb = document.getElementById('perm-table');
    tb.replaceChildren();
    const seen = new Map();
    for (const ev of state.events) {
      const k = `${ev.platform}:${ev.chat_id}`;
      if (!seen.has(k)) seen.set(k, { platform: ev.platform, chat_id: ev.chat_id, chat_name: ev.chat_name || ev.chat_id });
    }
    const permOpts = [
      ['hidden', 'hidden（不讀不顯示）'],
      ['read', 'read（只讀提醒，不代發）'],
      ['confirm', 'confirm（產生建議，你按送出才代發）'],
      ['auto', 'auto（自動產生建議、自動送出，不需要你按）'],
    ];
    for (const chat of seen.values()) {
      const tr = document.createElement('tr');
      const tdName = el('td', '', `${chat.platform.toUpperCase()} · ${chat.chat_name}`);
      tdName.style.width = 'auto';
      tr.appendChild(tdName);
      const tdSel = document.createElement('td');
      const sel = document.createElement('select');
      const cur = permOf(chat.platform, chat.chat_id);
      for (const [val, label] of permOpts) {
        const o = el('option', '', label);
        o.value = val;
        if (val === cur) o.selected = true;
        sel.appendChild(o);
      }
      sel.addEventListener('change', () => setPermission(chat.platform, chat.chat_id, sel.value));
      tdSel.appendChild(sel);
      tr.appendChild(tdSel);
      tb.appendChild(tr);
    }

    const sb = document.getElementById('sendlog-table');
    sb.replaceChildren();
    const logs = state.sendLogs || [];
    if (!logs.length) {
      const tr = document.createElement('tr');
      tr.appendChild(el('td', '', '尚無送出紀錄'));
      sb.appendChild(tr);
    } else {
      for (const l of logs) {
        const tr = document.createElement('tr');
        const td1 = el('td', '', `${l.command_id || '-'} · ${l.status || '-'}${l.error_code ? ' [' + l.error_code + ']' : ''}`);
        td1.style.width = '420px';
        tr.appendChild(td1);
        tr.appendChild(el('td', '', l.reason || '-'));
        sb.appendChild(tr);
      }
    }
  }

  async function mutateChatConfig(action, list, name) {
    const res = await fetch('/api/chats', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ action, list, name })
    });
    if (res.ok) {
      await refresh();
    } else {
      alert('更新聊天室設定失敗');
    }
  }

  function renderChatConfig() {
    const tb = document.getElementById('chat-cfg-table');
    tb.replaceChildren();
    const cc = state.chatConfig || {};
    const rows = [
      ['line', 'LINE 白名單', cc.env_line || [], cc.line_extra || []],
      ['wechat', 'WeChat 白名單', cc.env_wechat || [], cc.wechat_extra || []],
      ['blacklist', '黑名單', cc.env_blacklist || [], cc.blacklist_extra || []],
    ];
    let count = 0;
    for (const [kind, label, envItems, extraItems] of rows) {
      for (const name of envItems) {
        count++;
        const tr = document.createElement('tr');
        tr.appendChild(el('td', '', `${label}（.env）`));
        tr.appendChild(el('td', '', name));
        tb.appendChild(tr);
      }
      for (const name of extraItems) {
        count++;
        const tr = document.createElement('tr');
        tr.appendChild(el('td', '', `${label}（本頁新增）`));
        const td = document.createElement('td');
        td.style.display = 'flex';
        td.style.alignItems = 'center';
        td.style.justifyContent = 'space-between';
        td.style.gap = '8px';
        td.appendChild(el('span', '', name));
        const bDel = el('button', '', '移除');
        bDel.addEventListener('click', () => mutateChatConfig('remove', kind, name));
        td.appendChild(bDel);
        tr.appendChild(td);
        tb.appendChild(tr);
      }
    }
    if (!count) {
      const tr = document.createElement('tr');
      tr.appendChild(el('td', '', '尚未設定任何聊天室'));
      tb.appendChild(tr);
    }
  }

  async function saveScamGuard(patch) {
    const body = { ...patch };
    if (Array.isArray(body.keywords)) {
      body.keywords_joined = body.keywords.join('\n');
      delete body.keywords;
    }
    const res = await fetch('/api/scam-guard', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body)
    });
    if (res.ok) {
      const data = await res.json();
      state.scamGuard = data.scam_guard || state.scamGuard;
      renderAll();
    } else {
      alert('更新詐騙防範設定失敗');
    }
  }

  function renderScamGuard() {
    const sg = state.scamGuard || {};
    document.getElementById('chk-scam-enabled').checked = Boolean(sg.enabled);
    document.getElementById('chk-scam-muse').checked = sg.muse_judge !== false;
    const inpReply = document.getElementById('inp-scam-reply');
    if (document.activeElement !== inpReply) {
      inpReply.value = sg.reply_text || '';
    }
    const box = document.getElementById('scam-kw-list');
    box.replaceChildren();
    const kws = Array.isArray(sg.keywords) ? sg.keywords : [];
    if (!kws.length) {
      box.appendChild(el('span', 'muted-hint', '尚未新增關鍵字規則'));
      return;
    }
    for (const kw of kws) {
      const tag = el('span', 'name-tag');
      tag.style.background = '#ef444422';
      tag.style.color = '#fca5a5';
      tag.style.borderColor = '#ef444455';
      tag.appendChild(document.createTextNode(kw));
      const bDel = el('button', '', '×');
      bDel.type = 'button';
      bDel.title = `移除 ${kw}`;
      bDel.addEventListener('click', () => {
        saveScamGuard({ keywords: kws.filter(x => x !== kw) });
      });
      tag.appendChild(bDel);
      box.appendChild(tag);
    }
  }

  function renderConfig() {
    renderMyNames();
    renderChatConfig();
    renderScamGuard();
    const tb = document.getElementById('cfg-table');
    tb.replaceChildren();
    const cfg = state.config || {};
    const keys = [
      ['daemon_version', 'Daemon 版本'],
      ['dry_run', '預覽模式（DRY_RUN）'],
      ['read_interval_sec', 'Daemon 讀取間隔（秒）'],
      ['muse_analyze_interval_sec', 'Muse 批次分析間隔（秒）'],
      ['retention_days', '本機保留天數（RETENTION_DAYS）'],
      ['line_whitelist_count', 'LINE 白名單數量'],
      ['wechat_whitelist_count', 'WeChat 白名單數量'],
      ['blacklist_count', '黑名單數量'],
      ['pii_guardrail_enabled', 'PII Guardrail 總開關'],
      ['pii_mask_otp', '遮罩 OTP 驗證碼'],
      ['pii_mask_secrets', '遮罩密碼 / Token'],
      ['pii_mask_id', '遮罩身分證號'],
      ['pii_mask_card', '遮罩信用卡號（Luhn）'],
      ['pii_mask_phone', '遮罩手機號碼'],
      ['pii_mask_email', '遮罩 Email'],
      ['line_file_count', 'LINE 資料檔（.edb）'],
      ['wechat_file_count', 'WeChat 資料檔（.db）'],
      ['read_errors', '讀取錯誤數'],
      ['uia_errors', 'UIA 錯誤數'],
      ['truncated', '盤點是否截斷（depth > 6）'],
      ['events_seen_total', '去重索引總數'],
      ['send_enabled', '代發總開關（SEND_ENABLED）'],
      ['account_verified', '帳號守衛驗證（Account Guard）'],
      ['mcp_enabled', '本機 MCP Server（MCP_ENABLED）'],
      ['mcp_port', 'MCP 連接埠（127.0.0.1）'],
      ['cleaned_expired_files', '上次清理過期檔數'],
    ];
    for (const [k, label] of keys) {
      const tr = document.createElement('tr');
      tr.appendChild(el('td', '', label));
      tr.appendChild(el('td', '', cfg[k] !== undefined ? String(cfg[k]) : '-'));
      tb.appendChild(tr);
    }
  }

  function renderAll() {
    renderSummary();
    renderChatFilter();
    renderLists();
    renderPermissions();
    renderConfig();
  }

  async function refresh() {
    const [sRes, eRes] = await Promise.all([fetch('/api/status'), fetch('/api/events')]);
    const s = await sRes.json();
    const e = await eRes.json();
    state.config = s.config || {};
    state.inventory = s.inventory || {};
    state.events = e.events || [];
    state.states = e.states || {};
    state.suggestions = e.suggestions || {};
    state.requested = new Set(e.requested || []);
    state.permissions = e.permissions || {};
    state.account = e.account || {};
    state.sendLogs = e.send_logs || [];
    state.myNames = Array.isArray(e.my_names) ? e.my_names : [];
    state.chatConfig = e.chat_config || {};
    state.scamGuard = e.scam_guard || state.scamGuard;
    renderAll();
  }

  for (const id of ['tab-muse', 'tab-todo', 'tab-done', 'tab-perm', 'tab-cfg']) {
    document.getElementById(id).addEventListener('click', (ev) => {
      const tab = ev.currentTarget.dataset.tab;
      state.tab = tab;
      document.querySelectorAll('nav button[data-tab]').forEach(b => b.classList.toggle('active', b.dataset.tab === tab));
      document.getElementById('panel-muse').classList.toggle('hidden', tab !== 'muse');
      document.getElementById('panel-todo').classList.toggle('hidden', tab !== 'todo');
      document.getElementById('panel-done').classList.toggle('hidden', tab !== 'done');
      document.getElementById('panel-perm').classList.toggle('hidden', tab !== 'perm');
      document.getElementById('panel-cfg').classList.toggle('hidden', tab !== 'cfg');
    });
  }
  document.querySelectorAll('#f-platform-btns .plat-btn').forEach(btn => {
    btn.addEventListener('click', (ev) => {
      const p = ev.currentTarget.dataset.platform || '';
      state.platform = p;
      document.querySelectorAll('#f-platform-btns .plat-btn').forEach(b => b.classList.toggle('active', (b.dataset.platform || '') === p));
      renderChatFilter();
      renderLists();
    });
  });
  ['f-chat', 'f-pii', 'f-merge'].forEach(id => document.getElementById(id).addEventListener('change', renderLists));
  document.getElementById('btn-days-1').addEventListener('click', () => {
    state.rangeDays = 1;
    updateDateFilterUi();
    renderLists();
  });
  document.getElementById('btn-days-2').addEventListener('click', () => {
    state.rangeDays = 2;
    updateDateFilterUi();
    renderLists();
  });
  document.getElementById('btn-days-3').addEventListener('click', () => {
    state.rangeDays = 3;
    updateDateFilterUi();
    renderLists();
  });
  document.getElementById('f-days-range').addEventListener('input', (ev) => {
    state.rangeDays = Number(ev.currentTarget.value) || 1;
    updateDateFilterUi();
    renderLists();
  });
  updateDateFilterUi();
  document.getElementById('btn-members').addEventListener('click', (ev) => {
    ev.stopPropagation();
    document.getElementById('member-panel').classList.toggle('hidden');
  });
  document.getElementById('member-panel').addEventListener('click', (ev) => ev.stopPropagation());
  document.addEventListener('click', () => {
    document.getElementById('member-panel').classList.add('hidden');
  });
  document.getElementById('inp-member-search').addEventListener('input', (ev) => {
    state.memberQuery = ev.currentTarget.value || '';
    renderLists();
  });
  document.getElementById('btn-members-clear').addEventListener('click', () => {
    state.selectedMembers.clear();
    renderLists();
  });
  document.getElementById('btn-confirm-acct').addEventListener('click', confirmAccount);
  document.getElementById('btn-save-my-names').addEventListener('click', addMyName);
  document.getElementById('inp-my-names').addEventListener('keydown', (ev) => {
    if (ev.key === 'Enter') {
      ev.preventDefault();
      addMyName();
    }
  });
  document.getElementById('btn-add-chat').addEventListener('click', () => {
    const kind = document.getElementById('sel-add-list').value;
    const inp = document.getElementById('inp-add-chat');
    const name = inp.value.trim();
    if (!name) return alert('請輸入聊天室名稱');
    inp.value = '';
    mutateChatConfig('add', kind, name);
  });
  document.getElementById('chk-scam-enabled').addEventListener('change', (ev) => {
    saveScamGuard({ enabled: ev.currentTarget.checked });
  });
  document.getElementById('chk-scam-muse').addEventListener('change', (ev) => {
    saveScamGuard({ muse_judge: ev.currentTarget.checked });
  });
  document.getElementById('btn-save-scam-reply').addEventListener('click', () => {
    const val = document.getElementById('inp-scam-reply').value.trim();
    if (!val) return alert('回覆文字不可為空');
    saveScamGuard({ reply_text: val });
  });
  const addScamKw = () => {
    const inp = document.getElementById('inp-scam-kw');
    const parts = String(inp.value || '').split(/[,，\n]/).map(s => s.trim()).filter(Boolean);
    if (!parts.length) return alert('請輸入關鍵字');
    const next = [...((state.scamGuard && state.scamGuard.keywords) || [])];
    for (const p of parts) {
      if (!next.some(x => x.toLowerCase() === p.toLowerCase())) next.push(p);
    }
    inp.value = '';
    saveScamGuard({ keywords: next });
  };
  document.getElementById('btn-add-scam-kw').addEventListener('click', addScamKw);
  document.getElementById('inp-scam-kw').addEventListener('keydown', (ev) => {
    if (ev.key === 'Enter') {
      ev.preventDefault();
      addScamKw();
    }
  });
  document.getElementById('btn-refresh').addEventListener('click', refresh);
  document.getElementById('btn-muse-select-all').addEventListener('click', () => {
    const deduped = dedupEvents(state.events);
    for (const { ev } of deduped) {
      if (permOf(ev.platform, ev.chat_id) !== 'hidden' && statusOf(ev) === 'pending') {
        const sg = state.suggestions[eventKey(ev)];
        if (sg && sg.suggestion) state.ticked.add(eventKey(ev));
      }
    }
    renderLists();
  });
  document.getElementById('btn-muse-clear').addEventListener('click', () => {
    state.ticked.clear();
    renderLists();
  });
  document.getElementById('btn-muse-batch-done').addEventListener('click', async () => {
    if (!state.ticked.size) return alert('請先 Tick 勾選要處理的建議回覆');
    const deduped = dedupEvents(state.events);
    const targets = deduped.filter(({ ev }) => state.ticked.has(eventKey(ev))).map(x => x.ev);
    if (!targets.length) return;
    await setGroupStatus(targets, 'done');
    state.ticked.clear();
    updateMuseBatchBtn();
  });

  refresh();
  setInterval(refresh, 15000);
})();
</script>
</body>
</html>
"##;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_json_string_fields() {
        let s = r#"{"platform":"line","chat_id":"abc","note":"a\"b\nc","replied_at":null}"#;
        assert_eq!(extract_json_str(s, "platform").as_deref(), Some("line"));
        assert_eq!(extract_json_str(s, "note").as_deref(), Some("a\"b\nc"));
        assert_eq!(extract_json_str(s, "replied_at"), None);
    }

    #[test]
    fn html_has_no_inner_html_sink() {
        assert!(!INDEX_HTML.contains("innerHTML"));
        assert!(!INDEX_HTML.contains("outerHTML"));
        assert!(!INDEX_HTML.contains("document.write"));
    }
}
