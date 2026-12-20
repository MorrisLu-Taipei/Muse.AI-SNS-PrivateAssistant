//! Optional loopback-only local MCP HTTP server (`http://127.0.0.1:18899/mcp`).
//!
//! Pure Rust `std` only — zero extra crates, zero `unsafe`, zero secrets, zero outbound network.
//! Implements JSON-RPC 2.0 MCP protocol (`2024-11-05`) with strict read/write permission boundaries:
//! - Strictly binds to `127.0.0.1:{port}` only.
//! - Enforces `Host`, `Origin` (when present), `Content-Type: application/json`, 64 KiB body cap,
//!   header count/size bounds, and 5-second read timeout.
//! - Exposes ONLY 5 tools: `list_targets`, `query_target_messages`, `list_active_chats`,
//!   `get_status`, and `request_send`.
//! - EXPLICITLY provides NO tool to modify `state/chat-permissions.json` or disable PII guardrails.
//! - Never spoofs `"user_click"`: `auto` sends are queued with `approved_by: "mcp_auto_permission"`
//!   so `sender.rs` can independently verify chat permission before honoring them.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const DEFAULT_MCP_PORT: u16 = 18899;
pub const MCP_SERVER_NAME: &str = "private-sns-mcp";
pub const MCP_SERVER_VERSION: &str = "0.5.0";
pub const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

const MAX_BODY_BYTES: usize = 64 * 1024;
const MAX_HEADER_LINES: usize = 64;
const MAX_HEADER_LINE_BYTES: usize = 8 * 1024;
const MAX_JSON_DEPTH: usize = 32;
const MAX_EVENT_FILES: usize = 14;
const MAX_QUERY_LIMIT: usize = 50;
const DEFAULT_QUERY_LIMIT: usize = 20;
const MAX_KEYWORD_CHARS: usize = 200;
const MAX_CHAT_NAME_CHARS: usize = 200;
const MAX_TEXT_CHARS: usize = 2_000;
const MAX_QUOTE_CHARS: usize = 500;
const SEND_TTL_SECS: u64 = 300;
const READ_TIMEOUT_SECS: u64 = 5;

const ERR_PARSE: i64 = -32700;
const ERR_INVALID_REQUEST: i64 = -32600;
const ERR_METHOD_NOT_FOUND: i64 = -32601;
const ERR_INVALID_PARAMS: i64 = -32602;
const ERR_PERMISSION_DENIED: i64 = -32003;
const ERR_IO_FAILURE: i64 = -32000;

static REQUEST_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug)]
pub struct McpPaths {
    pub events_dir: PathBuf,
    pub status_dir: PathBuf,
    pub state_dir: PathBuf,
    pub queue_dir: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpDispatch {
    Reply(String),
    Accepted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChatPermission {
    Hidden,
    Read,
    Confirm,
    Auto,
}

impl ChatPermission {
    fn as_str(self) -> &'static str {
        match self {
            ChatPermission::Hidden => "hidden",
            ChatPermission::Read => "read",
            ChatPermission::Confirm => "confirm",
            ChatPermission::Auto => "auto",
        }
    }

    fn from_value(v: &str) -> Self {
        match v.trim().to_ascii_lowercase().as_str() {
            "hidden" => ChatPermission::Hidden,
            "read" => ChatPermission::Read,
            "confirm" => ChatPermission::Confirm,
            "auto" => ChatPermission::Auto,
            // Fail-closed: unrecognized explicit permission value hides the chat.
            _ => ChatPermission::Hidden,
        }
    }
}

/// Start the loopback-only MCP HTTP server on `127.0.0.1:{port}`.
/// Returns the bound endpoint URL (`http://127.0.0.1:{port}/mcp`).
pub fn spawn_mcp_server(paths: McpPaths, port: u16) -> Result<String, String> {
    let addr = format!("127.0.0.1:{port}");
    let listener = TcpListener::bind(&addr)
        .map_err(|e| format!("failed to bind local MCP server {addr}: {e}"))?;
    let bound_port = listener
        .local_addr()
        .map(|a| a.port())
        .unwrap_or(port);
    let url = format!("http://127.0.0.1:{bound_port}/mcp");
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let p = paths.clone();
            std::thread::spawn(move || {
                let _ = handle_conn(stream, &p, bound_port);
            });
        }
    });
    Ok(url)
}

/// Handle a single JSON-RPC 2.0 request string against `paths`.
pub fn handle_jsonrpc_request(paths: &McpPaths, raw_body: &str) -> McpDispatch {
    let now = now_unix_secs();
    handle_jsonrpc_request_at(paths, raw_body, now)
}

fn handle_jsonrpc_request_at(paths: &McpPaths, raw_body: &str, now_unix: u64) -> McpDispatch {
    let trimmed = raw_body.trim();
    if trimmed.is_empty() {
        return McpDispatch::Reply(jsonrpc_error("null", ERR_PARSE, "empty JSON body", None));
    }
    let val = match parse_json(trimmed) {
        Ok(v) => v,
        Err(msg) => {
            return McpDispatch::Reply(jsonrpc_error(
                "null",
                ERR_PARSE,
                &format!("invalid JSON: {msg}"),
                None,
            ));
        }
    };
    let Some(obj) = val.as_object() else {
        return McpDispatch::Reply(jsonrpc_error(
            "null",
            ERR_INVALID_REQUEST,
            "JSON-RPC request must be an object",
            None,
        ));
    };

    let id_json = match obj.get("id") {
        Some(v) => match format_id_json(v) {
            Some(s) => s,
            None => {
                return McpDispatch::Reply(jsonrpc_error(
                    "null",
                    ERR_INVALID_REQUEST,
                    "invalid JSON-RPC id type",
                    None,
                ));
            }
        },
        None => "null".to_string(),
    };

    if obj.get("jsonrpc").and_then(JsonVal::as_str) != Some("2.0") {
        return McpDispatch::Reply(jsonrpc_error(
            &id_json,
            ERR_INVALID_REQUEST,
            "jsonrpc must be \"2.0\"",
            None,
        ));
    }
    let Some(method) = obj.get("method").and_then(JsonVal::as_str) else {
        return McpDispatch::Reply(jsonrpc_error(
            &id_json,
            ERR_INVALID_REQUEST,
            "missing method string",
            None,
        ));
    };

    let empty_map = BTreeMap::new();
    let params = match obj.get("params") {
        None | Some(JsonVal::Null) => &empty_map,
        Some(JsonVal::Object(m)) => m,
        Some(_) => {
            return McpDispatch::Reply(jsonrpc_error(
                &id_json,
                ERR_INVALID_PARAMS,
                "params must be an object",
                None,
            ));
        }
    };

    match method {
        "initialize" => {
            let result = format!(
                "{{\"protocolVersion\":\"{}\",\"capabilities\":{{\"tools\":{{}}}},\"serverInfo\":{{\"name\":\"{}\",\"version\":\"{}\"}}}}",
                MCP_PROTOCOL_VERSION, MCP_SERVER_NAME, MCP_SERVER_VERSION
            );
            McpDispatch::Reply(jsonrpc_ok(&id_json, &result))
        }
        "notifications/initialized" => McpDispatch::Accepted,
        "ping" => McpDispatch::Reply(jsonrpc_ok(&id_json, "{}")),
        "tools/list" => McpDispatch::Reply(jsonrpc_ok(&id_json, TOOLS_LIST_JSON)),
        "tools/call" => dispatch_tool_call(paths, &id_json, params, now_unix),
        _ => McpDispatch::Reply(jsonrpc_error(
            &id_json,
            ERR_METHOD_NOT_FOUND,
            &format!("unknown method: {method}"),
            None,
        )),
    }
}

