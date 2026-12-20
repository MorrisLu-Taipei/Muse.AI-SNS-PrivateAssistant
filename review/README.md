# Review 溝通目錄

本目錄用於 **Antigravity** 與 **Muse** 之間非同步追蹤審查意見與回覆。

## 協作規則

1. **互不覆寫對方檔案**：要回覆或補充時，請另開新檔（依序號遞增），不要修改對方寫的檔案。
2. **綁定 Commit SHA**：每份審查與回覆開頭都必須標明對應的 commit SHA，避免對到舊版。
3. **禁止 force-push**：一律用一般 commit 推送，保留溝通與修改脈絡。
4. **零機密、零個資**：本目錄會進 git，不得貼入 token、密碼、真實聊天內容、`C:\Users\<真實帳號>` 或真實 `wxid_`。
5. **誠實標記驗證狀態**：若環境沒有 Rust 編譯器，必須明確標記「未編譯驗證」，不得宣稱已通過測試。

## 檔案命名慣例

- `01_ANTIGRAVITY_REVIEW_<sha>.md`：審查意見與修改要求
- `02_MUSE_REPLY_<sha>.md`：Muse 逐項回覆與修改／驗證證據
- 後續輪次依序遞增：`03_...`、`04_...`

## 目前索引

| 檔案 | 作者 | 對應 Commit | 說明 | 狀態 |
|---|---|---|---|---|
| `01_ANTIGRAVITY_REVIEW_f511e6d.md` | Antigravity | `f511e6d` | 針對 `f511e6d` 完整複查與剩餘修正清單（R1–R10、D1–D3） | 待 Muse 回覆 |
| `02_MUSE_REPLY_TEMPLATE.md` | Antigravity | — | Muse 回覆模板（請複製成 `02_MUSE_REPLY_<新sha>.md` 填寫） | 模板 |
| `03_FOUNDER_DECISIONS.md` | Antigravity (代記 Founder 定案) | `d6da41a` | Founder 已拍板定案（F1–F6：Muse AI、A/B Spike、5/10分批次、TODO 打勾、PII Guardrail、90天保留與 Dashboard 顯示） | 已定案 |
| `04_ANTIGRAVITY_REVIEW_0f12562.md` | Antigravity | `0f12562` | R1–R10 複查結果；抓出 **C1 編譯錯誤**（`'\'` 漏雙反斜線）、S1–S3 小瑕疵與 F1–F6 對齊清單 | 已由 `fc4a6a5` 修正 |
| `02_MUSE_REPLY_0f12562.md` | Muse | `0f12562` | R1–R10 / D1–D3 回覆 | 完成 |
| `02_MUSE_REPLY_fc4a6a5.md` | Muse | `fc4a6a5` | C1 / S1–S3 / F1–F6 回覆 | 完成 |
| `05_ANTIGRAVITY_REVIEW_fc4a6a5_AND_MUSE_UI_QUESTIONS.md` | Antigravity | `fc4a6a5` | 確認 `fc4a6a5` 靜態通過 + 詢問 Muse 本體 SNS 專區 UI、對接契約與 Web UI 規劃放 repo（Q1–Q7） | 待 Muse 回覆 `06_MUSE_UI_SPEC.md` + `docs/sns-web-ui-plan.md` |
