# 11 — 按送出才代發規格（Send-on-Click Spec）

日期：2026-12-20
狀態：**規格定案，尚未實作**。daemon 目前仍是唯讀收集、無發送功能；本文件是 v0.3 代發功能的實作規格，未通過第 8 節驗收前不得啟用。

## 0. Founder 決策（2026-12-20）

Morris 核准：User 直接在 SNS 專區寫回復、按「送出」後，系統才代發到 LINE / WeChat，User 不用再切回 LINE / WeChat 自己貼。

同時定死紅線：

- **絕不自動送出（No auto-send, ever）**：沒有任何排程、AI 判斷、建議回復、關鍵字規則可以自己送訊息。每一則代發都必須對應一次 User 在 SNS 專區的明確「送出」點擊。
- 建議回復（suggested_reply）只是草稿；User 沒按送出，就永遠不送。
- 代發預設關閉（opt-in），且可隨時一鍵停用（kill switch）。

## 1. 架構：Send Queue / Outbox

代發走本機 send queue，不開網路埠、不用 GitHub、不用 Webhook，延續 review/10 的本機互通模型：

```mermaid
flowchart LR
  UI["SNS 專區 Dashboard<br/>User 編輯回復 + 按送出"] -->|"一次點擊 = 一筆核准"| SQ["outbox/send-queue/<br/>Muse 唯寫、atomic write"]
  SQ --> SENDER["Rust daemon sender 模組<br/>SEND_ENABLED=true 才啟用"]
  SENDER -->|"防送錯檢查全過"| APP["LINE / WeChat<br/>A2 UI Automation 輸入 + 送出"]
  SENDER -->|"結果回寫"| LOG["state/send-log/<br/>daemon 唯寫結果、Muse 唯讀"]
  LOG --> UI
```

檔案分工（延續單向分工、永不同改一檔）：

| 路徑 | 誰寫 | 誰讀 | 內容 |
|---|---|---|---|
| `outbox/send-queue/*.json` | Muse（經配對裝置 files.write） | daemon sender | 已核准的待送指令，一檔一則 |
| `state/send-log/*.json` | daemon sender | Muse / Dashboard | 送出結果（成功 / 失敗 / 中止原因） |
| `inbox/events/`、`inbox/status/` | daemon（收集） | Muse | 不變，sender 不得改寫 |

> 注意：`outbox/` 目前也放盤點 / 預覽輸出；send queue 用子目錄 `outbox/send-queue/` 區隔，預覽輸出不得混入。

## 2. Send Queue 指令格式（schema v1）

```json
{
  "schema": "private-sns/send-command/v1",
  "command_id": "uuid-v4",
  "platform": "line",
  "chat_id": "<example_chat_id_hex>",
  "chat_name": "範例聊天室",
  "reply_to_message_id": "9bb85d8b34291d34",
  "text": "User 按送出當下的最終文字",
  "text_sha256": "hex",
  "approved_by": "user_click",
  "approved_at": "2026-12-20T17:49:19+08:00",
  "expires_at": "2026-12-20T17:59:19+08:00",
  "idempotency_key": "command_id"
}
```

規則：

- `approved_by` 只能是 `user_click`；daemon 收到其他值一律拒絕（fail-closed）。這是「絕不自動送出」在程式層的硬檢查，不是文件約定。
- `text_sha256` 必須與 `text` 相符，不符拒絕（防檔案被竄改 / 寫壞）。
- `expires_at` 預設核准後 10 分鐘；過期指令不送、標 `expired`，要送請 User 重新按一次。避免 PC 睡眠醒來後把舊訊息突然送出。
- `command_id` 全域唯一且只處理一次（idempotency）：daemon 處理過的 id 記錄在 `state/send-log/`，重複檔案直接跳過，防重送。
- 文字長度上限與空字串檢查：空字串不送；超長（例如 > 2000 字）拒絕並回報，不截斷硬送。

## 3. 核准（Approval）流程

1. Dashboard 待回覆卡片：User 編輯建議回復（或自己打），畫面固定顯示平台、聊天室名稱、回覆對象訊息摘要。
2. 按「送出」→ 跳確認列（平台 + 聊天室 + 全文預覽），User 再按「確認送出」才寫入 send queue。兩段點擊防誤觸；確認列不可省略、不可設定關閉。
3. 寫入 send queue 後卡片狀態變 `queued`；daemon 回寫結果後變 `sent` / `failed` / `aborted`，並顯示原因。
4. 送出成功才把該 TODO 標 `done` + `replied_at` + 實際送出文字；失敗 / 中止時 TODO 維持 `pending`，不假裝已回復。
5. User 可在 `queued` 狀態按「取消」：Muse 寫取消標記，daemon 若尚未開始送就中止；已開始送的不可取消，結果以 send-log 為準。

## 4. 防送錯聊天室（Anti-Wrong-Chat）— 全部通過才送，任一不過就中止