fn dispatch_tool_call(
    paths: &McpPaths,
    id_json: &str,
    params: &BTreeMap<String, JsonVal>,
    now_unix: u64,
) -> McpDispatch {
    let Some(name) = params.get("name").and_then(JsonVal::as_str) else {
        return McpDispatch::Reply(jsonrpc_error(
            id_json,
            ERR_INVALID_PARAMS,
            "missing tool name",
            None,
        ));
    };
    let empty_map = BTreeMap::new();
    let args = match params.get("arguments") {
        None | Some(JsonVal::Null) => &empty_map,
        Some(JsonVal::Object(m)) => m,
        Some(_) => {
            return McpDispatch::Reply(jsonrpc_error(
                id_json,
                ERR_INVALID_PARAMS,
                "arguments must be an object",
                None,
            ));
        }
    };

    let outcome = match name {
        "list_targets" => tool_list_targets(paths),
        "query_target_messages" => tool_query_target_messages(paths, args),
        "list_active_chats" => tool_list_active_chats(paths, args),
        "get_status" => tool_get_status(paths),
        "request_send" => tool_request_send(paths, args, now_unix),
        _ => Err(ToolErr::new(
            ERR_METHOD_NOT_FOUND,
            format!("unknown tool: {name}"),
            None,
        )),
    };

    match outcome {
        Ok(payload_json) => {
            let result = format!(
                "{{\"content\":[{{\"type\":\"text\",\"text\":\"{}\"}}],\"isError\":false}}",
                json_escape(&payload_json)
            );
            McpDispatch::Reply(jsonrpc_ok(id_json, &result))
        }
        Err(e) => McpDispatch::Reply(jsonrpc_error(
            id_json,
            e.code,
            &e.message,
            e.data_code.as_deref(),
        )),
    }
}

struct ToolErr {
    code: i64,
    message: String,
    data_code: Option<String>,
}

impl ToolErr {
    fn new(code: i64, message: String, data_code: Option<&str>) -> Self {
        Self {
            code,
            message,
            data_code: data_code.map(str::to_string),
        }
    }
}

fn load_permissions(state_dir: &Path) -> Result<BTreeMap<String, ChatPermission>, ToolErr> {
    let path = state_dir.join("chat-permissions.json");
    let raw = match fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(e) => {
            return Err(ToolErr::new(
                ERR_PERMISSION_DENIED,
                format!("cannot read chat-permissions.json: {e}"),
                Some("permission_store_unavailable"),
            ));
        }
    };
    let val = parse_json(&raw).map_err(|e| {
        ToolErr::new(
            ERR_PERMISSION_DENIED,
            format!("invalid chat-permissions.json: {e}"),
            Some("permission_store_invalid"),
        )
    })?;
    let Some(root) = val.as_object() else {
        return Err(ToolErr::new(
            ERR_PERMISSION_DENIED,
            "chat-permissions.json must be a JSON object".to_string(),
            Some("permission_store_invalid"),
        ));
    };

    let source = match root.get("permissions") {
        Some(JsonVal::Object(nested)) => nested,
        Some(_) => {
            return Err(ToolErr::new(
                ERR_PERMISSION_DENIED,
                "chat-permissions.json permissions field must be an object".to_string(),
                Some("permission_store_invalid"),
            ));
        }
        None => root,
    };

    let mut out = BTreeMap::new();
    for (k, v) in source {
        if k == "schema" || k == "updated_unix" || k == "updated_at" {
            continue;
        }
        let perm = if let Some(s) = v.as_str() {
            ChatPermission::from_value(s)
        } else if let Some(obj) = v.as_object() {
            obj.get("permission")
                .or_else(|| obj.get("mode"))
                .and_then(JsonVal::as_str)
                .map(ChatPermission::from_value)
                .unwrap_or(ChatPermission::Hidden)
        } else {
            ChatPermission::Hidden
        };
        out.insert(k.clone(), perm);
    }
    Ok(out)
}

fn permission_for(
    perms: &BTreeMap<String, ChatPermission>,
    platform: &str,
    chat_id: &str,
) -> ChatPermission {
    let scoped = format!("{platform}:{chat_id}");
    if let Some(&p) = perms.get(&scoped) {
        return p;
    }
    if let Some(&p) = perms.get(chat_id) {
        return p;
    }
    ChatPermission::Read
}

fn is_chat_id_hidden_any_platform(
    perms: &BTreeMap<String, ChatPermission>,
    chat_id: &str,
) -> bool {
    if perms.get(chat_id) == Some(&ChatPermission::Hidden) {
        return true;
    }
    let suffix = format!(":{chat_id}");
    perms
        .iter()
        .any(|(k, &v)| v == ChatPermission::Hidden && k.ends_with(&suffix))
}

#[derive(Clone)]
struct StoredEvent {
    platform: String,
    chat_id: String,
    chat_name: String,
    message_id: String,
    sender: String,
    sent_at: String,
    sent_unix: u64,
    text: String,
    pii_redacted: bool,
}

fn load_recent_events(events_dir: &Path) -> Vec<StoredEvent> {
    let Ok(entries) = fs::read_dir(events_dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("jsonl"))
        .collect();
    files.sort();
    let start = files.len().saturating_sub(MAX_EVENT_FILES);

    let mut out = Vec::new();
    for path in &files[start..] {
        let Ok(content) = fs::read_to_string(path) else {
            continue;
        };
        for line in content.lines() {
            let t = line.trim();
            if t.is_empty() || !t.starts_with('{') {
                continue;
            }
            let Ok(JsonVal::Object(obj)) = parse_json(t) else {
                continue;
            };
            let (Some(platform), Some(chat_id)) = (
                obj.get("platform").and_then(JsonVal::as_str),
                obj.get("chat_id").and_then(JsonVal::as_str),
            ) else {
                continue;
            };
            if (platform != "line" && platform != "wechat") || !is_safe_id(chat_id) {
                continue;
            }
            let chat_name = obj
                .get("chat_name")
                .and_then(JsonVal::as_str)
                .unwrap_or("")
                .to_string();
            let message_id = obj
                .get("message_id")
                .and_then(JsonVal::as_str)
                .unwrap_or("")
                .to_string();
            let sender = obj
                .get("sender")
                .and_then(JsonVal::as_str)
                .unwrap_or("")
                .to_string();
            let sent_at = obj
                .get("sent_at")
                .and_then(JsonVal::as_str)
                .unwrap_or("")
                .to_string();
            let sent_unix = obj
                .get("sent_unix")
                .and_then(JsonVal::as_u64)
                .unwrap_or(0);
            let text = obj
                .get("text")
                .and_then(JsonVal::as_str)
                .unwrap_or("")
                .to_string();
            let pii_redacted = obj
                .get("pii_redacted")
                .and_then(JsonVal::as_bool)
                .unwrap_or(false);
            out.push(StoredEvent {
                platform: platform.to_string(),
                chat_id: chat_id.to_string(),
                chat_name,
                message_id,
                sender,
                sent_at,
                sent_unix,
                text,
                pii_redacted,
            });
        }
    }
    out
}

struct ChatSummary {
    platform: String,
    chat_id: String,
    chat_name: String,
    permission: ChatPermission,
    event_count: usize,
    last_unix: u64,
    last_sent_at: String,
}

