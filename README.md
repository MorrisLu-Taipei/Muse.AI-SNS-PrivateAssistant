<p align="center">
  <img src="assets/tigerai-logo.png" alt="TigerAI Logo" width="150" />
</p>

# Muse.AI SNS PrivateAssistant

> **授權說明**：本專案可免費使用，但 **LOGO、工作列 icon 與「作者介紹」連結（https://morrislu-ai.tigerai.workers.dev/）不得修改或移除**，詳見 [`LICENSE`](LICENSE)。
>
> **非官方聲明**：本專案為獨立開源工具，與 LINE、WeChat、WhatsApp / Meta 或 Muse 無隸屬或背書關係。使用前請先閱讀 [`SECURITY.md`](SECURITY.md)、[`風險與知情同意`](docs/risk-and-consent.md) 與 [`商標聲明`](docs/trademark.md)。

## 版本更新紀錄摘要

| 日期 | 版本 / 項目 | 摘要 |
|---|---|---|
| 2026-12-22 | v0.6.0 | 正式版：RAII `ComGuard` 修復 COM 提前釋放崩潰（18 處）、穩定去重（移除 UIA `sequence`）、三階段 `CountdownPopup`（正中央 3 秒倒數 → 頂部可穿透橫幅 → 結果閃示）、Tick 批次流程、詐騙引用回覆實機成功（Qt6 `LcListView` 滾輪捲動 + 誤判排除）、`monitored-chats.json` → `ack`、14/90 天與 CSV 規劃、`SDD.md` 與開源治理文件（`SECURITY.md` / `risk-and-consent` / `trademark`）、`actions/checkout` v7 |
| 2026-12-21 | v0.5.1 | UIA 規則引擎、四級權限（`hidden`/`read`/`confirm`/`auto`）、帳號守衛、結構化 `error_code`、重試 3 次（`unknown` 禁重送）、獨立視窗優先（找不到才喚醒主視窗）、可選本機 MCP（預設關閉）、Dashboard port `8899` |

## 使用者情境故事：訊息很多，重要的卻漏回

### 問題
早上九點，User 的手機開始震個不停。LINE 客戶問：「報價出來了嗎？」WeChat 家人問：「週末聚餐幾點？」群組裡有人 @ 他，訊息一則接一則往上衝。等他開完會回頭找，客戶那則已經被洗到看不見了——想起來的時候，已經過了半天，客戶也去找別人了。

他不是不想回，是訊息太多、太散。更麻煩的是，他不想把私人聊天整包上傳到雲端，也不想讓程式自己亂回話。回什麼、什麼時候回，應該他自己決定。但每回一則就要切回 LINE、切回 WeChat、複製貼上，光想就累。

### 故事
User 不用自己裝程式，也不用看懂任何設定檔。他只要跟自己的 Muse 說一句：「幫我裝 LINE / WeChat 特助。」

Muse 就像一個能幹的助理，自己讀安裝說明、把程式裝好，然後只問他三件事：要監看哪幾個聊天室？你在每個聊天室裡叫什麼名字？（很多人每個群名字都不一樣，講清楚才分得出哪些是你自己說的話。）每個聊天室要怎麼處理——只看不回、回之前先給你確認、還是自動回？

問完，程式就在他自己的電腦裡安靜工作，只收他指定的那幾個聊天室，其他一律不碰，驗證碼、密碼這類敏感資訊先遮掉。

訊息先存在他自己的電腦裡。Muse 每隔幾分鐘來讀一次：全部訊息放進「全部訊息」讓他隨時監看；真正需要回復的，Muse 先把前後文看完，整理成一張小卡——發生什麼事、為什麼要回、建議怎麼回，草稿都先寫好，放進「Muse.AI 建議回覆訊息」。如果有很重要的，Muse 直接在聊天裡敲他：「這則要回，我草稿準備好了。」

