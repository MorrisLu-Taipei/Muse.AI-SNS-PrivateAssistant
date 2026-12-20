# 本機與 SNS 專區同步契約

SNS 專區（雲端 Muse 專用）是建議回覆的唯一入口；本機 AI 只走 `bridge/` 回報，不操作 SNS 專區。訊息內容不進 `bridge/`，也不進 GitHub。

## 同步方向（每 5 分鐘）

| 方向 | 來源 | 目的地 | 內容 |
|---|---|---|---|
| 本機 → 專區 | `inbox/status/config-summary.json` | SNS 專區健康/config | daemon 版本、events 總數、PII 累計遮罩、send 設定、read_errors；有變或超過 30 分鐘才同步 |
| 本機 → 專區 | `inbox/events/` 新增 | SNS 專區待回覆 | 只匯入雲端 Muse 判斷要回的，附上下文 review、reason 提醒、建議回覆 |
| 專區 → 本機 | `state/monitored-chats.json` | daemon + `state/monitored-chats-ack.json` | 監看聊天室清單（`platform`、`chat_name`、`merge_name`、`permission`）；daemon 讀取並回 ack 後啟動抓取 |
| 本機 → 雲端 | `bridge/notify.json` + `bridge/reports/` | 雲端 Muse 驗收 | 本機更新通知（附 commit 與測試證據）；版本號由雲端定版控管 |
| 專區 → 本機 | SNS 專區 Tick 批次送出 | `outbox/send-queue/` | `confirm` 權限走 Tick 勾選完批次排入（`approved_by=user_click`，帶 sha256 與建議 `+10～15 分鐘` 到期時間）；`auto` 新訊息仍自動 |
| 本機 → 專區 | `state/send-log/` | SNS 專區 sendResults | 成功/失敗/`error_code`/`attempts` 回報；確定未送出最多重試 3 次，`unknown` 禁止自動重送 |
| 本機 → 雲端 | `state/scam-guard.json` | 雲端 Muse 檢查 | 與 config 的 `send_allow_scam_warning_rule` 及定版授權文字比對，不一致就通知 User |

## 數字定義與保留策略

- 本機待回訊息：白名單聊天室全部未篩選原文（14 天滾動；日期篩選預設今天，拉桿 1～14 天）。
- SNS 專區待回覆（已給建議）：雲端 Muse 判斷要回、已附建議的筆數（建議與已回復保留 90 天）。
- 聊天室下拉選單：列「聊天室名稱（`chat_name`）」，不列合併名稱（`merge_name`）。
- 略過放回「全部訊息」；「打勾（已回復）」按鈕移除，統一走 Tick 流程。
- CSV 匯出保存：規劃由本機 daemon 執行（目前規劃中，暫不實作）。
- 已遮罩 PII：daemon 累計遮罩數，不是待回覆卡片數。

## 詐騙訊息自動回應（已實機驗證通過）

- **定版授權文字**：`這可能是詐騙訊息，請勿加入。由管理者上線後刪除 [Auto Reply From Muse AI]`
- **觸發**：邀請加入群組／換群／申請新群類詐騙，僅檢查本輪真正新增訊息（`new_dedup_keys`），排除 `self`、我方自動回覆回音與管理員防詐公告句型；同一聊天室 10 分鐘冷卻、一波只回 1 次，引用原訊息（`quote_text`）。
- **成功定義**：`state/send-log/` 出現 `status=sent` 且回讀確認訊息真的出現在聊天室。
- **狀態（2026-12-21）**：**已實機成功**（`retest-quote-20261221-052603`、`status=sent`、`attempts=1`、`reason=已送出並回讀確認`）。`state/scam-guard.json` 為 `enabled=true`、`muse_judge=true` 且文字與定版一致；誤判防詐公告的回溯掃描 Bug 已於 `ee7af28` 修正。