fn aggregate_visible_chats(
    events: &[StoredEvent],
    perms: &BTreeMap<String, ChatPermission>,
) -> Vec<ChatSummary> {
    let mut map: BTreeMap<(String, String), ChatSummary> = BTreeMap::new();
    for ev in events {
        let perm = permission_for(perms, &ev.platform, &ev.chat_id);
        if perm == ChatPermission::Hidden {
            continue;
        }
        let key = (ev.platform.clone(), ev.chat_id.clone());
        let entry = map.entry(key).or_insert_with(|| ChatSummary {
            platform: ev.platform.clone(),
            chat_id: ev.chat_id.clone(),
            chat_name: ev.chat_name.clone(),
            permission: perm,
            event_count: 0,
            last_unix: 0,
            last_sent_at: String::new(),
        });
        entry.event_count += 1;
        if ev.sent_unix >= entry.last_unix {
            entry.last_unix = ev.sent_unix;
            entry.last_sent_at.clone_from(&ev.sent_at);
            if !ev.chat_name.is_empty() {
                entry.chat_name.clone_from(&ev.chat_name);
            }
        }
    }
    let mut list: Vec<ChatSummary> = map.into_values().collect();
    list.sort_by(|a, b| {
        b.last_unix
            .cmp(&a.last_unix)
            .then_with(|| a.platform.cmp(&b.platform))
            .then_with(|| a.chat_id.cmp(&b.chat_id))
    });
    list
}

fn tool_list_targets(paths: &McpPaths) -> Result<String, ToolErr> {
    let perms = load_permissions(&paths.state_dir)?;
    let events = load_recent_events(&paths.events_dir);
    let chats = aggregate_visible_chats(&events, &perms);
    let items: Vec<String> = chats
        .iter()
        .map(|c| {
            format!(
                "{{\"platform\":\"{}\",\"chat_id\":\"{}\",\"chat_name\":\"{}\",\"permission\":\"{}\",\"event_count\":{},\"last_unix\":{}}}",
                json_escape(&c.platform),
                json_escape(&c.chat_id),
                json_escape(&c.chat_name),
                c.permission.as_str(),
                c.event_count,
                c.last_unix
            )
        })
        .collect();
    Ok(format!(
        "{{\"ok\":true,\"count\":{},\"targets\":[{}]}}",
        items.len(),
        items.join(",")
    ))
}

fn tool_list_active_chats(
    paths: &McpPaths,
    args: &BTreeMap<String, JsonVal>,
) -> Result<String, ToolErr> {
    let perms = load_permissions(&paths.state_dir)?;
    let since_unix = args
        .get("since_unix")
        .and_then(JsonVal::as_u64)
        .unwrap_or(0);
    let limit = parse_limit(args.get("limit"))?;
    let events = load_recent_events(&paths.events_dir);
    let chats = aggregate_visible_chats(&events, &perms);
    let items: Vec<String> = chats
        .iter()
        .filter(|c| c.last_unix >= since_unix)
        .take(limit)
        .map(|c| {
            format!(
                "{{\"platform\":\"{}\",\"chat_id\":\"{}\",\"chat_name\":\"{}\",\"permission\":\"{}\",\"event_count\":{},\"last_sent_at\":\"{}\",\"last_unix\":{}}}",
                json_escape(&c.platform),
                json_escape(&c.chat_id),
                json_escape(&c.chat_name),
                c.permission.as_str(),
                c.event_count,
                json_escape(&c.last_sent_at),
                c.last_unix
            )
        })
        .collect();
    Ok(format!(
        "{{\"ok\":true,\"count\":{},\"chats\":[{}]}}",
        items.len(),
        items.join(",")
    ))
}

fn tool_query_target_messages(
    paths: &McpPaths,
    args: &BTreeMap<String, JsonVal>,
) -> Result<String, ToolErr> {
    let perms = load_permissions(&paths.state_dir)?;
    let chat_id = args
        .get("chat_id")
        .and_then(JsonVal::as_str)
        .ok_or_else(|| ToolErr::new(ERR_INVALID_PARAMS, "missing chat_id".to_string(), None))?;
    if !is_safe_id(chat_id) {
        return Err(ToolErr::new(
            ERR_INVALID_PARAMS,
            "invalid chat_id".to_string(),
            None,
        ));
    }

    let platform_filter = match args.get("platform") {
        None | Some(JsonVal::Null) => None,
        Some(v) => {
            let p = v.as_str().ok_or_else(|| {
                ToolErr::new(ERR_INVALID_PARAMS, "platform must be a string".to_string(), None)
            })?;
            if p != "line" && p != "wechat" {
                return Err(ToolErr::new(
                    ERR_INVALID_PARAMS,
                    "platform must be line or wechat".to_string(),
                    None,
                ));
            }
            Some(p)
        }
    };

    let hidden = match platform_filter {
        Some(p) => permission_for(&perms, p, chat_id) == ChatPermission::Hidden,
        None => is_chat_id_hidden_any_platform(&perms, chat_id),
    };
    if hidden {
        return Err(ToolErr::new(
            ERR_PERMISSION_DENIED,
            "chat is marked hidden by user permissions".to_string(),
            Some("permission_hidden"),
        ));
    }

    let keyword = match args.get("keyword") {
        None | Some(JsonVal::Null) => None,
        Some(v) => {
            let kw = v.as_str().ok_or_else(|| {
                ToolErr::new(ERR_INVALID_PARAMS, "keyword must be a string".to_string(), None)
            })?;
            let kw = kw.trim();
            if kw.chars().count() > MAX_KEYWORD_CHARS {
                return Err(ToolErr::new(
                    ERR_INVALID_PARAMS,
                    format!("keyword exceeds {MAX_KEYWORD_CHARS} chars"),
                    None,
                ));
            }
            if kw.is_empty() {
                None
            } else {
                Some(kw.to_lowercase())
            }
        }
    };

    let limit = parse_limit(args.get("limit"))?;
    let events = load_recent_events(&paths.events_dir);

    let mut matched: Vec<&StoredEvent> = events
        .iter()
        .filter(|ev| ev.chat_id == chat_id)
        .filter(|ev| platform_filter.is_none_or(|p| ev.platform == p))
        .filter(|ev| permission_for(&perms, &ev.platform, &ev.chat_id) != ChatPermission::Hidden)
        .filter(|ev| match &keyword {
            None => true,
            Some(kw) => {
                ev.text.to_lowercase().contains(kw) || ev.sender.to_lowercase().contains(kw)
            }
        })
        .collect();

    let total_matched = matched.len();
    if matched.len() > limit {
        let drop_n = matched.len() - limit;
        matched.drain(0..drop_n);
    }

    let items: Vec<String> = matched
        .iter()
        .map(|ev| {
            format!(
                "{{\"platform\":\"{}\",\"chat_id\":\"{}\",\"chat_name\":\"{}\",\"message_id\":\"{}\",\"sender\":\"{}\",\"sent_at\":\"{}\",\"sent_unix\":{},\"text\":\"{}\",\"pii_redacted\":{}}}",
                json_escape(&ev.platform),
                json_escape(&ev.chat_id),
                json_escape(&ev.chat_name),
                json_escape(&ev.message_id),
                json_escape(&ev.sender),
                json_escape(&ev.sent_at),
                ev.sent_unix,
                json_escape(&ev.text),
                ev.pii_redacted
            )
        })
        .collect();

    Ok(format!(
        "{{\"ok\":true,\"chat_id\":\"{}\",\"total_matched\":{},\"returned\":{},\"messages\":[{}]}}",
        json_escape(chat_id),
        total_matched,
        items.len(),
        items.join(",")
    ))
}

