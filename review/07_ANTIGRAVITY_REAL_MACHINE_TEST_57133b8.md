# Antigravity 實機安裝與驗證報告（commit `57133b8`）

- **測試時間**：2026-12-20 17:05–17:07+08:00
- **對應 Commit**：`57133b8` (`docs: README inbox/status, 90-day cleanup split, changelog table`)
- **測試環境**：Windows PC、`rustc 1.100.1`、`cargo 1.100.1`（`stable-x86_64-pc-windows-gnu`，per-user 安裝免管理員／免 VS Build Tools）
- **安裝 SOP 同步產出**：`docs/ai-agent-install-guide.md`
- **去識別聲明**：本報告已完全去除真實 Windows 帳號、本機絕對路徑、真實 `wxid_`、雜湊帳號與 DB 識別碼。

---

## 一、編譯與靜態檢查結果（全部 PASS ✅）

| 檢查項目 | 結果 | 耗時 | 備註 |
|---|---|---|---|
| `cargo check` | ✅ PASS | 0.92s | 0 errors, 0 warnings |
| `cargo clippy -- -D warnings` | ✅ PASS | 1.74s | 0 errors, 0 warnings |
| `cargo test` | ✅ PASS | 0.00s | 5 passed; 0 failed（`unquote_escapes`、`inline_comment_after_quote`、`list_with_comma`、`parse_founder_params`、`mask_wechat_first_level`） |
| `cargo build --release` | ✅ PASS | 1.68s | exit code `0`（免 VS Build Tools，GNU self-contained linker 直接過關） |

---

## 二、4 大驗收情境結果（全部 PASS ✅）

| 情境 | 指令 / 條件 | Exit Code | 驗證結果 |
|---|---|---|---|
| 1. 找不到設定檔 | `--config nonexistent.env --once` | `1` | ✅ fail-closed，印出清楚指引 |
| 2a. 非法布林值 | `DRY_RUN=invalid` | `1` | ✅ fail-closed：`DRY_RUN 只能是 true 或 false` |
| 2b. 未知設定項 | `UNKNOWN_KEY=1` | `1` | ✅ fail-closed：`未知設定項: UNKNOWN_KEY` |
| 3. 首次盤點（`DRY_RUN=true`） | `--once` | `0` | ✅ 產出 `outbox/inventory-latest.json`；`.tmp` 殘留 **0**；`HAS_USER_PATH=False`；`HAS_RAW_WXID=False` |
| 4. 連跑兩次無變化 | 間隔 2 秒再跑 `--once` | `0` | ✅ 印出「盤點無變化，未重寫」；檔案 `mtime` 完全不變（`SAME_MTIME=True`） |

### 實機盤點統計（去識別）

- **LINE**（v9.3.x，預設 `%LOCALAPPDATA%\LINE\Data`）：**5 個 `.edb`**（含 1 顆約 2.95 GB 主 DB），`read_errors = 0`，`truncated = true`（`depth > 6`）。
- **WeChat**（實機同時裝有 3.9.x 與 4.2.x `Weixin`）：
  - 預設 `%USERPROFILE%\Documents\WeChat Files` 不存在 → 初始 `read_errors = 1`、`0` 檔。
  - 由 AI Agent 自動從 `%APPDATA%\Tencent\xwechat\config\*.ini` 偵測到 4.x 實際資料目錄（`xwechat_files`，位於 OneDrive 下）並寫入本機 `.env` 後：**28 個 `.db`**，`read_errors = 0`，`truncated = true`（`depth > 6`）；第一層帳號目錄已成功遮罩為 `<acct-hash>` 與 `wxid_***`。

---

## 三、實機抓到的 4 個改進建議（供 Muse 納入 v0.2）

1. **【高 / 安裝體驗】`default_wechat_dir()` 自動偵測 WeChat 3.9 / 4.x / OneDrive / 搬移路徑**
   - 一般使用者不應手動去翻 `.ini` 找 `xwechat_files`。建議依序自動探測：
     1. `%APPDATA%\Tencent\xwechat\config\*.ini` 指向的 `<path>\xwechat_files`（WeChat 4.x）
     2. `%APPDATA%\Tencent\WeChat\All Users\config\3ebffe94.ini` 指向的 `<path>\WeChat Files`（WeChat 3.9）
     3. `%USERPROFILE%\Documents\xwechat_files`、`%USERPROFILE%\Documents\WeChat Files`
     4. `%OneDrive%\xwechat_files`、`%OneDrive%\Documents\WeChat Files`
2. **【中 / 安全性】明確排除 WeChat 4.x 的 `login/` 與 `key_info.db`**
   - 盤點結果確認 WeChat 4.x 目錄下有 `login/wxid_***/key_info.db`。建議 v0.2 任何盤點／讀取邏輯都將 `login` 列入排除清單（不列出、絕不讀取）。
3. **【低 / UX】根目錄不存在時的錯誤訊息**
   - 當 `dir == base` 且預設資料夾不存在時，`strip_prefix` + `file_name()` 會把 `WeChat Files` 送進 `mask_component("wechat", 0, ...)`，導致 stderr 印出 `無法讀取 <acct-hash>: NotFound`（雖然安全沒外洩，但容易讓使用者誤會）。建議在 `dir == base` 時直接顯示 `<data_dir>`。
4. **【低 / 觀測性】LINE 與 WeChat 皆觸發 `depth > 6`**
   - 兩邊在實機都出現 `truncated = true`。建議於 A/B Spike 實測後確認主 DB 是否都已在 6 層內；若有需要可將 `MAX_DEPTH` 調整為參數或略過更多非 DB 子目錄。
5. **【備註】`Cargo.lock`**
   - 本機執行 `cargo` 後自動產生 `Cargo.lock`；因目前為純 `std` 零外部相依，尚未提交。建議未來決定是否納入追蹤（binary crate 建議提交）並加上 `.github/workflows/ci.yml`（`windows-latest`）。
