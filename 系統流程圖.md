# Muse.AI SNS PrivateAssistant 系統流程圖

```mermaid
flowchart LR
  A[User PC LINE/WeChat 登入] --> B[Rust daemon 唯讀白名單]
  B --> C[.env 設定]
  B --> D[上傳 <your-private-repo> 私人 repo]
  D --> E[Muse 每5分鐘讀]
  E --> F[SNS 專區 Dashboard]
  E --> G[提醒 User 回復 記錄回復]
```

程式 repo：https://github.com/UserLu-Taipei/Muse.AI-SNS-PrivateAssistant
資料 repo：每位 User 自己的私人 repo

User：這支程式要給其他人使用，安裝用 .env 設定，每人用自己的私人 repo，不要共用資料。
