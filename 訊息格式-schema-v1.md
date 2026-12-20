# Private SNS 訊息格式 schema v1（草案，待 Morris 確認）

Daemon 上傳到私人 repo `MorrisLu-Taipei/Private-SNS-Morris` 的格式。
一則新訊息一個 JSON 物件，JSONL 一行一則，檔名 `inbox/YYYY-MM-DD.jsonl`。
內容只進私人 repo 與私人聊天，不進公司 repo、不代發送。

```json
{
  "schema": "private-sns/message/v1",
  "platform": "line",
  "chat_id": "白名單內的聊天室識別",
  "chat_name": "聊天室名稱",
  "message_id": "平台訊息 id，沒有就用時間+發送者雜湊",
  "sender": "發送者",
  "sent_at": "2026-12-20T15:47:00+08:00",
  "text": "訊息內容",
  "context_before": [
    {"sender": "前一則發送者", "sent_at": "...", "text": "前文，讓 Muse 讀懂脈絡"}
  ],
  "needs_reply": true,
  "morris_replied": null
}
```

欄位說明：

- `context_before`：前 N 則（config 的 `context_before`，預設 10），Morris 要求讀上下文，不只看單句。
- `needs_reply`：Muse 判斷是否需要 Morris 回復；需要就私人聊天提醒。
- `morris_replied`：Morris 回復後由 Muse 補記 `{"text": "回復內容", "at": "時間"}`，避免重複提醒，也留紀錄。
- 去重：Muse 端用 `platform + chat_id + message_id` 判斷新舊，同一則不重複通知。
- 盤點報告格式見 daemon 輸出的 `private-sns/inventory/v1`（無內容，只有檔案清單）。
