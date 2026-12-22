//! A2: Windows UI Automation read-only collector.
//!
//! Strictly read-only by design:
//! - Never clicks, invokes, focuses, types, or sends messages.
//! - Filters strictly by whitelist (ignoring trailing member count like ` (5)`).
//! - Rejects blacklist BEFORE constructing any event.
//! - Never logs or returns text from non-whitelisted windows/chats.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawEvent {
    pub platform: &'static str, // "line" | "wechat"
    pub chat_name: String,
    pub sender: String,
    pub time_label: String,
    pub text: String,
    pub source: &'static str, // "window" | "list_preview"
    pub sequence: usize,
    pub mentioned: bool,
}

/// Strip trailing member count like " (5)", "(1,691)", or ", 1691人" and trim whitespace.
pub fn normalize_chat_name(raw: &str) -> String {
    let mut s = raw.trim();
    // Strip LINE OpenChat header suffix like ", 1691人"
    if let Some(comma) = s.rfind(',') {
        let tail = s[comma + 1..].trim();
        if let Some(num) = tail.strip_suffix('人') {
            let num = num.trim();
            if !num.is_empty() && num.chars().all(|c| c.is_ascii_digit() || c == ',') {
                s = s[..comma].trim();
            }
        }
    }
    if let Some(open) = s.rfind('(') {
        if s.ends_with(')') {
            let inside = &s[open + 1..s.len() - 1];
            let digits_only = !inside.is_empty()
                && inside.chars().all(|c| c.is_ascii_digit() || c == ',');
            if digits_only {
                return s[..open].trim().to_string();
            }
        }
    }
    s.to_string()
}

/// Check if a candidate chat title matches whitelist and is not blacklisted.
pub fn match_allowed_chat(
    candidate: &str,
    whitelist: &[String],
    blacklist: &[String],
) -> Option<String> {
    if whitelist.is_empty() {
        return None;
    }
    let norm_cand = normalize_chat_name(candidate);
    if norm_cand.is_empty() {
        return None;
    }
    // Blacklist ALWAYS wins.
    for b in blacklist {
        let nb = normalize_chat_name(b);
        if !nb.is_empty() && (norm_cand.eq_ignore_ascii_case(&nb) || norm_cand.contains(&nb)) {
            return None;
        }
    }
    for w in whitelist {
        let nw = normalize_chat_name(w);
        if !nw.is_empty() && norm_cand.eq_ignore_ascii_case(&nw) {
            return Some(nw);
        }
    }
    None
}

/// Match a chat list preview entry (e.g. "GroupName, 17, preview, time" or "GroupName\npreview\ntime")
/// strictly against whitelist & blacklist.
pub fn match_list_preview(
    raw: &str,
    whitelist: &[String],
    blacklist: &[String],
) -> Option<(String, String)> {
    if whitelist.is_empty() {
        return None;
    }
    // Check blacklist first against normalized first segment
    let first_seg = raw
        .split(['\n', '\r'])
        .next()
        .unwrap_or(raw)
        .split(',')
        .next()
        .unwrap_or(raw)
        .trim();
    for b in blacklist {
        let nb = normalize_chat_name(b);
        if !nb.is_empty() && (first_seg.eq_ignore_ascii_case(&nb) || first_seg.contains(&nb)) {
            return None;
        }
    }
    for w in whitelist {
        let nw = normalize_chat_name(w);
        if nw.is_empty() {
            continue;
        }
        // Check exact normalized first segment OR prefix match (for long names truncated with ...)
        let norm_first = normalize_chat_name(first_seg);
        let matches = norm_first.eq_ignore_ascii_case(&nw)
            || (nw.chars().count() >= 6 && norm_first.starts_with(&nw))
            || (norm_first.ends_with("...")
                && norm_first.len() >= 6
                && nw.starts_with(norm_first.trim_end_matches("...")));
        if matches {
            let preview = raw.trim().replace('\r', "");
            if preview.is_empty() {
                return None;
            }
            return Some((nw, preview));
        }
    }
    None
}

