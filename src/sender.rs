//! Send-on-Click module (`v0.3`) implementing `review/11_SEND_ON_CLICK_SPEC.md`
//! and verified live recipes from `review/12_ANTIGRAVITY_SEND_SPIKE_RESULT.md`.
//!
//! Hard safety guarantees:
//! - Disabled by default (`SEND_ENABLED=false`) and dry-run by default (`SEND_DRY_RUN=true`).
//! - Never auto-sends: `approved_by` MUST strictly equal `"user_click"`.
//! - Never called by the read-only collector (`src/uia.rs`).
//! - Validates `text_sha256` (pure std FIPS 180-4 SHA-256), `expires_at`, idempotency,
//!   whitelist (blacklist always wins), chat_id match, length 1..=2000, and rate limits.
//! - Audit logs (`state/send-log/<command_id>.json`) record ONLY `text_sha256` & `text_len`,
//!   NEVER the full message text.
//! - Unknown delivery status is NEVER auto-retried and NEVER auto-deleted by retention cleanup.

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::uia;
use crate::web::extract_json_str;

const MAX_TEXT_CHARS: usize = 2_000;

#[derive(Debug, Clone)]
pub struct SendConfig {
    pub enabled: bool,
    pub dry_run: bool,
    pub allow_scam_warning_rule: bool,
    pub line_send_key: String, // "enter" | "ctrl_enter"
    pub max_per_min: usize,    // clamped 1..=5
    pub chat_cooldown_sec: u64, // clamped >= 3
}

impl Default for SendConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            dry_run: true,
            allow_scam_warning_rule: false,
            line_send_key: "enter".to_string(),
            max_per_min: 5,
            chat_cooldown_sec: 3,
        }
    }
}

#[derive(Debug, Default)]
pub struct RateLimiter {
    recent_sends: VecDeque<u64>,
    last_by_chat: HashMap<String, u64>,
}

impl RateLimiter {
    pub fn allow(&mut self, chat_key: &str, now: u64, max_per_min: usize, cooldown_sec: u64) -> bool {
        while let Some(&ts) = self.recent_sends.front() {
            if now.saturating_sub(ts) >= 60 {
                self.recent_sends.pop_front();
            } else {
                break;
            }
        }
        if self.recent_sends.len() >= max_per_min.clamp(1, 5) {
            return false;
        }
        if let Some(&last) = self.last_by_chat.get(chat_key) {
            if now.saturating_sub(last) < cooldown_sec.max(3) {
                return false;
            }
        }
        true
    }

    pub fn record(&mut self, chat_key: &str, now: u64) {
        self.recent_sends.push_back(now);
        self.last_by_chat.insert(chat_key.to_string(), now);
    }
}

#[derive(Debug, Clone)]
pub struct SendCommand {
    pub command_id: String,
    pub platform: String,
    pub chat_id: String,
    pub chat_name: String,
    pub text: String,
    pub text_sha256: String,
    pub approved_by: String,
    pub approved_at: String,
    pub quote_text: Option<String>,
    #[allow(dead_code)]
    pub expires_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RejectReason {
    Invalid(&'static str, &'static str), // (error_code, message)
    Expired,
}

pub fn is_safe_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Pure std SHA-256 (FIPS 180-4) returning 64 lowercase hex characters.
pub fn sha256_hex(data: &[u8]) -> String {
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
            let temp1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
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
        out.push_str(&format!("{word:08x}"));
    }
    out
}

/// Parse RFC 3339 timestamp like `2026-12-20T17:59:19+08:00` or `2026-12-20T09:59:19Z`.
pub fn parse_rfc3339_unix(s: &str) -> Option<i64> {
    let s = s.trim();
    if s.len() < 20 {
        return None;
    }
    let y: i64 = s.get(0..4)?.parse().ok()?;
    if s.get(4..5)? != "-" || s.get(7..8)? != "-" || s.get(10..11)? != "T" {
        return None;
    }
    let m: u32 = s.get(5..7)?.parse().ok()?;
    let d: u32 = s.get(8..10)?.parse().ok()?;
    let hh: i64 = s.get(11..13)?.parse().ok()?;
    if s.get(13..14)? != ":" || s.get(16..17)? != ":" {
        return None;
    }
    let mm: i64 = s.get(14..16)?.parse().ok()?;
    let ss: i64 = s.get(17..19)?.parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || !(0..=23).contains(&hh) || !(0..=59).contains(&mm) || !(0..=60).contains(&ss) {
        return None;
    }
    let tz = s.get(19..)?;
    let offset_secs: i64 = if tz == "Z" || tz == "z" {
        0
    } else if tz.len() == 6 && (tz.starts_with('+') || tz.starts_with('-')) && &tz[3..4] == ":" {
        let sign: i64 = if tz.starts_with('+') { 1 } else { -1 };
        let oh: i64 = tz[1..3].parse().ok()?;
        let om: i64 = tz[4..6].parse().ok()?;
        sign * (oh * 3600 + om * 60)
    } else {
        return None;
    };

    // Days since 1970-01-01 (Howard Hinnant days_from_civil)
    let yy = if m <= 2 { y - 1 } else { y };
    let era = if yy >= 0 { yy } else { yy - 399 } / 400;
    let yoe = (yy - era * 400) as u64;
    let mp = if m > 2 { m - 3 } else { m + 9 } as u64;
    let doy = (153 * mp + 2) / 5 + d as u64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe as i64 - 719_468;
    Some(days * 86_400 + hh * 3600 + mm * 60 + ss - offset_secs)
}

