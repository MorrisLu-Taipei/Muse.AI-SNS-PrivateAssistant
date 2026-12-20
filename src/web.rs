//! Local SNS 專區 Web UI (`http://127.0.0.1:8787`) — pure std TcpListener, zero extra crates.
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
pub const DEFAULT_PORT: u16 = 8787;

#[derive(Clone)]
pub struct UiPaths {
    pub events_dir: PathBuf,
    pub status_dir: PathBuf,
    pub state_dir: PathBuf,
}

impl UiPaths {
    pub fn from_config(cfg: &crate::Config) -> Self {
        if cfg.dry_run {
            Self {
                events_dir: PathBuf::from("outbox").join("events-preview"),
                status_dir: PathBuf::from("outbox"),
                state_dir: PathBuf::from("state"),
            }
        } else {
            let inbox = PathBuf::from(&cfg.inbox_dir);
            let state_dir = inbox
                .parent()
                .map(|p| p.join("state"))
                .unwrap_or_else(|| PathBuf::from("state"));
            Self {
                events_dir: inbox.join("events"),
                status_dir: inbox.join("status"),
                state_dir,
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
            let resp = format!("{{\"events\":[{events_json}],\"states\":{states_json}}}");
            send_resp(&mut stream, "200 OK", "application/json; charset=utf-8", resp.as_bytes())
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
    // Read latest up to 7 daily files, newest lines capped at 500
    let start = files.len().saturating_sub(7);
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
    let slice_start = lines.len().saturating_sub(500);
    lines[slice_start..].join(",")
}

/// Read state/state.jsonl and return map { "platform:chat_id:message_id": { ...latest } }
fn collect_states_json(state_dir: &Path) -> String {
    let state_file = state_dir.join("state.jsonl");
    let Ok(text) = fs::read_to_string(&state_file) else {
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

const INDEX_HTML: &str = r#"<!doctype html>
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
  .grid { display:grid; grid-template-columns:repeat(auto-fit,minmax(190px,1fr)); gap:12px; margin-bottom:18px; }
  .stat { background:var(--card); border:1px solid var(--line); border-radius:12px; padding:14px; }
  .stat .label { color:var(--muted); font-size:12px; margin-bottom:6px; }
  .stat .val { font-size:20px; font-weight:700; }
  .badge { display:inline-block; padding:2px 8px; border-radius:999px; font-size:11px; font-weight:600; margin-right:6px; }
  .b-line { background:#06c75522; color:#4ade80; border:1px solid #06c75555; }
  .b-wechat { background:#07c16022; color:#34d399; border:1px solid #07c16055; }
  .b-pii { background:#f59e0b22; color:#fbbf24; border:1px solid #f59e0b55; }
  .b-done { background:#22c55e22; color:#86efac; }
  .b-dismiss { background:#64748b22; color:#cbd5e1; }
  .toolbar { display:flex; gap:8px; flex-wrap:wrap; margin-bottom:14px; align-items:center; }
  .card { background:var(--card); border:1px solid var(--line); border-radius:12px; padding:14px 16px; margin-bottom:10px; }
  .card-head { display:flex; justify-content:space-between; gap:8px; flex-wrap:wrap; margin-bottom:8px; font-size:13px; color:var(--muted); }
  .card-body { white-space:pre-wrap; word-break:break-word; font-size:14px; line-height:1.55; margin:8px 0; }
  .card-actions { display:flex; gap:8px; flex-wrap:wrap; align-items:center; margin-top:10px; }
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
    <button id="tab-todo" class="active" data-tab="todo">待回覆 TODO</button>
    <button id="tab-done" data-tab="done">已回復 / 歷史</button>
    <button id="tab-cfg" data-tab="cfg">設定與健康狀態</button>
    <button id="btn-refresh">重新整理</button>
    <a class="author" href="https://morrislu-ai.tigerai.workers.dev/" target="_blank" rel="noopener noreferrer">作者介紹</a>
  </nav>
</header>
<main>
  <section class="grid" id="summary-grid"></section>

  <section id="panel-todo">
    <div class="toolbar">
      <select id="f-platform">
        <option value="">全部平台</option>
        <option value="line">LINE</option>
        <option value="wechat">WeChat</option>
      </select>
      <select id="f-chat"><option value="">全部聊天室</option></select>
      <select id="f-pii">
        <option value="">全部訊息</option>
        <option value="1">僅看已遮罩 PII</option>
      </select>
      <span id="count-info" style="color:var(--muted);font-size:13px;margin-left:auto"></span>
    </div>
    <div id="todo-list"></div>
  </section>

  <section id="panel-done" class="hidden">
    <div id="done-list"></div>
  </section>

  <section id="panel-cfg" class="hidden">
    <div class="card"><table class="kv" id="cfg-table"></table></div>
  </section>
</main>
<script>
(() => {
  let state = { config: {}, inventory: {}, events: [], states: {}, tab: 'todo' };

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

  function fmtUnix(u) {
    if (!u) return '-';
    return new Date(u * 1000).toLocaleString('zh-TW');
  }

  function renderSummary() {
    const g = document.getElementById('summary-grid');
    g.replaceChildren();
    const cfg = state.config || {};
    const pending = state.events.filter(e => statusOf(e) === 'pending').length;
    const done = state.events.filter(e => statusOf(e) === 'done').length;
    const pii = state.events.filter(e => e.pii_redacted).length;
    const ageSec = cfg.last_run_unix ? Math.max(0, Math.floor(Date.now()/1000 - cfg.last_run_unix)) : null;
    const stale = ageSec !== null && cfg.read_interval_sec && ageSec > cfg.read_interval_sec * 2;
    const healthText = (cfg.read_errors > 0 || stale) ? '注意 / 異常' : '正常';
    const healthCls = (cfg.read_errors > 0 || stale) ? 'warn' : 'ok';

    const items = [
      ['Daemon 狀態', healthText, healthCls],
      ['待回覆 TODO', String(pending), pending > 0 ? 'warn' : 'ok'],
      ['已回復', String(done), 'ok'],
      ['已遮罩 PII', String(pii), ''],
      ['模式 / 保留', `${cfg.dry_run ? 'DRY_RUN 預覽' : '正式 inbox'} / ${cfg.retention_days ?? '-'} 天`, ''],
      ['上次執行', fmtUnix(cfg.last_run_unix), ''],
    ];
    for (const [label, val, cls] of items) {
      const box = el('div', 'stat');
      box.appendChild(el('div', 'label', label));
      box.appendChild(el('div', `val ${cls}`, val));
      g.appendChild(box);
    }
  }

  function renderChatFilter() {
    const sel = document.getElementById('f-chat');
    const prev = sel.value;
    const chats = [...new Set(state.events.map(e => e.chat_name).filter(Boolean))].sort();
    sel.replaceChildren();
    sel.appendChild(el('option', '', '全部聊天室')).value = '';
    for (const c of chats) {
      const o = el('option', '', c);
      o.value = c;
      sel.appendChild(o);
    }
    sel.value = prev;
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

  function makeCard(ev, st) {
    const card = el('div', 'card');
    const head = el('div', 'card-head');
    const left = el('div');
    left.appendChild(el('span', `badge ${ev.platform === 'wechat' ? 'b-wechat' : 'b-line'}`, ev.platform.toUpperCase()));
    if (ev.pii_redacted) {
      const types = Array.isArray(ev.redacted_types) ? ev.redacted_types.join(',') : '';
      left.appendChild(el('span', 'badge b-pii', `PII 已遮罩 ${types}`));
    }
    if (st === 'done') left.appendChild(el('span', 'badge b-done', '已回復'));
    if (st === 'dismissed') left.appendChild(el('span', 'badge b-dismiss', '已略過'));
    left.appendChild(el('strong', '', ev.chat_name || '(未命名)'));
    head.appendChild(left);
    head.appendChild(el('span', '', `${ev.sender || ''} · ${ev.sent_at || ''} · ${ev.source || ''}`));
    card.appendChild(head);
    card.appendChild(el('div', 'card-body', ev.text || ''));

    const actions = el('div', 'card-actions');
    if (st === 'pending') {
      const bDone = el('button', 'primary', '✓ 打勾（已回復）');
      bDone.addEventListener('click', () => setStatus(ev, 'done'));
      const bDis = el('button', '', '略過');
      bDis.addEventListener('click', () => setStatus(ev, 'dismissed'));
      actions.append(bDone, bDis);
    } else {
      const bUndo = el('button', '', '還原為待回覆');
      bUndo.addEventListener('click', () => setStatus(ev, 'pending'));
      actions.append(bUndo);
    }
    card.appendChild(actions);
    return card;
  }

  function renderLists() {
    const pf = document.getElementById('f-platform').value;
    const cf = document.getElementById('f-chat').value;
    const piiOnly = document.getElementById('f-pii').value === '1';

    const todos = state.events.slice().reverse().filter(ev => {
      if (statusOf(ev) !== 'pending') return false;
      if (pf && ev.platform !== pf) return false;
      if (cf && ev.chat_name !== cf) return false;
      if (piiOnly && !ev.pii_redacted) return false;
      return true;
    });
    document.getElementById('count-info').textContent = `顯示 ${todos.length} 則`;
    const tBox = document.getElementById('todo-list');
    tBox.replaceChildren();
    if (!todos.length) tBox.appendChild(el('div', 'empty', '目前沒有符合條件的待回覆訊息'));
    else todos.forEach(ev => tBox.appendChild(makeCard(ev, 'pending')));

    const doneItems = state.events.slice().reverse().filter(ev => statusOf(ev) !== 'pending');
    const dBox = document.getElementById('done-list');
    dBox.replaceChildren();
    if (!doneItems.length) dBox.appendChild(el('div', 'empty', '尚無已回復或已略過的紀錄'));
    else doneItems.forEach(ev => dBox.appendChild(makeCard(ev, statusOf(ev))));
  }

  function renderConfig() {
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
    renderAll();
  }

  for (const id of ['tab-todo', 'tab-done', 'tab-cfg']) {
    document.getElementById(id).addEventListener('click', (ev) => {
      const tab = ev.currentTarget.dataset.tab;
      state.tab = tab;
      document.querySelectorAll('nav button[data-tab]').forEach(b => b.classList.toggle('active', b.dataset.tab === tab));
      document.getElementById('panel-todo').classList.toggle('hidden', tab !== 'todo');
      document.getElementById('panel-done').classList.toggle('hidden', tab !== 'done');
      document.getElementById('panel-cfg').classList.toggle('hidden', tab !== 'cfg');
    });
  }
  ['f-platform', 'f-chat', 'f-pii'].forEach(id => document.getElementById(id).addEventListener('change', renderLists));
  document.getElementById('btn-refresh').addEventListener('click', refresh);

  refresh();
  setInterval(refresh, 15000);
})();
</script>
</body>
</html>
"#;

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