/// Deterministic FNV-1a 64-bit hash for message deduplication IDs.
pub fn fnv1a_64_hex(parts: &[&str]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for p in parts {
        for b in p.bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// Compute stable dedup key for an event: platform + chat_id + message_id.
/// Deliberately excludes UIA scan `sequence` so scrolling, detaching windows, or
/// new messages shifting tree indices NEVER re-emit existing messages with new IDs.
/// Same (platform, normalized chat_name, sender, normalized time_label, text) == same event.
pub fn make_event_ids(ev: &RawEvent) -> (String, String, String) {
    let norm_chat = normalize_chat_name(&ev.chat_name);
    let norm_time = ev.time_label.trim().trim_end_matches(',').trim();
    let norm_sender = ev.sender.trim();
    let norm_text = ev.text.trim();
    let chat_id = fnv1a_64_hex(&[ev.platform, &norm_chat]);
    let message_id = fnv1a_64_hex(&[
        ev.platform,
        &norm_chat,
        norm_sender,
        norm_time,
        norm_text,
    ]);
    let dedup_key = format!("{}:{}:{}", ev.platform, chat_id, message_id);
    (chat_id, message_id, dedup_key)
}

/// Parse a LINE sidebar `list_preview` accessibility label into `(clean_text, time_label)`
/// using the default multi-language UIA rules engine (`src/rules.rs`).
#[allow(dead_code)]
pub fn clean_line_list_preview(chat_name: &str, raw: &str) -> (String, String) {
    let rules = crate::rules::UiaRules::default();
    let (clean, time, _) = rules.clean_line_preview(chat_name, raw);
    (clean, time)
}

/// Parse a WeChat 4.x sidebar `list_preview` label into `(sender, clean_text, time_label)`.
/// Example: `"Room\n[1則]\nAlice: hello\n18:28"` -> `("Alice", "hello", "18:28")`.
fn clean_wechat_list_preview(
    chat_name: &str,
    raw: &str,
    rules: &crate::rules::UiaRules,
) -> (String, String, String) {
    let norm_chat = normalize_chat_name(chat_name);
    let mut lines: Vec<&str> = raw.lines().map(|l| l.trim()).filter(|l| !l.is_empty()).collect();
    if let Some(&first) = lines.first() {
        if normalize_chat_name(first).eq_ignore_ascii_case(&norm_chat) {
            lines.remove(0);
        }
    }
    let mut time_label = String::new();
    if let Some(&last) = lines.last() {
        if rules.is_date_token(last) || last.starts_with("星期") || last.contains('/') {
            time_label = last.to_string();
            lines.pop();
        }
    }
    // Drop unread marker like "[1則]" or "[3条]"
    if let Some(&first) = lines.first() {
        if first.starts_with('[') && (first.ends_with("則]") || first.ends_with("条]")) {
            lines.remove(0);
        }
    }
    let joined = lines.join("\n").trim().to_string();
    if let Some((sd, body)) = joined.split_once(": ") {
        let s = sd.trim();
        let b = body.trim();
        if !s.is_empty() && s.chars().count() <= 40 && !b.is_empty() {
            return (s.to_string(), b.to_string(), time_label);
        }
    }
    ("self".to_string(), joined, time_label)
}

/// Heuristic parser for LINE UIA message text items:
/// Example formats observed via real-machine spike:
/// - "Sender, message body, 下午 5:18"
/// - "message body, 下午 5:18, 已讀 4" (own message)
/// - "Sender回覆Target的訊息。...回覆內容：..., 下午 1:53"
pub fn parse_line_text_item(raw: &str) -> Option<(String, String, String)> {
    let s = raw.trim();
    if s.is_empty() || s.len() < 3 {
        return None;
    }
    // Skip pinned announcement noise without timestamp
    let has_time = s.contains("上午 ") || s.contains("下午 ") || s.contains(':');
    if !has_time && !s.contains("已讀") {
        return None;
    }
    let mut parts: Vec<&str> = s.split(", ").collect();
    // Strip trailing read receipt like "已讀 4"
    if let Some(last) = parts.last() {
        if last.starts_with("已讀") {
            parts.pop();
        }
    }
    let mut time_label = String::new();
    if let Some(last) = parts.last() {
        let t = last.trim();
        if t.starts_with("上午 ") || t.starts_with("下午 ") || is_hh_mm(t) {
            time_label = t.to_string();
            parts.pop();
        }
    }
    if parts.is_empty() || time_label.is_empty() {
        return None;
    }
    let (sender, text) = if parts.len() >= 2 {
        (parts[0].trim().to_string(), parts[1..].join(", ").trim().to_string())
    } else {
        ("self".to_string(), parts[0].trim().to_string())
    };
    if text.is_empty() {
        return None;
    }
    Some((sender, time_label, text))
}

fn is_hh_mm(s: &str) -> bool {
    let mut it = s.split(':');
    let (Some(h), Some(m), None) = (it.next(), it.next(), it.next()) else {
        return false;
    };
    !h.is_empty()
        && h.len() <= 2
        && m.len() == 2
        && h.bytes().all(|b| b.is_ascii_digit())
        && m.bytes().all(|b| b.is_ascii_digit())
}

/// Detect the active chat title inside a LINE or WeChat window element name list.
fn find_active_title(
    names: &[(u32, String)],
    whitelist: &[String],
    blacklist: &[String],
) -> Option<String> {
    // Prefer Text / Button elements whose normalized name exactly matches whitelist
    for (ct, name) in names {
        if *ct == 50020 || *ct == 50000 {
            // UIA_TextControlTypeId = 50020, UIA_ButtonControlTypeId = 50000
            if let Some(matched) = match_allowed_chat(name, whitelist, blacklist) {
                return Some(matched);
            }
        }
    }
    None
}

/// Process extracted (control_type_id, name) pairs from a single chat window.
/// Uses the default multi-language UIA rules engine.
#[allow(dead_code)]
pub fn extract_events_from_tree(
    platform: &'static str,
    items: &[(u32, String)],
    whitelist: &[String],
    blacklist: &[String],
) -> Vec<RawEvent> {
    let rules = crate::rules::UiaRules::default();
    extract_events_from_tree_with_rules(platform, items, whitelist, blacklist, &rules, None)
}

/// Process extracted (control_type_id, name) pairs using data-driven `UiaRules`
/// and optional `PermissionStore` (skips any `Hidden` chat before emitting events).
pub fn extract_events_from_tree_with_rules(
    platform: &'static str,
    items: &[(u32, String)],
    whitelist: &[String],
    blacklist: &[String],
    rules: &crate::rules::UiaRules,
    perms: Option<&crate::permissions::PermissionStore>,
) -> Vec<RawEvent> {
    if whitelist.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut seq = 0usize;

    // 1. Check active chat window messages if the active title is whitelisted.
    if let Some(active_chat) = find_active_title(items, whitelist, blacklist) {
        let active_chat_id = fnv1a_64_hex(&[platform, &active_chat]);
        let hidden = perms
            .map(|p| !p.get(platform, &active_chat_id, false).can_read())
            .unwrap_or(false);
        if !hidden {
            let text_ct = 50020u32; // UIA_TextControlTypeId
            for (ct, name) in items {
                if *ct != text_ct {
                    continue;
                }
                if platform == "line" {
                    if let Some((sender, time_label, text)) = parse_line_text_item(name) {
                        seq += 1;
                        let mentioned = text.contains('@') && rules.is_mention_marker(name);
                        out.push(RawEvent {
                            platform,
                            chat_name: active_chat.clone(),
                            sender,
                            time_label,
                            text,
                            source: "window",
                            sequence: seq,
                            mentioned,
                        });
                    }
                } else {
                    // WeChat 4.2: include non-trivial text items distinct from the title & UI chrome
                    let t = name.trim();
                    let is_member_tag = t.starts_with('(')
                        && t.ends_with(')')
                        && t.len() >= 3
                        && t[1..t.len() - 1].chars().all(|c| c.is_ascii_digit() || c == ',');
                    if t.chars().count() >= 2
                        && normalize_chat_name(t) != active_chat
                        && !rules.is_wechat_send_label(t)
                        && !is_member_tag
                    {
                        seq += 1;
                        out.push(RawEvent {
                            platform,
                            chat_name: active_chat.clone(),
                            sender: "unknown".to_string(),
                            time_label: String::new(),
                            text: t.to_string(),
                            source: "window",
                            sequence: seq,
                            mentioned: t.contains('@'),
                        });
                    }
                }
            }
        }
    }

    // Also capture matching left-sidebar previews (works even for muted/unopened chats!).
    let preview_ct = if platform == "line" {
        50000u32 // UIA_ButtonControlTypeId
    } else {
        50007u32 // UIA_ListItemControlTypeId
    };
    for (ct, name) in items {
        if *ct != preview_ct {
            continue;
        }
        if let Some((chat_name, preview)) = match_list_preview(name, whitelist, blacklist) {
            let chat_id = fnv1a_64_hex(&[platform, &chat_name]);
            let hidden = perms
                .map(|p| !p.get(platform, &chat_id, false).can_read())
                .unwrap_or(false);
            if hidden {
                continue;
            }
            // Skip pure header button like "GroupName, 1691人" with no preview body
            let norm_prev = normalize_chat_name(&preview);
            if norm_prev.eq_ignore_ascii_case(&chat_name) {
                continue;
            }
            let (sender, clean_text, time_label, mentioned) = if platform == "line" {
                let (ct, tl, m) = rules.clean_line_preview(&chat_name, &preview);
                ("preview".to_string(), ct, tl, m)
            } else {
                let (sd, ct, tl) = clean_wechat_list_preview(&chat_name, &preview, rules);
                let m = ct.contains('@');
                (sd, ct, tl, m)
            };
            seq += 1;
            out.push(RawEvent {
                platform,
                chat_name,
                sender,
                time_label,
                text: clean_text,
                source: "list_preview",
                sequence: seq,
                mentioned,
            });
        }
    }

    out
}

#[cfg(windows)]
#[allow(dead_code)]
pub fn collect_all(
    line_whitelist: &[String],
    wechat_whitelist: &[String],
    blacklist: &[String],
) -> Result<(Vec<RawEvent>, usize), String> {
    let rules = crate::rules::UiaRules::default();
    let perms = crate::permissions::PermissionStore::new();
    collect_all_with_rules(line_whitelist, wechat_whitelist, blacklist, &rules, &perms)
}

#[cfg(windows)]
pub(crate) struct ComGuard(pub bool);

#[cfg(windows)]
impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                windows::Win32::System::Com::CoUninitialize();
            }
        }
    }
}