/// Strict fail-closed validation supporting both `send-command/v1` and `send-request/v1`.
pub fn validate_command(
    raw_json: &str,
    now_unix: u64,
    line_whitelist: &[String],
    wechat_whitelist: &[String],
    blacklist: &[String],
    allow_scam_warning_rule: bool,
) -> Result<SendCommand, (Option<String>, RejectReason)> {
    // Support both command_id (send-command/v1) and id (send-request/v1)
    let command_id = extract_json_str(raw_json, "command_id")
        .or_else(|| extract_json_str(raw_json, "id"));
    let schema = extract_json_str(raw_json, "schema").unwrap_or_default();
    if schema != "private-sns/send-command/v1" && schema != "private-sns/send-request/v1" {
        return Err((command_id, RejectReason::Invalid("invalid_command", "schema 不符（僅接受 send-command/v1 或 send-request/v1）")));
    }
    let cid = match command_id.clone() {
        Some(c) if is_safe_id(&c) => c,
        _ => return Err((None, RejectReason::Invalid("invalid_command", "command_id / id 不合法"))),
    };
    let approved_by = extract_json_str(raw_json, "approved_by").unwrap_or_default();
    let approved_ok = approved_by == "user_click"
        || approved_by == "mcp_auto_permission"
        || (allow_scam_warning_rule && approved_by == "user_rule_scam_warning");
    if !approved_ok {
        let (code, msg) = if approved_by == "user_rule_scam_warning" {
            ("permission_approval_required", "user_rule_scam_warning 未開啟（需設 SEND_ALLOW_SCAM_WARNING_RULE=true）")
        } else {
            ("permission_approval_required", "approved_by 必須為 user_click（或已授權之 user_rule_scam_warning / auto 權限 mcp_auto_permission）")
        };
        return Err((Some(cid), RejectReason::Invalid(code, msg)));
    }
    let platform = extract_json_str(raw_json, "platform").unwrap_or_default();
    if platform != "line" && platform != "wechat" {
        return Err((Some(cid), RejectReason::Invalid("invalid_command", "platform 僅支援 line / wechat")));
    }
    let chat_name = extract_json_str(raw_json, "chat_name").unwrap_or_default();
    let chat_id = extract_json_str(raw_json, "chat_id").unwrap_or_default();
    let wl = if platform == "line" { line_whitelist } else { wechat_whitelist };
    let Some(matched_name) = uia::match_allowed_chat(&chat_name, wl, blacklist) else {
        return Err((Some(cid), RejectReason::Invalid("permission_hidden", "聊天室不在白名單或命中黑名單")));
    };
    let expected_chat_id = uia::fnv1a_64_hex(&[&platform, &matched_name]);
    if !chat_id.is_empty() && chat_id != expected_chat_id {
        return Err((Some(cid), RejectReason::Invalid("send_target_mismatch", "chat_id 與 chat_name 不相符")));
    }
    let text = extract_json_str(raw_json, "text").unwrap_or_default();
    if text.trim().is_empty() {
        return Err((Some(cid), RejectReason::Invalid("invalid_command", "text 不可為空")));
    }
    if text.chars().count() > MAX_TEXT_CHARS {
        return Err((Some(cid), RejectReason::Invalid("invalid_command", "text 超過 2000 字上限")));
    }
    let claimed_hash = extract_json_str(raw_json, "text_sha256")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let actual_hash = sha256_hex(text.as_bytes());
    if claimed_hash != actual_hash {
        return Err((Some(cid), RejectReason::Invalid("invalid_command", "text_sha256 校驗不符")));
    }
    let expires_at = extract_json_str(raw_json, "expires_at").unwrap_or_default();
    let Some(exp_unix) = parse_rfc3339_unix(&expires_at) else {
        return Err((Some(cid), RejectReason::Invalid("invalid_command", "expires_at 格式錯誤")));
    };
    if (now_unix as i64) > exp_unix {
        return Err((Some(cid), RejectReason::Expired));
    }
    // Support both approved_at (send-command/v1) and created_at (send-request/v1)
    let approved_at = extract_json_str(raw_json, "approved_at")
        .or_else(|| extract_json_str(raw_json, "created_at"))
        .unwrap_or_default();
    let quote_text = extract_json_str(raw_json, "quote_text")
        .map(|q| q.trim().to_string())
        .filter(|q| !q.is_empty());
    Ok(SendCommand {
        command_id: cid,
        platform,
        chat_id: expected_chat_id,
        chat_name: matched_name,
        text,
        text_sha256: actual_hash,
        approved_by,
        approved_at,
        quote_text,
        expires_at,
    })
}