中午休息，User 打開建議回覆，看到三件待回：客戶的報價、家人的聚餐、群組的提問。他一則一則看，改兩個字、補一句話，全部回完，把要送的打勾，按一次「一起送出」。只送一則也可以，打勾一則就送一則。

按完他就把手機放下，去吃飯。程式在背景一則一則把訊息送回 LINE / WeChat，送之前螢幕跳出三秒倒數提醒他，而且會等他沒在打字才動，絕不跟他搶畫面、搶鍵盤。萬一送失敗，自動重試三次；三次都不行，Muse 會回來告訴他：「這則沒送出去，你手動處理一下。」不會默默消失。

不想回的，按「略過」，就放回全部訊息，眼不見為淨。放了好幾天的舊訊息也不用回了，留在全部訊息當紀錄，十四天後自動滾掉。設成自動的聊天室，新訊息 Muse 判斷要回就直接送出，但舊訊息絕不洗版。最厲害的是，半夜有人在群組貼「換新群組、點連結加入」這種詐騙訊息，程式立刻引用那則訊息跳出來警告：「這可能是詐騙訊息，請勿加入。」群友還沒被騙，警告已經先到了。

晚上，User 再打開看一次，待回清單空了，只剩一件不急的事。他安心關機——重要的訊息，再也沒有漏回過。

### 怎麼解決
- **Agent 安裝、Agent 設定**：User 只說一句話，Muse 裝好並問聊天室設定，不用自己填設定檔。
- **只收指定的聊天室**：沒指定的不讀、不記錄；敏感資訊先遮罩。
- **訊息先放本機**：存在 User 自己的電腦，Muse 定時讀取同步，不經 GitHub；只有遮罩過的必要內容送 Muse 分析。
- **Muse 先整理，User 再決定**：要回的才進建議清單，附上下文、摘要、建議草稿；User 全部回完打勾，一次一起送出，背景慢慢送，他去做別的事。
- **自動有邊界**：自動只送新訊息；詐騙警告自動引用回覆；其他都要 User 打勾才送。
- **保留有期限**：全部訊息保留 14 天滾動，建議與已回復保留 90 天，之後可匯出保存。

> 現況：v0.6.0 定版。實機引用回覆已驗證通過（2026-12-21 `status=sent`、`attempts=1`）。

給其他 User 使用的個人 LINE / WeChat AI 特助。
程式 repo：https://github.com/MorrisLu-Taipei/Muse.AI-SNS-PrivateAssistant

## 特別說明：雲端 Muse × 本機 AI 檔案橋接模式

### 為什麼需要橋接？

本機 AI（在 User 電腦上寫程式、修 daemon 的 AI）更新完程式後，雲端 Muse 不會自動知道：daemon 是故意零連網、沒有 Webhook，雲端也看不到本機畫面。以前只能靠 User 在兩邊複製貼上傳話，慢又容易漏。

橋接模式讓兩邊 AI 直接用本機檔案溝通，**不用 User 傳話**：雲端 Muse 寫任務、本機 AI 執行回報、更新後寫通知檔，雲端每 5 分鐘檢查一次，看到通知就讀回報、驗收，再向 User 報告結果。User 只做最後拍板，不當傳聲筒。

### 三個溝通位置

| 位置 | 誰寫 | 用途 |
|---|---|---|
| `bridge/tasks/` | 雲端 Muse | 任務檔：目標、背景、驗收標準 |
| `bridge/reports/` | 本機 AI | 回報檔：做了什麼、版本、測試結果 |
| `bridge/notify.json` | 本機 AI | 更新通知：`updated_at`、`version`、`summary`、`report` 路徑；雲端每 5 分鐘檢查，時間有變就讀回報 |

### 流程

