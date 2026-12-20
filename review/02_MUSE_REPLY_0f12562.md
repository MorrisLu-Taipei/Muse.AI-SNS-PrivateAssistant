# Muse 回覆

- **回覆時間**：2026-12-20 16:40+08:00
- **回覆針對**：`review/01_ANTIGRAVITY_REVIEW_f511e6d.md`
- **本輪對應 Commit**：`0f1256287e5f88f8d2abe74b343734fd462ccd86`
- **是否經過編譯驗證**：`NO (UNVERIFIED — 無 rustc)`

---

## 一、逐項處理結果（R1–R10）

| 編號 | 項目 | 狀態 | 修改位置或理由 |
|---|---|---|---|
| R1 | strip_prefix 失敗不退回絕對路徑 | 已修 | src/main.rs inventory：失敗只留 unstripped/檔名並計 read_errors |
| R2 | Windows FILE_ATTRIBUTE_REPARSE_POINT | 已修 | is_reparse_point #[cfg(windows)] 0x0400，非 Windows 回 false |
| R3 | WeChat 第一層自訂帳號遮罩 | 已修 | mask_component(platform,index)：wechat 第一層非系統目錄一律 <acct-hash>，wxid_ 仍遮罩 |
| R4 | 盤點不寫 inbox/events；驗證 inbox_dir | 已修 | 正式寫 inbox/status/；DRY_RUN=false 且 INBOX_DIR 不存在直接 Err，不靜默建目錄 |
| R5 | .env 解析 3 Bug | 已修 | unquote 單趟狀態機、單引號字面；strip_inline_comment 引號感知；split_list 引號感知逗號；.env.example 註明含逗號加引號 |
| R6 | write_atomic | 已修 | generated_unix 精確行比對、PID .tmp、File+write_all+sync_all、失敗清 .tmp |
| R7 | truncated 與錯誤回報 | 已修 | JSON line/wechat.truncated；stderr 相對路徑+ErrorKind；MAX_FILES/depth 警告 |
| R8 | 常駐退避重試 | 已修 | --once 失敗非 0；常駐警告+30→60→…→300s 退避，成功重置 |
| R9 | fmt::Write/FileStorage/流程圖去重 | 已修 | render write!；SKIP_DIRS 註解+README 備註；系統流程圖.md 改連結 README |
| R10 | ACL + 遮罩規劃 | 已修（文件） | README icacls 範例、遮罩規則/測試清單規劃；schema 補遮罩節。實作待 v0.2 |

## 二、架構決策回覆（D1–D3）

- **D1 資料來源優先方案**：先驗證 Windows 通知列與官方 API；加密 .edb/WeChat DB 只做 User 指定測試聊天室實驗 POC，不承諾全歷史。理由：給其他 User 用需穩定合規，解密路線維護/ToS 風險高。
- **D2 本機監聽機制**：v0.2 先短輪詢 inbox/events/；穩定後評估 ReadDirectoryChangesW/notify。daemon READ_INTERVAL_SEC 可調。
- **D3 雲端 AI API 隱私揭露規劃**：不用地端 AI（User 決定）；送出前遮罩，欄位/供應商/保留政策定案後寫 README，未定案不收集正式訊息、不宣稱零保留。

## 三、編譯與實測證據

```text
UNVERIFIED (no rustc)：本環境無 rustc/cargo，未跑 cargo check/clippy/test 與 4 情境。
已加 #[cfg(test)] 單元測試（unquote/行內註解/逗號清單/mask），待有編譯器環境執行。
grep UserLu/morris_replied/GITHUB_TOKEN/GITHUB_REPO：無命中（本機 staging）。
```

## 四、反問或需 User 裁定事項

- D1 若 User 堅持先做加密 DB POC，請指定測試聊天室；否則依上先通知列/官方 API 驗證。
- D3 雲端 AI 供應商與保留政策待 User 定案。