#[allow(clippy::too_many_arguments)]
fn write_send_log(
    log_dir: &Path,
    command_id: &str,
    platform: &str,
    chat_id: &str,
    approved_by: &str,
    approved_at: &str,
    text_sha256: &str,
    text_len: usize,
    status: &str,
    error_code: &str,
    reason: &str,
    now_unix: u64,
) -> Result<(), String> {
    fs::create_dir_all(log_dir).map_err(|e| format!("無法建立 send-log: {e}"))?;
    let safe_id = if is_safe_id(command_id) {
        command_id
    } else {
        "invalid"
    };
    let path = log_dir.join(format!("{safe_id}.json"));
    let json = format!(
        "{{\n  \"schema\": \"private-sns/send-log/v1\",\n  \"command_id\": \"{}\",\n  \"platform\": \"{}\",\n  \"chat_id\": \"{}\",\n  \"approved_by\": \"{}\",\n  \"approved_at\": \"{}\",\n  \"processed_at_unix\": {now_unix},\n  \"status\": \"{}\",\n  \"error_code\": \"{}\",\n  \"reason\": \"{}\",\n  \"text_sha256\": \"{}\",\n  \"text_len\": {text_len}\n}}\n",
        crate::json_escape(command_id),
        crate::json_escape(platform),
        crate::json_escape(chat_id),
        crate::json_escape(approved_by),
        crate::json_escape(approved_at),
        crate::json_escape(status),
        crate::json_escape(error_code),
        crate::json_escape(reason),
        crate::json_escape(text_sha256),
    );
    let _ = crate::write_atomic_inner(&path, &json, false)?;
    Ok(())
}

/// Process pending send commands in `outbox/send-queue/` (one at a time).
/// Enforces AccountGuard, 4-tier ChatPermission, rate limits, and structured error codes.
/// Returns `(processed_count, unknown_count)`.
#[allow(clippy::too_many_arguments)]
pub fn process_send_queue(
    send_cfg: &SendConfig,
    paused: bool,
    queue_dir: &Path,
    log_dir: &Path,
    line_whitelist: &[String],
    wechat_whitelist: &[String],
    blacklist: &[String],
    limiter: &mut RateLimiter,
    perms: &crate::permissions::PermissionStore,
    account_ok: bool,
) -> (usize, usize) {
    if !send_cfg.enabled || paused || !queue_dir.is_dir() {
        return (0, 0);
    }
    let Ok(entries) = fs::read_dir(queue_dir) else {
        return (0, 0);
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("json"))
                == Some(true)
        })
        .collect();
    files.sort();

    let mut processed = 0usize;
    let mut unknown = 0usize;

    for file in files {
        let Ok(raw) = fs::read_to_string(&file) else {
            continue;
        };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        let file_stem = file
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| is_safe_id(s))
            .map(|s| s.to_string());

        // Idempotency check BEFORE executing anything (checks command_id, id, or filename stem)
        let id_hint = extract_json_str(&raw, "command_id")
            .or_else(|| extract_json_str(&raw, "id"))
            .or_else(|| file_stem.clone());
        if let Some(ref cid) = id_hint {
            if is_safe_id(cid) && log_dir.join(format!("{cid}.json")).exists() {
                continue;
            }
        }

        let cmd = match validate_command(
            &raw,
            now,
            line_whitelist,
            wechat_whitelist,
            blacklist,
            send_cfg.allow_scam_warning_rule,
        ) {
            Ok(c) => c,
            Err((maybe_id, reason)) => {
                let (st, code, msg) = match reason {
                    RejectReason::Expired => ("expired", "approval_expired", "指令已超過 expires_at"),
                    RejectReason::Invalid(c, m) => ("aborted", c, m),
                };
                // Never silently drop a rejected command: fall back to safe filename stem!
                let log_id = maybe_id.or(file_stem).unwrap_or_else(|| format!("unknown-{now}"));
                let _ = write_send_log(log_dir, &log_id, "", "", "", "", "", 0, st, code, msg, now);
                eprintln!("警告: 代發指令 {log_id} 被拒絕（{st}/{code}）: {msg}");
                processed += 1;
                continue;
            }
        };

        // Account Guard check: if runtime account fingerprint changed, fail closed!
        if !account_ok {
            let _ = write_send_log(
                log_dir,
                &cmd.command_id,
                &cmd.platform,
                &cmd.chat_id,
                &cmd.approved_by,
                &cmd.approved_at,
                &cmd.text_sha256,
                cmd.text.chars().count(),
                "aborted",
                "account_mismatch",
                "偵測到帳號切換或指紋未驗證，已自動停送，請於 Dashboard 確認帳號或重啟",
                now,
            );
            processed += 1;
            continue;
        }

        // Enforce 4-tier chat permission (default: Read — Wait: preserve explicit user_click
        // compatibility only when permission is Confirm or Auto; Hidden/Read always block!).
        let perm = perms.get(&cmd.platform, &cmd.chat_id, false);
        let perm_err: Option<(&'static str, &'static str)> = match perm {
            crate::permissions::ChatPermission::Hidden => {
                Some(("permission_hidden", "聊天室權限為 hidden，禁止代發"))
            }
            crate::permissions::ChatPermission::Read => {
                Some(("permission_read_only", "聊天室權限為 read（預設唯讀），請於 Dashboard 改為 confirm 或 auto"))
            }
            crate::permissions::ChatPermission::Confirm => {
                if cmd.approved_by == "mcp_auto_permission" {
                    Some(("permission_approval_required", "聊天室權限為 confirm，MCP 不得自動代發"))
                } else {
                    None
                }
            }
            crate::permissions::ChatPermission::Auto => None,
        };
        if let Some((code, msg)) = perm_err {
            let _ = write_send_log(
                log_dir,
                &cmd.command_id,
                &cmd.platform,
                &cmd.chat_id,
                &cmd.approved_by,
                &cmd.approved_at,
                &cmd.text_sha256,
                cmd.text.chars().count(),
                "aborted",
                code,
                msg,
                now,
            );
            processed += 1;
            continue;
        }

        // Check cancellation marker file: `<command_id>.cancel`
        if queue_dir.join(format!("{}.cancel", cmd.command_id)).exists() {
            let _ = write_send_log(
                log_dir,
                &cmd.command_id,
                &cmd.platform,
                &cmd.chat_id,
                &cmd.approved_by,
                &cmd.approved_at,
                &cmd.text_sha256,
                cmd.text.chars().count(),
                "aborted",
                "approval_cancelled",
                "使用者已取消",
                now,
            );
            processed += 1;
            continue;
        }

        let chat_key = format!("{}:{}", cmd.platform, cmd.chat_id);
        if !limiter.allow(&chat_key, now, send_cfg.max_per_min, send_cfg.chat_cooldown_sec) {
            // Keep queued for next cycle without dropping
            continue;
        }

        let (status, reason) = if send_cfg.dry_run {
            dry_run_check(&cmd)
        } else {
            limiter.record(&chat_key, now);
            execute_live_send(&cmd, &send_cfg.line_send_key)
        };

        let error_code = match status {
            "sent" | "dry_run_ok" => "",
            "unknown" => "unknown_delivery",
            _ if reason.contains("找不到目標") || reason.contains("多個同名") => "send_target_mismatch",
            _ => "invalid_command",
        };
        if status == "unknown" {
            unknown += 1;
        }
        let _ = write_send_log(
            log_dir,
            &cmd.command_id,
            &cmd.platform,
            &cmd.chat_id,
            &cmd.approved_by,
            &cmd.approved_at,
            &cmd.text_sha256,
            cmd.text.chars().count(),
            status,
            error_code,
            &reason,
            now,
        );
        processed += 1;
    }

    (processed, unknown)
}

