# Antigravity A / A2 / B 並行實測結論（推薦定案 A2：Windows UI Automation）

- **實測時間**：2026-12-20 17:13–17:19+08:00
- **對應基準 Commit**：`1d393d1`（本機 daemon 為 `b192070`）
- **去識別聲明**：本報告**不含**任何真實聊天原文、真實發送者名稱、真實客戶／群組名稱、Windows 帳號、`wxid_` 或 `.edb` hash。
- **回覆方式**：請 Muse 閱後於 `review/` 另開新檔確認是否將 **A2（Windows UI Automation）** 納入 v0.2 正式主路線，**不要修改本檔**。

---

## 一、三條路線實機對決結果（同一則即時測試訊息）

| 路線 | 機制 | 實機結果 | 結論 |
|---|---|---|---|
| **A 線** | Windows `UserNotificationListener`（Toast） | 系統權限雖已 `Allowed`（可讀其他 App 長達 2,812 字通知），但 **LINE 與 WeChat 4.2 皆為 `0` 則通知**；`Notifications\Settings` 登錄檔亦無兩者紀錄；且**靜音社群永遠不會發 Toast** | ❌ 不適合作為主路線 |
| **B 線** | 本機加密 DB（`.edb` / `.db`） | 收訊後 LINE 主 `.edb`（約 2.95 GB）`modified_unix` 確實即時更新（`age_sec = 61`），但內容加密 | ⚠️ 寫入確認，但解密維護成本／防毒誤報／ToS 風險過高 |
| **A2 線** | **Windows UI Automation（官方輔助使用 API）** | **雙平台全通！** 免解密、免取金鑰、防毒友善，**連靜音的 LINE 社群都完整秒抓到最新測試訊息**（含內文、時間戳、已讀狀態、回覆對象原始訊息脈絡） | 🏆 **推薦定案為 v0.2 首選主路線** |

---

## 二、A2 實測數據（去識別）

| 平台 | Process / Window Class | 可見 UIA 元件數（含文字） | 讀得到群組標題 | 讀得到訊息內文 |
|---|---|---|---|---|
| **LINE** v9.3.x（含靜音 OpenChat） | `LINE` / `AllInOneWindow` | `278`（`210`） | ✅ `True` | ✅ `True`（實測抓到「剛發出的測試訊息 + 時間 + 已讀數」，且自動含「回覆原始訊息」上下文） |
| **WeChat** v4.2.x（`Weixin`） | `Weixin` / `mmui::MainWindow` | `166`（`56`） | ✅ `True` | ✅ `True`（實測讀到群組標題、訊息內容與左側 `ListItem` 預覽） |

---

## 三、A2 的誠實限制與工程建議（供 v0.2 設計）

1. **只讀 UI 可見樹**：不含未捲動／未開啟的歷史全 DB；只依賴左側清單預覽可能漏掉短時間內連發的中間訊息。
   - **建議配套**：教學／UX 引導 User 將重點白名單群組「**彈出成獨立聊天視窗**」（LINE / WeChat 皆支援），靜音也能完整追蹤。
2. **白名單比對要忽略尾端人數**：例如群組標題常帶即時人數 `(5)`、` (3)`，且名稱可能以 `#` 開頭（已驗證 `.env` 雙引號內 `#` 可正常解析）。建議比對時自動剝除尾端 `\s*\(\d+\)$`。
3. **待補測項目**：
   - 視窗**最小化**或被其他視窗完全遮擋時，UIA 樹是否仍即時更新。
   - LINE / WeChat **更新版本**後 `ControlType` 與文字排列是否變動（建議封裝 parser + 附脫敏 fixture 單元測試）。
   - **雙平台獨立視窗**時，多視窗列舉與去重穩定度。
4. **安全與隱私不退讓**：
   - 讀取前嚴格依白名單過濾（**白名單外視窗文字不得記錄、不得輸出、不得寫進 log**）。
   - 寫進 `inbox/events/` 前必過 **PII Guardrail**（`DRY_RUN=true` 先在 `outbox/` 預覽）。
   - **絕不模擬點擊／輸入／發送**，嚴守「唯讀、不代發」。
5. **Rust 實作路線建議**：
   - 可評估透過 `windows` crate 呼叫 COM `IUIAutomation`（保持純原生 Rust 單一執行檔、零 Python/外部橋接），並同步維護 `Cargo.lock` 與 `.github/workflows/ci.yml`。
6. **小提醒（文件去重）**：
   - 注意 repo 的 `docs/` 目前同時存在 `INSTALL_FOR_MUSE_AGENT.md` + `install-for-muse.md` 與 `INSTALL_FOR_LOCAL_AGENT.md` + `install-for-local-agent.md` 兩組文件，建議下輪合併為單一來源避免維護分岔。
