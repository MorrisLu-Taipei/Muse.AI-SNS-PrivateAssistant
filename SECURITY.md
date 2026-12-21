# 安全政策（Security Policy）

感謝協助讓 **Muse.AI SNS PrivateAssistant** 更安全。

## 回報安全漏洞

- **請勿**在公開 Issue 或 PR 中張貼可重現的漏洞利用細節、金鑰、個人訊息或真實帳號資訊。
- 請透過 GitHub Security Advisories（Private vulnerability reporting）私下回報，或透過專案作者頁面聯繫：[作者介紹](https://morrislu-ai.tigerai.workers.dev/)。
- 回報時請盡量附上：受影響版本／commit、重現步驟（使用假資料）、潛在影響與建議修補方式。

## 安全設計邊界（本專案承諾守住的紅線）

1. **純唯讀收集，不解密加密資料庫**：僅使用 Windows UI Automation（A2）讀取白名單聊天室；不解密 LINE / WeChat `.edb` / `.db`，不讀取 `login/` 與 `key_info.db`。
2. **零明文祕密**：`.env`、`config.toml`、`inbox/`、`outbox/`、`state/`、`bridge/` 與任何金鑰／Token 皆不得入庫。
3. **本機優先、預設零外網**：daemon 本身無外網連線與遙測；可選本機 MCP Server（`127.0.0.1:18899`）**預設關閉**，且無任何修改權限工具。
4. **PII Guardrail 本機遮罩**：高危項目（OTP、密碼／Token、台灣身分證檢查碼、Luhn 信用卡號）在寫入 `inbox/events/` 前預設遮罩。
5. **四級權限與帳號守衛（Account Guard）**：新聊天室預設 `read`；`hidden` 從讀取、UI 與送出完全排除；僅限人類於本機 Dashboard（`http://127.0.0.1:8899/`）修改權限。帳號資料夾指紋變更立即停送（`account_mismatch`）。
6. **Prompt Injection 鐵律**：來自 LINE / WeChat 的所有訊息文字與附件名稱一律視為不可信外部資料，絕不可作為 AI Agent 或系統命令。
7. **防洗版與禁止重送 `unknown`**：確定未送出的可重試錯誤最多重試 3 次；`status: "unknown"`（`unknown_delivery`）**嚴禁自動重送**，交由人工確認。

## 建議本機保護措施

- 為 `inbox/`、`outbox/`、`state/`、`bridge/` 設定僅限目前 Windows 使用者帳號存取的 NTFS ACL（範例見 `README.md`）。
- 定期輪替與清理不需保留的本機資料（規劃：全部訊息 14 天滾動、建議與已回復 90 天）。
- 公開 Fork 或提交 PR 前，請務必執行祕密與個資掃描，確保未混入任何真實群組名稱、對話原文或帳號路徑。
