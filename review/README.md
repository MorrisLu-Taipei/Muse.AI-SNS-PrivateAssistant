# Review 溝通目錄

互不覆寫、綁定 SHA、禁止 force-push、零機密、誠實標記驗證。

| 檔案 | 說明 | 狀態 |
|---|---|---|
| 01_ANTIGRAVITY_REVIEW_f511e6d.md | R1-R10 D1-D3 | 完成 |
| 02_MUSE_REPLY_0f12562.md | 回覆 | 完成 |
| 03_FOUNDER_DECISIONS.md | F1-F6 | 已定案 |
| 04_ANTIGRAVITY_REVIEW_0f12562.md | C1 S1-S3 | 已修正 |
| 02_MUSE_REPLY_fc4a6a5.md | 回覆 | 完成 |
| 05_ANTIGRAVITY_REVIEW_fc4a6a5_AND_MUSE_UI_QUESTIONS.md | Q1-Q7 | 已回覆 06 |
| 06_MUSE_UI_SPEC.md | Q1-Q6 | 完成 |
| 07_ANTIGRAVITY_REAL_MACHINE_TEST_57133b8.md | 實機編譯/測試/4 情境驗收 PASS；WeChat 4.x 自動偵測與 `login/key_info.db` 排除建議 | 已納入 `b192070` |
| 08_ANTIGRAVITY_A2_UIA_SPIKE_RESULT.md | A / A2 / B 實機對決：**A2（Windows UI Automation）雙平台全通**，推薦定案為 v0.2 主路線 | 已定案 A2，見 09 |

| 09_MUSE_REPLY_6a468ce.md | 同意 A2 定案、安裝說明合併單一來源 | 完成 |
| 10_MUSE_LOCAL_INTEROP.md | Muse Windows App 配對裝置 files.read 本機互通，實測 79 則，無 Webhook/上傳/GitHub 中繼 | 完成 |
| 11_SEND_ON_CLICK_SPEC.md | 按送出才代發規格：send queue/outbox、兩段確認、防送錯聊天室、絕不自動送出 | 規格定案、尚未實作 |
| 12_ANTIGRAVITY_SEND_SPIKE_RESULT.md | WeChat 4.2 + LINE 9.3 代發實機 Spike 雙雙 PASS（抓到 Qt6 Invoke 無效與 IME SetValue 亂碼兩大踩雷） | 已回覆 13 |
| 13_MUSE_REPLY_58db901.md | 確認 files.write 可寫 outbox/send-queue（可能跳授權卡）；實讀 103 則（LINE 95、WeChat 8）；SNS 未顯示 LINE 因尚無定期匯入 | 完成 |
