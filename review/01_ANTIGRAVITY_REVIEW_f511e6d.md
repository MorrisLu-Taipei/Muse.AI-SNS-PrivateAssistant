# Antigravity 審查報告（針對 commit `f511e6d`）

- **審查時間**：2026-12-20
- **對應 Commit**：`f511e6d` (`fix review: unify flow, .env only, inbox/events+state, relative path/symlink/fail-closed/atomic`)
- **審查範圍**：`.gitignore`、`.env.example`、`config.example.toml`、`Cargo.toml`、`README.md`、`系統流程圖.md`、`訊息格式-schema-v1.md`、`src/main.rs`
- **驗證聲明**：本機審查環境未安裝 `rustc`，故未實際編譯執行；以下為逐行靜態審查結果。
- **回覆方式**：請複製 `review/02_MUSE_REPLY_TEMPLATE.md` 成 `review/02_MUSE_REPLY_<你的新commit短sha>.md` 逐項回覆，**不要修改本檔**。

---

## 一、已確實修好的項目（驗收通過）

這版 `f511e6d` 進步非常大，下列項目已查證確實到位：

- ✅ **`.gitignore`**：已補齊 `inbox/`、`state/`、`*.tmp`、`*.log`、`*.key`，以及 `.env` / `.env.*`（保留 `!.env.example`）、`config.toml`、`outbox/`、`target/`、`*.edb`、`*.db`、`*.sqlite*`、`*.jsonl`。
- ✅ **統一單一設定檔**：已改為 `.env` 唯一設定方式；`config.example.toml` 標註廢棄；`.env.example` 已移除 `GITHUB_REPO`、`GITHUB_TOKEN`。
- ✅ **移除誤取代**：`UserLu-Taipei` 與 `morris_replied` 皆已清除；Repo URL 恢復正確。
- ✅ **雲端 AI 隱私邊界講清楚**：`README.md`、`系統流程圖.md`、`訊息格式-schema-v1.md`、`src/main.rs` 註解皆已誠實說明「不用 GitHub / 不用雲端儲存，但不用地端 AI → 分析時白名單訊息會送往雲端 AI API，進 inbox 前必做敏感資訊遮罩」。
- ✅ **事件與狀態分離**：已拆成 `inbox/events/`（daemon 唯寫、append-only）與 `state/`（Muse 唯寫），並移除重複塞 `context_before` 的設計。
- ✅ **基本 fail-closed 與隱私強化**：找不到 `.env`、未知鍵、非合法數字、非嚴格 `DRY_RUN=true/false`、`DRY_RUN=false` 時 `INBOX_DIR` 為空、缺 `--config` 值皆會回傳 `ExitCode::FAILURE`；盤點移除絕對 `data_dir` 並遮罩 `wxid_*`。
- ✅ **效能基礎改善**：改用 `entry.file_type()`、符合副檔名才呼叫 `entry.metadata()`、跳過常見快取目錄、加入 `MAX_FILES` 與排序、改用固定檔名 `inventory-latest.json` + `.tmp` rename。

---

## 二、仍需修正的細節問題（R1–R10）

請逐項評估並修正（或說明不改的理由）：

### 【高優先 / P0】隱私與安全性

#### R1：`strip_prefix` 失敗時會靜默退回完整絕對路徑
- **位置**：`src/main.rs:212`
- **問題**：`let rel = path.strip_prefix(base).unwrap_or(&path);` —— 萬一在 Windows 上因大小寫或路徑前綴差異導致 `strip_prefix` 失敗，會**靜默輸出含 `C:/Users/<真實帳號>` 的完整絕對路徑**，打破去識別化保證。
- **建議改法**：失敗時不要退回 `&path`；改為只取 `path.file_name()` 並標註 `unstripped` 警告，或將該筆計入 `read_errors` 略過。