```mermaid
flowchart LR
  A["雲端 Muse<br/>寫 bridge/tasks/*.md"] --> B["本機 AI<br/>讀任務、執行、修程式"]
  B --> C["本機 AI<br/>寫 bridge/reports/*.md"]
  C --> D["本機 AI<br/>更新 bridge/notify.json"]
  D --> E["雲端 Muse<br/>每 5 分鐘檢查 notify"]
  E --> F["雲端 Muse 驗收<br/>向 User 報告"]
```

| 步驟 | 誰做 | 做什麼 |
|---|---|---|
| 1 | 雲端 Muse | 把任務寫進 `bridge/tasks/`（一檔一任務，含驗收標準） |
| 2 | 本機 AI | 讀任務，在本機執行（改程式、跑測試、重啟 daemon） |
| 3 | 本機 AI | 把結果寫進 `bridge/reports/`，再更新 `bridge/notify.json` |
| 4 | 雲端 Muse | 每 5 分鐘經配對裝置 `files.read` 檢查 `notify.json`，有更新就讀回報 |
| 5 | 雲端 Muse | 驗收（讀版本、心跳、測試結果），只把結論與需要拍板的事報告 User |

### 規則（安全邊界）

- 橋接檔案**不寫訊息內容**：只寫版本、摘要、檔案路徑與測試結果。
- **不寫 `.env`、不寫任何憑證／密碼／Token**，雲端也不讀 `.env`。
- 橋接只在本機資料夾，不經 GitHub 中繼訊息；repo 裡只放模式說明文件，不放私人回報。
- 雲端派任務、本機執行，邊界不變：代發仍只在 User 按送出後（詐騙自動回覆為 User 授權的唯一例外，且開關預設關閉）。

完整格式與範例見 [`docs/agent-bridge.md`](docs/agent-bridge.md)。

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

## 系統架構圖

誰跟誰連、資料放哪、邊界在哪，一張看完。重點：daemon 收集只寫本機 `inbox/`；雲端 Muse 透過 User 本機 **Muse Windows App 配對裝置**的 `files.read` 直接唯讀本機檔案。代發走本機 `outbox/send-queue/`：confirm 聊天室 User 全部回完 Tick 後按一次「一起送出」才批次送；auto 聊天室只自動送新訊息，詐騙警告自動引用回覆。**不用 GitHub 中繼、不用 Webhook、不用手動上傳、不用另外進雲端 inbox**；只有經遮罩的白名單欄位供 Muse AI 分析，不用地端 AI。

```mermaid
flowchart TB
  subgraph PC["User 本機 PC（不開入站埠）"]
    direction TB
    LINE["LINE / WeChat<br/>User 已登入"]
    subgraph Daemon["Rust daemon（收集唯讀、無網路；sender 預設關閉）"]
      CFG[".env 設定<br/>白名單 / 黑名單 / 間隔 / PII 開關"]
      SRC["資料來源 A2 定案<br/>Windows UI Automation 唯讀"]
      FLT["過濾層<br/>白名單 + 黑名單排除<br/>PII Guardrail 遮罩 + 去重"]
      GATE["預覽閘門<br/>DRY_RUN=true 只寫 outbox/"]
      CFG --> SRC --> FLT --> GATE
    end
    subgraph Handoff["本機交接（單向分工、永不同改一檔）"]
      EV["inbox/events/<br/>daemon 唯寫、append-only、atomic write"]
      STATUS["inbox/status/<br/>daemon 唯寫、inventory + config-summary"]
      ST["state/<br/>Muse 唯寫<br/>pending / done / dismissed"]
      OUT["outbox/<br/>盤點 / 預覽輸出"]
      SQ["outbox/send-queue/<br/>Muse 唯寫、User 按送出才產生<br/>一檔一則、10 分鐘過期"]
      SLOG["state/send-log/<br/>daemon 唯寫送出結果"]
    end
    APP["Muse Windows App<br/>User PC 配對裝置<br/>檔案存取經 User 授權"]
    TRAY["工作列小 icon<br/>啟動 / 停止 / 開 Dashboard"]
    LINE --> SRC
    GATE -->|確認後 DRY_RUN=false| EV
    GATE -->|盤點 / 狀態| STATUS
    GATE -->|預覽| OUT
    SQ -->|SEND_ENABLED=true 才讀<br/>防送錯檢查全過| SENDER["sender 模組（已實作）<br/>輸入 + 送出 + 回讀驗證"]
    SENDER -->|僅 User 核准文字| LINE
    SENDER --> SLOG
    EV -.->|本機檔案，不上傳| APP
    STATUS -.->|本機檔案，不上傳| APP
  end
  subgraph Cloud["雲端 Muse（經配對裝置互通）"]
    READ["files.read 直接唯讀<br/>inbox/events/ + inbox/status/<br/>不改 events/、不讀 .env"]
    BATCH["每 5 分鐘批次分析（可調 10 分鐘）<br/>無新訊息不呼叫 AI<br/>只用經遮罩的白名單欄位"]
    UI["SNS 專區 Dashboard<br/>TODO + 建議回復 + 狀態"]
    READ --> BATCH --> UI
  end
  APP <-->|配對裝置通道<br/>非 GitHub / 非 Webhook / 非手動上傳| READ
  UI -->|User Tick 後一起送出<br/>confirm 按才送 / auto 只送新訊息| SQ
  SLOG -.->|sent / failed / aborted / unknown| UI
  UI -->|略過放回全部訊息| ST
  BATCH --> ST
  TRAY -.-> UI
```

