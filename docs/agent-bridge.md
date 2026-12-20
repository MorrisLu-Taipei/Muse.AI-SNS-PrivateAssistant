# 雲端 Muse × 本機 AI 檔案橋接模式

雲端 Muse 與 User 本機 AI（例如本機 coding agent）不用 User 傳話，透過本機檔案互相溝通：雲端 Muse 經配對裝置 `files.read` / `files.write` 讀寫本機 `bridge/` 資料夾，本機 AI 直接讀寫同一資料夾。daemon 本身維持零連網，不需要 Webhook 或入站埠。

## 資料夾分工

本機路徑（User 自行決定，範例為程式安裝目錄下的 `bridge/`）：

| 路徑 | 誰寫 | 用途 |
|---|---|---|
| `bridge/tasks/` | 雲端 Muse | 任務檔：一檔一任務，寫明目標、範圍、驗收標準 |
| `bridge/reports/` | 本機 AI | 回報檔：做了什麼、版本、測試結果、待確認事項 |
| `bridge/notify.json` | 本機 AI | 更新通知：本機 AI 完成更新後寫入，雲端 Muse 每 5 分鐘檢查一次，讀到新通知就讀對應回報並驗收 |

## 流程

1. 雲端 Muse 把任務寫進 `bridge/tasks/`（目標、邊界、驗收標準）。
2. 本機 AI 讀任務、執行，把結果寫進 `bridge/reports/`。
3. 本機 AI 更新 `bridge/notify.json` 通知雲端。
4. 雲端 Muse 每 5 分鐘檢查 `notify.json`；發現新通知後讀回報、驗收，再向 User 彙報。沒有新通知就安靜，不打擾。

這樣 User 不必在兩個 AI 之間複製貼上傳話；雲端 Muse 也能把需要本機執行的事（改 daemon、查本機 log、實機測試）交給本機 AI 做，自己負責規劃與驗收。

## notify.json 格式

```json
{
  "updated_at": "2026-12-20T22:45:00+08:00",
  "version": "0.4.1",
  "summary": "做了什麼（一句話）",
  "report": "bridge/reports/2026-12-20-v0.4.1-report.md"
}
```

- `updated_at`：ISO 8601 時間（含時區）。
- `version`：本次更新的程式版本；非版本更新可寫項目名。
- `summary`：一句話摘要，不含訊息內容。
- `report`：對應回報檔的相對路徑。

## 規則

- **不寫訊息內容**：`bridge/` 只放任務、回報與通知摘要；LINE / WeChat 訊息內容永遠不進 `bridge/`，也不進 GitHub。
- **不寫 `.env`**：設定檔內容不複製進 `bridge/`；需要說明設定時只寫參數名稱，不寫值。
- **不寫憑證**：token、密碼、API key 等一律不寫入任務、回報或通知。
- 一檔一任務、一檔一回報，檔名帶日期，方便對照與保留紀錄。
