# Muse.AI SNS PrivateAssistant

給其他 User 使用的個人 LINE / WeChat AI 特助（開發中，測試完成後可公開）。
程式 repo：https://github.com/MorrisLu-Taipei/Muse.AI-SNS-PrivateAssistant

## 系統流程圖

```mermaid
flowchart LR
  subgraph Local["User 本機（不開入站埠）"]
    CFG["1. .env 設定（白名單 / 讀取間隔 / inbox 路徑）"]
    SRC["2. Rust daemon 唯讀來源（LINE / WeChat 登入狀態）"]
    FLT["3. 白名單過濾 + 敏感資訊遮罩（OTP / 密碼 / 卡號）+ 去重"]
    GATE["4. 本機預覽閘門（dry_run 首次確認無誤才放行）"]
    INBOX["5. inbox/events/（daemon 唯寫、atomic write）"]
    MUSE["6. 本機 Muse 程式監聽 inbox，收到馬上讀"]
    STATE["7. state/（Muse 唯寫：已讀 / 待回 / 已回復）"]
    UI["8. SNS 專區 Dashboard（狀態 / 待回覆 / 白名單）"]
    CFG --> SRC --> FLT --> GATE --> INBOX --> MUSE
    MUSE --> STATE
    MUSE --> UI
    UI -- "提醒 User 回復 / 標記已回" --> STATE
  end
```

## 架構原則

- **不用 GitHub 當中繼、不用雲端儲存**：聊天原文不進 GitHub repo，避免明文上雲、Git 雙寫衝突、history 永久留存。daemon 只寫本機 `inbox/events/`，Muse 只寫 `state/`，兩邊永不同改同一檔。
- **不用地端 AI，隱私邊界講清楚**：分析時會將白名單訊息送往雲端 AI API（不是零雲端）。所以進 inbox 前必做敏感資訊遮罩（OTP、密碼、卡號、身分證字號），黑名單聊天室永不收集。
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
- 資料來源（通知列 / 官方 API / 實驗性讀取）尚未定案，定案前不寫正式收集。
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

## 架構決策（D1–D3，2026-12-20）

- D1 資料來源：先驗證 Windows 通知列（Notification Listener）與官方 API 可行性；加密 `.edb`/WeChat DB 只做 User 指定測試聊天室的實驗 POC，不作正式承諾、不破解全歷史。
- D2 監聽：v0.2 先短輪詢 `inbox/events/`（簡單、可攜）；穩定後評估 `ReadDirectoryChangesW`/`notify`，daemon 端 `READ_INTERVAL_SEC` 維持可調。
- D3 雲端 AI：不用地端 AI（User 決定）；送出前遮罩，欄位/供應商/保留政策定案後寫入本節，未定案不收集正式訊息。
- FileStorage 備註：盤點跳過 `FileStorage`（一般 DB 在 `Msg/`）；POC 實測若特定版本 DB 在其下再調整。
