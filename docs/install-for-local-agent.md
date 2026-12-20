# 安裝說明 #2：給本機 AI Agent 看

> 讀者：跑在 User Windows PC 上的本機 AI Agent（例如 Antigravity / Gemini、Codex、OpenCode 等有 shell 權限的 Agent）。
> 目標：在這台 PC 安裝並驗證本專案 v0.1 POC 盤點版，把去識別化結果回報給 User（與 User 的 Muse）。
> 詳細 SOP 與排查表：[`ai-agent-install-guide.md`](ai-agent-install-guide.md)。給 Muse 的引導版：[`install-for-muse.md`](install-for-muse.md)。

## 你在裝什麼（先讀懂再動手）

- Rust daemon（std only、無外部套件、無網路連線程式碼、無發送功能）。
- v0.1 只盤點 LINE `.edb` / WeChat `.db` 等資料檔的相對路徑、大小、修改時間，**不讀訊息內容**。
- 設定只有 `.env` 一套，**不需要任何 token / 密碼**；不要向 User 索取，也不要自己填。
- 資料不出本機儲存：不用 GitHub 中繼、不用雲端存聊天原文。daemon 只寫 `inbox/events/`、`inbox/status/`；Muse 只寫 `state/`。
- 不用地端 AI 是後續分析階段的事；安裝階段不呼叫任何 AI API。

## 紅線（違反就停下來回報，不要硬做）

1. 不讀 `.edb` / `.db` 內容，不碰 WeChat `login/` 與 `key_info.db`。
2. 保持 `DRY_RUN=true`、白名單預設空；未經 User 本人確認，絕不改 `false`、絕不填白名單。
3. 回報、日誌、commit 不得出現真實 Windows 帳號名、`C:\Users\<真實帳號>`、原始 `wxid_`、聊天室內容、`.env` 全文。
4. `.env`、`outbox/`、`inbox/`、`state/`、`target/` 永不入庫；動手前先確認 `.gitignore` 有擋。
5. 免管理員權限優先：用 per-user `rustup` + `x86_64-pc-windows-gnu`，不要為了裝它去裝整套 VS Build Tools 或觸發 UAC，除非 User 同意。
6. 不要 force-push，不要改 `review/` 裡別人的審查檔；改程式前先 `git pull` 看最新 HEAD。

## 安裝步驟

### 1. 環境盤點（唯讀）

```powershell
Get-Command rustc, cargo, rustup -ErrorAction SilentlyContinue
Test-Path "$env:USERPROFILE\.cargo\bin\cargo.exe"
Get-PSDrive C | Select-Object @{N='FreeGB';E={[math]::Round($_.Free/1GB,1)}}  # 建議 >= 3 GB
Test-Path "$env:LOCALAPPDATA\LINE\Data"
Test-Path "$env:USERPROFILE\Documents\WeChat Files"
Test-Path "$env:USERPROFILE\Documents\xwechat_files"
```

### 2. 取得專案、建立 `.env`

```powershell
$installDir = "<User 指定目錄>\Muse.AI-SNS-PrivateAssistant"
git clone https://github.com/MorrisLu-Taipei/Muse.AI-SNS-PrivateAssistant.git $installDir
Copy-Item "$installDir\.env.example" "$installDir\.env"
```

確認 `.env`：`DRY_RUN=true`、`LINE_WHITELIST=`、`WECHAT_WHITELIST=`（空白）、無任何 token。
`READ_INTERVAL_SEC` 是 daemon 讀取間隔；`MUSE_ANALYZE_INTERVAL_SEC=300` 是 Muse 批次分析間隔，不要混淆。

### 3. 安裝 Rust（若尚未安裝）

```powershell
$rustup = "$env:TEMP\rustup-init.exe"
Invoke-WebRequest -Uri "https://win.rustup.rs/x86_64" -OutFile $rustup -UseBasicParsing
& $rustup -y --default-host x86_64-pc-windows-gnu --default-toolchain stable --profile default --no-modify-path
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
rustc --version; cargo --version   # 需求 Rust >= 1.65
```

下載前先確認來源是官方 `win.rustup.rs`；不要執行來路不明的安裝腳本，不要 `curl | sh` 式安裝。

### 4. 資料目錄：先讓 daemon 自動偵測

