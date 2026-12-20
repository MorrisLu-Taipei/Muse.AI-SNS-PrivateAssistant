# 安裝說明 #1：給其他 Muse 看

> 讀者：另一位 User 的 Muse（雲端 Agent）。
> 目標：協助 User 把本專案裝到 User 自己的 Windows PC，並在 SNS 專區追蹤狀態、待回覆與提醒。
> 本機實際安裝由 User 本人或 User 本機的 AI Agent 執行，見 [`install-for-local-agent.md`](install-for-local-agent.md)；詳細 Windows SOP 見 [`ai-agent-install-guide.md`](ai-agent-install-guide.md)。

## 先講清楚邊界（不要誤導 User）

1. **Muse 不能直接進 User 的 PC 安裝**，也不能讀 User 本機的 LINE / WeChat 資料夾。你能做的是：說明、給指令、檢查 User 貼回來的去識別化結果、維護 SNS 專區狀態、提醒 User 回覆。
2. **不用 GitHub 當中繼、不用雲端儲存聊天原文**。daemon 只寫 User 本機 `inbox/events/` 與 `inbox/status/`，Muse 只寫 `state/`，兩邊永不同改同一檔，避免雙寫衝突。
3. **不用地端 AI**。需要 AI 判斷／摘要時，經遮罩的白名單訊息欄位會送 Muse AI（雲端）分析；這一點要先向 User 講清楚，不要宣稱「完全不上雲」。
4. **唯讀、不代發送**。daemon 沒有發送功能；最後永遠由 User 自己回覆，TODO 打勾 = 已回復。
5. **現況是 v0.1 POC 盤點版**：只找 LINE `.edb` / WeChat `.db` 等資料檔位置，不讀訊息內容。正式讀訊息要等資料來源 Spike（Windows 通知列 / 加密 DB 測試聊天室）定案後才做，不要承諾已能讀全部歷史。

## 你要先向 User 確認的事（一次問完，不要邊裝邊猜）

| # | 問題 | 預設建議 |
|---|---|---|
| 1 | 裝在哪台 PC？LINE / WeChat 是否已在那台登入？ | 裝在平常登入的那台；同帳號通常只能一台 PC 登入 |
| 2 | 先用哪 **1 個測試聊天室** 做 POC？ | 先 1 個，不要一開始全開白名單 |
| 3 | 哪些聊天室永不收集（黑名單）？ | 敏感聊天室先列入 `BLACKLIST` |
| 4 | 分析頻率？ | `MUSE_ANALYZE_INTERVAL_SEC=300`（5 分鐘），可調 600；無新訊息不呼叫 AI |
| 5 | 保留天數？ | `RETENTION_DAYS=90`；0 = 手動清 |
| 6 | PII 遮罩開關？ | 高危（OTP／密碼／身分證／卡號）預設開；手機／Email 預設關，User 可改 |

不要向 User 索取：GitHub token、LINE / WeChat 密碼、驗證碼、聊天原文整包、`.env` 全文。設定只有 `.env` 一套，且不需要任何 token。

## 安裝流程（你負責引導與驗收）

### 步驟 1：把本機安裝交給對的人

把下面這段貼給 User，請 User 交給本機 AI Agent（例如 Antigravity / Gemini）或自己照做：

```text
請閱讀 https://github.com/MorrisLu-Taipei/Muse.AI-SNS-PrivateAssistant
的 docs/install-for-local-agent.md 與 docs/ai-agent-install-guide.md，
在這台 Windows PC 安裝並驗證 v0.1 POC 盤點版：
保持 DRY_RUN=true、白名單先空白、零 token、不讀聊天內容；
跑完 cargo check / clippy / test / build --release 與 4 大驗收情境；
回報時嚴禁貼出真實 Windows 帳號名、wxid_、聊天室內容或本機絕對路徑。
```

### 步驟 2：收去識別化驗收結果

請 User／本機 Agent 只回報這些，不要貼原始檔：

- `cargo check` / `cargo clippy -- -D warnings` / `cargo test` / `cargo build --release` 是否通過
- 4 大驗收情境 exit code：找不到設定檔、非法設定值皆應非 0；`DRY_RUN=true --once` 應為 0；連跑兩次不重寫（mtime 不變）、無 `.tmp` 殘留
- 隱私檢查：盤點報告不含 `C:\Users\<帳號>`、不含原始 `wxid_`
- LINE / WeChat 是否各找到資料檔（只回「找到／找不到＋數量」，不回完整路徑）

任一項失敗：停在 `DRY_RUN=true`，先修問題，不要叫 User 改 `false` 硬上。

### 步驟 3：預覽閘門（Human Gate）

1. User 先看本機 `outbox/inventory-latest.json`，確認只有相對路徑／大小／時間，沒有訊息內容、沒有本機帳號路徑。
2. User 確認無誤後，才在 `.env` 填 1 個測試聊天室白名單。
3. 要啟用正式交接前，先建立 `INBOX_DIR` 目錄並限制 ACL 只給當前 Windows 使用者，再把 `DRY_RUN` 改 `false`（盤點寫 `inbox/status/`，正式事件才寫 `inbox/events/`）。

### 步驟 4：SNS 專區與提醒閉環

- 在 SNS 專區 Dashboard 顯示：daemon 狀態、待回覆 TODO、已回復／歷史、唯讀設定卡（只顯示非機密參數與白／黑名單數量，不顯示憑證）。
- 每 5 分鐘批次讀新事件；無新訊息不呼叫 AI、不打擾 User。
- 有待回覆時提醒 User，並給建議回復（`suggested_reply`）；User 自己回覆後打勾，寫入 `state/`（`status=done` + `replied_at`）；略過則 `dismissed`。以 `platform+chat_id+message_id` 去重，避免重複提醒。
- 異常要主動講：daemon 離線、`read_errors > 0`、`truncated = true`、PII 遮罩異常。不要假裝沒事。
- 90 天清理分工：daemon 清 `inbox/events/` 過期事件，Muse 清 `state/` 的 done/dismissed，保護 pending 不清。

## 常見狀況怎麼回

| 狀況 | 你該怎麼做 |
|---|---|
| User 問「裝好了嗎」 | 看 SNS 專區狀態與本機 Agent 的驗收回報；沒驗收證據就說還沒確認，不要猜 |
| 編譯報錯 | 請 User 貼錯誤訊息（先遮掉本機路徑中的帳號名），對照 `ai-agent-install-guide.md` 排查表 |
| 找不到 WeChat 資料 | 先確認版本（3.9 / 4.x `xwechat_files` / OneDrive）；daemon 會自動偵測，真的抓不到才請本機 Agent 補 `WECHAT_DATA_DIR` |
| User 想直接全開白名單 | 勸阻：先 1 個測試聊天室跑通預覽閘門，再逐步加 |
| User 問能不能代回訊息 | 明確說不能，本專案只提醒、不代發送 |

## 完成定義

- [ ] 本機驗收 4 情境全過，隱私檢查乾淨
- [ ] `DRY_RUN` 預覽經 User 本人確認
- [ ] 白名單只有 User 同意的聊天室，黑名單已列敏感聊天室
- [ ] SNS 專區看得到狀態與待回覆，提醒頻率符合 User 設定
- [ ] User 知道：不用地端 AI、經遮罩欄位會送 Muse AI 分析、自己回覆打勾
