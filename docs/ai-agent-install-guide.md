# AI Agent 安裝說明入口

本專案將給 Agent 看的安裝與對接說明拆分為兩份專用文件，避免混淆職責：

1. **給其他 Muse Agent 看**：[`INSTALL_FOR_MUSE_AGENT.md`](INSTALL_FOR_MUSE_AGENT.md)
   - 批次讀取 `inbox/events/`、去重游標、`state/` 寫入、SNS 專區 Web UI、90 天清理分工、安全與 XSS 防護。
2. **給本機 AI Agent 看**（如 Antigravity / Gemini、Claude Code、Codex）：[`INSTALL_FOR_LOCAL_AGENT.md`](INSTALL_FOR_LOCAL_AGENT.md)
   - Windows 免管理員安裝 Rust GNU、自動偵測 LINE / WeChat 3.9 & 4.x & OneDrive、編譯/clippy/test、4 大驗收情境與隱私檢查。

> 註：舊連結仍保留在本頁作為導覽，請直接開啟上方對應文件。