邊界說明：

| 邊界 | 規則 |
|---|---|
| daemon → inbox/events/ | 只新增事件，不改舊檔；先寫 .tmp 再 rename |
| Muse Windows App → 雲端 Muse | PC 配對成裝置；雲端 Muse 用 `files.read` 直接唯讀 `inbox/events/`、`inbox/status/`，不改 events/、不讀 `.env` |
| Muse → state/ | 只寫已讀 / 待回 / 已回復狀態，不回寫 events/ |
| 本機 → Muse AI | 只送經 PII 遮罩的白名單欄位；OTP / 密碼 / 卡號 / 身分證不送 |
| GitHub / Webhook / 上傳 | 都不用：GitHub 只放程式碼；訊息不經 GitHub、不 POST Webhook、不需手動上傳或另進雲端 inbox |

> **本機互通（已實機驗證）**：Muse Windows App 把 User PC 配對成裝置，雲端 Muse 透過配對裝置的 `files.read` 直接唯讀本機 `inbox/events/` 與 `inbox/status/`（不改 events/、不讀 `.env`）。不需要 Webhook、不需要手動上傳、不需要 GitHub 中繼。2026-12-20 實測讀到 79 則（LINE 76、WeChat 3，`pii_redacted=true` 1 則），SNS 專區 TODO 已產生。詳見 `review/10_MUSE_LOCAL_INTEROP.md`。

| 發送 | 支援 Tick 批次送出：`confirm` 勾選後按送出寫 `outbox/send-queue/`（`approved_by=user_click`）；`auto` 僅對新訊息自動送出；送前 3 秒倒數提示＋防送錯檢查＋滾輪引用捲動，送後回讀驗證，`unknown` 禁重送 |
| 防送錯 | 白名單 + 視窗身分精確相符 + 輸入框為空 + 貼上回讀逐字相符，任一不過就中止不送；送後回讀驗證，結果 unknown 禁止自動重送 |

## 作業流程圖

從安裝到每天使用，照步驟走。菱形是判斷點，沒通過就停在該步，不要跳步。

