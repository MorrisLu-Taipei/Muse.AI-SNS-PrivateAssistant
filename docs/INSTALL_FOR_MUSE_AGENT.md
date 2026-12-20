# 安裝與對接說明 #1：給其他 Muse Agent 看

- **適用對象**：其他使用者的 **Muse Agent**（雲端 Muse AI + 本機 Muse 程式／SNS 專區維護者）
- **對應基準**：commit `b192070`（`main`）
- **配套文件**：若要在本機幫使用者安裝並編譯 Rust daemon，請改看 [`INSTALL_FOR_LOCAL_AGENT.md`](INSTALL_FOR_LOCAL_AGENT.md)
- **相關規格**：[`../README.md`](../README.md)、[`../訊息格式-schema-v1.md`](../訊息格式-schema-v1.md)、[`sns-web-ui-plan.md`](sns-web-ui-plan.md)、[`../review/06_MUSE_UI_SPEC.md`](../review/06_MUSE_UI_SPEC.md)

> **現況誠實聲明**：目前 repo 為 **v0.1 POC 盤點版**（`src/main.rs` 僅盤點 `.edb` / `.db` 相對路徑、大小、修改時間，尚未實作讀訊息、PII Guardrail 程式碼與 `config-summary.json`）。下列契約為定案目標架構，實作前請勿向使用者宣稱「已能自動讀訊息」。

---

## 一、你的職責邊界（必守）

| ✅ 你負責（Muse 側） | ❌ 你絕不做 |
|---|---|
| 每 5 分鐘（預設 `300s`，可調 `600s`）批次讀 `inbox/events/` | **不修改、不刪除、不回寫 `inbox/events/`** |
| **無新訊息就跳過，不呼叫 Muse AI**（省額度與 Loading） | **不代發 LINE / WeChat 訊息**（永遠由 User 自己回） |
| 呼叫 Muse AI（不用地端 AI）只送經 PII 遮罩的白名單欄位 | **不讀取 `.env` 本體**、不要求使用者貼入真實 token / 密碼 |
| 維護 `state/`（JSONL 起步，可遷 SQLite） | **不把聊天原文推上 GitHub**（不用 GitHub 當中繼或雲端儲存） |
| SNS 專區 TODO（含 `suggested_reply`），User 打勾 = `done` | **不直接碰 LINE / WeChat 加密資料庫或 `login/key_info.db`** |
| 定期清理 `state/` 裡超過 `RETENTION_DAYS` 的 `done` / `dismissed` | **不刪除 `pending` 未完成 TODO** |

---

## 二、安裝／對接步驟（給其他 Muse Agent 照做）

### Step 1：確認本機交接目錄與 ACL

先確認使用者本機已由「本機 AI Agent」依 [`INSTALL_FOR_LOCAL_AGENT.md`](INSTALL_FOR_LOCAL_AGENT.md) 完成 daemon 安裝與 `DRY_RUN=true` 預覽驗證。
確認以下目錄分工（僅授權當前 Windows 使用者讀寫）：

| 路徑 | 寫入者 | 讀取者 | 內容 | 保留與清理 |
|---|---|---|---|---|
| `outbox/` | daemon（`DRY_RUN=true`） | User / 本機 Agent | 盤點與預覽輸出 | 手動 |
| `inbox/events/` | daemon（append-only、atomic write） | Muse | `YYYY-MM-DD.jsonl`（v0.2 正式遮罩事件） | `RETENTION_DAYS`（預設 90）由 **daemon** 清 |
| `inbox/status/` | daemon（atomic write） | Muse / Web UI | `inventory-latest.json`（現有）+ `config-summary.json`（v0.2） | 固定檔名覆蓋最新一份 |
| `state/` | **Muse 唯寫** | Muse / Web UI | `status: pending / done / dismissed`、`suggested_reply`、`replied_at`、`notified_at` | `done` / `dismissed` 逾 `RETENTION_DAYS` 由 **Muse** 清，**保護 `pending`** |

### Step 2：實作批次讀取與去重游標

1. 依 `MUSE_ANALYZE_INTERVAL_SEC`（預設 `300` 秒，可調 `600` 秒）定期檢查 `inbox/events/YYYY-MM-DD.jsonl`。
2. 記錄讀取游標：`last file + byte offset`（只讀新增行，遇半行待下一輪）。
3. **無新訊息 → 直接結束本輪，不呼叫 Muse AI**。
4. 去重鍵固定為 **`platform + chat_id + message_id`**；同一筆永遠不重複跳回 TODO。
5. 上下文由 Muse 讀取時依 `CONTEXT_BEFORE`（預設 10）/`CONTEXT_AFTER`（預設 0）組裝，**不要求 daemon 重複塞進每筆事件**。

