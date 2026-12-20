# Private SNS 訊息格式 schema v1（草案）

不經 GitHub、不經雲端儲存。Daemon 只寫本機 `inbox/events/`（append-only、atomic write：
先寫 `.tmp` 再 rename），Muse 只寫 `state/`（已讀 / 待回 / 已回復），兩邊永不同改同一檔，
避免雙寫衝突。分析時白名單訊息會送往雲端 AI API（不用地端 AI），所以進 inbox 前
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
  "text": "訊息內容（已遮罩敏感資訊）"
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
  "needs_reply": true,
  "replied": null
}
```

- `needs_reply`：Muse 判斷是否需要 User 回復；需要就在 SNS 專區 / 私人聊天提醒。
- `replied`：User 回復後由 Muse 補記 `{"text": "回復內容", "at": "時間"}`，
  或在 Dashboard 標記已回復，避免重複提醒。

## 敏感遮罩（v0.2 前訂定）

事件 `text` 必須已遮罩：OTP/驗證碼、密碼值、信用卡號、身分證字號、手機（可選）；
黑名單聊天室不產生事件。遮罩規則與單元測試清單見 README「敏感資訊遮罩規劃」。
