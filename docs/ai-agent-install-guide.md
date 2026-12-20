# AI Agent 安裝與驗證 SOP（Windows）

本文件記錄**讓 AI Agent 協助使用者在 Windows PC 安裝與驗證本專案（v0.1 POC 盤點版）的標準程序**。
目標：讓一般使用者**不用自己找 Rust、不用自己裝 VS Build Tools、不用自己翻 WeChat 隱藏設定檔**，同時確保全程**零個資外洩、零權限濫用、fail-closed**。

> **適用範圍**：v0.1 POC 盤點版（僅盤點本機 `.edb` / `.db` 相對路徑、大小、修改時間；**不含**讀訊息內容、發訊息、連網或呼叫 AI）。
> **去識別聲明**：本文件所有路徑與範例皆為通用 placeholder，不含任何真實使用者帳號或聊天室資訊。

---

## 一、AI Agent 執行原則（必守）

1. **不動任何聊天內容**：安裝與驗證階段只做編譯、測試與檔案 metadata 盤點；不讀 `.edb` / `.db` 內容、不碰 `login/` 或 `key_info.db`。
2. **維持 `DRY_RUN=true`、白名單預設空**：絕不擅自改成 `false`，也不得填入任何 token / 密碼。
3. **保護使用者隱私**：回覆、日誌與 Git commit 中**不得**出現真實 Windows 使用者名稱、`C:\Users\<真實帳號>`、真實 `wxid_`、未遮罩的自訂 WeChat 帳號名、或真實 `.edb` hash 檔名。
4. **免管理員權限優先**：使用 `rustup` 的 `x86_64-pc-windows-gnu` 工具鏈（per-user 安裝，不觸發 UAC，也不需安裝數 GB 的 VS Build Tools）。
5. **`.env` 永不入庫**：確認 `.gitignore` 已忽略 `.env`、`outbox/`、`inbox/`、`state/`、`target/`。

---

## 二、標準安裝與驗證步驟（共 6 步）

### Step 1：環境與現況盤點（唯讀）

檢查是否已有 Rust 工具鏈、C linker、套件管理工具、磁碟空間與預設資料夾：

```powershell
# 1. Rust 是否已安裝
Get-Command rustc, cargo, rustup -ErrorAction SilentlyContinue
Test-Path "$env:USERPROFILE\.cargo\bin\cargo.exe"

# 2. C 碟剩餘空間（建議 >= 3 GB）
Get-PSDrive C | Select-Object @{N='FreeGB';E={[math]::Round($_.Free/1GB,1)}}

# 3. 常見聊天軟體預設目錄
Test-Path "$env:LOCALAPPDATA\LINE\Data"
Test-Path "$env:USERPROFILE\Documents\WeChat Files"
Test-Path "$env:USERPROFILE\Documents\xwechat_files"
```

### Step 2：取得專案並建立本機 `.env`

```powershell
$installDir = "<使用者指定目錄>\Muse.AI-SNS-PrivateAssistant"
git clone https://github.com/MorrisLu-Taipei/Muse.AI-SNS-PrivateAssistant.git $installDir
Copy-Item "$installDir\.env.example" "$installDir\.env"
```

確認 `.env` 預設保持 `DRY_RUN=true`、`LINE_WHITELIST=`、`WECHAT_WHITELIST=`（空白）。

### Step 3：安裝 Rust 工具鏈（若尚未安裝）

使用官方 `rustup-init.exe` 安裝 per-user 的 `stable-x86_64-pc-windows-gnu`（純 `std` 專案可直接使用內建 linker，免裝 Visual Studio Build Tools，免系統管理員權限）：

```powershell
$rustup = "$env:TEMP\rustup-init.exe"
Invoke-WebRequest -Uri "https://win.rustup.rs/x86_64" -OutFile $rustup -UseBasicParsing
& $rustup -y --default-host x86_64-pc-windows-gnu --default-toolchain stable --profile default --no-modify-path
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
rustc --version
cargo --version
```

> 若之後 v0.2 引入需要 native C/Windows SDK 的外部 crate，再改評估 `x86_64-pc-windows-msvc` + VS Build Tools。
> 安裝後提醒：由於加了 `--no-modify-path`，後續新開的終端機若找不到 `cargo`，可呼叫 `"$env:USERPROFILE\.cargo\bin\cargo.exe"` 或手動把 `%USERPROFILE%\.cargo\bin` 加入使用者 PATH。