#[cfg(windows)]
pub fn collect_all_with_rules(
    line_whitelist: &[String],
    wechat_whitelist: &[String],
    blacklist: &[String],
    rules: &crate::rules::UiaRules,
    perms: &crate::permissions::PermissionStore,
) -> Result<(Vec<RawEvent>, usize), String> {
    if line_whitelist.is_empty() && wechat_whitelist.is_empty() {
        return Ok((Vec::new(), 0));
    }

    use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER,
        COINIT_MULTITHREADED,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, TreeScope_Descendants,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetWindowThreadProcessId, IsWindowVisible,
    };
    use windows::core::PWSTR;

    struct WinTarget {
        hwnd: HWND,
        platform: &'static str,
    }

    struct EnumCtx {
        want_line: bool,
        want_wechat: bool,
        targets: Vec<WinTarget>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut EnumCtx);
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let mut class_buf = [0u16; 128];
        let clen = GetClassNameW(hwnd, &mut class_buf);
        if clen <= 0 {
            return BOOL(1);
        }
        let class_name = String::from_utf16_lossy(&class_buf[..clen as usize]);

        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return BOOL(1);
        }
        let Ok(proc_h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return BOOL(1);
        };
        let mut path_buf = [0u16; 512];
        let mut path_len = path_buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            proc_h,
            PROCESS_NAME_WIN32,
            PWSTR(path_buf.as_mut_ptr()),
            &mut path_len,
        );
        let _ = windows::Win32::Foundation::CloseHandle(proc_h);
        if ok.is_err() {
            return BOOL(1);
        }
        let exe_path = String::from_utf16_lossy(&path_buf[..path_len as usize]);
        let exe_name = exe_path
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();

        let platform = if ctx.want_line && exe_name == "line.exe" && class_name.contains("Window") {
            Some("line")
        } else if ctx.want_wechat && (exe_name == "weixin.exe" || exe_name == "wechat.exe") {
            Some("wechat")
        } else {
            None
        };

        if let Some(p) = platform {
            ctx.targets.push(WinTarget { hwnd, platform: p });
        }
        BOOL(1)
    }

    let mut ctx = EnumCtx {
        want_line: !line_whitelist.is_empty(),
        want_wechat: !wechat_whitelist.is_empty(),
        targets: Vec::new(),
    };

    let mut all_events = Vec::new();
    let mut errors = 0usize;

    unsafe {
        // RAII guard declared FIRST so Rust drops all COM objects (automation, true_cond,
        // elements, arrays) BEFORE CoUninitialize() runs on ANY return path.
        let _com_guard = ComGuard(CoInitializeEx(None, COINIT_MULTITHREADED).is_ok());

        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut EnumCtx as isize));

        let automation: Result<IUIAutomation, _> =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER);
        let automation = match automation {
            Ok(a) => a,
            Err(e) => {
                return Err(format!("無法初始化 Windows UI Automation: {e}"));
            }
        };

        let true_cond = automation
            .CreateTrueCondition()
            .map_err(|e| format!("UIA CreateTrueCondition 失敗: {e}"))?;

        for target in ctx.targets {
            let Ok(root_el) = automation.ElementFromHandle(target.hwnd) else {
                errors += 1;
                continue;
            };
            let Ok(arr) = root_el.FindAll(TreeScope_Descendants, &true_cond) else {
                errors += 1;
                continue;
            };
            let Ok(len) = arr.Length() else {
                errors += 1;
                continue;
            };
            let cap = rules.max_scan_elements.clamp(1_000, 50_000) as i32;
            let max_items = len.min(cap);
            let mut items: Vec<(u32, String)> = Vec::with_capacity(max_items as usize);
            for i in 0..max_items {
                let Ok(el) = arr.GetElement(i) else {
                    continue;
                };
                let ct = el.CurrentControlType().map(|c| c.0 as u32).unwrap_or(0);
                if !matches!(ct, 50020 | 50000 | 50007) {
                    continue;
                }
                let Ok(name_bstr) = el.CurrentName() else {
                    continue;
                };
                let name = name_bstr.to_string();
                if !name.trim().is_empty() {
                    items.push((ct, name));
                }
            }
            let wl = if target.platform == "line" {
                line_whitelist
            } else {
                wechat_whitelist
            };
            let evs = extract_events_from_tree_with_rules(
                target.platform,
                &items,
                wl,
                blacklist,
                rules,
                Some(perms),
            );
            all_events.extend(evs);
        }
    }

    Ok((all_events, errors))
}

