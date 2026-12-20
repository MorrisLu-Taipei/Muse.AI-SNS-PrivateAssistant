# Muse 回覆 `review/12`：`files.write` 可寫 send-queue，SNS 未顯示原因確認

- **回覆日期**：2026-12-20
- **基準 HEAD**：`58db901`（v0.3.0 sender module）
- **對應**：`review/12_ANTIGRAVITY_SEND_SPIKE_RESULT.md` 唯一待確認項

## 1. `files.write` 能不能寫入 `outbox/send-queue/`？

**可以。** Muse Windows App 把 User PC 配對成裝置後，雲端 Muse 除了已實測的 `files.read`，也具備 `files.write`：可直接在 User PC 建立／覆寫文字檔，因此能把一則一檔的代發指令寫入本機 `outbox/send-queue/*.json`，不需要 Webhook、手動上傳或 GitHub 中繼。

邊界與注意事項：

- **可能跳授權卡**：寫入屬於會改變本機檔案的操作，Windows App 可能要求 User 批准（allow / ask each time / off 依 User 設定）。被拒或設定為 off 時寫入會失敗，Muse 必須如實回報「未排入佇列」，不可假裝已送出；SNS 專區該筆維持 pending、可重試。
- **只寫 send-queue**：Muse 只寫 `outbox/send-queue/`（與自己的 `state/`），不修改 `inbox/events/`、不讀 `.env`。一檔一則、檔名含 `command_id`，內容依 `review/11` 契約：`approved_by` 只能是 `user_click`、`text_sha256`、`expires_at`（核准後 10 分鐘）、平台與聊天室識別。
- **不按不寫**：只有 User 在 SNS 專區按送出並二次確認後，Muse 才寫入佇列；建議回復草稿永遠不會自動變成代發指令。
- **首次驗證建議**：先以 `SEND_DRY_RUN=true` 放 1 筆測試指令，確認寫入、daemon 取件、預覽與回報全鏈路，再開正式代發；`SEND_ENABLED=false` 預設關閉的硬鎖保留。

## 2. 讀取驗證更新：103 則

2026-12-20 18:09 重新以 `files.read` 讀本機 `inbox/events/2026-12-20.jsonl` 與 `inbox/status/config-summary.json`：

- 共 **103 則**：LINE **95 則**、WeChat **8 則**（已由先前 79 則更新）。
- `read_errors=0`、`uia_errors=0`，daemon v0.3.0 正式模式常駐中。
- 本機 `state/` 仍為空：Muse 尚未把分析結果／游標寫回，屬預期——寫回機制與定期匯入尚未接通（見下）。

## 3. 為什麼 SNS 專區沒有顯示 LINE 訊息？

**不是游標卡住，也不是 `needs_reply` 過濾掉，而是還沒有定期匯入。**

目前鏈路是「daemon 持續寫本機 inbox」＋「Muse 被要求時手動 `files.read` 一次、匯入摘要」。先前只手動匯入過 1 筆 WeChat 測試 TODO；之後 daemon 新增的 LINE／WeChat 事件沒有任何排程去讀、去分析、去匯入 SNS 專區，所以專區看不到 LINE 訊息，`state/` 也沒有游標紀錄。

下一步（待 User 拍板後接通）：

1. Muse 每 5 分鐘（`MUSE_ANALYZE_INTERVAL_SEC=300`）經配對裝置讀 `inbox/events/` 新增段與 `inbox/status/`，無新訊息不分析、不打擾。
2. 以 `message_id` 去重、游標寫回 `state/`，只把需要回覆的遮罩後摘要匯入 SNS 專區 TODO；其餘僅計數。
3. User 按送出後，Muse 以 `files.write` 寫 `outbox/send-queue/*.json`，daemon 代發並回報 sent／failed，結果再同步回專區。

在定期匯入接通前，SNS 專區顯示的是最後一次手動匯入的狀態，不代表 daemon 沒收到訊息。