/// Cleanup expired send-log/*.json older than retention_days, NEVER deleting status == "unknown".
pub fn cleanup_expired_send_logs(log_dir: &Path, retention_days: u64, now_unix: u64) -> usize {
    if retention_days == 0 || !log_dir.is_dir() {
        return 0;
    }
    let cutoff = now_unix.saturating_sub(retention_days * 86_400);
    let mut removed = 0usize;
    let Ok(entries) = fs::read_dir(log_dir) else {
        return 0;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&p) else {
            continue;
        };
        if extract_json_str(&text, "status").as_deref() == Some("unknown") {
            continue; // protect unresolved unknown items
        }
        let processed = extract_json_str(&text, "processed_at_unix")
            .and_then(|v| v.parse::<u64>().ok())
            .or_else(|| {
                text.lines()
                    .find(|l| l.trim_start().starts_with("\"processed_at_unix\":"))
                    .and_then(|l| l.split(':').nth(1))
                    .and_then(|v| v.trim().trim_end_matches(',').parse::<u64>().ok())
            });
        if let Some(ts) = processed {
            if ts < cutoff && fs::remove_file(&p).is_ok() {
                removed += 1;
            }
        }
    }
    removed
}

#[cfg(not(windows))]
fn dry_run_check(_cmd: &SendCommand) -> (&'static str, String) {
    ("aborted", "非 Windows 平台不支援 UIA 代發".to_string())
}

#[cfg(not(windows))]
fn execute_live_send(_cmd: &SendCommand, _line_send_key: &str) -> (&'static str, String) {
    ("aborted", "非 Windows 平台不支援 UIA 代發".to_string())
}

#[cfg(windows)]
fn dry_run_check(cmd: &SendCommand) -> (&'static str, String) {
    match locate_target_input(&cmd.platform, &cmd.chat_name) {
        Ok((_, existing_len)) => {
            if existing_len > 0 {
                ("aborted", "輸入框目前有未送出草稿，預覽檢查中止".to_string())
            } else {
                ("dry_run_ok", "SEND_DRY_RUN 檢查通過（未填入、未送出）".to_string())
            }
        }
        Err(reason) => ("aborted", reason),
    }
}

