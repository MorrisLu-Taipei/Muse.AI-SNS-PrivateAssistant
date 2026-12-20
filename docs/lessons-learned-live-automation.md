# 實機踩雷與自動化經驗紀錄（Windows UIA × LINE / WeChat）

本文件整理 `v0.4.x`～`v0.5.0` 在 Windows 實機測試「讀取 → 倒數提示 → 捲動 → 引用回覆 → 詐騙防護 → 回讀確認」過程中的真實根因與可複製經驗，供後續維護者與本機／雲端 AI Agent 參考。

> **隱私原則**：本文件僅記錄架構行為、Windows UIA 實測現象與通用解法，**不包含任何聊天室真實名稱、對話內容、帳號資訊或憑證**。

---

## 1. 最佳實踐：監控中的聊天室一律拉成「獨立視窗」

在桌面實測中，將少量需要監控的社團／群組聊天室從 LINE 主程式拉出為獨立視窗，效益遠高於共用主視窗：

| 比較項目 | LINE 主視窗 | 獨立聊天室視窗 |
|---|---|---|
| UIA 元素總數 | 約 `2,182+`（含側欄、頁籤、清單與對話） | 約 `87`（**約輕量 25 倍**） |
| 多群同時監控 | 同時只能看到當前開啟的那一個聊天室 | `EnumWindows` 逐一掃描所有可見視窗，**多群可同時即時讀取** |
| 代發定位穩定度 | 需額外比對側欄或點選切換，易受截斷／長名稱影響 | 直接包含唯一 `LcButton` 標題、`LcListView` 與 `AutoSuggestTextArea` |
| 對日常使用的干擾 | 與私訊聊天搶同一個主視窗 | 主視窗可自由用於私訊聊天，不影響獨立視窗監控與代發 |

- `src/uia.rs` 的 `collect_all_with_rules` 本身已會遍歷所有可見的目標程式視窗（`for target in ctx.targets`），原生支援多獨立視窗平行收集。
- **建議操作**：監控數量不多時，直接將白名單群組各拉成獨立視窗放旁邊即可；`locate_target_input`（`src/sender.rs`）已優先掃描已可見的獨立視窗，**找不到才喚醒縮至系統匣的主視窗**，日常可放心將主視窗收起來。

---

## 2. LINE Qt6 `LcListView` 離屏訊息與引用回覆（`quote_text`）

### 實測問題
- 目標訊息雖然在 UIA 樹中找得到，但若已捲出可視範圍，其 bounding rect 會出現負 Y 座標（例如 `cy=-966`、`cy=-1258`）。
- LINE 的 Qt6 訊息項目（`ControlType.Text` / `50020`）僅支援 `InvokePattern`，**不支援 `ScrollItemPattern`**；外層 `LcListView`（`50008`）亦不支援 `ScrollPattern`。
- 因此直接呼叫 `ScrollIntoView()` 會是無效操作（silent no-op），右鍵點下去會打在視窗外，右鍵選單永遠不會出現。

### 有效解法（`src/sender.rs`）
1. 先定位外層 `LcListView` 的可視矩形範圍 `view_r`（避免把右鍵打在標題列、公告列或輸入框上）。
2. 若目標訊息不在可視區內，將游標移至 `LcListView` 中央，**以 `MOUSEEVENTF_WHEEL` 分段滾輪捲動**（依距離自動調整格數，每步檢查前景視窗鎖與座標是否卡住）。
3. 確認目標訊息與可視區有足夠重疊後，點擊兩者交集的可視中點開啟右鍵選單。
4. 同步搜尋頂層可見 popup 視窗（最多 60 個）與 `target_hwnd` 子節點（Qt6 `LcContextMenu`），找到多語系「回覆 / Reply」標籤後點擊。
5. 將 `quote_text 目標訊息仍在視窗外` 正確歸類為 `quote_not_found`（可重試），而非 `invalid_command`。

---

## 3. 為什麼不用 Windows 虛擬桌面 / Win32 Desktop Object？

實機測試環境（Windows 11）：

| 方案 | 實測結果 | 結論 |
|---|---|---|
| `IVirtualDesktopManager::MoveWindowToDesktop` | 跨行程搬移他人視窗回傳 **`0x80070005`（`E_ACCESSDENIED`）**；`GetWindowDesktopId` 回傳 `0x8002802B`；無公開官方 API 可建立或切換虛擬桌面 | **不可行**（系統安全邊界阻擋） |
| Win32 `CreateDesktop` / `SwitchDesktop` | 既有 `LINE.exe` / `Weixin.exe` 行程已綁定 `WinSta0\Default`；`SwitchDesktop` 會直接切走整個實體螢幕畫面 | **不可行**（無法背景無感操作） |
| **螢幕正中央 3 秒倒數提示視窗** | `560×140`、`WS_EX_TOPMOST \| WS_EX_TOOLWINDOW \| WS_EX_NOACTIVATE`，`3→2→1` 倒數，**無論使用者在場或不在場皆自動往下執行**，完成後以 `RestoreFg` 還原原前景視窗 | **定案採用**（簡單、可靠、全自動） |