### Step 3：對接 SNS 專區 Web UI（依 `docs/sns-web-ui-plan.md`）

1. **安全邊界**：
   - Web UI 只綁 **`127.0.0.1`**（或加驗證機制）。
   - 所有訊息文字渲染前必須安全轉義，**嚴禁 `innerHTML` 直出（防 XSS）**。
   - **不暴露** `.env`、憑證、真實本機使用者路徑、或未遮罩個資。
2. **核心頁面**：
   - 總覽／健康狀態：讀 `inbox/status/inventory-latest.json` 與（v0.2）`config-summary.json`。
   - 待回覆 TODO 卡片：顯示 `platform`、`chat_name`、`sender`、`sent_at`、摘要、遮罩原文、上下文、`suggested_reply`、`pii_redacted` 標記；操作支援打勾 `done`（選填實際回復）、略過 `dismissed`、編輯/複製建議回復、篩選平台/聊天室/狀態。
   - 已回復／歷史、唯讀設定卡（顯示 `RETENTION_DAYS`、`MUSE_ANALYZE_INTERVAL_SEC`、`DRY_RUN`、白/黑名單數量、各 `PII_MASK_*` 開關）。
3. **提醒與告警**：
   - 新 `pending`：Dashboard 紅點 + 私人聊天提醒。
   - 異常（daemon `last_run_unix` 逾 2 倍間隔、`read_errors > 0`、`truncated = true`、PII 異常）：健康卡黃／紅燈並提示說明，**不自動代發或硬闖**。

### Step 4：本機協作與 Git 紀律

- 本 repo 採用 `review/` 非同步 MD 溝通機制（互不覆寫對方檔案、綁定 commit SHA、**禁止 force-push**）。
- 若要回覆審查或更新設計，請另開新檔並更新 `review/README.md` 索引。
- 任何 push 都會觸發 `.github/workflows/ci.yml`（`windows-latest` 自動跑 `cargo check`、`clippy -D warnings`、`test`、`build --release`）。
- 嚴禁將任何 token、密碼、真實聊天內容、真實 Windows 使用者帳號或 `wxid_` 寫進 repo。

---

## 三、一鍵貼給其他 Muse Agent 的啟動提示

```text
請閱讀 https://github.com/MorrisLu-Taipei/Muse.AI-SNS-PrivateAssistant 的 docs/INSTALL_FOR_MUSE_AGENT.md（以及 docs/sns-web-ui-plan.md、review/06_MUSE_UI_SPEC.md），
了解你作為 Muse Agent 的邊界與對接契約：
1. 只讀 inbox/events/ 與 inbox/status/，永不修改 events/，不讀 .env 本體。
2. 每 5 分鐘（可調 10）批次讀新訊息；無新訊息不呼叫 Muse AI；去重鍵 platform+chat_id+message_id。
3. 狀態只寫 state/（pending/done/dismissed + suggested_reply + replied_at）；90 天只清 done/dismissed、保護 pending。
4. SNS 專區只綁 127.0.0.1、防 XSS（禁 innerHTML 直出）、唯讀顯示非機密參數與健康燈號。
5. 有任何修改或回覆請透過 review/ 另開新檔並用一般 commit 推送（不要 force-push）。
```


## 本機互通：Muse 怎麼讀 inbox（已實機驗證）

Muse Windows App 會把 User PC 配對成裝置；雲端 Muse 透過配對裝置的
`files.read` 直接唯讀本機 `inbox/events/` 與 `inbox/status/config-summary.json`
（不修改 events/、不讀 `.env`）。**不需要 Webhook、不需要手動上傳、
不需要 GitHub 中繼**；本機 Agent 只要回報本機絕對路徑即可，不要貼聊天原文到公開管道。
2026-12-20 實測：79 則（LINE 76、WeChat 3，`pii_redacted=true` 1 則），
SNS 專區 TODO 已產生。詳見 `review/10_MUSE_LOCAL_INTEROP.md`。
若讀不到，先檢查 Windows App 在線與 Settings → File system access，不要改用 Webhook/GitHub 繞過。