sender 用 A2 UI Automation 操作前，依序檢查，任一失敗立即中止該則、寫 `aborted` + 原因、**不換聊天室重試、不猜**：

1. **白名單檢查**：`platform + chat_id` 必須仍在 `.env` 白名單內；不在（User 已移除）→ 中止。
2. **視窗身分檢查**：目標聊天視窗的標題 / UIA 識別必須與 `chat_name` 精確相符（正規化空白與尾端人數後比對）；同名聊天室有多個視窗、或找不到唯一視窗 → 中止，請 User 先手動開啟正確聊天室（重點群組建議彈出獨立視窗，延續 review/09）。
3. **輸入框檢查**：輸入框必須存在、可用、且目前為空；裡面已有 User 打到一半的文字 → 中止，絕不覆蓋、絕不接著送。
4. **貼上後回讀檢查**：把文字填入輸入框後，先回讀輸入框內容與 `text` 逐字比對；不一致 → 清空輸入框並中止，不按送出。
5. **送出後驗證**：送出後在同一聊天室讀回最新一則自己（self）的訊息，文字相符才標 `sent`；讀不到或不符 → 標 `unknown`（可能已送出），**禁止自動重送**，Dashboard 顯示「結果未確認，請到 LINE/WeChat 看一眼」，由 User 人工確認後結案。
6. **一次一則**：sender 同時間只處理一則指令；佇列多則時依核准時間逐則送，每則重新跑完整檢查，不沿用上一則的視窗狀態。
7. **頻率上限**：例如每分鐘最多 5 則、同一聊天室間隔至少 3 秒（`.env` 可調、只能調更嚴）；超限的指令排隊等待，不丟棄、不加速。

## 5. 開關與 Kill Switch

- `.env` 新增 `SEND_ENABLED=false`（預設關閉）。關閉時 sender 不讀 send queue，Dashboard 送出按鈕停用並顯示原因。
- 首次啟用先走預覽：`SEND_DRY_RUN=true` 時 sender 只做全部檢查、把「將送到哪個聊天室、什麼文字」寫進 send-log 預覽，不真的輸入 / 送出；User 確認至少 3 則預覽正確後，才改 `SEND_DRY_RUN=false`。
- 工作列小 icon 加「暫停代發」一鍵開關；暫停時佇列保留但不送，Dashboard 顯示已暫停。daemon 停止 / PC 鎖定 / LINE 未登入時一律不送，指令過期後依第 2 節處理。
- 黑名單聊天室永遠不可代發，即使白名單誤填也以黑名單為準（fail-closed）。

## 6. 稽核（Audit）

- 每則指令全程留痕：`command_id`、平台、chat_id、核准時間、送出時間、結果、失敗 / 中止原因。send-log 只存文字的 sha256 與長度，不存全文（全文只在 User 的 LINE/WeChat 與 Dashboard TODO 記錄裡）。
- Dashboard 歷史頁可查每一筆代發紀錄；異常（aborted / unknown）要在總覽健康卡亮燈，不能默默吞掉。
- 保留天數沿用 `RETENTION_DAYS`（預設 90）：daemon 清過期 send-log，`unknown` 未結案的紀錄不清。

## 7. 明確不做

- 不做自動回復、關鍵字回復、排程送出、AI 自行決定送出。
- 不代發圖片 / 檔案 / 貼圖（v1 只送純文字）；不編輯、不收回已送訊息。
- 不對白名單外聊天室送任何訊息；不新增好友、不加入群組、不模擬點擊收集以外的 UI。
- 收集路徑維持唯讀：sender 是獨立模組，收集器（collector）程式碼不得呼叫 sender。

## 8. 驗收（全部通過才可把 SEND_ENABLED 預設改為可啟用）

1. 單一測試聊天室：預覽模式 3 則正確 → 正式送 1 則，LINE / WeChat 各驗一次，送後回讀相符。
2. 故意改錯 chat_name → 中止且不送；同名視窗兩個 → 中止。
3. 輸入框預先打字 → 中止且原文保留。
4. 指令過期、重複 command_id、approved_by 非 user_click、text_sha256 不符 → 全部拒絕。
5. 送出後拔網路 / 關視窗造成 unknown → 不重送，Dashboard 正確顯示待人工確認。
6. Kill switch 暫停後佇列不送；恢復後過期指令不補送。
7. `cargo check / clippy / test` 全過，含上述拒絕路徑的單元測試。

## 9. 與既有決策的關係

- 本規格**取代** README 原「唯讀、不代發送」原則中的「不代發送」部分，改為「收集唯讀；代發僅限 User 按送出核准」。其餘邊界（白名單、PII 遮罩、本機交接、不用 GitHub/Webhook/上傳、不用地端 AI）全部不變。
- F4 回復閉環更新：打勾 = 已回復，來源可以是 User 自己回，或本規格的按送出代發成功；兩者都寫 `state/` done + replied_at + 實際文字。