```mermaid
flowchart TD
  A["1. 安裝：跟你的 Muse 說一句<br/>幫我裝 LINE / WeChat 特助"] --> B["2. Agent 問三件事<br/>監看聊天室 / 合併名稱 / 權限<br/>寫入本機設定"]
  B --> C["3. 盤點 POC<br/>cargo run --release -- --once"]
  C --> D{"outbox 盤點正常？<br/>只有相對路徑、無帳號路徑"}
  D -->|否| D1["看錯誤修正設定 / 路徑<br/>fail-closed，不硬跑"]
  D1 --> C
  D -->|是| E["4. 資料來源 A2<br/>Windows UI Automation 唯讀<br/>重點群組彈出獨立視窗"]
  E --> F{"讀得到測試訊息？<br/>漏訊可接受？"}
  F -->|否| F1["換來源或停在 POC<br/>不承諾讀全部歷史"]
  F -->|是| G["5. 預覽閘門 DRY_RUN=true<br/>本機看實際輸出"]
  G --> H{"白名單 / 遮罩 / 去重<br/>都正確？"}
  H -->|否| H1["改白黑名單與 PII 開關"]
  H1 --> G
  H -->|是| I["6. 建立 INBOX_DIR 目錄<br/>設 ACL 只給當前 User<br/>改 DRY_RUN=false 啟用"]
  I --> J["7. daemon 常駐唯讀收集<br/>過濾 + 遮罩後寫 inbox/events/ + inbox/status/"]
  J --> J2["7b. User 本機開 Muse Windows App<br/>PC 配對裝置並授權檔案存取"]
  J2 --> K{"雲端 Muse 經配對裝置 files.read<br/>每 5 分鐘直接讀本機 inbox<br/>有新訊息？<br/>不用 GitHub / Webhook / 上傳"}
  K -->|無| K1["不呼叫 AI，安靜等待"]
  K1 --> K
  K -->|有| L["8. Muse 用經遮罩欄位分析<br/>判斷要不要回 + 建議回復"]
  L --> M["9. SNS 專區 TODO 提醒 User<br/>User 編輯回復、按送出 + 二次確認<br/>（不按就永遠不送）"]
  M --> M2{"10. send queue 防送錯檢查<br/>白名單 / 視窗身分 / 輸入框 / 回讀<br/>全過？"}
  M2 -->|否| M3["中止不送、TODO 維持 pending<br/>Dashboard 顯示原因"]
  M3 --> M
  M2 -->|是| N["11. 代發 + 送後回讀驗證<br/>成功記錄已回復<br/>寫 state/ done + replied_at"]
  N --> O["12. 保留 90 天自動清理<br/>daemon 清 events、Muse 清 done/dismissed<br/>pending 不清"]
  O --> K
  J -.->|PC 離線 / 登入失效 / 讀取失敗| P["退避重試 + Dashboard 顯示異常<br/>不硬送、不硬闖"]
  P -.-> J
```

日常作業節奏：

| 頻率 | 做什麼 | 誰做 |
|---|---|---|
| 持續 | 唯讀收集白名單訊息、遮罩、寫 inbox/events/ | daemon |
| 每 5 分鐘（可調 10） | 雲端 Muse 經本機 Muse App 配對裝置 `files.read` 直接讀 `inbox/events/`、`inbox/status/`；無新訊息不呼叫 AI；不用 GitHub / Webhook / 上傳 | Muse |
| 有待回時 | Dashboard TODO + 建議回復提醒 | Muse → User |
| 回復時 | confirm：User 全部回完 Tick 後一起送出；auto：只自動送新訊息；daemon 防送錯檢查後代發並回讀驗證 | User → send queue → daemon |
| 回復後 | 記錄已回復（保留 90 天），避免重複提醒；略過放回全部訊息 | User / 代發成功 → state/ |
| 每天 / 定期 | 清理 90 天前 events（daemon）與 done/dismissed（Muse，保護 pending） | daemon / Muse |
| 異常時 | 退避重試、Dashboard 顯示狀態 | daemon / Muse |

## 架構原則

