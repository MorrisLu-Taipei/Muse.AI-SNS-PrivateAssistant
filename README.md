# Muse.AI SNS PrivateAssistant

給其他 User 使用的個人 LINE / WeChat AI 特助（開發中，測試完成後可公開）。
程式 repo：https://github.com/MorrisLu-Taipei/Muse.AI-SNS-PrivateAssistant

## 系統流程圖

```mermaid
flowchart LR
  subgraph Local["User 本機（不開入站埠）"]
    CFG[".env 設定（白名單 / 頻率 / 保留90天 / PII 開關）"]
    SRC["資料來源 Spike：A 通知列 / B 加密 DB（並行實測）"]
    FLT["白名單 + 黑名單排除 + PII Guardrail 遮罩 + 去重"]
    GATE["本機預覽閘門（DRY_RUN=true 先確認）"]
    INBOX["inbox/events/（daemon 唯寫、atomic write、90天清理）"]
    MUSE["每 5 分鐘批次讀（可調 10 分鐘）；無新訊息不呼叫 AI"]
    STATE["state/（Muse 唯寫：pending / done / dismissed + replied_at）"]
    UI["SNS 專區 Dashboard（TODO + 建議回復 + 唯讀顯示設定參數）"]
    CFG --> SRC --> FLT --> GATE --> INBOX --> MUSE
    MUSE --> STATE
    MUSE --> UI
    UI -- "提醒 User 回復 / 標記已回" --> STATE
  end
```

## 架構原則

- **不用 GitHub 當中繼、不用雲端儲存**：聊天原文不進 GitHub repo，避免明文上雲、Git 雙寫衝突、history 永久留存。daemon 只寫本機 `inbox/events/`，Muse 只寫 `state/`，兩邊永不同改同一檔。
- **不用地端 AI，隱私邊界講清楚**：分析統一使用 Muse AI（雲端），不用地端 AI；不經 GitHub 儲存，會送經遮罩的白名單訊息欄位給 Muse AI。所以進 inbox 前必做敏感資訊遮罩（OTP、密碼、卡號、身分證字號），黑名單聊天室永不收集。
- **唯讀、不代發送**：daemon 沒有發送功能、沒有網路連線程式碼；白名單預設空 = 不收集任何聊天室。
- **預覽閘門**：`DRY_RUN=true`（預設）只寫本機 `outbox/` 預覽，User 確認輸出無誤、且先建立 `INBOX_DIR` 目錄後才改 `false`（盤點寫 `inbox/status/`，正式事件才寫 `inbox/events/`）。
- **工作列小 icon**（規劃）：啟動 / 停止，點開 SNS 專區看有沒有裝好與目前狀態。

## 安裝（User）

需求：Rust >= 1.65（`src/main.rs` 用到 `let ... else`）。

1. clone 本 repo。
2. 複製 `.env.example` 改名 `.env`，填白名單、讀取間隔、inbox 路徑。設定只有 `.env` 一套，不要把 token / 密碼寫進去（本程式不需要 GitHub token）。
3. 先跑盤點 POC：`cargo run --release -- --once`
4. 看 `outbox/inventory-latest.json`（只有相對路徑 / 大小 / 時間，無訊息內容、無本機帳號路徑），確認無誤再往下。

## 現況與限制（誠實版）

- v0.1 是 POC 盤點工具：只找 LINE `.edb` / WeChat `.db` 等資料檔，不讀訊息內容。Windows LINE 與 WeChat 本機資料都是加密的，能不能在登入狀態下讀、怎麼讀，必須先用 User 指定的測試聊天室驗證，不能先承諾讀全部歷史。
- 資料來源 F2：A Windows 通知列 + B 加密 DB 並行最小實測（Spike，B 限單一測試聊天室），實測後再拍板正式來源。
- 程式尚未在本機編譯驗證（開發環境無 Rust 編譯器）；編譯報錯請貼回 issue / 維護者。

## 檔案

- `src/main.rs` — Rust daemon（std only，無外部套件）
- `.env.example` — 設定範例（唯一設定方式）
- `訊息格式-schema-v1.md` — inbox/events 與 state 格式
- `系統流程圖.md` — 指向本 README（單一事實來源）

## Windows 目錄權限（ACL）建議

`outbox/`、`inbox/`、`state/` 只授權當前 Windows 使用者讀寫，避免同機其他帳號讀到。
範例（請把路徑換成自己的，執行前先確認）：

```bat
icacls outbox /inheritance:r /grant:r "%USERNAME%:(OI)(CI)F"
icacls inbox /inheritance:r /grant:r "%USERNAME%:(OI)(CI)F"
icacls state /inheritance:r /grant:r "%USERNAME%:(OI)(CI)F"
```

## 敏感資訊遮罩規劃（v0.2 讀訊息前必做）

進 `inbox/events/` 前、更在送雲端 AI API 前，至少遮罩/排除：
OTP/驗證碼、密碼關鍵字後的值、信用卡號、身分證字號、台灣手機（可選）、黑名單聊天室整則排除。
規則需附單元測試清單（正例遮罩、誤殺檢查如一般數字/日期不誤遮），未通過不啟用正式收集。
雲端 AI 揭露：屆時 README 須列明送出欄位、供應商、是否保留對話；未定案前不宣稱零保留。

## Founder 定案 F1–F6（2026-12-20，review/03）

- F1 AI：不用地端 AI，統一 Muse AI（雲端）；不經 GitHub 儲存。
- F2 資料來源：A 通知列 + B 加密 DB 並行 Spike。A 測 UserNotificationListener 可見性/漏訊/群組名稱；B 限單一測試聊天室驗證登入狀態可讀性；比較漏訊、維護成本後拍板。
- F3 頻率：MUSE_ANALYZE_INTERVAL_SEC 預設 300（5 分鐘），可調 600；無新訊息不呼叫 AI。
- F4 回復閉環：SNS 專區 TODO（含 suggested_reply）打勾 = 已回復，寫 state/ status=done + replied_at；以 platform+chat_id+message_id 防重複。
- F5 PII Guardrail：daemon 內建、.env 開關；高危（OTP/密碼/API Key/卡號/身分證）預設 true，手機/Email 預設 false；黑名單整則丟棄；異常 fail-closed；事件標 pii_redacted/redacted_types，絕不留原文。單元測試規劃：各類正例遮罩、誤殺（日期/一般數字）、開關關閉行為、黑名單丟棄。
- F6 保留：RETENTION_DAYS 預設 90 自動清除 inbox/events/ 過期事件與 state/ 已完成（done/dismissed）項目；保護 pending 未完成 TODO 不清；0 = 手動清。Dashboard 唯讀顯示非機密參數（RETENTION_DAYS、MUSE_ANALYZE_INTERVAL_SEC、DRY_RUN、白/黑名單數量、PII 開關），不顯示憑證。
- FileStorage 備註：盤點跳過 FileStorage（一般 DB 在 Msg/）；POC 實測若特定版本 DB 在其下再調整。