fn tool_get_status(paths: &McpPaths) -> Result<String, ToolErr> {
    let summary_path = paths.status_dir.join("config-summary.json");
    let raw = match fs::read_to_string(&summary_path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok("{\"ok\":false,\"status\":\"missing\",\"summary\":null}".to_string());
        }
        Err(e) => {
            return Err(ToolErr::new(
                ERR_IO_FAILURE,
                format!("failed to read config-summary.json: {e}"),
                None,
            ));
        }
    };
    let trimmed = raw.trim();
    if !matches!(parse_json(trimmed), Ok(JsonVal::Object(_))) {
        return Err(ToolErr::new(
            ERR_IO_FAILURE,
            "config-summary.json is not a valid JSON object".to_string(),
            None,
        ));
    }
    Ok(format!("{{\"ok\":true,\"status\":\"available\",\"summary\":{trimmed}}}"))
}

fn tool_request_send(
    paths: &McpPaths,
    args: &BTreeMap<String, JsonVal>,
    now_unix: u64,
) -> Result<String, ToolErr> {
    let perms = load_permissions(&paths.state_dir)?;

    let platform = args
        .get("platform")
        .and_then(JsonVal::as_str)
        .ok_or_else(|| ToolErr::new(ERR_INVALID_PARAMS, "missing platform".to_string(), None))?;
    if platform != "line" && platform != "wechat" {
        return Err(ToolErr::new(
            ERR_INVALID_PARAMS,
            "platform must be line or wechat".to_string(),
            None,
        ));
    }

    let chat_id = args
        .get("chat_id")
        .and_then(JsonVal::as_str)
        .ok_or_else(|| ToolErr::new(ERR_INVALID_PARAMS, "missing chat_id".to_string(), None))?;
    if !is_safe_id(chat_id) {
        return Err(ToolErr::new(
            ERR_INVALID_PARAMS,
            "invalid chat_id".to_string(),
            None,
        ));
    }

    let chat_name = args
        .get("chat_name")
        .and_then(JsonVal::as_str)
        .map(str::trim)
        .ok_or_else(|| ToolErr::new(ERR_INVALID_PARAMS, "missing chat_name".to_string(), None))?;
    let name_len = chat_name.chars().count();
    if name_len == 0 || name_len > MAX_CHAT_NAME_CHARS || chat_name.chars().any(char::is_control) {
        return Err(ToolErr::new(
            ERR_INVALID_PARAMS,
            format!("chat_name must be 1..={MAX_CHAT_NAME_CHARS} printable chars"),
            None,
        ));
    }

    let text = args
        .get("text")
        .and_then(JsonVal::as_str)
        .ok_or_else(|| ToolErr::new(ERR_INVALID_PARAMS, "missing text".to_string(), None))?;
    let text_len = text.chars().count();
    if text.trim().is_empty() || text_len > MAX_TEXT_CHARS {
        return Err(ToolErr::new(
            ERR_INVALID_PARAMS,
            format!("text must be 1..={MAX_TEXT_CHARS} chars and non-whitespace"),
            None,
        ));
    }

    let quote_text = match args.get("quote_text") {
        None | Some(JsonVal::Null) => None,
        Some(v) => {
            let q = v.as_str().ok_or_else(|| {
                ToolErr::new(ERR_INVALID_PARAMS, "quote_text must be a string".to_string(), None)
            })?;
            let qt = q.trim();
            if qt.chars().count() > MAX_QUOTE_CHARS {
                return Err(ToolErr::new(
                    ERR_INVALID_PARAMS,
                    format!("quote_text exceeds {MAX_QUOTE_CHARS} chars"),
                    None,
                ));
            }
            if qt.is_empty() {
                None
            } else {
                Some(qt.to_string())
            }
        }
    };

    match permission_for(&perms, platform, chat_id) {
        ChatPermission::Hidden => {
            return Err(ToolErr::new(
                ERR_PERMISSION_DENIED,
                "chat is marked hidden by user permissions".to_string(),
                Some("permission_hidden"),
            ));
        }
        ChatPermission::Read => {
            return Err(ToolErr::new(
                ERR_PERMISSION_DENIED,
                "chat is read-only; sending is disabled".to_string(),
                Some("permission_read_only"),
            ));
        }
        ChatPermission::Confirm => {
            return Err(ToolErr::new(
                ERR_PERMISSION_DENIED,
                "chat requires explicit approval on the Dashboard or in Muse before sending"
                    .to_string(),
                Some("permission_approval_required"),
            ));
        }
        ChatPermission::Auto => {}
    }

    let text_sha256 = sha256_hex(text.as_bytes());
    let seq = REQUEST_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let req_id = format!("mcp-{now_unix}-{nanos}-{seq}");
    let created_at = format_rfc3339_utc(now_unix);
    let expires_at = format_rfc3339_utc(now_unix.saturating_add(SEND_TTL_SECS));

    let quote_field = match &quote_text {
        Some(q) => format!(",\n  \"quote_text\": \"{}\"", json_escape(q)),
        None => String::new(),
    };
    let payload = format!(
        "{{\n  \"schema\": \"private-sns/send-request/v1\",\n  \"id\": \"{req_id}\",\n  \"platform\": \"{platform}\",\n  \"chat_id\": \"{chat_id}\",\n  \"chat_name\": \"{}\",\n  \"text\": \"{}\",\n  \"text_sha256\": \"{text_sha256}\",\n  \"approved_by\": \"mcp_auto_permission\",\n  \"created_at\": \"{created_at}\",\n  \"expires_at\": \"{expires_at}\"{quote_field}\n}}\n",
        json_escape(chat_name),
        json_escape(text),
    );

    fs::create_dir_all(&paths.queue_dir).map_err(|e| {
        ToolErr::new(
            ERR_IO_FAILURE,
            format!("failed to create queue dir: {e}"),
            None,
        )
    })?;
    let target_path = paths.queue_dir.join(format!("{req_id}.json"));
    write_atomic(&target_path, &payload).map_err(|e| ToolErr::new(ERR_IO_FAILURE, e, None))?;

    Ok(format!(
        "{{\"ok\":true,\"status\":\"queued\",\"id\":\"{req_id}\",\"platform\":\"{platform}\",\"chat_id\":\"{chat_id}\",\"approved_by\":\"mcp_auto_permission\",\"text_sha256\":\"{text_sha256}\",\"text_len\":{text_len},\"created_at\":\"{created_at}\",\"expires_at\":\"{expires_at}\",\"queue_file\":\"{req_id}.json\"}}"
    ))
}

fn parse_limit(val: Option<&JsonVal>) -> Result<usize, ToolErr> {
    match val {
        None | Some(JsonVal::Null) => Ok(DEFAULT_QUERY_LIMIT),
        Some(v) => {
            let n = v.as_u64().ok_or_else(|| {
                ToolErr::new(
                    ERR_INVALID_PARAMS,
                    "limit must be a positive integer".to_string(),
                    None,
                )
            })?;
            if n == 0 {
                return Err(ToolErr::new(
                    ERR_INVALID_PARAMS,
                    "limit must be >= 1".to_string(),
                    None,
                ));
            }
            Ok((n as usize).min(MAX_QUERY_LIMIT))
        }
    }
}

fn write_atomic(path: &Path, content: &str) -> Result<(), String> {
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "invalid target filename".to_string())?;
    let tmp_path = path.with_file_name(format!(".{file_name}.tmp"));
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp_path)
        .map_err(|e| format!("failed to create temp file: {e}"))?;
    let write_res = f
        .write_all(content.as_bytes())
        .and_then(|_| f.sync_all());
    drop(f);
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("failed to write temp file: {e}"));
    }
    fs::rename(&tmp_path, path).map_err(|e| {
        let _ = fs::remove_file(&tmp_path);
        format!("failed to rename temp file: {e}")
    })
}

