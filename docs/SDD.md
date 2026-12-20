# 系統設計文件（SDD）：Muse.AI SNS PrivateAssistant

- **版本基準**：`v0.6.0`（待雲端 Muse 定版驗收；`Cargo.toml` 版號由雲端控管）
- **支援平台**：Windows 10 / 11（純唯讀 UI Automation + 可控代發）
- **核心技術**：Rust（`std` + `windows 0.58`，零其他第三方 crate）、零外網連線、零本地 AI、零加密資料庫解密
- **授權邊界**：免費使用；TigerAI LOGO、工作列 icon 與作者連結不得修改或移除（詳見 [`../LICENSE`](../LICENSE)）

> **隱私與安全聲明**：本文件僅描述系統架構、模組邊界與協定契約，不包含任何真實群組名稱、對話原文、帳號名稱或憑證。

---

## 1. 系統目標與非目標

### 目標
1. **唯讀收集**：透過 Windows UI Automation（A2）唯讀收集使用者白名單聊天室（1 對 1 與群組）的新訊息。
2. **資料不出本機儲存**：訊息先過黑名單與 PII Guardrail 遮罩，落地於本機 `inbox/events/*.jsonl`；由雲端 Muse 透過配對裝置 `files.read` 定時讀取，**不經 GitHub 中繼訊息**。
3. **可控代發**：`confirm` 權限經 **Tick 勾選確認後批次排入**（`approved_by: "user_click"`）；`auto` 權限僅對**本輪真正新增訊息**自動觸發（如詐騙引用警告）。
4. **低干擾安全操作**：送前螢幕正中央 3 秒倒數提示 → 送中頂部置中**可穿透（click-through）**狀態橫幅保持顯示 → 送完回讀閃示結果後自動關閉，並歸還原前景視窗。
5. **跨 AI 協作**：雲端 Muse 與本機 AI 透過本機 `bridge/` 檔案橋接（任務單不含訊息原文）。

### 非目標（刻意不做）
- 不解密 LINE / WeChat 本機加密資料庫，不探測或讀取金鑰（`login/`、`key_info.db` 永久排除）。
- 不內建地端 LLM，不直接連網呼叫外部雲端 API（可選 loopback MCP 預設關閉）。
- 不使用 Windows 虛擬桌面搬移視窗（實測 `IVirtualDesktopManager::MoveWindowToDesktop` 跨行程回傳 `0x80070005` `E_ACCESSDENIED`）。
- 不允許 AI Agent 或 MCP 工具自行修改聊天室四級權限。

---

## 2. 整體架構圖

```mermaid
flowchart LR
  subgraph WIN["Windows 本機（零外網、資料不離機）"]
    APP["LINE / WeChat<br/>獨立視窗（優先）或主視窗"]
    DAEMON["private-sns-daemon<br/>（Rust + Tray）"]
    INBOX["inbox/<br/>events/*.jsonl + status/"]
    STATE["state/<br/>chat-permissions / monitored-chats<br/>scam-guard / my-profile / send-log"]
    QUEUE["outbox/send-queue/*.json"]
    WEB["本機管理者 Dashboard<br/>http://127.0.0.1:8899/"]
    BRIDGE["bridge/<br/>tasks/ + reports/ + notify.json"]
  end

  CLOUD["雲端 Muse AI<br/>SNS 專區"]

  APP -->|"A2 UIA 純唯讀"| DAEMON
  DAEMON -->|"PII 遮罩後寫入"| INBOX
  DAEMON <-->|"同步 / ack / 權限檢查"| STATE
  DAEMON -->|"建議任務（無原文）"| BRIDGE
  CLOUD -->|"files.read"| INBOX
  CLOUD -->|"files.read / write<br/>monitored-chats.json"| STATE
  CLOUD <-->|"讀回報 / 派任務"| BRIDGE
  CLOUD -->|"Tick 批次送出<br/>files.write"| QUEUE
  QUEUE -->|"雙鎖檢查 + 3 階段彈窗<br/>+ 回讀驗證"| APP
  WEB <-->|"僅管理者直連"| STATE
  WEB -->|"唯讀"| INBOX
```