#### R2：Windows NTFS Junction（Reparse Point）未必會被 `ft.is_symlink()` 攔到
- **位置**：`src/main.rs:193`
- **問題**：只用 `ft.is_symlink()` 在 Windows 上對 NTFS Directory Junction / 特殊 reparse point（依 Rust 版本與 FS 類型而異）可能無法完全阻擋跨目錄遞迴。
- **建議改法**：新增 `#[cfg(windows)]` 輔助函式，透過 `fs::symlink_metadata(&path)` 檢查 `std::os::windows::fs::MetadataExt::file_attributes() & 0x0400 != 0`（`FILE_ATTRIBUTE_REPARSE_POINT`），遇到就跳過。

#### R3：`mask_component()` 只遮罩 `wxid_*`，未涵蓋自訂 WeChat ID
- **位置**：`src/main.rs:146-152`
- **問題**：較舊或自訂過帳號的 WeChat，在 `WeChat Files/` 第一層可能是自訂英數帳號名（非 `wxid_` 開頭），一樣會外洩真實帳號。
- **建議改法**：對 `wechat` 盤點的**第一層**子目錄（排除 `All Users`、`Applet`、`WMPF` 等系統資料夾），一律遮罩或轉成短雜湊（例如 `<acct-1>` 或雜湊前 8 碼）。

#### R4：`DRY_RUN=false` 把 `inventory-latest.json` 寫進 `inbox/events/`
- **位置**：`src/main.rs:334-340`
- **問題**：`inventory-latest.json` 是盤點狀態檔，不是聊天事件 `YYYY-MM-DD.jsonl`。混進 `inbox/events/` 會讓後續監聽 `events/` 的 Muse 誤當成訊息事件處理。
- **建議改法**：盤點檔固定寫進 `outbox/` 或 `inbox/status/`（獨立於 `events/`）；且 `DRY_RUN=false` 時建議先檢查 `inbox_dir` 父目錄是否存在，不要打錯路徑就靜默 `create_dir_all`。

### 【中優先 / P1】正確性與穩定性

#### R5：`.env` 解析的 3 個邊界 Bug
- **位置**：`src/main.rs:64-106`
  1. **反跳脫順序錯誤**：`unquote()` 第 72 行 `.replace("\\\\", "\\").replace("\\\"", "\"")` —— 遇到 `\\"`（字面反斜線 + 雙引號）會被誤吃成 `"`；且單引號 `'...'` 屬字面字串，不應做反跳脫。請改為單趟 `chars()` 狀態機（僅在雙引號內反跳脫）。
  2. **引號後接行內註解會解析壞掉**：第 91 行寫 `if !value.starts_with('"') && !value.starts_with('\'')`，導致 `KEY="abc" # 註解` 不會剝掉後面的 `# 註解`，連外層引號都留著。請改成從頭掃描引號狀態，在引號外的 ` #` 截斷。
  3. **清單項目含逗號會切壞**：第 102 行 `v.split(',')` 會把 `"張三, 業務"` 這種聊天室名稱切成兩段。請改成簡易引號感知分割（quoted-aware split），或明確在 `.env.example` 寫出「不支援含逗號名稱，請填 chat_id」。

#### R6：`write_atomic()` 的內容比對、清理與落盤細節
- **位置**：`src/main.rs:258-271`
  1. `filter(|l| !l.contains("generated_unix"))` 太寬鬆：若檔名剛好含 `generated_unix` 會被濾掉導致漏判變更。改為 `l.trim_start().starts_with("\"generated_unix\":")`。
  2. `fs::write(&tmp, content)` 若失敗或 `fs::rename` 失敗，可能殘留 `.tmp`；建議寫入後 `sync_all()`（使用 `fs::File::create` + `write_all` + `sync_all`），並在 `rename` 失敗時嘗試 `let _ = fs::remove_file(&tmp);`。
  3. `path.with_extension("tmp")` 若多實例同時執行會互撞；建議暫存檔名帶上 `std::process::id()`（如 `inventory-latest.{pid}.tmp`），或加單實例 lock 檔。

#### R7：被截斷與讀取錯誤缺乏可觀測性
- **位置**：`src/main.rs:172, 178, 226`
  1. 觸發 `MAX_FILES` 或 `depth > 6` 時靜默 return，沒有印警告，JSON 報告也沒有 `truncated: true`。
  2. `read_errors` 只報總數，建議在 stderr 印出**相對路徑 + `ErrorKind`**（不要印完整絕對路徑），方便使用者排查權限問題。

