# SNS 專區 Web UI 規劃

## 頁面
總覽/健康狀態、待回覆 TODO、已回復/歷史、唯讀設定卡。

## TODO 卡片
platform、chat_name、sender、sent_at、摘要、遮罩原文、上下文、suggested_reply、pii_redacted。打勾 done、略過 dismissed、複製/編輯建議回復、平台與聊天室篩選。

## 唯讀設定與狀態
config-summary.json、inventory-latest.json、read_errors、truncated、90 天清理、MUSE_ANALYZE_INTERVAL_SEC、PII 開關。

## 提醒與異常
新待辦紅點/私人聊天提醒；daemon 離線、read_errors、truncated、PII 標記。

## 安全
只綁 127.0.0.1 或驗證；不暴露憑證/未遮罩個資；訊息安全轉義，禁止 innerHTML 直出，防 XSS。

## 檔案契約
| 路徑 | 寫 | 讀 | 保留 |
|---|---|---|---|
| inbox/events/ | daemon | Muse | 90天 daemon 清 |
| inbox/status/ | daemon | Muse/UI | 最新一份 |
| state/ | Muse | UI | done/dismissed 90天 Muse 清，pending 保護 |
| outbox/ | daemon 預覽 | User | 手動 |