### Step 4：自動偵測 LINE / WeChat 資料目錄（免使用者手動找）

目前 v0.1 的 `default_wechat_dir()` 僅檢查 `%USERPROFILE%\Documents\WeChat Files`（舊版 WeChat 3.9 預設位置）。實機常見狀況是：
- 裝了 **WeChat 4.x（`Weixin` / `xwechat`）**，資料夾名為 `xwechat_files`
- 使用者開了 **OneDrive** 或曾搬移資料位置（實際根路徑寫在 Tencent 的 `.ini` 設定檔中）

AI Agent 應自動依序探測（**只讀路徑指標，不讀任何訊息 DB**）：

```powershell
# 1. 檢查已安裝的 LINE / WeChat 版本（唯讀 Uninstall 登錄檔）
Get-ItemProperty "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*",
                 "HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*",
                 "HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*" -ErrorAction SilentlyContinue |
  Where-Object { $_.DisplayName -match "WeChat|微信|Weixin|LINE" } |
  Select-Object DisplayName, DisplayVersion

# 2. 探測 WeChat 4.x (xwechat) 實際儲存根目錄（從 %APPDATA%\Tencent\xwechat\config\*.ini）
Get-ChildItem "$env:APPDATA\Tencent\xwechat\config" -Filter "*.ini" -ErrorAction SilentlyContinue | ForEach-Object {
  $val = (Get-Content $_.FullName -Raw -ErrorAction SilentlyContinue).Trim()
  if ($val -match "^[A-Za-z]:\\") {
    $candidate = Join-Path $val "xwechat_files"
    if (Test-Path $candidate) { Write-Output "WECHAT4_DIR_FOUND=True" }
  }
}

# 3. 常見備選位置
@("$env:USERPROFILE\Documents\xwechat_files",
  "$env:USERPROFILE\Documents\WeChat Files",
  "$env:OneDrive\xwechat_files",
  "$env:OneDrive\Documents\WeChat Files") | ForEach-Object {
  if ($_ -and (Test-Path $_)) { Write-Output "CANDIDATE_EXISTS=True" }
}
```

- 偵測到後，由 AI Agent 直接更新**本機 `.env`** 的 `WECHAT_DATA_DIR=<偵測到的路徑>`（**不要**在對話中貼出含使用者帳號的完整路徑，只需回報「已自動偵測並寫入本機 `.env`」）。
- 若發現資料夾位於 **OneDrive** 目錄內，順手提醒使用者：該平台資料庫可能已被 OneDrive 同步至雲端備份，請自行評估隱私設定。

### Step 5：編譯、靜態檢查與單元測試

```powershell
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
Set-Location $installDir
cargo check
cargo clippy -- -D warnings
cargo test
cargo build --release
```

通過標準：
- `cargo check`：0 error、0 warning
- `cargo clippy -- -D warnings`：0 error、0 warning
- `cargo test`：全部 `ok`（v0.1 共 5 項）
- `cargo build --release`：exit code `0`

> **PowerShell 小陷阱**：在 Windows PowerShell 5.1 使用 `cargo ... 2>&1` 時，`cargo` 的進度訊息走 stderr，PowerShell 會將其包成 `NativeCommandError`（導致整體 exit code 看似 1）；請直接檢查 `cargo` 本身的輸出與 `$LASTEXITCODE`，不要誤判為編譯失敗。

### Step 6：執行 4 大驗收情境（必跑）