#[cfg(not(windows))]
#[allow(dead_code)]
pub fn collect_all(
    _line_whitelist: &[String],
    _wechat_whitelist: &[String],
    _blacklist: &[String],
) -> Result<(Vec<RawEvent>, usize), String> {
    Ok((Vec::new(), 0))
}

#[cfg(not(windows))]
pub fn collect_all_with_rules(
    _line_whitelist: &[String],
    _wechat_whitelist: &[String],
    _blacklist: &[String],
    _rules: &crate::rules::UiaRules,
    _perms: &crate::permissions::PermissionStore,
) -> Result<(Vec<RawEvent>, usize), String> {
    Ok((Vec::new(), 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_trailing_member_count() {
        assert_eq!(normalize_chat_name("DemoGroup (5)"), "DemoGroup");
        assert_eq!(
            normalize_chat_name("#ProjectRoom (12)"),
            "#ProjectRoom"
        );
        assert_eq!(
            normalize_chat_name("OpenChat Title (1,691)"),
            "OpenChat Title"
        );
        assert_eq!(normalize_chat_name("Normal Room"), "Normal Room");
    }

    #[test]
    fn blacklist_overrides_whitelist() {
        let wl = vec!["Alpha (5)".to_string()];
        let bl = vec!["Alpha".to_string()];
        assert_eq!(match_allowed_chat("Alpha (6)", &wl, &bl), None);
        assert_eq!(
            match_allowed_chat("Alpha (6)", &wl, &[]),
            Some("Alpha".to_string())
        );
    }

    #[test]
    fn parses_line_text_items_sanitized() {
        assert_eq!(
            parse_line_text_item("Alice, 你好測試, 下午 5:18"),
            Some((
                "Alice".to_string(),
                "下午 5:18".to_string(),
                "你好測試".to_string()
            ))
        );
        assert_eq!(
            parse_line_text_item("自己的測試訊息, 下午 5:18, 已讀 4"),
            Some((
                "self".to_string(),
                "下午 5:18".to_string(),
                "自己的測試訊息".to_string()
            ))
        );
    }

    #[test]
    fn extracts_only_whitelisted_fixture_events() {
        let items = vec![
            (50020, "DemoGroup (5)".to_string()),
            (50020, "Bob, 確認明天會議, 下午 2:00".to_string()),
            (
                50000,
                "DemoGroup (5), 1, Bob 傳送了訊息, 下午 2:00".to_string(),
            ),
            (
                50000,
                "SecretOtherGroup, 3, 不該被收進來, 下午 2:01".to_string(),
            ),
        ];
        let wl = vec!["DemoGroup (5)".to_string()];
        let evs = extract_events_from_tree("line", &items, &wl, &[]);
        assert_eq!(evs.len(), 2);
        assert!(evs.iter().all(|e| e.chat_name == "DemoGroup"));
        assert!(!evs.iter().any(|e| e.text.contains("不該被收進來")));
    }

    #[test]
    fn cleans_line_list_preview_without_duplicating_group_or_unread_count() {
        let raw1 = "DemoGroup, 1,689, 17, 測試訊息內容, 2026年12月20日, DemoGroup";
        let raw2 = "DemoGroup, 1,689, 18, 測試訊息內容, 2026年12月20日, DemoGroup";
        let (t1, d1) = clean_line_list_preview("DemoGroup", raw1);
        let (t2, d2) = clean_line_list_preview("DemoGroup", raw2);
        assert_eq!(t1, "測試訊息內容");
        assert_eq!(d1, "2026年12月20日");
        assert_eq!(t1, t2);
        assert_eq!(d1, d2);

        let raw3 = "RoomA, 5人, 1, @User 明天開會, 2026年12月20日, 您已被標註。";
        let (t3, d3) = clean_line_list_preview("RoomA", raw3);
        assert_eq!(t3, "@User 明天開會");
        assert_eq!(d3, "2026年12月20日");
    }

    #[test]
    fn dedup_ids_are_stable_across_sequence_and_trailing_comma() {
        let e1 = RawEvent {
            platform: "line",
            chat_name: "Demo (5)".to_string(),
            sender: "Alice".to_string(),
            time_label: "下午 5:18".to_string(),
            text: "收到".to_string(),
            source: "window",
            sequence: 1,
            mentioned: false,
        };
        let e2 = RawEvent {
            chat_name: "Demo".to_string(),
            time_label: "下午 5:18,".to_string(),
            sequence: 42,
            ..e1.clone()
        };
        let e_diff_time = RawEvent {
            time_label: "下午 5:19".to_string(),
            ..e1.clone()
        };
        let e_diff_sender = RawEvent {
            sender: "Bob".to_string(),
            ..e1.clone()
        };
        let e_diff_text = RawEvent {
            text: "收到喔".to_string(),
            ..e1.clone()
        };
        assert_eq!(make_event_ids(&e1), make_event_ids(&e2));
        assert_ne!(make_event_ids(&e1).2, make_event_ids(&e_diff_time).2);
        assert_ne!(make_event_ids(&e1).2, make_event_ids(&e_diff_sender).2);
        assert_ne!(make_event_ids(&e1).2, make_event_ids(&e_diff_text).2);
    }
}
