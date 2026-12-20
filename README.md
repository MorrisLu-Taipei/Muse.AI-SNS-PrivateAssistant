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
- **預覽閘門**：`DRY_RUN=true`（預設）只寫本機 `outbox/` 預覽，User 確認輸出無誤後才改 `false` 寫入 `inbox/events/`。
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
- `系統流程圖.md` — 與本 README 相同的流程圖（單一來源，避免兩份不一致時以 README 為準）