- 若未來需要物理層級 100% 零干擾，唯一方案是將通訊軟體與 daemon 獨立跑在 VM 或第二台機器上。

---

## 4. 詐騙自動防護（Scam Guard）與建議任務的誤判防呆

### 實測踩雷
- 在 `v0.5.0` 初次成功引用回覆的同一輪中，滾輪捲動把較舊的管理員防詐公告捲入畫面，結果 `scam-guard` 誤將公告中的提醒詞當作新詐騙訊息自動回覆了一則警告。
- **根因**：`src/main.rs` 原本僅檢查整批「`!new_lines.is_empty()`」，卻遍歷了全部可見的 `raw_events`，導致只要有任何 1 則新訊息進來，就會回頭把畫面上所有舊訊息再掃一遍（自動建議任務 `bridge/tasks/suggest-*.json` 也有同樣問題）。

### 正確防護（`src/main.rs`）
1. 在收集階段額外維護 `new_dedup_keys: HashSet<String>`，讓 **`scam-guard` 與自動建議任務都只處理本輪真正新增的訊息**，絕不回溯觸發歷史訊息。
2. `scam-guard` 額外排除我方自動回覆回音標籤（`[Auto Reply From Muse AI]`）與常見管理員防詐公告字樣（如「這可能是詐騙訊息」、「不要被騙」、「都是假的」、「請勿加入」），防止誤殺與自回迴圈。
3. 維持五道安全鎖（總開關、`SEND_ENABLED`、`SEND_ALLOW_SCAM_WARNING_RULE`、該聊天室權限為 `auto`、每聊天室 10 分鐘冷卻 + 去重）。

---

## 5. 其他實戰踩雷清單

| 問題 | 根因 | 解法 |
|---|---|---|
| PowerShell 5.1 寫出的 JSON 解析失敗（`expected '{' at byte 1`） | `Set-Content -Encoding UTF8` 會自動加上 UTF-8 BOM（`\u{feff}`） | 讀取設定檔時一律 `.trim_start_matches('\u{feff}')`（如 `PermissionStore::load`、`sync_monitored_chats`） |
| 長側欄聊天室找不到標題或輸入框 | 舊版 UIA 掃描上限 `2,000`，大型 LINE 主視窗的標題在 `idx≈2110`、輸入框在 `idx≈2169` | 將 UIA 掃描上限提高至 `10,000`（`v0.4.1`），並推薦改用獨立聊天室視窗 |
| 主視窗縮進系統匣時找不到目標 | 隱藏視窗不在一般可見列舉結果中 | 偵測隱藏主視窗後以 `ShowWindow(SW_SHOW)` + `SW_RESTORE` 喚醒 |
| 重複送出風險 vs 暫時性失敗 | 若送出結果不確定仍重試，會在群組洗版 | 僅對**確定未送出**的可重試 `error_code` 最多重試 **3 次**；`status: "unknown"`（`unknown_delivery`）**嚴禁重試**；連敗 3 次寫入 `bridge/reports/` 與 `bridge/notify.json` 通知人工處理 |
| 編譯 release 時 `os error 5` | 執行中的 `--tray` daemon 鎖住執行檔 | 重編前先停止執行中的 `private-sns-daemon.exe` |
| PowerShell 判斷 `cargo` 成敗誤判 | `cargo` 將進度寫在 stderr，PS 5.1 的 `2>&1` 會包成 `NativeCommandError` | 一律以 `$LASTEXITCODE` 判斷成功與否 |
| 本機 Dashboard 誤開或暴露 | 本機管理介面不應掛在一般使用者工作列選單 | Port 固定為 `8899`（僅綁 `127.0.0.1`），自工作列選單移除，由管理者直接輸入網址開啟；一般使用者統一從 Muse AI 的 SNS 專區進入 |

---

## 6. 交付與回報邊界

- 任何寫入 repo 或 `bridge/` 的文件與報告，一律禁止包含：明文密碼／金鑰／Token、`.env` 內容、真實群組名稱、聊天訊息原文、真實 `C:\Users\<帳號>` 或 `wxid_`。
- `git status` 與提交前必須確認 `inbox/`、`outbox/`、`state/`、`bridge/`、`.env` 皆未被追蹤。
