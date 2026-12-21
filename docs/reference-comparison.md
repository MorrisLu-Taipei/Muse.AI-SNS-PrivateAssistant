# 參考專案比較與借鏡清單

本文件記錄與開源同類專案的架構差異與可借鏡設計概念（**僅做概念比較與學習，未複製任何程式碼**）。

## 參考對象

- **`mlds-hk/whatsapp-muse-task-bridge`**（Apache License 2.0，Python + SQLite + Docker Compose，非官方 WhatsApp × Muse 群組任務橋接）

## 架構與定位對比

| 面向 | `whatsapp-muse-task-bridge` | `Muse.AI-SNS-PrivateAssistant` |
|---|---|---|
| **通訊平台** | WhatsApp（非官方 WAHA gateway） | **LINE + WeChat**（Windows UI Automation） |
| **部署方式** | Server + Docker Compose（Python / SQLite） | **Windows 單一 Rust exe + Tray**（免 Docker、零外網） |
| **帳號模式** | 獨立 AI 門號加入群組作為公開 AI 成員 | 使用者本人桌面帳號的個人隱私特助 |
| **主要風險** | 非官方 gateway 有平台封號風險（需獨立門號與同意） | 不逆向協定、不解密加密 DB，風險低但需注意桌面焦點與條款 |
| **回覆方式** | `@門號` 或回覆門號 → 自動直接回覆（支援雙向語音） | 建議回覆先經 **Tick 批次核准**才代發（`auto` 詐騙警示為例外） |
| **任務狀態機** | 完整 `pending → claimed → heartbeat → completed / failed`（逾時 handover） | 本機 `bridge/tasks/` 檔案橋接 + `state/send-log/` |
| **隱私保護** | 成員同意 + 伺服器本機 SQLite + HMAC / scope token | 內建 **PII Guardrail** 本機遮罩 + 四級權限 + Account Guard |
| **自動更新** | opt-in 簽章自動更新與備份回滾（v0.2） | 目前為手動 `git pull` 重編 |

## 已採納／規劃借鏡的設計

1. **已採納（本次補齊）**：
   - 公開開源治理文件：[`../SECURITY.md`](../SECURITY.md)、[`risk-and-consent.md`](risk-and-consent.md)、[`trademark.md`](trademark.md)
   - 自動化相依套件檢查：[`.github/dependabot.yml`](../.github/dependabot.yml)
   - 清楚的非官方隸屬聲明與風險揭露
2. **後續可評估（Roadmap 構想，非承諾時程）**：
   - **`bridge/tasks/` 逾時交接（claim timeout / handover）**：避免雲端 Muse 中斷時建議請求卡住無人處理。
   - **opt-in 簽章自動更新與備份回滾**：降低一般 Windows 使用者升級 daemon 的操作成本。
   - **雙語 README（英文 / 繁中）** 與 CI `gitleaks` 掃描。
