# 實機踩雷與自動化經驗紀錄（Windows UIA × LINE / WeChat）

本文件整理 `v0.4.x`～`v0.6.0`（待雲端定版驗收）在 Windows 實機測試「讀取 → 監看設定同步 → 倒數提示 → 捲動 → 引用回覆 → 詐騙防護 → Tick 批次流程 → 回讀確認」過程中的真實根因與可複製經驗，供後續維護者與本機／雲端 AI Agent 參考。

> **隱私原則**：本文件僅記錄架構行為、Windows UIA 實測現象與通用解法，**不包含任何聊天室真實名稱、對話內容、帳號資訊或憑證**。

---

## 1. 監看清單、合併名稱與同步閉環（最重要）

1. **監看清單放在設定區**：支援新增／刪除／維護監看聊天室（1 對 1 與群組皆為聊天室）。
2. **合併名稱（`merge_name`）**：代表 **User 本人在該聊天室中的顯示名稱**，用於判定 `@我` 與「回覆我的訊息」，並寫入本機 `state/my-profile.json`；**聊天室下拉選單一律列「聊天室名稱」，不可列合併名稱。**
3. **設定 → 寫入本機 → daemon ack → 啟動抓取**：
   - 雲端／設定端寫入 `state/monitored-chats.json`。
   - daemon 每輪讀取（自動剝除 UTF-8 BOM `\u{feff}`），更新有效白名單、`state/chat-permissions.json` 與 `state/my-profile.json`，並回寫 `state/monitored-chats-ack.json`（含 `version`、`count`、`ok: true`）。
4. **訊息先放本地，heartbeat 同步雲端**：訊息不經 GitHub 中繼，一律先寫本機 `inbox/events/`（先過 PII 遮罩），再由雲端 Muse 經配對裝置 `files.read` 定時讀取。
5. **安裝時必問聊天室設定**：本機 AI 安裝引導開啟正式監看前，必須先詢問使用者每個監看聊天室的 `platform`、`chat_name`、`merge_name` 與 `permission`（`hidden` / `read` / `confirm` / `auto`）。

---

## 2. 最佳實踐：獨立聊天室視窗與 `8899` 對齊原則

| 比較項目 | LINE 主視窗 | 獨立聊天室視窗 |
|---|---|---|
| UIA 元素總數 | 約 `2,182+`（含側欄、頁籤、清單與對話） | 約 `87`（**約輕量 25 倍**） |
| 多群同時監控 | 同時只能看到當前開啟的那一個聊天室 | `EnumWindows` 逐一掃描所有可見視窗，**多群可同時即時讀取** |
| 代發定位穩定度 | 需額外比對側欄或點選切換，易受截斷／長名稱影響 | 直接包含唯一 `LcButton` 標題、`LcListView` 與 `AutoSuggestTextArea` |
| 對日常使用的干擾 | 與私訊聊天搶同一個主視窗 | 主視窗可自由用於私訊聊天，不影響獨立視窗監控與代發 |

- `locate_target_input`（`src/sender.rs`）已**優先掃描已開啟的獨立視窗，找不到才喚醒縮至系統匣的主視窗**。
- **`8899` 與雲端 SNS 專區功能一致、既有功能不可拿掉**：`http://127.0.0.1:8899/` 僅綁本機 loopback，自工作列選單移除，由管理者手動直連開啟；一般使用者統一由雲端 Muse SNS 專區進入。

---

## 3. Tick 批次送出流程與保留／CSV 規劃

1. **人類習慣全部一起回完再一次送出 → Tick 批次流程**：
   - `confirm` 權限：每則建議回覆先 **Tick 勾選**，確認編輯完後按一次批次送出才依序排入（`outbox/send-queue/*.json` 帶 `approved_by: "user_click"`、`sha256`、`expires_at` 建議 `+10～15 分鐘`）；單則立即送出保留為非預設。
   - `auto` 權限：**只對本輪真正新增的訊息**自動執行，絕不回溯處理歷史舊訊息。
   - **「打勾（已回復）」按鈕已移除**，統一由 Tick 流程處理；**「略過」放回「全部訊息」**；跨好幾天的舊訊息原則上不回。
