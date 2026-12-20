# Private SNS 訊息格式 schema v1（草案）

不經 GitHub、不經雲端儲存。Daemon 只寫本機 `inbox/events/`（append-only、atomic write：
先寫 `.tmp` 再 rename），Muse 只寫 `state/`（已讀 / 待回 / 已回復），兩邊永不同改同一檔，
避免雙寫衝突。分析統一使用 Muse AI（雲端，不用地端 AI）；Muse 每 5 分鐘批次讀（可調 10 分鐘），無新訊息不呼叫 AI，所以進 inbox 前
必做敏感資訊遮罩（OTP / 密碼 / 卡號 / 身分證字號）。

## 事件（daemon 唯寫）`inbox/events/YYYY-MM-DD.jsonl`，一行一則

```json
{
  "schema": "private-sns/message/v1",
  "platform": "line",
  "chat_id": "白名單內的聊天室識別",
  "chat_name": "聊天室名稱",
  "message_id": "平台訊息 id；沒有就用時間+發送者+內容+序號雜湊，避免同秒連發碰撞",
  "sender": "發送者",
  "sent_at": "2026-12-20T15:47:00+08:00",
  "text": "訊息內容（已遮罩敏感資訊）",
  "pii_redacted": true,
  "redacted_types": ["otp"]
}
```

- 事件只存訊息本體一次，不重複塞 `context_before`；上下文由 Muse 讀取時依
  `CONTEXT_BEFORE` / `CONTEXT_AFTER` 回查組裝，避免資料膨脹。
- 去重：Muse 端用 `platform + chat_id + message_id` 判斷新舊，同一則不重複通知。
- 盤點報告：`outbox/inventory-latest.json`（DRY_RUN）或 `inbox/status/inventory-latest.json`（正式），不混 `inbox/events/`；含 `truncated`/`read_errors`，schema `private-sns/inventory/v1`，
  只有相對路徑 / 大小 / 時間，無內容、無本機帳號路徑。

## 狀態（Muse 唯寫）`state/`

```json
{
  "schema": "private-sns/state/v1",
  "platform": "line",
  "chat_id": "...",
  "message_id": "...",
  "status": "pending",
  "suggested_reply": "Muse 建議回復內容",
  "replied_at": null,
  "notified_at": "2026-12-20T15:47:00+08:00"
}
```

- `status`：`pending` | `done` | `dismissed`。SNS 專區 TODO（含 `suggested_reply`）打勾 = 已回復，寫 `done` + `replied_at`。
- 以 `platform + chat_id + message_id` 防重複跳回 TODO。
- 保留清理（RETENTION_DAYS 預設 90，0=手動清）：清過期 `inbox/events/` 與 `state/` 的 done/dismissed，保護 pending 不清。
- Dashboard 唯讀顯示非機密設定參數，不顯示憑證。

## 敏感遮罩（v0.2 前訂定）

事件 `text` 必須已遮罩：OTP/驗證碼、密碼值、信用卡號、身分證字號、手機（可選）；
黑名單聊天室不產生事件。遮罩規則與單元測試清單見 README「敏感資訊遮罩規劃」。