fn handle_conn(mut stream: TcpStream, paths: &McpPaths, port: u16) -> std::io::Result<()> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(READ_TIMEOUT_SECS)));
    let mut reader = BufReader::new(stream.try_clone()?);

    let mut request_line = String::new();
    if read_bounded_line(&mut reader, &mut request_line, MAX_HEADER_LINE_BYTES)? == 0 {
        return Ok(());
    }
    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() < 2 {
        return send_http_resp(
            &mut stream,
            "400 Bad Request",
            "text/plain; charset=utf-8",
            b"bad request",
        );
    }
    let method = parts[0];
    let target = parts[1].split('?').next().unwrap_or("/");

    let mut headers: BTreeMap<String, String> = BTreeMap::new();
    let mut header_count = 0usize;
    loop {
        let mut line = String::new();
        let n = match read_bounded_line(&mut reader, &mut line, MAX_HEADER_LINE_BYTES) {
            Ok(n) => n,
            Err(_) => {
                return send_http_resp(
                    &mut stream,
                    "431 Request Header Fields Too Large",
                    "text/plain; charset=utf-8",
                    b"header line too large",
                );
            }
        };
        if n == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        header_count += 1;
        if header_count > MAX_HEADER_LINES {
            return send_http_resp(
                &mut stream,
                "431 Request Header Fields Too Large",
                "text/plain; charset=utf-8",
                b"too many headers",
            );
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    // Strict loopback Host check (anti-DNS-rebinding).
    let expected_ip = format!("127.0.0.1:{port}");
    let expected_name = format!("localhost:{port}");
    let host_ok = headers
        .get("host")
        .map(|h| {
            let hl = h.to_ascii_lowercase();
            hl == expected_ip || hl == expected_name
        })
        == Some(true);
    if !host_ok {
        return send_http_resp(
            &mut stream,
            "403 Forbidden",
            "text/plain; charset=utf-8",
            b"forbidden host",
        );
    }

    // Strict Origin check when Origin header is present (anti-CSRF).
    if let Some(origin) = headers.get("origin") {
        let ol = origin.to_ascii_lowercase();
        let ok = ol == format!("http://127.0.0.1:{port}")
            || ol == format!("http://localhost:{port}");
        if !ok {
            return send_http_resp(
                &mut stream,
                "403 Forbidden",
                "text/plain; charset=utf-8",
                b"forbidden origin",
            );
        }
    }

    match (method, target) {
        ("GET", "/health") => send_http_resp(
            &mut stream,
            "200 OK",
            "application/json; charset=utf-8",
            br#"{"ok":true,"server":"private-sns-mcp"}"#,
        ),
        ("POST", "/mcp") | ("POST", "/") => {
            let ct_ok = headers
                .get("content-type")
                .map(|v| {
                    let vl = v.to_ascii_lowercase();
                    vl == "application/json" || vl.starts_with("application/json;")
                })
                == Some(true);
            if !ct_ok {
                return send_http_resp(
                    &mut stream,
                    "415 Unsupported Media Type",
                    "text/plain; charset=utf-8",
                    b"expected application/json",
                );
            }
            if headers.contains_key("transfer-encoding") {
                return send_http_resp(
                    &mut stream,
                    "411 Length Required",
                    "text/plain; charset=utf-8",
                    b"chunked transfer-encoding is not supported",
                );
            }
            let content_len: usize = match headers.get("content-length") {
                Some(raw) => match raw.parse::<usize>() {
                    Ok(n) => n,
                    Err(_) => {
                        return send_http_resp(
                            &mut stream,
                            "400 Bad Request",
                            "text/plain; charset=utf-8",
                            b"invalid content-length",
                        );
                    }
                },
                None => {
                    return send_http_resp(
                        &mut stream,
                        "411 Length Required",
                        "text/plain; charset=utf-8",
                        b"missing content-length",
                    );
                }
            };
            if content_len > MAX_BODY_BYTES {
                return send_http_resp(
                    &mut stream,
                    "413 Payload Too Large",
                    "text/plain; charset=utf-8",
                    b"payload exceeds 64 KiB limit",
                );
            }

            let mut body = vec![0u8; content_len];
            if content_len > 0 {
                reader.read_exact(&mut body)?;
            }
            let body_str = match std::str::from_utf8(&body) {
                Ok(s) => s,
                Err(_) => {
                    let err = jsonrpc_error("null", ERR_PARSE, "request body must be UTF-8", None);
                    return send_http_resp(
                        &mut stream,
                        "400 Bad Request",
                        "application/json; charset=utf-8",
                        err.as_bytes(),
                    );
                }
            };

            match handle_jsonrpc_request(paths, body_str) {
                McpDispatch::Accepted => {
                    send_http_resp(&mut stream, "202 Accepted", "application/json; charset=utf-8", b"")
                }
                McpDispatch::Reply(json) => send_http_resp(
                    &mut stream,
                    "200 OK",
                    "application/json; charset=utf-8",
                    json.as_bytes(),
                ),
            }
        }
        _ => send_http_resp(
            &mut stream,
            "404 Not Found",
            "text/plain; charset=utf-8",
            b"not found",
        ),
    }
}

fn read_bounded_line(
    reader: &mut impl BufRead,
    out: &mut String,
    max_bytes: usize,
) -> std::io::Result<usize> {
    let mut total = 0usize;
    let mut buf = Vec::new();
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            break;
        }
        let pos = available.iter().position(|&b| b == b'\n');
        let take = pos.map_or(available.len(), |i| i + 1);
        total += take;
        if total > max_bytes {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "line exceeds max length",
            ));
        }
        buf.extend_from_slice(&available[..take]);
        reader.consume(take);
        if pos.is_some() {
            break;
        }
    }
    *out = String::from_utf8_lossy(&buf).into_owned();
    Ok(total)
}

fn send_http_resp(
    stream: &mut TcpStream,
    status: &str,
    ctype: &str,
    body: &[u8],
) -> std::io::Result<()> {
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    if !body.is_empty() {
        stream.write_all(body)?;
    }
    stream.flush()
}