- **不用 GitHub 當中繼、不用雲端儲存**：聊天原文不進 GitHub repo，避免明文上雲、Git 雙寫衝突、history 永久留存。daemon 只寫本機 `inbox/events/`，Muse 只寫 `state/`，兩邊永不同改同一檔。
- **不用地端 AI，隱私邊界講清楚**：分析統一使用 Muse AI（雲端），不用地端 AI；不經 GitHub 儲存，會送經遮罩的白名單訊息欄位給 Muse AI。所以進 inbox 前必做敏感資訊遮罩（OTP、密碼、卡號、身分證字號），黑名單聊天室永不收集。
- **收集唯讀、代發有邊界**：只收指定聊天室。confirm 沒 Tick 一起送出永遠不送；auto 只自動送新訊息不洗版；詐騙警告自動引用回覆。失敗重試三次，都失敗通知 User 手動。
- **預覽閘門**：`DRY_RUN=true`（預設）只寫本機 `outbox/` 預覽，User 確認輸出無誤、且先建立 `INBOX_DIR` 目錄後才改 `false`（盤點寫 `inbox/status/`，正式事件才寫 `inbox/events/`）。
- **工作列小 icon**（規劃）：啟動 / 停止，點開 SNS 專區看有沒有裝好與目前狀態。

## 安裝（User）

給 Agent 看的安裝說明（都是給 Agent 讀的，人不用自己啃）：

- #1 給其他 Muse：[`docs/INSTALL_FOR_MUSE_AGENT.md`](docs/INSTALL_FOR_MUSE_AGENT.md) — Muse 怎麼引導 User、驗收、維護 SNS 專區與提醒閉環。
- #2 給本機 AI Agent：[`docs/INSTALL_FOR_LOCAL_AGENT.md`](docs/INSTALL_FOR_LOCAL_AGENT.md) — 本機 Agent（例如 Antigravity / Gemini）怎麼在 Windows PC 實際安裝、驗證與去識別化回報。
- 詳細 Windows SOP：[`docs/ai-agent-install-guide.md`](docs/ai-agent-install-guide.md)

需求：Rust >= 1.65（`src/main.rs` 用到 `let ... else`）。

1. clone 本 repo。
2. 跟你的 Muse 說：「幫我裝 LINE / WeChat 特助。」Muse 自己讀安裝說明裝好，只問你三件事：監看哪幾個聊天室、你在裡面叫什麼名字、每個聊天室怎麼處理。設定檔是 Agent 的事，你不用填。
3. 先跑盤點 POC：`cargo run --release -- --once`
4. 看 `outbox/inventory-latest.json`（只有相對路徑 / 大小 / 時間，無訊息內容、無本機帳號路徑），確認無誤再往下。

## 現況與限制（誠實版）

- **平台支援**：目前正式支援 **Windows**（A2 UI Automation 唯讀收集 + 本地 PII Guardrail + TigerAI 工作列小 icon + 本機管理者 Dashboard `http://127.0.0.1:8899/` + 實機驗證過的引用代發與 3 秒倒數彈窗）。**macOS 暫不官方實作**（留待有 Mac 環境的貢獻者以 `AXUIElement` + `NSStatusBar` 實作並歡迎 PR）。

- 資料來源定案 A2：Windows UI Automation（收集純唯讀、不解密加密 DB、不碰金鑰；過白名單、黑名單與 PII Guardrail）。
- 保留與匯出規劃：全部訊息 **14 天滾動**、建議與已回復 **90 天**；CSV 匯出保存規劃由本機 daemon 執行（目前規劃中，暫不實作）。
- GitHub Actions CI（`windows-latest`）已連續通過 `cargo check`、`cargo clippy -- -D warnings`、`cargo test`（51 passed）、`cargo build --release`。

## 檔案

