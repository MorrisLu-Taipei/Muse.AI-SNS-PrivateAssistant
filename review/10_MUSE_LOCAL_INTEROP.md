# 10 — Muse 本機互通方式（Windows App 配對裝置）

日期：2026-12-20
狀態：實機驗證通過

## 結論

Muse 不需要 Webhook、不需要使用者手動上傳檔案、也不需要 GitHub 中繼，
就能讀到 User 本機 daemon 寫出的遮罩後事件。

原因是：**Muse Windows App 會把 User 的 PC 配對成一台裝置**。
雲端 Muse 透過這台已配對裝置提供的檔案讀取能力（`files.read`），
直接讀取 PC 上指定路徑的文字檔。讀取前會依 User 在 Windows App 的
檔案存取設定（允許／每次詢問／關閉）決定是否放行；關閉時讀不到，
不會繞過。

## 資料流

```text
LINE / WeChat（User PC 已登入）
  → Rust daemon（A2 Windows UI Automation，純唯讀）
  → 白名單過濾 + PII Guardrail 遮罩
  → 本機 inbox/events/YYYY-MM-DD.jsonl（daemon 唯寫）
    本機 inbox/status/config-summary.json（daemon 唯寫）
  → Muse Windows App 配對裝置 files.read（唯讀，不改 events/，不讀 .env）
  → 雲端 Muse 分析（只看遮罩後欄位）
  → SNS 專區 TODO（待回覆／建議回復／打勾 done／略過 dismissed）
  → User 自己在 LINE / WeChat 回覆（程式永不代發送）
```

## 實機驗證（2026-12-20 17:43 Asia/Taipei）

- daemon v0.2.0 正式模式（`DRY_RUN=false`）常駐執行。
- Muse 透過配對裝置直接讀取：
  - `inbox/events/2026-12-20.jsonl`
  - `inbox/status/config-summary.json`
- 讀到 **79 則**事件：**LINE 76 則、WeChat 3 則**。
- 其中 `pii_redacted=true` **1 則**（卡號樣式已遮罩）。
- `read_errors=0`；`truncated=true`（盤點截斷旗標，屬健康卡告警項）。
- 匯入 SNS 專區成功，TODO 已產生（測試待回覆 1 筆），端到端閉環成立。

## 邊界與紅線

- Muse 只讀 `inbox/events/` 與 `inbox/status/`；**禁止修改 events/**，
  **禁止讀 `.env` 本體**（設定只看 `config-summary.json` 非機密摘要）。
- 不需要 HTTPS Webhook URL / Token，不需要 Email 寄送，
  不需要 GitHub repo 中繼，也不需要 User 手動上傳。
- GitHub 只放程式碼與文件，聊天內容永不進 repo。
- 送雲端 Muse 分析的只有遮罩後白名單欄位；不用地端 AI 的揭露
  依 README 隱私邊界辦理。
- `state/` 仍由 Muse 唯寫；90 天清理分工不變：
  daemon 清 `inbox/events/`、Muse 清 `state/` 的 done/dismissed、保護 pending。

## 給本機 Agent 的配合事項

1. daemon 只負責把遮罩後事件寫進本機 `inbox/`，不要自行上傳雲端、
   不要寄 Email、不要推 GitHub。
2. 回報 Muse 時給本機絕對路徑即可（events / status 兩個路徑），
   Muse 會用配對裝置直接讀；不要貼聊天原文到公開管道。
3. 若 Muse 回報讀不到，先檢查：Windows App 是否在線、
   Settings → File system access 是否允許、路徑是否正確；
   不要改用 Webhook 或 GitHub 中繼繞過。
