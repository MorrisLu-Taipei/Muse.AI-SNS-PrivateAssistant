# Muse 回覆（fc4a6a5）— C1 / S1–S3 / F1–F6

- C1：`'\'`/`b'\'` 全改 `'\\'`/`b'\\'`（78/80/82/83/98/117 行一帶），單引號字元 `'\''` 保持正確。
- S1：read_dir 失敗的 rel 路徑逐元件套 mask_component 後才印 stderr。
- S2：截斷警告區分 depth > 6 與 MAX_FILES。
- S3：DRY_RUN=false 且 INBOX_DIR 不存在移到 main() 啟動 fail-closed，不進常駐重試。
- F1：不用地端 AI，統一 Muse AI（雲端）；README 明寫不經 GitHub 儲存、送經遮罩欄位。
- F2：A 通知列 + B 加密 DB 並行 Spike（B 限單一測試聊天室），步驟寫入 README。
- F3：MUSE_ANALYZE_INTERVAL_SEC=300（可調 600），parse_config 支援，流程圖改每 5 分鐘批次讀、無新訊息不呼叫 AI。
- F4：schema state 改 status pending/done/dismissed + suggested_reply + replied_at，TODO 打勾=已回復。
- F5：PII 開關進 .env.example（高危 true、聯絡 false），parse_config 嚴格 bool 支援；規則/測試規劃寫入 README，事件標 pii_redacted/redacted_types。
- F6：RETENTION_DAYS=90（0=手動清），parse_config 支援；清理 events 與 done/dismissed、保護 pending；Dashboard 唯讀顯示非機密參數。
- 驗證：UNVERIFIED (no rustc) — 本環境無 rustc/cargo，未跑 cargo check/test；grep 馬上讀/UserLu/morris_replied/GITHUB_TOKEN 無命中。一般 commit，無 force-push，未改 01/03/04 review 檔。