- `src/main.rs` — Rust daemon（std only，無外部套件）
- `.env.example` — 設定範例（唯一設定方式）
- `訊息格式-schema-v1.md` — inbox/events 與 state 格式
- `docs/INSTALL_FOR_MUSE_AGENT.md` — 安裝說明 #1（給其他 Muse）
- `docs/INSTALL_FOR_LOCAL_AGENT.md` — 安裝說明 #2（給本機 AI Agent）
- `docs/SDD.md` — 系統設計文件（SDD：架構、三階段狀態彈窗、代發安全序列、資料契約）
- `docs/lessons-learned-live-automation.md` — 實機踩雷與自動化經驗紀錄（獨立視窗、滾輪捲動、3 秒倒數提示、防誤判）
- `SECURITY.md` — 安全政策與漏洞回報方式
- `docs/risk-and-consent.md` — 風險揭露、知情同意與本機保留指引
- `docs/trademark.md` — 商標與非官方聲明
- `docs/reference-comparison.md` — 與同類開源專案（`whatsapp-muse-task-bridge`）之比較與借鏡清單
- `docs/ai-agent-install-guide.md` — Windows 安裝與驗證 SOP（詳細版）
- `系統流程圖.md` — 指向本 README（單一事實來源）

## Windows 目錄權限（ACL）建議

`outbox/`、`inbox/`、`state/` 只授權當前 Windows 使用者讀寫，避免同機其他帳號讀到。
範例（請把路徑換成自己的，執行前先確認）：

```bat
icacls outbox /inheritance:r /grant:r "%USERNAME%:(OI)(CI)F"
icacls inbox /inheritance:r /grant:r "%USERNAME%:(OI)(CI)F"
icacls state /inheritance:r /grant:r "%USERNAME%:(OI)(CI)F"
```

## 敏感資訊遮罩規劃（v0.2 讀訊息前必做）

進 `inbox/events/` 前、更在送雲端 AI API 前，至少遮罩/排除：
OTP/驗證碼、密碼關鍵字後的值、信用卡號、身分證字號、台灣手機（可選）、黑名單聊天室整則排除。
規則需附單元測試清單（正例遮罩、誤殺檢查如一般數字/日期不誤遮），未通過不啟用正式收集。
雲端 AI 揭露：屆時 README 須列明送出欄位、供應商、是否保留對話；未定案前不宣稱零保留。

## Founder 定案 F1–F6（2026-12-20，review/03）

- F1 AI：不用地端 AI，統一 Muse AI（雲端）；不經 GitHub 儲存。
- F2 資料來源已定案 A2 UI Automation（取代原 A/B Spike 計畫）；待補測：最小化/遮擋、版本更新 parser、獨立視窗去重。
- F3 頻率：MUSE_ANALYZE_INTERVAL_SEC 預設 300（5 分鐘），可調 600；無新訊息不呼叫 AI。
- F4 回復閉環：建議回覆 Tick 後一起送出，成功記錄已回復（90 天）；略過放回全部訊息（14 天滾動）。
- F7 代發：confirm Tick 一起送出才代發；auto 只送新訊息；詐騙警告自動引用。防送錯檢查、送後回讀、unknown 不重送、失敗重試三次。
- F5 PII Guardrail：daemon 內建、.env 開關；高危（OTP/密碼/API Key/卡號/身分證）預設 true，手機/Email 預設 false；黑名單整則丟棄；異常 fail-closed；事件標 pii_redacted/redacted_types，絕不留原文。單元測試規劃：各類正例遮罩、誤殺（日期/一般數字）、開關關閉行為、黑名單丟棄。
- F6 保留：RETENTION_DAYS 預設 90：daemon 清除 inbox/events/ 過期事件、Muse 清除 state/ 已完成（done/dismissed）項目；保護 pending 未完成 TODO 不清；0 = 手動清。Dashboard 唯讀顯示非機密參數（RETENTION_DAYS、MUSE_ANALYZE_INTERVAL_SEC、DRY_RUN、白/黑名單數量、PII 開關），不顯示憑證。
- FileStorage 備註：盤點跳過 FileStorage（一般 DB 在 Msg/）；POC 實測若特定版本 DB 在其下再調整。