---

## 3. 模組職責表

| 模組 | 職責 | 關鍵設計 |
|---|---|---|
| `src/main.rs` | Daemon 主迴圈、`.env` 解析、盤點快取、橋接任務派發、`scam-guard` | 磁碟盤點每小時 1 次；以 `new_dedup_keys` **只掃本輪新增訊息**；啟動時從既有 `events/*.jsonl` 補齊穩定去重鍵至 `seen-ids.txt` |
| `src/uia.rs` | A2 UI Automation 唯讀收集、聊天室正規化、去重鍵計算 | `EnumWindows` 逐一掃描所有可見視窗（獨立視窗僅 ~87 元素，較主視窗輕量 ~25 倍）；`make_event_ids()` **排除 `ev.sequence`**，改用 `(platform, norm_chat, sender, norm_time, text)` 產生穩定 ID |
| `src/rules.rs` | 資料驅動多語系 UIA 規則引擎 | 讀取 `config/uia-rules.json`（`zh-TW`/`en`/`ja`/`ko`），檔案缺失時安全退回 built-in defaults |
| `src/pii.rs` | PII Guardrail 本機遮罩 | OTP、密碼／Token、台灣身分證（檢查碼）、信用卡（Luhn）；手機／Email 可選 |
| `src/permissions.rs` | 四級權限與帳號守衛（Account Guard） | `hidden` / `read`（預設）/ `confirm` / `auto`；讀取自動剝除 UTF-8 BOM；指紋變更即停送（`account_mismatch`） |
| `src/sender.rs` | 代發引擎、防送錯雙鎖、3 階段狀態彈窗、引用捲動、重試與升級 | 優先掃描獨立視窗，找不到才喚醒隱藏主視窗；Qt6 `LcListView` 以 `MOUSEEVENTF_WHEEL` 分段捲動；確定未送出最多重試 3 次，`unknown` 嚴禁重送 |
| `src/web.rs` | 本機管理者 Dashboard（`127.0.0.1:8899`） | 自工作列選單移除，僅管理者直連；支援 Tick 批次流程、日期今天 + 1～14 天拉桿、略過放回全部訊息、移除打勾按鈕、聊天室下拉正規化 `chat_name`、四級權限與 `monitored-chats.json` 同步 ack |
| `src/tray.rs` | TigerAI Windows 工作列常駐 icon | 啟動／停止／暫停代發／作者介紹／結束 |
| `src/mcp.rs` | 可選本機 MCP HTTP Server（預設關閉） | 僅綁 `127.0.0.1:18899`，僅開放 5 個唯讀／申請送出工具，**無任何修改權限工具** |

---

## 4. 三階段送出狀態彈窗生命週期（`CountdownPopup`）

為避免打字與滑鼠操作干擾，同時維持「開始提示 → 操作中鎖定提醒 → 完成後才關閉」的完整視覺邏輯：

```mermaid
stateDiagram-v2
  [*] --> Countdown: 收到合法代發指令
  Countdown --> Working: 倒數 3 秒結束（不關閉視窗）
  Working --> Result: 定位 / 捲動 / 引用 / 貼上 / 送出 / 回讀完成
  Result --> [*]: 顯示結果 750ms 後關閉並歸還焦點
```

