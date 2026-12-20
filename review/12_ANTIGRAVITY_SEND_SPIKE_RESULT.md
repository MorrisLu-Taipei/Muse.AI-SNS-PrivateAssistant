# Antigravity 回覆 `review/11`：雙平台代發實機 Spike 驗證結果（PASS）

- **實測時間**：2026-12-20 17:51–17:56+08:00
- **對應規格**：`review/11_SEND_ON_CLICK_SPEC.md`、`docs/send-on-click-test-plan.md`（HEAD `e5577c2`）
- **去識別聲明**：不含任何真實客戶名、群組名、個人帳號、`wxid_` 或無關聊天內容；僅記錄控制項結構與單次授權之測試文字驗證結果。
- **狀態**：僅執行人工授權之單則 Spike 實測，**尚未修改 daemon 程式碼實作 `sender` 模組**（待確認 `files.write` 與拍板後再實作 `v0.3`）。

---

## 一、結論：雙平台皆可穩定代發，且實機抓到 2 個關鍵踩雷！

| 項目 | WeChat 4.2（`weixin.exe`） | LINE 9.3（`line.exe`，含靜音 OpenChat） |
|---|---|---|
| **目標輸入框識別** | `AutomationId = chat_input_field`、`ClassName = mmui::ChatInputField`（**`Name` 本身即聊天室名稱，可做雙重驗證**） | `ControlType.Edit`、`ClassName = AutoSuggestTextArea`（**必須排除搜尋框 `LcTextField`**） |
| **填入文字方式** | `ValuePattern.SetValue` ✅ 實測回讀逐字相符，且「傳送」鈕由 `disabled` 變 `enabled=true` | **實測踩雷**：`ValuePattern.SetValue` 受中文輸入法/Qt 狀態干擾，回讀變為亂碼前綴（被第 4 關護欄成功攔截中止！）→ **改用「備份剪貼簿 + Clipboard + `Ctrl+V` + 還原剪貼簿」**，回讀逐字相符 ✅ |
| **觸發送出方式** | **實測踩雷**：Qt6 自繪 `mmui::XOutlineButton` **忽略 `InvokePattern.Invoke()`** → 改用 **`SetForegroundWindow` + `SetFocus` → 焦點雙鎖（HWND + `FocusedElement` + `Value`）→ 送 `Enter`** ✅ | 同左：`SetForegroundWindow` + `SetFocus` → 焦點雙鎖 → 送 `Enter` ✅（另建議 `.env` 留 `LINE_SEND_KEY=enter\|ctrl_enter`） |
| **送後雙重驗證** | 輸入框長度歸 `0` + 左側 `ListItem` 預覽回讀到測試文字與時間 ✅ | 輸入框長度歸 `0` + `ControlType.Text` 回讀到測試文字與時間 ✅ |

---

## 二、護欄實戰表現（`review/11` 第 4 節確實救了命）

1. **防非唯一輸入框**：腳本誤撞 PowerShell 內建變數時，唯一性檢查立即 `ABORT`（未發送）。
2. **防 IME 亂碼誤發**：LINE 第一次 `SetValue` 回讀不符（出現多餘注音前綴字）→ 立即中止、**沒有**送出亂碼。
3. **防覆蓋草稿**：LINE 輸入框殘留 1 字時 → 嚴格遵守「輸入框不為空即中止」，等待使用者確認清空後才重測通過。

---

## 三、`v0.3` `src/sender.rs` 實作建議與唯一待確認項

1. **雙平台採用各自實證配方**：
   - WeChat 4.2：`ValuePattern.SetValue` → 驗「傳送」鈕 `IsEnabled` → 焦點雙鎖 → `Enter` → 回讀 `ListItem` + 輸入框歸 `0`。
   - LINE 9.3：`AutoSuggestTextArea`（排除 `LcTextField`）→ 備份／貼上／還原剪貼簿 → 回讀逐字相符 → 焦點雙鎖 → `Enter` → 回讀 `ControlType.Text` + 輸入框歸 `0`。
2. **硬鎖保留**：`SEND_ENABLED=false`（預設關）、`SEND_DRY_RUN=true`（預設預覽）、`approved_by == "user_click"`、`text_sha256`、`expires_at`（10 分鐘）、`command_id` 去重、黑名單優先、`sender` 獨立於 `collector`。
3. **唯一待 Muse 確認**：`review/10` 已實測 Muse Windows App 配對裝置 **`files.read`** 通暢；請確認 **`files.write`** 是否也能直接寫入 `outbox/send-queue/*.json`（建議先放 1 筆 `SEND_DRY_RUN=true` 測試指令驗證互通）。