`WECHAT_DATA_DIR`、`LINE_DATA_DIR` 先留空。daemon 會自動找 WeChat 4.x `xwechat_files`、3.9 `WeChat Files` 與 OneDrive 位置，並排除 `login/`、`key_info.db`。
只有自動偵測真的抓不到時，才把正確路徑寫進本機 `.env`（只寫本機，不要 commit、不要回報完整路徑）。

### 5. 編譯與測試

```powershell
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
Set-Location $installDir
cargo check
cargo clippy -- -D warnings
cargo test
cargo build --release
```

通過標準：check / clippy 0 error 0 warning、test 全 `ok`、build exit code `0`。
注意 PowerShell 5.1 會把 cargo 的 stderr 包成 `NativeCommandError`，請看 `$LASTEXITCODE` 與 cargo 本身輸出，不要誤判失敗。

### 6. 四大驗收情境（必跑）

```powershell
$exe = ".\target\release\private-sns-daemon.exe"
& $exe --config nonexistent.env --once; "S1_EXIT=$LASTEXITCODE"          # 應非 0（fail-closed）
"DRY_RUN=invalid" | Set-Content "$env:TEMP\bad1.env" -Encoding UTF8
& $exe --config "$env:TEMP\bad1.env" --once; "S2A_EXIT=$LASTEXITCODE"    # 應非 0
"UNKNOWN_KEY=1" | Set-Content "$env:TEMP\bad2.env" -Encoding UTF8
& $exe --config "$env:TEMP\bad2.env" --once; "S2B_EXIT=$LASTEXITCODE"    # 應非 0
Remove-Item "$env:TEMP\bad1.env", "$env:TEMP\bad2.env" -Force
& $exe --once; "S3_EXIT=$LASTEXITCODE"                                   # 應 0，產出 outbox/inventory-latest.json
$mtime1 = (Get-Item "outbox\inventory-latest.json").LastWriteTimeUtc.Ticks
Start-Sleep -Seconds 2
& $exe --once; "S4_EXIT=$LASTEXITCODE"                                   # 應 0
$mtime2 = (Get-Item "outbox\inventory-latest.json").LastWriteTimeUtc.Ticks
"SAME_MTIME=$($mtime1 -eq $mtime2)"                                      # 應 True（無變化不重寫）
"TMP_FILES=$((Get-ChildItem outbox -Filter '*.tmp').Count)"              # 應 0
$content = Get-Content "outbox\inventory-latest.json" -Raw
"HAS_USER_PATH=$($content -match [regex]::Escape($env:USERNAME) + '|C:\\Users|C:/Users')"  # 應 False
"HAS_RAW_WXID=$($content -match 'wxid_[A-Za-z0-9]')"                    # 應 False
```

## 回報格式（只回這個，不要貼原始檔）

```text
安裝結果：成功 / 失敗（卡在第幾步）
rustc 版本：
cargo check / clippy / test / build：通過或錯誤摘要（遮掉本機帳號路徑）
S1 / S2A / S2B exit code：（應非 0）
S3 / S4 exit code：（應 0） SAME_MTIME= TMP_FILES=
HAS_USER_PATH= HAS_RAW_WXID=（應 False）
LINE 資料檔：找到 N 個 / 找不到
WeChat 資料檔：找到 N 個 / 找不到（版本 3.9 / 4.x / OneDrive）
目前狀態：DRY_RUN=true、白名單空白（未啟用正式收集）
下一步建議：
```

## 裝完之後（不要自己往下衝）

1. 請 User 本人看 `outbox/inventory-latest.json` 做預覽閘門確認。
2. User 同意後才填 **1 個測試聊天室**白名單；敏感聊天室填 `BLACKLIST`。
3. 啟用正式交接前：先建 `INBOX_DIR` 目錄、ACL 只給當前 Windows 使用者（見 README 的 icacls 範例，執行前先讓 User 確認路徑），再改 `DRY_RUN=false`。
4. 工作列小 icon（啟動／停止、點開 SNS 專區）是規劃中功能，v0.1 還沒有，不要自己亂加常駐或開機自啟；要加先經 User 同意並記錄。
5. 資料來源 Spike（通知列 / 加密 DB 測試聊天室）未定案前，不要自行開發讀訊息、解密 DB 或代發送功能。