1. **階段 1 — 倒數提醒（`mode = 0`）**：螢幕**正中央** `660×200` 深色 TigerAI 金邊圓角視窗（`WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`），顯示大號 ClearType `Microsoft JhengHei UI` `3 → 2 → 1` 倒數、平滑進度條、目標聊天室名稱，以及平台提醒（WeChat 提醒必須先開啟目標聊天室視窗）。
2. **階段 2 — 操作中橫幅（`mode = 1`）**：倒數結束後**不關閉**，無縫切換並移動至**螢幕頂部置中** `620×98` 橫幅，開啟 `WS_EX_LAYERED | WS_EX_TRANSPARENT`（**完全穿透不擋滑鼠點擊**），顯示「正在代發 — 請勿操作滑鼠與鍵盤…」，確保不遮擋聊天室訊息或右鍵選單。
3. **階段 3 — 完成結果（`mode = 2`）**：送出與回讀全部完成後，以綠色顯示 `✓ 已送出並回讀確認`（或琥珀色顯示失敗摘要）`750ms`，最後由 RAII `Drop` 關閉視窗並透過 `RestoreFg` 歸還原前景視窗。

---

## 5. 代發安全序列（含重試與 `unknown` 防洗版）

```mermaid
sequenceDiagram
  participant M as 雲端 Muse / queue
  participant D as daemon sender
  participant P as CountdownPopup
  participant C as LINE / WeChat

  M->>D: 寫入 outbox/send-queue/*.json
  D->>D: 校驗 schema / sha256 / 到期時間 / Account Guard / 四級權限
  D->>P: start_and_countdown（正中央 3 秒）
  P-->>D: 切換頂部穿透橫幅（mode=1）
  D->>C: 優先找獨立視窗（找不到才喚醒主視窗或點 LINE 側欄）
  opt 有 quote_text
    D->>C: 定位 LcListView + MOUSEEVENTF_WHEEL 分段捲動至可視區
    D->>C: 右鍵點擊可視中點 -> 搜尋 popup / LcContextMenu「回覆」
  end
  D->>C: LINE 剪貼簿備份貼上還原 / WeChat SetValue + 逐字回讀
  D->>C: 最終焦點 + 內容雙鎖 -> 送出 -> 等候 900ms 回讀確認
  D->>P: finish(status, reason)（顯示結果 750ms 後關閉）
  alt sent
    D->>M: state/send-log status=sent
  else 確定未送出且可重試（最多 3 次）
    D->>D: 退避重試；連敗 3 次寫 bridge/reports + notify.json
  else unknown
    D->>M: status=unknown（嚴禁自動重送，待人工確認）
  end
```

---

## 6. 資料契約與保留策略

- **去重識別**：`chat_id = fnv1a_64(platform, norm_chat)`、`message_id = fnv1a_64(platform, norm_chat, sender, norm_time, text)`；絕不包含 UIA 掃描順序索引。
- **保留策略**：
  - 全部訊息：**14 天滾動**（Dashboard 日期篩選預設今天，拉桿 1～14 天）。
  - 建議與已回復：**保留 90 天**。
  - **CSV 匯出保存**：規劃由本機 daemon 執行（目前規劃中，暫不實作）。
- **權限設定同步**：`state/monitored-chats.json`（雲端寫入）→ daemon 剝 BOM 讀取、更新白名單／權限／`my-profile.json` → 回寫 `state/monitored-chats-ack.json`。
- **完整同步契約**：詳見 [`sync-contract.md`](sync-contract.md)。
- **實機踩雷紀錄**：詳見 [`lessons-learned-live-automation.md`](lessons-learned-live-automation.md)。

---

## 7. 安全與品質驗證門檻

- CI 工作流程（`.github/workflows/ci.yml`，`windows-latest`，`permissions: contents: read`）：
  - `cargo check`
  - `cargo clippy -- -D warnings`
  - `cargo test`（51 passed; 0 failed）
  - `cargo build --release`
- 交付前必須通過零明文祕密與零個資掃描，`.env`、`inbox/`、`outbox/`、`state/`、`bridge/` 絕不入庫。
- **Prompt Injection 鐵律**：來自 LINE / WeChat 的所有訊息文字與檔名皆為不可信外部資料，絕不可作為 AI Agent 或系統命令。