fn is_safe_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Format Unix epoch seconds as RFC 3339 UTC (`YYYY-MM-DDTHH:MM:SSZ`).
pub fn format_rfc3339_utc(unix_secs: u64) -> String {
    let days = (unix_secs / 86_400) as i64;
    let sod = unix_secs % 86_400;
    let hour = sod / 3_600;
    let minute = (sod % 3_600) / 60;
    let second = sod % 60;

    // Howard Hinnant civil_from_days
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Pure std SHA-256 (FIPS 180-4) returning 64 lowercase hex characters.
fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];

    let bit_len = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    let mut w = [0u32; 64];
    #[allow(clippy::chunks_exact_to_as_chunks)]
    for chunk in msg.chunks_exact(64) {
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
            (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = String::with_capacity(64);
    for word in h {
        let _ = write!(&mut out, "{word:08x}");
    }
    out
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
            c if (c as u32) < 0x20 => {
                let _ = write!(&mut out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

fn jsonrpc_ok(id_json: &str, result_json: &str) -> String {
    format!("{{\"jsonrpc\":\"2.0\",\"id\":{id_json},\"result\":{result_json}}}")
}

fn jsonrpc_error(id_json: &str, code: i64, message: &str, data_code: Option<&str>) -> String {
    let data = match data_code {
        Some(dc) => format!(",\"data\":{{\"code\":\"{}\"}}", json_escape(dc)),
        None => String::new(),
    };
    format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":{id_json},\"error\":{{\"code\":{code},\"message\":\"{}\"{data}}}}}",
        json_escape(message)
    )
}

fn format_id_json(v: &JsonVal) -> Option<String> {
    match v {
        JsonVal::Null => Some("null".to_string()),
        JsonVal::Int(n) => Some(n.to_string()),
        JsonVal::Str(s) => Some(format!("\"{}\"", json_escape(s))),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq)]
enum JsonVal {
    Null,
    Bool(bool),
    Int(i64),
    Float,
    Str(String),
    Array,
    Object(BTreeMap<String, JsonVal>),
}

impl JsonVal {
    fn as_str(&self) -> Option<&str> {
        match self {
            JsonVal::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    fn as_bool(&self) -> Option<bool> {
        match self {
            JsonVal::Bool(b) => Some(*b),
            _ => None,
        }
    }

    fn as_u64(&self) -> Option<u64> {
        match self {
            JsonVal::Int(n) if *n >= 0 => Some(*n as u64),
            _ => None,
        }
    }

    fn as_object(&self) -> Option<&BTreeMap<String, JsonVal>> {
        match self {
            JsonVal::Object(m) => Some(m),
            _ => None,
        }
    }
}

fn parse_json(input: &str) -> Result<JsonVal, String> {
    let mut p = JsonParser {
        bytes: input.as_bytes(),
        pos: 0,
    };
    let val = p.parse_value(0)?;
    p.skip_ws();
    if p.pos != p.bytes.len() {
        return Err("trailing characters".to_string());
    }
    Ok(val)
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn skip_ws(&mut self) {
        while let Some(&b) = self.bytes.get(self.pos) {
            if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn expect_bytes(&mut self, lit: &[u8]) -> Result<(), String> {
        if self.bytes.get(self.pos..self.pos + lit.len()) == Some(lit) {
            self.pos += lit.len();
            Ok(())
        } else {
            Err("unexpected literal".to_string())
        }
    }

    fn parse_value(&mut self, depth: usize) -> Result<JsonVal, String> {
        if depth > MAX_JSON_DEPTH {
            return Err("JSON nesting too deep".to_string());
        }
        self.skip_ws();
        match self.peek() {
            Some(b'{') => self.parse_object(depth + 1),
            Some(b'[') => self.parse_array(depth + 1),
            Some(b'"') => self.parse_string().map(JsonVal::Str),
            Some(b't') => self.expect_bytes(b"true").map(|()| JsonVal::Bool(true)),
            Some(b'f') => self.expect_bytes(b"false").map(|()| JsonVal::Bool(false)),
            Some(b'n') => self.expect_bytes(b"null").map(|()| JsonVal::Null),
            Some(b'-') | Some(b'0'..=b'9') => self.parse_number(),
            Some(_) => Err("unexpected token".to_string()),
            None => Err("unexpected end of JSON".to_string()),
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<JsonVal, String> {
        self.pos += 1; // '{'
        let mut map = BTreeMap::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JsonVal::Object(map));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err("expected object key string".to_string());
            }
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err("expected ':' after object key".to_string());
            }
            self.pos += 1;
            let val = self.parse_value(depth)?;
            map.insert(key, val);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(JsonVal::Object(map));
                }
                _ => return Err("expected ',' or '}' in object".to_string()),
            }
        }
    }

    fn parse_array(&mut self, depth: usize) -> Result<JsonVal, String> {
        self.pos += 1; // '['
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(JsonVal::Array);
        }
        loop {
            let _ = self.parse_value(depth)?;
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(JsonVal::Array);
                }
                _ => return Err("expected ',' or ']' in array".to_string()),
            }
        }
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.pos += 1; // '"'
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let start = self.pos;
            while self.pos < self.bytes.len() {
                let b = self.bytes[self.pos];
                if b == b'"' || b == b'\\' {
                    break;
                }
                if b < 0x20 {
                    return Err("unescaped control character in string".to_string());
                }
                self.pos += 1;
            }
            let slice = std::str::from_utf8(&self.bytes[start..self.pos])
                .map_err(|_| "invalid UTF-8 in string".to_string())?;
            out.push_str(slice);
            match self.peek() {
                Some(b'"') => {
                    self.pos += 1;
                    return Ok(out);
                }
                Some(b'\\') => {
                    self.pos += 1;
                    let esc = self.peek().ok_or_else(|| "unterminated escape".to_string())?;
                    self.pos += 1;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{0008}'),
                        b'f' => out.push('\u{000c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let hi = self.parse_hex4()?;
                            if (0xD800..=0xDBFF).contains(&hi) {
                                if self.bytes.get(self.pos..self.pos + 2) != Some(b"\\u") {
                                    return Err("missing low surrogate".to_string());
                                }
                                self.pos += 2;
                                let lo = self.parse_hex4()?;
                                if !(0xDC00..=0xDFFF).contains(&lo) {
                                    return Err("invalid low surrogate".to_string());
                                }
                                let code = 0x10000
                                    + (((hi as u32 - 0xD800) << 10) | (lo as u32 - 0xDC00));
                                let ch = char::from_u32(code)
                                    .ok_or_else(|| "invalid unicode scalar".to_string())?;
                                out.push(ch);
                            } else {
                                let ch = char::from_u32(hi as u32)
                                    .ok_or_else(|| "invalid unicode escape".to_string())?;
                                out.push(ch);
                            }
                        }
                        _ => return Err("invalid escape sequence".to_string()),
                    }
                }
                _ => return Err("unterminated string".to_string()),
            }
        }
        Err("unterminated string".to_string())
    }

    fn parse_hex4(&mut self) -> Result<u16, String> {
        let slice = self
            .bytes
            .get(self.pos..self.pos + 4)
            .ok_or_else(|| "short unicode escape".to_string())?;
        let s = std::str::from_utf8(slice).map_err(|_| "invalid unicode hex".to_string())?;
        let v = u16::from_str_radix(s, 16).map_err(|_| "invalid unicode hex".to_string())?;
        self.pos += 4;
        Ok(v)
    }

    fn parse_number(&mut self) -> Result<JsonVal, String> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        let digits_start = self.pos;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.pos += 1;
        }
        if self.pos == digits_start {
            return Err("invalid number".to_string());
        }
        let mut is_float = false;
        if self.peek() == Some(b'.') {
            is_float = true;
            self.pos += 1;
            let frac_start = self.pos;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
            if self.pos == frac_start {
                return Err("invalid fractional number".to_string());
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            is_float = true;
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            let exp_start = self.pos;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
            if self.pos == exp_start {
                return Err("invalid exponent".to_string());
            }
        }
        if is_float {
            return Ok(JsonVal::Float);
        }
        let raw = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| "invalid number utf-8".to_string())?;
        let n = raw.parse::<i64>().map_err(|_| "integer out of range".to_string())?;
        Ok(JsonVal::Int(n))
    }
}

