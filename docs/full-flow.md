# 完整流程圖

## 完整流程圖（收訊息 → TODO → 按送出代發 → 回報）

```mermaid
flowchart TD
    A["LINE / WeChat 已登入視窗"] -->|"A2 Windows UI Automation 純唯讀"| B["Rust daemon<br/>白名單 + 黑名單 + PII Guardrail"]
    B --> C["本機 inbox/events/*.jsonl<br/>daemon 唯寫"]
    B --> D["本機 inbox/status/<br/>config-summary.json / inventory"]
    C --> E["Muse Windows App 配對裝置"]
    D --> E
    E -->|"files.read 直接讀<br/>讀訊息不用逐次權限<br/>不經 GitHub / Webhook / 手動上傳"| F["雲端 Muse 每 5 分鐘批次讀新增段<br/>message_id 去重 + 游標"]
    F --> G{"有需要回覆的新訊息?"}
    G -->|"否"| H["安靜，不打擾<br/>不呼叫多餘分析"]
    G -->|"是"| CR["上下文 review<br/>同聊天室最近最多 8 則<br/>不捏造時間/價格/承諾"]
    CR --> I["SNS 專區 TODO<br/>上下文 + 建議回復已填入訊息框"]
    I --> J["User 編輯回復"]
    J --> K{"User 按送出 + 二次確認?"}
    K -->|"否"| L["永遠不送<br/>不自動回覆"]
    K -->|"是"| M["Muse 經配對裝置 files.write<br/>outbox/send-queue/*.json<br/>一檔一則 / approved_by=user_click / hash / 10 分鐘過期"]
    M --> N["Rust daemon sender 取件"]
    N --> O{"防送錯檢查全過?<br/>白名單 / 視窗身分唯一 / 聊天室精確相符<br/>輸入框存在且為空 / 貼上回讀逐字相符"}
    O -->|"否"| P["中止不送<br/>回報 failed / aborted<br/>TODO 維持 pending"]
    O -->|"是"| Q["daemon 代發到 LINE / WeChat<br/>一次一則"]
    Q --> R{"送後回讀驗證"}
    R -->|"成功"| S["state/send-log 回報 sent<br/>SNS 專區標 done / 歷史"]
    R -->|"失敗"| P
    R -->|"不確定 unknown"| T["禁止自動重送<br/>待 User 人工確認"]
    E -.->|"PC 離線 / node_offline"| OFF["本輪跳過、游標不前進<br/>通知 User 一次<br/>PC 上線後下一輪自動補讀"]
```

### 每一步誰做

| 步驟 | 誰做 | 做什麼 | 邊界 |
|---|---|---|---|
| 1 收集 | Rust daemon | A2 UI Automation 唯讀白名單聊天室，過黑名單與 PII 遮罩 | 不模擬點擊收集、不讀加密 DB、不碰 `.env` 以外憑證 |
| 2 本機交接 | daemon | 寫 `inbox/events/` 與 `inbox/status/` | daemon 唯寫 events/status；訊息不進 GitHub |
| 3 讀取 | 雲端 Muse | 每 5 分鐘經 Muse Windows App 配對裝置 `files.read` 讀新增段 | 讀訊息不用逐次權限；不改 `inbox/events/`、不讀 `.env` |
| 4 上下文 review | 雲端 Muse | 匯入前取同聊天室最近最多 8 則，判斷訴求、產生建議回復並預填訊息框 | 不捏造時間/價格/承諾；需 User 拍板只寫收到確認後再回；review 永不送出 |
| 5 TODO | SNS 專區 | 顯示待回覆卡，User 編輯 | 沒按送出永遠不送 |
| 6 核准 | User | 按送出 + 二次確認平台/聊天室/全文 | 每則代發對應一次點擊 |
| 7 排隊 | 雲端 Muse | `files.write` 寫 `outbox/send-queue/*.json` | 一檔一則、hash、10 分鐘過期；寫入可能跳授權卡 |
| 8 代發 | Rust daemon | 防送錯檢查全過才送到 LINE/WeChat | 任一檢查不過就中止，不猜、不換聊天室 |
| 9 回報 | daemon + Muse | `state/send-log/` 回報 sent/failed/unknown，更新 SNS 專區 | unknown 禁止自動重送；成功才標 done |

詳細代發契約見 `review/11_SEND_ON_CLICK_SPEC.md`，本機互通見 `review/10_MUSE_LOCAL_INTEROP.md`，實機測試見 `docs/send-on-click-test-plan.md`。