```powershell
$exe = ".\target\release\private-sns-daemon.exe"

# 情境 1：找不到設定檔 → fail-closed 非 0
& $exe --config nonexistent.env --once; "S1_EXIT=$LASTEXITCODE"

# 情境 2：非法設定值 / 未知 key → fail-closed 非 0
"DRY_RUN=invalid" | Set-Content "$env:TEMP\bad1.env" -Encoding UTF8
& $exe --config "$env:TEMP\bad1.env" --once; "S2A_EXIT=$LASTEXITCODE"
"UNKNOWN_KEY=1" | Set-Content "$env:TEMP\bad2.env" -Encoding UTF8
& $exe --config "$env:TEMP\bad2.env" --once; "S2B_EXIT=$LASTEXITCODE"
Remove-Item "$env:TEMP\bad1.env", "$env:TEMP\bad2.env" -Force

# 情境 3：DRY_RUN=true 首次執行 → 產出報告、無 .tmp、無個資路徑
& $exe --once; "S3_EXIT=$LASTEXITCODE"
$inv = Get-Item "outbox\inventory-latest.json"
$mtime1 = $inv.LastWriteTimeUtc.Ticks
"TMP_FILES=$((Get-ChildItem outbox -Filter '*.tmp').Count)"

# 情境 4：連跑兩次無變化 → 不重寫、mtime 不變
Start-Sleep -Seconds 2
& $exe --once; "S4_EXIT=$LASTEXITCODE"
$mtime2 = (Get-Item "outbox\inventory-latest.json").LastWriteTimeUtc.Ticks
"SAME_MTIME=$($mtime1 -eq $mtime2)"

# 隱私檢查（請勿印出真實內容）
$content = Get-Content "outbox\inventory-latest.json" -Raw
"HAS_USER_PATH=$($content -match [regex]::Escape($env:USERNAME) + '|C:\\Users|C:/Users')"
"HAS_RAW_WXID=$($content -match 'wxid_[A-Za-z0-9]')"
```

驗收門檻：
- `S1_EXIT`、`S2A_EXIT`、`S2B_EXIT` 皆非 `0`
- `S3_EXIT=0`、`S4_EXIT=0`
- `TMP_FILES=0`、`SAME_MTIME=True`
- `HAS_USER_PATH=False`、`HAS_RAW_WXID=False`

---

## 三、常見問題排查表

| 現象 | 原因 | 處置 |
|---|---|---|
| `wechat 無法讀取 <acct-hash>: NotFound` | 預設 `Documents\WeChat Files` 不存在（多半是裝了 WeChat 4.x `xwechat_files` 或資料被移到 OneDrive／他槽）；頂層資料夾名剛好被 `mask_component` 遮罩 | 依 Step 4 自動探測並填入 `WECHAT_DATA_DIR`（v0.2 建議寫進 `src/main.rs` 自動偵測） |
| `警告: line/wechat 盤點截斷（depth > 6）` | 子目錄層級超過 6 層（常為貼圖／快取或深層目錄） | POC 階段確認主 `.edb` / `.db` 是否已列出即可 |
| PowerShell 出現 `NativeCommandError` 但測試其實通過 | PS 5.1 對 stderr 的包裝行為 | 直接看 `cargo` 文字結果與 `$LASTEXITCODE` |
| 盤點看到 `login/wxid_***/key_info.db` | WeChat 4.x 金鑰相關資料庫 | **嚴禁讀取**；v0.2 任何讀訊息模組必須明確跳過 `login/` 與 `key_info.db` |
| 找不到 `cargo` 指令 | `--no-modify-path` 未改動全域 PATH | 執行檔位於 `%USERPROFILE%\.cargo\bin\cargo.exe` |

---

## 四、直接貼給其他使用者 AI Agent 的安裝指令（一鍵複製）

```text
請閱讀 https://github.com/MorrisLu-Taipei/Muse.AI-SNS-PrivateAssistant 的 docs/ai-agent-install-guide.md，
依照 SOP 在這台 Windows PC 幫我安裝並驗證 v0.1 POC 盤點版：
1. 免管理員權限安裝 rustup (x86_64-pc-windows-gnu)。
2. 保持 DRY_RUN=true、白名單空白、零 token。
3. 自動偵測我的 LINE 與 WeChat（含 3.9、4.x xwechat_files、OneDrive）資料目錄並寫入本機 .env，不要叫我自己找。
4. 跑完 cargo check、cargo clippy -- -D warnings、cargo test、cargo build --release 與 4 大驗收情境（含隱私檢查）。
5. 回報結果時嚴禁貼出我的真實 Windows 帳號名、wxid_、或聊天室內容。
```

---

## 五、下一步（安裝完成後）

1. 在 `.env` 填入 **1 個測試聊天室**做 A/B 並行實測（Spike）：
   - **B 線**：傳 1 則測試文字（不含個資）後重跑 `--once`，觀察哪顆 `.edb` / `.db` 的 `size` 或 `modified_unix` 變化。
   - **A 線**：實測 Windows 通知中心（`UserNotificationListener`）是否收到 LINE / WeChat 原生 Toast 通知與完整內文。
2. A/B 定案後再開發 v0.2 正式讀訊息與 PII Guardrail 程式碼。