2. **保留策略與 CSV 匯出規劃（目前 CSV 暫不實作）**：
   - 全部訊息：**14 天滾動**（日期篩選預設「今天」，拉桿為 `1～14 天`）。
   - 建議與已回復紀錄：**保留 90 天**。
   - 最後 **CSV 匯出保存**規劃由本機 daemon 負責（**現階段僅寫入規劃，尚未實作**）。

---

## 4. LINE Qt6 `LcListView` 離屏訊息與引用回覆（`quote_text`）

### 實測問題
- 目標訊息若已捲出可視範圍，UIA bounding rect 會出現負 Y 座標（例如 `cy=-966`、`cy=-1258`）。
- LINE 的 Qt6 訊息項目（`ControlType.Text` / `50020`）僅支援 `InvokePattern`，**不支援 `ScrollItemPattern`**；外層 `LcListView`（`50008`）亦不支援 `ScrollPattern`。
- 直接呼叫 `ScrollIntoView()` 為 silent no-op，右鍵點在視窗外，右鍵選單永遠不會出現。

### 有效解法（`src/sender.rs`）
1. 定位外層 `LcListView` 可視範圍 `view_r`，避開標題列、公告列與輸入框。
2. 若目標訊息不在可視區，將游標移至 `LcListView` 中央，以 **`MOUSEEVENTF_WHEEL` 分段滾輪捲動**（依距離調整格數、檢查前景視窗鎖與卡住偵測）。
3. 確認目標訊息與可視區有足夠重疊後，點擊交集可視中點開啟右鍵選單。
4. 同時搜尋頂層可見 popup 視窗（最多 60 個）與 `target_hwnd` 子節點（Qt6 `LcContextMenu`），點擊多語系「回覆 / Reply」。
5. **實機驗證結果**：`retest-quote-20261221-052603` 於 **第 1 次嘗試即 `status: "sent"` 並回讀確認**。

---

## 5. 為何不用 Windows 虛擬桌面 / Win32 Desktop Object？

| 方案 | 實測結果 | 結論 |
|---|---|---|
| `IVirtualDesktopManager::MoveWindowToDesktop` | 跨行程搬移他人視窗回傳 **`0x80070005`（`E_ACCESSDENIED`）**；`GetWindowDesktopId` 回傳 `0x8002802B`；無公開官方 API 可建立或切換虛擬桌面 | **不可行** |
| Win32 `CreateDesktop` / `SwitchDesktop` | 既有 `LINE.exe` / `Weixin.exe` 綁定 `WinSta0\Default`；`SwitchDesktop` 會切走整個實體螢幕畫面 | **不可行** |
| **螢幕正中央 3 秒倒數彈窗 + 焦點歸還** | `660×200` 深色 TigerAI 金邊圓角視窗（ClearType 微軟正黑體、平滑進度條、顯示目標聊天室與 WeChat/LINE 視窗提醒），`WS_EX_TOPMOST \| WS_EX_TOOLWINDOW \| WS_EX_NOACTIVATE`，**在場就放手 3 秒、不在也全自動執行**，結束後 `RestoreFg` 歸還焦點 | **定案採用** |

---

## 6. 重試規則、`unknown` 禁重送與誤判防詐公告排除

1. **最多重試 3 次，`unknown` 嚴禁重試**：僅對確定未送出的可重試 `error_code`（含 `quote_not_found`、`reply_menu_not_found`、`focus_lost`、`chat_not_open` 等）自動重試最多 3 次；`status: "unknown"`（`unknown_delivery`）**絕不重試**；連敗 3 次寫入 `bridge/reports/` 與 `bridge/notify.json` 通知人工處理。
2. **誤判防詐公告排除（`src/main.rs`）**：
   - 初次實測引用成功同輪，因滾輪捲出舊公告，舊版僅檢查 `!new_lines.is_empty()` 卻重掃全部可見 `raw_events`，導致誤回管理員防詐公告。
   - 已修正為以 `new_dedup_keys: HashSet<String>` **只對本輪真正新增訊息**執行 `scam-guard` 與自動建議任務派發。
   - 額外排除我方自動回覆回音標籤（`[Auto Reply From Muse AI]`）與防詐公告常見字樣（「這可能是詐騙訊息」、「不要被騙」、「都是假的」、「請勿加入」）。

