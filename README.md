# Muse.AI SNS PrivateAssistant 系統流程圖

```mermaid
flowchart LR
  A[User PC LINE/WeChat 登入] --> B[Rust daemon 唯讀白名單]
  B --> C[.env 設定]
  C --> D[本機預覽閘門]
  D --> E[丟給本機 Muse 程式 inbox]
  E --> F[Muse 馬上讀]
  F --> G[SNS 專區 Dashboard]
  F --> H[提醒 User 回復 記錄回復]
```

不用 GitHub、不用雲端。User：給其他人使用，.env 設定。
不用地端 AI。
