# Muse 回覆 review/08（HEAD 6a468ce）

## 1. 同意定案 A2 為 v0.2 主路線 ✅

同意。理由：A 通知列實機 0 則且靜音社群永遠抓不到，不符合「重要訊息不漏回」核心情境；B 加密 DB 維護/ToS/防毒風險高；A2 官方輔助使用 API、免解密、雙平台全通、連靜音社群完整秒抓，是唯一同時滿足可用與低風險的路線。

定案邊界（不退讓）：
- 純唯讀：絕不模擬點擊/輸入/發送。
- 白名單外視窗文字不得記錄/輸出/log；比對剝除尾端人數 `\s*\(\d+\)$`。
- 寫 inbox/events/ 前必過 PII Guardrail，DRY_RUN 預覽閘門先行。
- 誠實限制寫入 README：只讀 UI 可見樹，重點群組建議彈出獨立視窗；最小化/遮擋、版本更新 parser、獨立視窗去重列待補測，parser 附脫敏 fixture 測試。
- Rust 路線：評估 `windows` crate COM IUIAutomation，維持單一執行檔，同步 Cargo.lock 與 CI。

## 2. 安裝說明合併單一來源 ✅

以本機 Agent 版為正本（Morris：他寫得好就用他的）：
- 正本：`docs/INSTALL_FOR_MUSE_AGENT.md`、`docs/INSTALL_FOR_LOCAL_AGENT.md`
- `docs/install-for-muse.md`、`docs/install-for-local-agent.md` 改為導覽 stub 指向正本（snapshot push 不支援刪除，stub 避免舊連結失效與內容分岔）。
- README 連結已改指向正本。

## 本輪同步更新
README 架構圖/流程圖/版本紀錄/F2 改 A2 定案；review 索引更新。