---

## 7. 其他實戰踩雷清單

| 問題 | 根因 | 解法 |
|---|---|---|
| PowerShell 5.1 寫出 JSON 解析失敗 | `Set-Content -Encoding UTF8` 自動加 UTF-8 BOM（`\u{feff}`） | 讀取 JSON 時一律 `.strip_prefix('\u{feff}')` |
| 長側欄聊天室找不到標題或輸入框 | 舊版 UIA 掃描上限 `2,000` 被截斷 | 上限提高至 `10,000`（`v0.4.1`），並推薦獨立聊天室視窗 |
| WeChat 批次自動切換 | 目前側欄自動點擊僅實作於 `platform == "line"` | WeChat 代發前須開啟該聊天室或拉成獨立視窗（彈窗已提醒） |
| 主視窗縮進系統匣 | 隱藏視窗不在一般可見列舉中 | 優先找獨立視窗，找不到才以 `SW_SHOW` + `SW_RESTORE` 喚醒 |
| 編譯 release `os error 5` | 執行中 `--tray` daemon 鎖住執行檔 | 重編前先停止執行中的 `private-sns-daemon.exe` |
| PowerShell 誤報 `NativeCommandError` | `cargo` 進度寫 stderr 被 `2>&1` 包裝 | 一律以 `$LASTEXITCODE` 判斷成敗 |

---

## 8. 協作與版控邊界

- 本機 AI 執行完寫 `bridge/reports/` + 更新 `bridge/notify.json`（附 commit 與測試證據）。
- **版本號與定版由雲端 Muse 控管**（本批目標 `v0.6.0`），本機 AI 不擅自改版號、不擅自將 repo 轉為 public。
- 任何入庫文件與 `bridge/` 報告**禁止包含**真實群名、聊天原文、個資、`wxid_` 或憑證。

---

## 9. 合併訊息回復後沒有紀錄（2026-12-21 發現並修復）

### 症狀

- 同一位發文者的連續多則訊息被合併成一張建議卡，User 在建議回覆分頁 Tick 一起送出，daemon 代發成功並回讀確認。
- 但在「已回復／歷史」中，只有主訊息記錄了回復內容與時間；其餘合併訊息只顯示「已回復（未記錄回復內容）」，看起來像回了卻沒留下紀錄。

### 根因

- 合併顯示只是 UI 層的呈現方式，底層每一則訊息仍是獨立紀錄。
- Tick 批次送出時，回復內容與時間只寫入主訊息一筆，其餘合併訊息僅被標記為已處理（done），回復內容欄位維持空白。

### 修法

1. Tick 批次送出時，**每一則合併訊息都記錄同一回復內容與相同時間**，不再只有主訊息有紀錄。
2. 代發失敗或取消時，**合併訊息一起退回待回覆**，不會出現部分已回復、部分待回覆的不一致狀態。
3. 既有缺紀錄的合併訊息，自動補齊同一回復內容與時間。

### 驗證方式

- 以正式資料副本在沙箱重現：三則訊息合併成一卡，Tick 送出後每一則都顯示同一回復內容與時間；模擬代發失敗時合併訊息一起退回待回覆，重新送出成功後紀錄一致。

### 未修範圍（誠實標註）

- 歷史中仍有一批舊補匯入的 User 本人訊息標記為已處理、無回復內容。那是非 Tick 代發的補匯入紀錄，不在此修復範圍，**不要誤認為已修**；如需處理應另行規劃補齊規則。

### 經驗

- **合併顯示 ≠ 合併紀錄**：凡是 UI 把多筆紀錄合併呈現，寫入狀態（已回復、回復內容、時間、失敗退回）時必須逐筆同步，否則歷史紀錄必然出現「有狀態、沒內容」的破洞。
- 驗收回覆流程時，除了確認訊息真的送出，也要回頭檢查歷史中每一則被合併訊息的紀錄是否完整。
