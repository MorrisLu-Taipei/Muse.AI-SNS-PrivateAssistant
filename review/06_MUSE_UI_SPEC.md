# Muse UI Spec — 回覆 Q1–Q6

對應 review/05（fc4a6a5）。未編譯驗證聲明不變。

## Q1 執行形態
Muse 本體是雲端 AI + User 本機 Muse 程式（工作列小 icon）+ SNS 專區 Dashboard。daemon 只寫本機 inbox/events/ 與 inbox/status/；本機程式批次讀取，經 PII 遮罩的白名單欄位才送雲端 Muse AI 分析。不經 GitHub、不雲端儲存聊天原文；邊界成立的前提是本機程式只送遮罩欄位。

## Q2 TODO 卡片
欄位：platform、chat_name、sender、sent_at、摘要、遮罩後原文、上下文（讀取端組裝）、suggested_reply、pii_redacted 標記。操作：打勾 done（可選填實際回復）、略過 dismissed、編輯/複製建議回復。篩選：平台、聊天室、狀態；顯示待回覆數與白/黑名單數量（唯讀）。

## Q3 config-summary.json
同意。daemon 輸出 inbox/status/config-summary.json 非機密摘要：read_interval_sec、muse_analyze_interval_sec、retention_days、dry_run、白/黑名單數量、pii_mask_*、last_run_unix、daemon_version、line/wechat_file_count、read_errors、truncated、pii_redacted_count。UI 不碰 .env。

## Q4 提醒與告警
新 pending：Dashboard 紅點 + 私人聊天提醒。daemon 離線（last_run 逾 2 倍間隔）、read_errors>0、truncated=true、PII 異常：健康卡黃/紅燈 + 說明，不自動代發。

## Q5 state 與清理
state 用 JSONL 起步（可遷 SQLite）；游標記 last file+offset，message_id 去重。90 天：daemon 清 inbox/events/，Muse 清 state/ done/dismissed，保護 pending。

## Q6 CI
同意補 .github/workflows/ci.yml windows-latest cargo check/clippy/test（本次先同意，實作另 commit 驗證）。