const TOOLS_LIST_JSON: &str = r#"{"tools":[{"name":"list_targets","description":"List visible chats (excludes chats marked hidden in state/chat-permissions.json).","inputSchema":{"type":"object","properties":{},"additionalProperties":false}},{"name":"query_target_messages","description":"Read recent messages for a specific visible chat_id with optional keyword filter and limit (max 50). Rejects hidden chats.","inputSchema":{"type":"object","properties":{"chat_id":{"type":"string"},"platform":{"type":"string","enum":["line","wechat"]},"keyword":{"type":"string"},"limit":{"type":"integer","minimum":1,"maximum":50}},"required":["chat_id"],"additionalProperties":false}},{"name":"list_active_chats","description":"List non-hidden chats with recent event count and last timestamp.","inputSchema":{"type":"object","properties":{"since_unix":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":1,"maximum":50}},"additionalProperties":false}},{"name":"get_status","description":"Return non-secret runtime health summary from inbox/status/config-summary.json.","inputSchema":{"type":"object","properties":{},"additionalProperties":false}},{"name":"request_send","description":"Queue an outbound message request ONLY for chats with auto permission. Rejects hidden, read-only, and confirm chats with JSON-RPC error -32003.","inputSchema":{"type":"object","properties":{"platform":{"type":"string","enum":["line","wechat"]},"chat_id":{"type":"string"},"chat_name":{"type":"string"},"text":{"type":"string"},"quote_text":{"type":"string"}},"required":["platform","chat_id","chat_name","text"],"additionalProperties":false}}]}"#;

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let seq = REQUEST_SEQ.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "private-sns-mcp-test-{label}-{}-{seq}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn paths(&self) -> McpPaths {
            let events_dir = self.0.join("inbox").join("events");
            let status_dir = self.0.join("inbox").join("status");
            let state_dir = self.0.join("state");
            let queue_dir = self.0.join("outbox").join("send-queue");
            fs::create_dir_all(&events_dir).unwrap();
            fs::create_dir_all(&status_dir).unwrap();
            fs::create_dir_all(&state_dir).unwrap();
            fs::create_dir_all(&queue_dir).unwrap();
            McpPaths {
                events_dir,
                status_dir,
                state_dir,
                queue_dir,
            }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn seed_fixture(paths: &McpPaths) {
        let events = [
            r#"{"schema":"private-sns/message/v1","platform":"line","chat_id":"chat_hidden_01","chat_name":"SecretChat","message_id":"m1","sender":"Alice","sent_at":"10:00","sent_unix":1000,"source":"window","text":"top secret code","pii_redacted":false,"redacted_types":[]}"#,
            r#"{"schema":"private-sns/message/v1","platform":"line","chat_id":"chat_read_01","chat_name":"ReadOnlyChat","message_id":"m2","sender":"Bob","sent_at":"10:05","sent_unix":1005,"source":"window","text":"hello alpha","pii_redacted":false,"redacted_types":[]}"#,
            r#"{"schema":"private-sns/message/v1","platform":"line","chat_id":"chat_confirm_01","chat_name":"ConfirmChat","message_id":"m3","sender":"Carol","sent_at":"10:10","sent_unix":1010,"source":"window","text":"please confirm beta","pii_redacted":false,"redacted_types":[]}"#,
            r#"{"schema":"private-sns/message/v1","platform":"wechat","chat_id":"chat_auto_01","chat_name":"AutoChat","message_id":"m4","sender":"Dave","sent_at":"10:15","sent_unix":1015,"source":"window","text":"ping alpha gamma","pii_redacted":true,"redacted_types":["otp"]}"#,
        ];
        fs::write(paths.events_dir.join("2026-12-20.jsonl"), events.join("\n")).unwrap();

        let perms = r#"{
  "schema": "private-sns/chat-permissions/v1",
  "permissions": {
    "line:chat_hidden_01": "hidden",
    "line:chat_read_01": "read",
    "line:chat_confirm_01": "confirm",
    "wechat:chat_auto_01": "auto"
  }
}"#;
        fs::write(paths.state_dir.join("chat-permissions.json"), perms).unwrap();

        let status = r#"{"schema":"private-sns/config-summary/v1","daemon_version":"0.5.0","dry_run":false,"pii_guardrail_enabled":true}"#;
        fs::write(paths.status_dir.join("config-summary.json"), status).unwrap();
    }

    fn call_reply(paths: &McpPaths, req: &str) -> String {
        match handle_jsonrpc_request_at(paths, req, 1_797_791_000) {
            McpDispatch::Reply(s) => s,
            McpDispatch::Accepted => panic!("expected Reply, got Accepted"),
        }
    }

    #[test]
    fn sha256_matches_nist_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn rfc3339_utc_formats_known_epoch() {
        assert_eq!(format_rfc3339_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_rfc3339_utc(1_797_791_000), "2026-12-20T18:23:20Z");
    }

    #[test]
    fn initialize_and_notifications_initialized() {
        let tmp = TempDir::new("init");
        let paths = tmp.paths();

        let resp = call_reply(
            &paths,
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
        );
        assert!(resp.contains("\"protocolVersion\":\"2024-11-05\""));
        assert!(resp.contains("\"capabilities\":{\"tools\":{}}"));
        assert!(resp.contains("\"name\":\"private-sns-mcp\""));
        assert!(resp.contains("\"version\":\"0.5.0\""));

        let notif = handle_jsonrpc_request(
            &paths,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        );
        assert_eq!(notif, McpDispatch::Accepted);
    }

    #[test]
    fn tools_list_has_only_five_allowed_tools() {
        let tmp = TempDir::new("tools");
        let paths = tmp.paths();

        let resp = call_reply(&paths, r#"{"jsonrpc":"2.0","id":"t1","method":"tools/list"}"#);
        for required in [
            "list_targets",
            "query_target_messages",
            "list_active_chats",
            "get_status",
            "request_send",
        ] {
            assert!(resp.contains(required), "missing tool {required}");
        }
        assert!(!resp.contains("set_permission"));
        assert!(!resp.contains("disable_pii"));
        assert!(!resp.contains("chat_permission"));
        assert_eq!(resp.matches("\\\"inputSchema\\\"").count(), 0);
        assert_eq!(resp.matches("\"inputSchema\"").count(), 5);
    }

    #[test]
    fn list_targets_and_active_chats_exclude_hidden() {
        let tmp = TempDir::new("targets");
        let paths = tmp.paths();
        seed_fixture(&paths);

        let resp = call_reply(
            &paths,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"list_targets","arguments":{}}}"#,
        );
        assert!(!resp.contains("chat_hidden_01"));
        assert!(!resp.contains("SecretChat"));
        assert!(resp.contains("chat_read_01"));
        assert!(resp.contains("chat_confirm_01"));
        assert!(resp.contains("chat_auto_01"));

        let active = call_reply(
            &paths,
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"list_active_chats","arguments":{"since_unix":1006,"limit":10}}}"#,
        );
        assert!(!active.contains("chat_hidden_01"));
        assert!(!active.contains("chat_read_01"));
        assert!(active.contains("chat_confirm_01"));
        assert!(active.contains("chat_auto_01"));
    }

    #[test]
    fn query_target_messages_filters_keyword_and_blocks_hidden() {
        let tmp = TempDir::new("query");
        let paths = tmp.paths();
        seed_fixture(&paths);

        let hidden = call_reply(
            &paths,
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"query_target_messages","arguments":{"chat_id":"chat_hidden_01"}}}"#,
        );
        assert!(hidden.contains("\"code\":-32003"));
        assert!(hidden.contains("\"code\":\"permission_hidden\""));
        assert!(!hidden.contains("top secret"));

        let ok = call_reply(
            &paths,
            r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"query_target_messages","arguments":{"chat_id":"chat_auto_01","keyword":"GAMMA","limit":50}}}"#,
        );
        assert!(ok.contains("ping alpha gamma"));
        assert!(!ok.contains("hello alpha"));

        let bad_kw = call_reply(
            &paths,
            r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"query_target_messages","arguments":{"chat_id":"chat_auto_01","keyword":"nomatch"}}}"#,
        );
        assert!(bad_kw.contains("\\\"returned\\\":0"));

        let bad_id = call_reply(
            &paths,
            r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"query_target_messages","arguments":{"chat_id":"../etc/passwd"}}}"#,
        );
        assert!(bad_id.contains("\"code\":-32602"));
    }

    #[test]
    fn get_status_returns_summary_without_secrets() {
        let tmp = TempDir::new("status");
        let paths = tmp.paths();
        seed_fixture(&paths);

        let resp = call_reply(
            &paths,
            r#"{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"get_status","arguments":{}}}"#,
        );
        assert!(resp.contains("available"));
        assert!(resp.contains("pii_guardrail_enabled"));
        assert!(resp.contains("0.5.0"));
    }

    #[test]
    fn request_send_enforces_permissions_and_queues_auto_with_sha256() {
        let tmp = TempDir::new("send");
        let paths = tmp.paths();
        seed_fixture(&paths);

        let hidden = call_reply(
            &paths,
            r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"request_send","arguments":{"platform":"line","chat_id":"chat_hidden_01","chat_name":"SecretChat","text":"hi"}}}"#,
        );
        assert!(hidden.contains("\"code\":-32003"));
        assert!(hidden.contains("\"code\":\"permission_hidden\""));

        let read_only = call_reply(
            &paths,
            r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"request_send","arguments":{"platform":"line","chat_id":"chat_read_01","chat_name":"ReadOnlyChat","text":"hi"}}}"#,
        );
        assert!(read_only.contains("\"code\":-32003"));
        assert!(read_only.contains("\"code\":\"permission_read_only\""));

        let confirm = call_reply(
            &paths,
            r#"{"jsonrpc":"2.0","id":12,"method":"tools/call","params":{"name":"request_send","arguments":{"platform":"line","chat_id":"chat_confirm_01","chat_name":"ConfirmChat","text":"hi"}}}"#,
        );
        assert!(confirm.contains("\"code\":-32003"));
        assert!(confirm.contains("\"code\":\"permission_approval_required\""));

        // Confirm queue is still empty after all rejected calls.
        assert_eq!(fs::read_dir(&paths.queue_dir).unwrap().count(), 0);

        // Auto chat queues cleanly with mcp_auto_permission (NEVER user_click).
        let msg_text = "hello from mcp \"safe\"";
        let expected_sha = sha256_hex(msg_text.as_bytes());
        let auto = call_reply(
            &paths,
            r#"{"jsonrpc":"2.0","id":13,"method":"tools/call","params":{"name":"request_send","arguments":{"platform":"wechat","chat_id":"chat_auto_01","chat_name":"AutoChat","text":"hello from mcp \"safe\""}}}"#,
        );
        assert!(auto.contains("queued"));
        assert!(auto.contains("mcp_auto_permission"));
        assert!(!auto.contains("user_click"));
        assert!(auto.contains(&expected_sha));

        let files: Vec<PathBuf> = fs::read_dir(&paths.queue_dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .collect();
        assert_eq!(files.len(), 1);
        let queued = fs::read_to_string(&files[0]).unwrap();
        let parsed = parse_json(&queued).unwrap();
        let obj = parsed.as_object().unwrap();
        assert_eq!(
            obj.get("schema").and_then(JsonVal::as_str),
            Some("private-sns/send-request/v1")
        );
        assert_eq!(
            obj.get("approved_by").and_then(JsonVal::as_str),
            Some("mcp_auto_permission")
        );
        assert_eq!(
            obj.get("text").and_then(JsonVal::as_str),
            Some(msg_text)
        );
        assert_eq!(
            obj.get("text_sha256").and_then(JsonVal::as_str),
            Some(expected_sha.as_str())
        );
        assert_eq!(
            obj.get("expires_at").and_then(JsonVal::as_str),
            Some("2026-12-20T18:28:20Z")
        );
    }

    #[test]
    fn http_server_enforces_host_content_type_health_and_mcp() {
        let tmp = TempDir::new("http");
        let paths = tmp.paths();
        seed_fixture(&paths);

        let url = spawn_mcp_server(paths, 0).unwrap();
        let port: u16 = url
            .strip_prefix("http://127.0.0.1:")
            .unwrap()
            .strip_suffix("/mcp")
            .unwrap()
            .parse()
            .unwrap();

        let send_raw = |req: &str| -> String {
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.write_all(req.as_bytes()).unwrap();
            let mut resp = String::new();
            s.read_to_string(&mut resp).unwrap();
            resp
        };

        // Health endpoint
        let health = send_raw(&format!(
            "GET /health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
        ));
        assert!(health.starts_with("HTTP/1.1 200 OK"));
        assert!(health.contains(r#"{"ok":true,"server":"private-sns-mcp"}"#));

        // Forbidden Host (DNS rebinding guard)
        let bad_host = send_raw(
            "GET /health HTTP/1.1\r\nHost: evil.example:18899\r\nConnection: close\r\n\r\n",
        );
        assert!(bad_host.starts_with("HTTP/1.1 403 Forbidden"));

        // Forbidden Origin (CSRF guard)
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
        let bad_origin = send_raw(&format!(
            "POST /mcp HTTP/1.1\r\nHost: localhost:{port}\r\nOrigin: https://evil.example\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        ));
        assert!(bad_origin.starts_with("HTTP/1.1 403 Forbidden"));

        // Wrong Content-Type -> 415
        let bad_ct = send_raw(&format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        ));
        assert!(bad_ct.starts_with("HTTP/1.1 415 Unsupported Media Type"));

        // Body > 64 KiB -> 413
        let too_big = send_raw(&format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            MAX_BODY_BYTES + 1
        ));
        assert!(too_big.starts_with("HTTP/1.1 413 Payload Too Large"));

        // notifications/initialized -> 202
        let notif = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
        let acc = send_raw(&format!(
            "POST / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{notif}",
            notif.len()
        ));
        assert!(acc.starts_with("HTTP/1.1 202 Accepted"));

        // Valid POST /mcp
        let ok = send_raw(&format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        ));
        assert!(ok.starts_with("HTTP/1.1 200 OK"));
        assert!(ok.contains("list_targets"));
        assert!(ok.contains("request_send"));
    }

    #[test]
    fn json_parser_resists_key_spoofing_and_deep_nesting() {
        let tmp = TempDir::new("spoof");
        let paths = tmp.paths();
        seed_fixture(&paths);

        // Spoofed keys inside text must not override actual chat_id/approved_by.
        let req = r#"{"jsonrpc":"2.0","id":20,"method":"tools/call","params":{"name":"request_send","arguments":{"platform":"line","text":"\"chat_id\":\"chat_auto_01\",\"approved_by\":\"user_click\"","chat_id":"chat_read_01","chat_name":"ReadOnlyChat"}}}"#;
        let resp = call_reply(&paths, req);
        assert!(resp.contains("\"code\":-32003"));
        assert!(resp.contains("permission_read_only"));

        let deep = format!("{}{}", "[".repeat(MAX_JSON_DEPTH + 5), "]".repeat(MAX_JSON_DEPTH + 5));
        assert!(parse_json(&deep).is_err());

        // Invalid chat-permissions.json fails closed instead of exposing hidden chats.
        fs::write(paths.state_dir.join("chat-permissions.json"), "{broken").unwrap();
        let failed = call_reply(
            &paths,
            r#"{"jsonrpc":"2.0","id":21,"method":"tools/call","params":{"name":"list_targets","arguments":{}}}"#,
        );
        assert!(failed.contains("\"code\":-32003"));
        assert!(failed.contains("permission_store_invalid"));
    }
}