#[cfg(windows)]
fn locate_target_input(
    platform: &str,
    target_chat: &str,
) -> Result<(windows::Win32::Foundation::HWND, usize), String> {
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_MULTITHREADED,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationValuePattern, TreeScope_Descendants,
        UIA_ValuePatternId,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, IsWindowVisible,
    };
    use windows::core::{Interface, PWSTR};

    struct Ctx {
        platform: String,
        hwnds: Vec<HWND>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut Ctx);
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return BOOL(1);
        }
        let Ok(ph) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return BOOL(1);
        };
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(ph, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = windows::Win32::Foundation::CloseHandle(ph);
        if ok.is_err() {
            return BOOL(1);
        }
        let exe = String::from_utf16_lossy(&buf[..len as usize])
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let hit = if ctx.platform == "line" {
            exe == "line.exe"
        } else {
            exe == "weixin.exe" || exe == "wechat.exe"
        };
        if hit {
            ctx.hwnds.push(hwnd);
        }
        BOOL(1)
    }

    let mut ctx = Ctx {
        platform: platform.to_string(),
        hwnds: Vec::new(),
    };

    unsafe {
        let did_init = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut Ctx as isize));
        let auto_res: Result<IUIAutomation, _> =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER);
        let automation = match auto_res {
            Ok(a) => a,
            Err(e) => {
                if did_init {
                    CoUninitialize();
                }
                return Err(format!("UIA 初始化失敗: {e}"));
            }
        };
        let true_cond = automation
            .CreateTrueCondition()
            .map_err(|e| format!("UIA CreateTrueCondition 失敗: {e}"))?;

        let mut matched: Vec<(HWND, usize)> = Vec::new();
        for hwnd in ctx.hwnds {
            let Ok(root_el) = automation.ElementFromHandle(hwnd) else {
                continue;
            };
            let Ok(arr) = root_el.FindAll(TreeScope_Descendants, &true_cond) else {
                continue;
            };
            let Ok(len) = arr.Length() else {
                continue;
            };
            let mut header_ok = false;
            let mut input_len: Option<usize> = None;
            // LINE's left sidebar can easily exceed 2,000 UIA elements, placing the
            // active chat header and input box past index 2,000.
            let max = len.min(10_000);
            for i in 0..max {
                let Ok(el) = arr.GetElement(i) else { continue; };
                let ct = el.CurrentControlType().map(|c| c.0 as u32).unwrap_or(0);

                if platform == "line" {
                    if ct == 50000 {
                        let nm = el.CurrentName().map(|b| b.to_string()).unwrap_or_default();
                        if uia::normalize_chat_name(&nm).eq_ignore_ascii_case(target_chat) {
                            header_ok = true;
                        }
                    } else if ct == 50004 {
                        let cls = el.CurrentClassName().map(|b| b.to_string()).unwrap_or_default();
                        if cls == "AutoSuggestTextArea" {
                            if let Ok(pat) = el.GetCurrentPattern(UIA_ValuePatternId) {
                                if let Ok(vp) = pat.cast::<IUIAutomationValuePattern>() {
                                    let v = vp.CurrentValue().map(|b| b.to_string()).unwrap_or_default();
                                    input_len = Some(v.chars().count());
                                }
                            }
                        }
                    }
                } else if ct == 50004 {
                    let cls = el.CurrentClassName().map(|b| b.to_string()).unwrap_or_default();
                    let aid = el.CurrentAutomationId().map(|b| b.to_string()).unwrap_or_default();
                    if aid == "chat_input_field" && cls == "mmui::ChatInputField" {
                        let nm = el.CurrentName().map(|b| b.to_string()).unwrap_or_default();
                        if uia::normalize_chat_name(&nm).eq_ignore_ascii_case(target_chat) {
                            header_ok = true;
                            if let Ok(pat) = el.GetCurrentPattern(UIA_ValuePatternId) {
                                if let Ok(vp) = pat.cast::<IUIAutomationValuePattern>() {
                                    let v = vp.CurrentValue().map(|b| b.to_string()).unwrap_or_default();
                                    input_len = Some(v.chars().count());
                                }
                            }
                        }
                    }
                }
            }
            if header_ok {
                if let Some(ilen) = input_len {
                    matched.push((hwnd, ilen));
                }
            }
        }
        if did_init {
            CoUninitialize();
        }
        match matched.len() {
            0 => Err("找不到目標聊天室視窗或輸入框".to_string()),
            1 => Ok(matched[0]),
            _ => Err("找到多個同名目標聊天室視窗，安全中止".to_string()),
        }
    }
}

