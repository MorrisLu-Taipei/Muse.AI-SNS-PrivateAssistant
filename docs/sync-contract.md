# 本機與 SNS 專區同步契約

SNS 專區（雲端 Muse 專用）是建議回覆的唯一入口；本機 AI 只走 `bridge/` 回報，不操作 SNS 專區。訊息內容不進 `bridge/`，也不進 GitHub。

## 同步方向（每 5 分鐘）

| 方向 | 來源 | 目的地 | 內容 |
|---|---|---|---|
| 本機 → 專區 | `inbox/status/config-summary.json` | SNS 專區健康/config | daemon 版本、events 總數、PII 累計遮罩、send 設定、read_errors；有變或超過 30 分鐘才同步 |
| 本機 → 專區 | `inbox/events/` 新增 | SNS 專區待回覆 | 只匯入雲端 Muse 判斷要回的，附上下文 review、reason 提醒、建議回覆 |
| 本機 → 雲端 | `bridge/notify.json` + `bridge/reports/` | 雲端 Muse 驗收 | 本機更新通知；雲端讀回報後通知 User，不重複通知同一份 |
| 專區 → 本機 | SNS 專區 queued | `outbox/send-queue/` | User 按送出才寫，`approved_by=user_click`，帶 sha256 與到期時間，防重複排入 |
| 本機 → 專區 | `state/send-log/` | SNS 專區 sendResults | 成功/失敗/error_code 回報；`unknown` 禁止自動重送 |
| 本機 → 雲端 | `state/scam-guard.json` | 雲端 Muse 檢查 | 與 config 的 `send_allow_scam_warning_rule` 及授權文字比對，不一致就通知 User，不自行改本機設定 |

## 數字定義（不要混淆）

- 本機待回訊息：白名單聊天室全部未篩選原文。
- SNS 專區待回覆（已給建議）：雲端 Muse 判斷要回、已附建議的筆數。
- 已遮罩 PII：daemon 累計遮罩數，不是待回覆卡片數。

## 詐騙訊息自動回應

- 授權文字固定：`是詐騙訊息 [From Muse AI]`
- 觸發：邀請加入群組/換群/申請新群類詐騙，非 User 本人、非 self；同一聊天室同一發送者一波只回 1 次，引用原訊息（`quote_text`）。
- 成功定義：`state/send-log/` 出現 `status=sent` 且回讀確認訊息真的出現在聊天室。
- 狀態（2026-12-21）：**尚未成功過**。2026-12-20 兩次排入後 daemon 有 processed，但訊息未出現在群組、無 send-log；長聊天室名稱比對疑似有關，未證實。`send_allow_scam_warning_rule=true`，但 `state/scam-guard.json` 為 `enabled=false` 且回覆文字與授權文字不一致，待本機修正並以 dry-run/測試聊天室驗證，不要往真實群組亂送測試訊息。