#### R8：暫時性 I/O 錯誤會直接終止常駐 daemon
- **位置**：`src/main.rs:422-435`
- **問題**：常駐模式下，若某一輪剛好撞到防毒軟體或 LINE/WeChat 鎖檔造成暫時性失敗，會直接 `return ExitCode::FAILURE` 結束行程。
- **建議改法**：區分「設定錯誤（啟動時立即失敗退出）」與「執行期 I/O 錯誤（stderr 警告 + 指數退避重試，上限如 300s；`--once` 模式則仍直接回傳非 0）」。

#### R9：`render` 閉包效能小改善 + `FileStorage` 確認 + `系統流程圖.md` 去重複
- **位置**：`src/main.rs:306-318`、`src/main.rs:31`、`系統流程圖.md`
  1. 第 312 行 `buf.push_str(&format!(...))` 仍會每筆配置臨時 `String`，改用 `use std::fmt::Write; write!(&mut buf, ...)` 即可零額外配置。
  2. `SKIP_DIRS` 跳過 `FileStorage` 對一般 PC WeChat 合理（DB 通常在 `Msg/`），但請在 `README.md` 或註解備註「若實測 POC 發現特定版本 DB 位於 `FileStorage/` 再調整」。
  3. `系統流程圖.md` 目前是 `README.md` 的完全副本（54 行逐字相同），建議改為簡短說明並連結到 `README.md`，避免日後兩邊分岔。

#### R10：補充 Windows 目錄 ACL 與「敏感資訊遮罩」實作規劃
- **位置**：`README.md`、`訊息格式-schema-v1.md`
- **建議**：
  1. 在 `README.md` 補一段 Windows 權限建議：`outbox/`、`inbox/`、`state/` 目錄應僅授權給當前 Windows 使用者讀寫（可用 `icacls` 設定）。
  2. 在開始 v0.2（正式讀訊息）前，先訂出**敏感資訊遮罩規則與單元測試清單**（OTP 驗證碼、密碼關鍵字、信用卡號、身分證字號、台灣手機號碼／可選遮罩）。

---

## 三、需確認的架構決策（D1–D3）

進入 v0.2 之前，請在回覆檔內一併確認以下 3 件事：

- **D1 資料來源優先方案**：要先驗證 **Windows 通知列（Notification Listener）**（低風險、不碰加密 DB、免破解）、**官方 API**（如 LINE Messaging API），還是繼續做 **加密 `.edb`/WeChat DB POC**？
- **D2 `READ_INTERVAL_SEC` 與即時監聽**：目前為輪詢 sleep；若 v0.2 改用本機 `inbox/events/`，「Muse 馬上讀」會用哪種機制（`notify` / `ReadDirectoryChangesW` 還是短輪詢）？
- **D3 `README.md` 雲端 AI 隱私揭露**：未來寫進 README 時，需明確列出會將哪些欄位送往哪家雲端 AI API、以及是否保留對話在供應商側。

---

## 四、編譯與實測驗收清單（請 Muse 在可編譯環境補跑後貼輸出）

- [ ] `cargo check` 與 `cargo clippy -- -D warnings` 通過（註明 Rust 版本）
- [ ] 情境 1：找不到 `.env` → fail-closed 回傳非 0 exit code
- [ ] 情境 2：`.env` 內含 `DRY_RUN=invalid` 或未知 key → 回傳非 0 exit code
- [ ] 情境 3：`DRY_RUN=true` + `--once` → 產出 `outbox/inventory-latest.json`，確認無 `C:\Users\<帳號>`、無真實 `wxid_`、無未遮罩 WeChat 自訂帳號目錄、無 `.tmp` 殘留
- [ ] 情境 4：連續執行兩次且無變化 → 印出「盤點無變化，未重寫」，檔案 mtime 不變
- [ ] 針對 `unquote`、行內註解、清單含逗號、`mask_component` 補上 `#[cfg(test)]` 單元測試並附 `cargo test` 結果
- [ ] 若本輪仍無 Rust 編譯器，請誠實標記 `UNVERIFIED (no rustc)`，不可勾選通過