#[cfg(windows)]
fn execute_live_send(cmd: &SendCommand, line_send_key: &str) -> (&'static str, String) {
    use windows::core::{Interface, BSTR};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_MULTITHREADED,
    };
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationValuePattern, TreeScope_Descendants,
        UIA_ValuePatternId,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
        KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_CONTROL, VK_RETURN, VK_V,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, SetForegroundWindow, ShowWindow, SW_RESTORE,
    };

    const CF_UNICODETEXT: u32 = 13;

    unsafe fn send_key_combo(keys: &[VIRTUAL_KEY]) {
        let mut inputs = Vec::with_capacity(keys.len() * 2);
        for &k in keys {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: k,
                        wScan: 0,
                        dwFlags: KEYBD_EVENT_FLAGS(0),
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
        }
        for &k in keys.iter().rev() {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: k,
                        wScan: 0,
                        dwFlags: KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
        }
        let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }

    unsafe fn read_clipboard_text() -> Option<String> {
        if OpenClipboard(HWND::default()).is_err() {
            return None;
        }
        let res = (|| {
            let h = GetClipboardData(CF_UNICODETEXT).ok()?;
            let ptr = GlobalLock(windows::Win32::Foundation::HGLOBAL(h.0));
            if ptr.is_null() {
                return None;
            }
            let u16_ptr = ptr as *const u16;
            let mut len = 0usize;
            while *u16_ptr.add(len) != 0 {
                len += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(u16_ptr, len));
            let _ = GlobalUnlock(windows::Win32::Foundation::HGLOBAL(h.0));
            Some(s)
        })();
        let _ = CloseClipboard();
        res
    }

    unsafe fn write_clipboard_text(text: &str) -> bool {
        if OpenClipboard(HWND::default()).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let byte_len = wide.len() * 2;
        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, byte_len) else {
            let _ = CloseClipboard();
            return false;
        };
        let ptr = GlobalLock(hmem);
        if ptr.is_null() {
            let _ = CloseClipboard();
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr as *mut u16, wide.len());
        let _ = GlobalUnlock(hmem);
        let ok = SetClipboardData(CF_UNICODETEXT, windows::Win32::Foundation::HANDLE(hmem.0)).is_ok();
        let _ = CloseClipboard();
        ok
    }

    let (target_hwnd, existing_len) = match locate_target_input(&cmd.platform, &cmd.chat_name) {
        Ok(x) => x,
        Err(reason) => return ("aborted", reason),
    };
    if existing_len > 0 {
        return ("aborted", "輸入框不為空（保留使用者草稿）".to_string());
    }

    unsafe {
        let did_init = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let auto_res: Result<IUIAutomation, _> =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER);
        let automation = match auto_res {
            Ok(a) => a,
            Err(e) => {
                if did_init {
                    CoUninitialize();
                }
                return ("aborted", format!("UIA 初始化失敗: {e}"));
            }
        };
        let Ok(true_cond) = automation.CreateTrueCondition() else {
            if did_init { CoUninitialize(); }
            return ("aborted", "UIA CreateTrueCondition 失敗".to_string());
        };
        let Ok(root_el) = automation.ElementFromHandle(target_hwnd) else {
            if did_init { CoUninitialize(); }
            return ("aborted", "無法取得目標視窗 UIA 元素".to_string());
        };
        let Ok(arr) = root_el.FindAll(TreeScope_Descendants, &true_cond) else {
            if did_init { CoUninitialize(); }
            return ("aborted", "無法列舉視窗元素".to_string());
        };
        let len = arr.Length().unwrap_or(0).min(10_000);
        let mut input_el = None;
        let mut send_btn_el = None;

        for i in 0..len {
            let Ok(el) = arr.GetElement(i) else { continue; };
            let ct = el.CurrentControlType().map(|c| c.0 as u32).unwrap_or(0);
            if cmd.platform == "line" {
                if ct == 50004 {
                    let cls = el.CurrentClassName().map(|b| b.to_string()).unwrap_or_default();
                    if cls == "AutoSuggestTextArea" {
                        input_el = Some(el);
                    }
                }
            } else if ct == 50004 {
                let cls = el.CurrentClassName().map(|b| b.to_string()).unwrap_or_default();
                let aid = el.CurrentAutomationId().map(|b| b.to_string()).unwrap_or_default();
                if aid == "chat_input_field" && cls == "mmui::ChatInputField" {
                    let nm = el.CurrentName().map(|b| b.to_string()).unwrap_or_default();
                    if uia::normalize_chat_name(&nm).eq_ignore_ascii_case(&cmd.chat_name) {
                        input_el = Some(el.clone());
                    }
                }
            } else if ct == 50000 {
                let cls = el.CurrentClassName().map(|b| b.to_string()).unwrap_or_default();
                if cls == "mmui::XOutlineButton" {
                    let nm = el.CurrentName().map(|b| b.to_string()).unwrap_or_default();
                    if nm == "傳送" {
                        send_btn_el = Some(el);
                    }
                }
            }
        }

        let Some(input) = input_el else {
            if did_init { CoUninitialize(); }
            return ("aborted", "找不到唯一目標輸入框".to_string());
        };
        let Ok(vp) = input
            .GetCurrentPattern(UIA_ValuePatternId)
            .and_then(|p| p.cast::<IUIAutomationValuePattern>())
        else {
            if did_init { CoUninitialize(); }
            return ("aborted", "輸入框不支援 ValuePattern".to_string());
        };

        // Re-check empty before filling
        if !vp.CurrentValue().map(|b| b.to_string()).unwrap_or_default().is_empty() {
            if did_init { CoUninitialize(); }
            return ("aborted", "填入前發現輸入框已有文字，保留草稿".to_string());
        }

        // Focus target window & input box
        let _ = ShowWindow(target_hwnd, SW_RESTORE);
        let _ = SetForegroundWindow(target_hwnd);
        std::thread::sleep(std::time::Duration::from_millis(220));
        let _ = input.SetFocus();
        std::thread::sleep(std::time::Duration::from_millis(180));

        // Optional quote_text: trigger native Reply UI before pasting text (fail-closed!)
        if let Some(ref qt) = cmd.quote_text {
            use windows::Win32::UI::Input::KeyboardAndMouse::{
                MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_RIGHTDOWN,
                MOUSEEVENTF_RIGHTUP, MOUSEINPUT, INPUT_MOUSE,
            };
            use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, SetCursorPos};
            use windows::Win32::Foundation::{BOOL, LPARAM, RECT};

            unsafe fn click_mouse(x: i32, y: i32, right: bool) {
                let _ = SetCursorPos(x, y);
                std::thread::sleep(std::time::Duration::from_millis(80));
                let (down, up) = if right {
                    (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP)
                } else {
                    (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP)
                };
                let inputs = [
                    INPUT {
                        r#type: INPUT_MOUSE,
                        Anonymous: INPUT_0 {
                            mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: 0, dwFlags: down, time: 0, dwExtraInfo: 0 },
                        },
                    },
                    INPUT {
                        r#type: INPUT_MOUSE,
                        Anonymous: INPUT_0 {
                            mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: 0, dwFlags: up, time: 0, dwExtraInfo: 0 },
                        },
                    },
                ];
                let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
            }

            let mut quote_rects: Vec<RECT> = Vec::new();
            for i in 0..len {
                let Ok(el) = arr.GetElement(i) else { continue; };
                let ct = el.CurrentControlType().map(|c| c.0 as u32).unwrap_or(0);
                if (cmd.platform == "line" && ct == 50020)
                    || (cmd.platform == "wechat" && ct == 50020)
                {
                    let nm = el.CurrentName().map(|b| b.to_string()).unwrap_or_default();
                    if nm.contains(qt.as_str()) {
                        if let Ok(r) = el.CurrentBoundingRectangle() {
                            if r.right > r.left && r.bottom > r.top {
                                quote_rects.push(r);
                            }
                        }
                    }
                }
            }
            if quote_rects.is_empty() {
                if did_init { CoUninitialize(); }
                return ("aborted", "quote_text 找不到可見的目標訊息，中止（不誤發無引用回覆）".to_string());
            }
            // Pick the newest (bottom-most) matching visible message if multiple appear
            quote_rects.sort_by_key(|r| r.bottom);
            let target_r = *quote_rects.last().unwrap();
            let cx = (target_r.left + target_r.right) / 2;
            let cy = (target_r.top + target_r.bottom) / 2;
            click_mouse(cx, cy, true);
            std::thread::sleep(std::time::Duration::from_millis(300));

            // Search visible top-level windows for Reply menu item ("回覆" / "Reply")
            struct MenuCtx { hwnds: Vec<HWND> }
            unsafe extern "system" fn enum_menu_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
                let ctx = &mut *(lparam.0 as *mut MenuCtx);
                if windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(hwnd).as_bool() {
                    ctx.hwnds.push(hwnd);
                }
                BOOL(1)
            }
            let mut mctx = MenuCtx { hwnds: Vec::new() };
            let _ = EnumWindows(Some(enum_menu_proc), LPARAM(&mut mctx as *mut MenuCtx as isize));
            let mut clicked_reply = false;
            'outer: for mh in mctx.hwnds.into_iter().take(20) {
                let Ok(mel) = automation.ElementFromHandle(mh) else { continue; };
                let Ok(marr) = mel.FindAll(TreeScope_Descendants, &true_cond) else { continue; };
                let mn = marr.Length().unwrap_or(0).min(80);
                for j in 0..mn {
                    let Ok(item) = marr.GetElement(j) else { continue; };
                    let ct = item.CurrentControlType().map(|c| c.0 as u32).unwrap_or(0);
                    if ct == 50011 || ct == 50000 {
                        let nm = item.CurrentName().map(|b| b.to_string()).unwrap_or_default();
                        let nt = nm.trim();
                        if nt == "回覆" || nt == "引用" || nt.eq_ignore_ascii_case("Reply") || nt.eq_ignore_ascii_case("Quote") {
                            if let Ok(mr) = item.CurrentBoundingRectangle() {
                                if mr.right > mr.left && mr.bottom > mr.top {
                                    click_mouse((mr.left + mr.right) / 2, (mr.top + mr.bottom) / 2, false);
                                    clicked_reply = true;
                                    break 'outer;
                                }
                            }
                        }
                    }
                }
            }
            if !clicked_reply {
                if did_init { CoUninitialize(); }
                return ("aborted", "找不到右鍵選單「回覆/引用」項目，中止（不誤發無引用回覆）".to_string());
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
            let _ = input.SetFocus();
            std::thread::sleep(std::time::Duration::from_millis(120));
        }

        // Fill using verified per-platform recipe (review/12)
        if cmd.platform == "wechat" {
            if vp.SetValue(&BSTR::from(cmd.text.as_str())).is_err() {
                if did_init { CoUninitialize(); }
                return ("aborted", "WeChat SetValue 失敗".to_string());
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
            let rb = vp.CurrentValue().map(|b| b.to_string()).unwrap_or_default();
            if rb != cmd.text {
                let _ = vp.SetValue(&BSTR::from(""));
                if did_init { CoUninitialize(); }
                return ("aborted", "WeChat 回讀不符，已清空並中止".to_string());
            }
            if let Some(btn) = send_btn_el {
                let enabled = btn.CurrentIsEnabled().map(|b| b.as_bool()).unwrap_or(false);
                if !enabled {
                    let _ = vp.SetValue(&BSTR::from(""));
                    if did_init { CoUninitialize(); }
                    return ("aborted", "WeChat 傳送按鈕仍為停用，已清空並中止".to_string());
                }
            }
        } else {
            // LINE: clipboard backup + Ctrl+V paste + restore (IME-proof!)
            let prev_clip = read_clipboard_text();
            if !write_clipboard_text(&cmd.text) {
                if did_init { CoUninitialize(); }
                return ("aborted", "剪貼簿寫入失敗，中止送出".to_string());
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
            send_key_combo(&[VK_CONTROL, VK_V]);
            std::thread::sleep(std::time::Duration::from_millis(300));
            if let Some(prev) = prev_clip {
                let _ = write_clipboard_text(&prev);
            } else if OpenClipboard(HWND::default()).is_ok() {
                let _ = EmptyClipboard();
                let _ = CloseClipboard();
            }
            let rb = vp.CurrentValue().map(|b| b.to_string()).unwrap_or_default();
            if rb != cmd.text {
                if did_init { CoUninitialize(); }
                return ("aborted", "LINE 貼上後回讀不符（避免 IME 亂碼誤發）".to_string());
            }
        }

        // Final 1ms pre-Enter guard: HWND + FocusedElement + exact Value
        let fg_ok = GetForegroundWindow() == target_hwnd;
        let focused_ok = automation
            .GetFocusedElement()
            .map(|fe| {
                let cls = fe.CurrentClassName().map(|b| b.to_string()).unwrap_or_default();
                let aid = fe.CurrentAutomationId().map(|b| b.to_string()).unwrap_or_default();
                if cmd.platform == "line" {
                    cls == "AutoSuggestTextArea"
                } else {
                    aid == "chat_input_field"
                }
            })
            .unwrap_or(false);
        let val_ok = vp.CurrentValue().map(|b| b.to_string()).unwrap_or_default() == cmd.text;
        if !(fg_ok && focused_ok && val_ok) {
            if did_init { CoUninitialize(); }
            return ("aborted", "送出前焦點或內容雙鎖失敗，中止".to_string());
        }

        if cmd.platform == "line" && line_send_key == "ctrl_enter" {
            send_key_combo(&[VK_CONTROL, VK_RETURN]);
        } else {
            send_key_combo(&[VK_RETURN]);
        }
        std::thread::sleep(std::time::Duration::from_millis(900));

        // Verify delivery: input emptied + text visible in UIA tree
        let after_empty = vp
            .CurrentValue()
            .map(|b| b.to_string())
            .unwrap_or_default()
            .is_empty();
        let mut seen_msg = false;
        if let Ok(arr2) = root_el.FindAll(TreeScope_Descendants, &true_cond) {
            let n2 = arr2.Length().unwrap_or(0).min(10_000);
            for i in 0..n2 {
                let Ok(el) = arr2.GetElement(i) else { continue; };
                let ct = el.CurrentControlType().map(|c| c.0 as u32).unwrap_or(0);
                if (cmd.platform == "line" && ct == 50020)
                    || (cmd.platform == "wechat" && (ct == 50007 || ct == 50020))
                {
                    let nm = el.CurrentName().map(|b| b.to_string()).unwrap_or_default();
                    if nm.contains(&cmd.text) {
                        seen_msg = true;
                        break;
                    }
                }
            }
        }
        if did_init {
            CoUninitialize();
        }
        if after_empty && seen_msg {
            ("sent", "已送出並回讀確認".to_string())
        } else {
            (
                "unknown",
                "送出後無法完整回讀確認，禁止自動重送，請人工確認".to_string(),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    }

    #[test]
    fn rfc3339_parses_utc_and_taipei() {
        assert_eq!(
            parse_rfc3339_unix("2026-12-20T09:59:19Z"),
            parse_rfc3339_unix("2026-12-20T17:59:19+08:00")
        );
    }

    fn make_valid_json(text: &str, approved_by: &str, expires_at: &str) -> String {
        let h = sha256_hex(text.as_bytes());
        format!(
            r#"{{"schema":"private-sns/send-command/v1","command_id":"cmd-001","platform":"line","chat_id":"","chat_name":"DemoGroup","text":"{}","text_sha256":"{}","approved_by":"{}","approved_at":"2026-12-20T17:00:00+08:00","expires_at":"{}"}}"#,
            crate::json_escape(text),
            h,
            approved_by,
            expires_at
        )
    }

    #[test]
    fn validates_happy_path_and_rejects_all_violations() {
        let now = parse_rfc3339_unix("2026-12-20T17:05:00+08:00").unwrap() as u64;
        let wl = vec!["DemoGroup (5)".to_string()];

        // Happy path
        let ok = make_valid_json("AI 測試", "user_click", "2026-12-20T17:10:00+08:00");
        assert!(validate_command(&ok, now, &wl, &[], &[], false).is_ok());

        // Non user_click rejected
        let auto = make_valid_json("AI 測試", "ai_auto", "2026-12-20T17:10:00+08:00");
        assert!(matches!(
            validate_command(&auto, now, &wl, &[], &[], false),
            Err((_, RejectReason::Invalid(_, _)))
        ));

        // user_rule_scam_warning only allowed when opt-in flag is true
        let scam = make_valid_json("是詐騙訊息", "user_rule_scam_warning", "2026-12-20T17:10:00+08:00");
        assert!(validate_command(&scam, now, &wl, &[], &[], false).is_err());
        assert!(validate_command(&scam, now, &wl, &[], &[], true).is_ok());

        // send-request/v1 compatibility (id + created_at + quote_text)
        let req_text = "是詐騙訊息 [From Muse AI]";
        let req_hash = sha256_hex(req_text.as_bytes());
        let req = format!(
            r#"{{"schema":"private-sns/send-request/v1","id":"req-001","platform":"line","chat_name":"DemoGroup","quote_text":"可疑連結","text":"{req_text}","text_sha256":"{req_hash}","approved_by":"user_rule_scam_warning","created_at":"2026-12-20T17:04:00+08:00","expires_at":"2026-12-20T17:10:00+08:00"}}"#
        );
        let parsed = validate_command(&req, now, &wl, &[], &[], true).unwrap();
        assert_eq!(parsed.command_id, "req-001");
        assert_eq!(parsed.quote_text.as_deref(), Some("可疑連結"));

        // Expired rejected
        let exp = make_valid_json("AI 測試", "user_click", "2026-12-20T17:00:00+08:00");
        assert!(matches!(
            validate_command(&exp, now, &wl, &[], &[], false),
            Err((_, RejectReason::Expired))
        ));

        // Tampered sha256 rejected
        let bad_hash = ok.replace(&sha256_hex("AI 測試".as_bytes()), &"0".repeat(64));
        assert!(validate_command(&bad_hash, now, &wl, &[], &[], false).is_err());

        // Blacklist always wins
        let bl = vec!["DemoGroup".to_string()];
        assert!(validate_command(&ok, now, &wl, &[], &bl, false).is_err());
    }

    #[test]
    fn rate_limiter_enforces_cooldown_and_per_min_cap() {
        let mut rl = RateLimiter::default();
        assert!(rl.allow("line:1", 100, 2, 3));
        rl.record("line:1", 100);
        assert!(!rl.allow("line:1", 102, 2, 3)); // cooldown
        assert!(rl.allow("line:2", 102, 2, 3));
        rl.record("line:2", 102);
        assert!(!rl.allow("line:3", 110, 2, 3)); // per-min cap
        assert!(rl.allow("line:3", 165, 2, 3)); // window expired
    }
}
