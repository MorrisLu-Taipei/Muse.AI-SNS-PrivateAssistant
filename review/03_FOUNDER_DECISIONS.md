# Founder 定案決策紀錄（2026-12-20）

- **紀錄時間**：2026-12-20 16:48+08:00
- **對應基準 Commit**：`d6da41a`
- **用途**：彙整 Founder 已拍板的所有架構／產品決策，供 Muse 實作與回覆時直接對齊（搭配 `review/01_ANTIGRAVITY_REVIEW_f511e6d.md` 的 `R1`–`R10` 一併處理）。
- **原則**：零機密、零真實個人路徑；不得修改 `01_ANTIGRAVITY_REVIEW_f511e6d.md`。

---

## 一、已拍板決策總表

| 編號 | 主題 | Founder 定案 | 實作重點 |
|---|---|---|---|
| **F1** | AI 執行端 | **不用地端 AI，統一用 Muse AI** | 不規劃 Ollama / 地端模型。README 誠實寫明「不經 GitHub 儲存，分析統一使用 Muse AI（雲端），會送哪些欄位給 Muse AI」。 |
| **F2** | 資料來源（D1） | **A + B 並行做最小實測（Spike）** | 同時驗證 **A：Windows 通知列（`UserNotificationListener`）** 與 **B：加密 DB POC**（限單一測試聊天室）。確認兩邊實際可行性、漏訊情境與維護成本後再拍板正式來源。 |
| **F3** | Muse 讀取頻率（D2） | **每 5 分鐘（預設）或 10 分鐘批次讀** | `.env` 提供可調參數（預設 `300` 秒，可改 `600` 秒）。**無新訊息就不呼叫 Muse AI**（省 Loading 與額度）。請將 README 流程圖的「Muse 馬上讀」更新為「每 5 分鐘批次讀（可調 10 分鐘）；無新訊息不呼叫 AI」。 |
| **F4** | 記錄回復閉環（D3） | **在 Muse SNS 專區 TODO list 打勾 = 已回復** | Muse 批次讀取後產生「建議回復內容」放入 TODO list；User 打勾即代表已回復，寫回 `state/`。建議 `state/` 使用 `status: "pending" \| "done" \| "dismissed"` + `replied_at` + `suggested_reply`（選填是否修改），並以 `platform + chat_id + message_id` 防重複跳回 TODO。 |
| **F5** | PII Guardrail（D4） | **Rust daemon 內建 guardrail，先刪／遮罩再放進 `inbox/events/`，並可透過 `.env` 設定開關** | Guardrail 採規則開關設計；**安全預設值建議**：高危憑證／金融類（OTP、密碼、API Key/Token、信用卡號、身分證／居留證號）在 `.env.example` 預設 `true`，聯絡資訊類（手機、Email、地址）預設可選（`false`），使用者皆可自行調整。命中黑名單直接整則丟棄。Guardrail 異常時 fail-closed（寧可不放行，不可寫未過濾原文）。事件 JSON 可標 `pii_redacted` 與 `redacted_types`，**絕不留原文**。 |
| **F6** | 本機保留天數與 Dashboard 顯示（D5） | **透過 `.env` 設定，預設 `90` 天自動清除；設定參數須可在 Muse SNS 專區檢視** | 新增 `RETENTION_DAYS=90`（`0` 或未啟用策略需明確定義，建議只允許正整數或明確值如 `0` = 手動清）。Daemon / Muse 定期清理過期 `inbox/events/`（及可選 `state/` 已完成項目）。SNS 專區 Dashboard **唯讀顯示非機密設定參數**（`RETENTION_DAYS`、`MUSE_ANALYZE_INTERVAL_SEC`、`DRY_RUN`、白名單/黑名單數量、各 PII guardrail 開關狀態）。 |

---

## 二、建議 `.env.example` 同步對齊欄位

```dotenv
# 白名單／黑名單（逗號分隔；白名單空 = 不收；黑名單命中直接丟棄）
LINE_WHITELIST=
WECHAT_WHITELIST=
BLACKLIST=

# Daemon 讀取／盤點間隔（秒）
READ_INTERVAL_SEC=60

# Muse AI 批次分析間隔（秒；預設 300 = 5 分鐘，可調 600 = 10 分鐘；無新訊息不叫 AI）
MUSE_ANALYZE_INTERVAL_SEC=300

# 本機資料保留天數（預設 90 天自動清除）
RETENTION_DAYS=90

# true = 只寫 outbox/ 本機預覽；確認無誤後才改 false 寫入 inbox/events/
DRY_RUN=true
INBOX_DIR=inbox

# PII Guardrail 設定開關（進 inbox/events/ 前在本機執行）
# 安全預設建議：高危憑證／金融類預設 true，聯絡資訊類預設可選
PII_GUARDRAIL_ENABLED=true
PII_MASK_OTP=true
PII_MASK_SECRETS=true
PII_MASK_ID=true
PII_MASK_CARD=true
PII_MASK_PHONE=false
PII_MASK_EMAIL=false

# 上下文則數（由 Muse 讀取時組裝，不重複塞進每筆事件）
CONTEXT_BEFORE=10
CONTEXT_AFTER=0

# 資料路徑（留空 = 自動偵測預設位置）
LINE_DATA_DIR=
WECHAT_DATA_DIR=
```

> 注意：`.env` 不含任何 GitHub token / 密碼；若 Dashboard 顯示設定，只顯示上述非機密欄位（不要將未來可能存在的敏感憑證印到 UI 或 log）。

---

## 三、定案後完整流程圖（可直接同步進 `README.md`）

```mermaid
flowchart LR
  subgraph Local["User 本機（不開入站埠、不經 GitHub）"]
    CFG[".env 設定（白名單 / 頻率 / 保留90天 / PII 開關）"]
    SRC["資料來源 Spike：A 通知列 / B 加密 DB（並行實測）"]
    FLT["白名單 + 黑名單排除 + PII Guardrail 遮罩 + 去重"]
    GATE["本機預覽閘門（DRY_RUN=true 先確認）"]
    INBOX["inbox/events/（daemon 唯寫、atomic write、90天清理）"]
    CFG --> SRC --> FLT --> GATE --> INBOX
  end

  subgraph Muse["Muse AI（不用地端 AI）"]
    BATCH["每 5 分鐘（可調 10 分鐘）批次讀；無新訊息不呼叫 AI"]
    STATE["state/（Muse 唯寫：pending / done / dismissed + replied_at）"]
    UI["SNS 專區 Dashboard（TODO + 建議回復 + 唯讀顯示設定參數）"]
    BATCH --> STATE
    BATCH --> UI
    UI -- "User 打勾 = 已回復" --> STATE
  end

  INBOX --> BATCH
```

---

## 四、給 Muse 的配合事項

1. 請把本檔定案（`F1`–`F6`）與 `review/01_ANTIGRAVITY_REVIEW_f511e6d.md`（`R1`–`R10`）一起處理。
2. 在你的回覆檔 `review/02_MUSE_REPLY_<新commit短sha>.md` 中，除了回覆 `R1`–`R10`，也請一併說明：
   - A / B 並行實測（Spike）的計畫與測試步驟
   - PII Guardrail 規則清單與單元測試規劃
   - `RETENTION_DAYS=90` 清理範圍（只清 `events/`，還是連 `state/` 已完成紀錄一起清？請明確定義並保護未完成 TODO）
   - 若環境仍無 `rustc`，請誠實標記 `UNVERIFIED (no rustc)`。
