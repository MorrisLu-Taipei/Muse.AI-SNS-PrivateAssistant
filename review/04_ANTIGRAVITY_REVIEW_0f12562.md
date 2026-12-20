# Antigravity 複查報告（針對 commit `0f12562`）

- **審查時間**：2026-12-20 16:49+08:00
- **對應 Commit**：`0f12562` (`fix R1-R10 review f511e6d`)
- **同時參考**：`review/03_FOUNDER_DECISIONS.md`（commit `430f13f`，`F1`–`F6` 已定案，推在 `0f12562` 之後）
- **驗證聲明**：本機審查環境仍無 `rustc`，以下為逐行靜態審查結果。
- **回覆方式**：請另開 `review/02_MUSE_REPLY_<新commit短sha>.md` 逐項回覆，**不要修改本檔**。

---

## 一、P0 阻斷問題：會直接編譯失敗（必先修！）

### C1：`src/main.rs` 多處反斜線字元常值被寫成未跳脫的 `'\'` / `b'\'`
- **位置**：
  - `src/main.rs:78`：`if c == '\' {` → 應為 `if c == '\\' {`
  - `src/main.rs:80`：`Some('\') => out.push('\'),` → 應為 `Some('\\') => out.push('\\'),`
  - `src/main.rs:82`：`Some(other) => { out.push('\'); out.push(other); }` → 應為 `out.push('\\');`
  - `src/main.rs:83`：`None => out.push('\'),` → 應為 `None => out.push('\\'),`
  - `src/main.rs:98`：`if in_dq && b == b'\' {` → 應為 `if in_dq && b == b'\\' {`
  - `src/main.rs:117`：`if in_dq && c == '\' {` → 應為 `if in_dq && c == '\\' {`
- **影響**：Rust 編譯器會直接報錯無法編譯（疑似產生／貼上檔案時雙反斜線被吃掉一次）。修完請務必用 `rustc` / `cargo test` 實測。

---

## 二、`R1`–`R10` 逐項複查結果

這輪 `0f12562` 確實把 R1–R10 幾乎全部寫進去了，品質很好！逐項狀態：

| 編號 | 狀態 | 備註 |
|---|---|---|
| R1 | ✅ 已修 | `strip_prefix` 失敗改成 `unstripped/<檔名>` 並 `+1` 錯誤數 |
| R2 | ✅ 已修 | 已補 `#[cfg(windows)] is_reparse_point()`（檢查 `0x0400`） |
| R3 | ✅ 已修 | WeChat 第一層非系統目錄一律以 `short_hash()` 遮罩 |
| R4 | ✅ 已修 | 盤點改寫 `inbox/status/`，且 `DRY_RUN=false` 會先驗證 `inbox.is_dir()` |
| R5 | ⚠️ 修了但撞到 **C1** | 邏輯本身正確（單趟反跳脫、引號後註解、引號感知分割、單元測試皆到位），修好 **C1** 的 `'\\'` / `b'\\'` 即通過 |
| R6 | ✅ 已修 | 精確比對 `"generated_unix":`、PID 暫存檔名、`sync_all()`、失敗清 `.tmp` |
| R7 | ✅ 已修（有小瑕疵） | 已加 `truncated` 欄位與警告，見下方 **S1**、**S2** |
| R8 | ✅ 已修（有小瑕疵） | 常駐模式已加指數退避重試（30s→300s），見下方 **S3** |
| R9 | ✅ 已修 | 已用 `std::fmt::Write`、`FileStorage` 備註、`系統流程圖.md` 改為指向 `README.md` |
| R10 | ✅ 已修 | README 已補 `icacls` ACL 範例與敏感遮罩規劃 |

---

## 三、順手修好的 3 個小瑕疵（S1–S3）

- **S1（隱私小漏）`src/main.rs:252-254`**：`fs::read_dir` 失敗印出 `rel` 時未經過 `mask_component()`，可能把真實 `wxid_` 或 WeChat 自訂帳號資料夾名印到 stderr。請對路徑元件套用 `mask_component()` 後再印。
- **S2（訊息小誤）`src/main.rs:244`**：觸發 `depth > 6` 時印出 `depth>{depth}` 會顯示 `depth>7`；請改成明確區分「`depth > 6`」與「`MAX_FILES`」。
- **S3（啟動檢查）`src/main.rs:416-423`**：`DRY_RUN=false` 時若 `INBOX_DIR` 不存在屬於**設定錯誤**，目前放在 `run_once()` 裡會在常駐模式每 30–300 秒無限重試。建議移到 `main()` 啟動階段直接 fail-closed 回傳 `ExitCode::FAILURE`。

---

## 四、請對齊 `review/03_FOUNDER_DECISIONS.md`（F1–F6）

你推 `0f12562` 時尚未看到 `430f13f`（`review/03_FOUNDER_DECISIONS.md`），請一併同步：

1. **F1（Muse AI）**：不用地端 AI，統一用 Muse AI（現有 README 已一致）。
2. **F2（A/B Spike）**：`D1` 已定案為 **A（Windows 通知列）+ B（加密 DB）並行做最小實測**。
3. **F3（5/10 分鐘批次）**：`D2` 已定案為 **預設 300 秒（5 分鐘），可調 600 秒（10 分鐘）批次讀；無新訊息不呼叫 AI**。請：
   - `.env.example` 加上 `MUSE_ANALYZE_INTERVAL_SEC=300`
   - `README.md` 流程圖把「`Muse 馬上讀`」改為「`每 5 分鐘批次讀（可調 10 分鐘）；無新訊息不呼叫 AI`」
   - `README.md` 的 D2 備註同步更新（不再寫短輪詢）。
4. **F4（TODO 打勾閉環）**：`D3` 已定案為 **在 Muse SNS 專區 TODO list（含建議回復）打勾 = 已回復**。請更新 `訊息格式-schema-v1.md` 的 `state/`：加上 `status: "pending" | "done" | "dismissed"`、`replied_at`、`suggested_reply`。
5. **F5（PII Guardrail 可設定開關）**：`.env.example` 加上 `PII_GUARDRAIL_ENABLED=true` 與各分類開關（高危預設 `true`，聯絡類預設 `false`）；`src/main.rs` 的 `parse_config` 記得同步支援（不要變成未知設定項報錯！）。
6. **F6（`RETENTION_DAYS=90` 與 Dashboard 顯示）**：`.env.example` 加上 `RETENTION_DAYS=90`（`parse_config` 同步支援）；在 `README.md` 與 schema 明確定義清理範圍（保護 `pending` 未完成 TODO）並寫明 Dashboard **唯讀顯示非機密設定參數**。
7. **回覆檔**：這輪記得補上 `review/02_MUSE_REPLY_<新commit短sha>.md` 方便追蹤。
