# openBVE 3D 路線與物件工作室

[English](README.md) · **繁體中文（香港）** · 作者 [rtxrwomsiaddon](https://www.facebook.com/rtxrwomsiaddon/)

![Rust](https://img.shields.io/badge/Rust-1.96%2B-934b25)
![平台](https://img.shields.io/badge/Windows%20%C2%B7%20macOS%20%C2%B7%20Linux-wgpu-126687)
[![授權](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-34794b)](#授權)

在原生 3D 編輯器內沿線試乘、調整路軌、擺放物件，並預覽月台幕門和信號機的動作。你也可以在列車運行圖上比較各班車的時間和位置，儲存前逐行核對路線檔的變更。

> [!WARNING]
> **目前為早期版本，可能出現錯誤。** 建議先備份路線及共用物件，並在副本上編輯。
> 如遇問題，請到 [GitHub Issues 回報錯誤](https://github.com/EFour4/openbve-route-studio/issues/new)，列明版本或提交編號、作業系統、顯示卡、重現步驟、預期及實際結果。
> 可使用「說明 → 複製診斷報告」。提交前請刪除私人路徑，並只上載獲准分享的檔案。

## 系統需求

| 項目 | 需求 |
| --- | --- |
| 作業系統 | Windows x64、macOS（Apple Silicon 或 Intel），或使用 X11／Wayland 的 Linux x64。macOS 及 Linux 為實驗版本。 |
| 圖像處理 | 編輯器及離屏繪圖均需要支援 wgpu 的顯示卡及驅動程式。Windows 使用 Vulkan 或 Direct3D 12，macOS 使用 Metal，Linux 使用 Vulkan。 |
| 顯示空間 | 視窗最少需要 1080 × 680 邏輯點。建議在 100% 比例下使用 1600 × 900 或更大的工作區。 |
| 記憶體及儲存 | 請為路線、貼圖、備份及轉換副本預留空間。用量視路線而定，尚未量度最低記憶體及顯示記憶體需求。 |
| 內容 | 須自備路線、物件、音效及列車。繁體中文介面需要中文字型。只有自行編譯才需要 Rust。 |

**[下載 v5.0.0](https://github.com/EFour4/openbve-route-studio/releases/tag/v5.0.0)** · [里程碑 5 網格及動畫編輯](#里程碑-5--編輯物件來源檔) · [主分支的 48 個 MCP 工具及六項資源](#工具及資源)

| 平台 | 選擇版本及啟動方式 |
| --- | --- |
| Windows x64 | 解壓縮 `windows-x64.zip` 後執行 `bve-editor.exe`。 |
| macOS | Apple Silicon 請選 `macos-arm64.zip`，Intel 請選 `macos-x64.zip`。解壓縮後開啟 `openBVE Route Studio.app`。此版本使用臨時簽署，未經 Apple 公證，macOS 可能會阻止開啟。 |
| Linux x64 | 解壓縮 `linux-x64.tar.gz`，進入解壓縮後的目錄並執行 `./bve-editor`。請使用支援 Vulkan 的驅動程式及 X11 或 Wayland。 |

檔名均以 `openBVE-Route-Studio-v5.0.0-` 開頭，下載頁附 SHA-256 校驗碼。實際路線和 GPU 介面測試在 Windows 完成。macOS 和 Linux 為實驗版本。Linux 建議安裝 Noto Sans CJK，找不到支援的中文字型時，編輯器會使用英文。

## v5.0.0 後的主分支更新

以下功能已加入主分支，須自行編譯。v5.0.0 下載版本仍使用原有佈局，提供 44 個 MCP 工具。

### 使用教學

按 **F1** 或選擇「**說明 → 使用教學**」。在啟動時的路線選擇視窗按「使用教學」，即可由第一課開始。每課有三個步驟，可從底部清單選擇 20 課中的任何一課，或按「目前工具」跳到相關教學。拖曳面板上緣可調整高度。按 **F1** 收起教學，再次開啟時會回到本次使用期間上次閱讀的一課。

初次練習可先開啟路線，選擇「移動物件及復原」。點選一個自由物件，按 **F** 聚焦，再按 **W** 並拖曳座標軸。按 **Ctrl+Z** 復原位置。練習會實際修改目前的文件。如要保留修改，請用「另存副本…」。

![跟隨教學練習移動物件](docs/tutorial.png)

### 工作區及路線大綱

按工具列頂端的雙箭嘴，可切換純圖示或圖示連文字。將滑鼠停在圖示上即可查看用途及快捷鍵。可在「編輯 → 偏好設定 → 介面」儲存選擇。按 **T** 可隱藏整條工具列。左側面板可切換路線、物件庫及匯入功能，三維轉盤和連續樣條工具亦會停駐在左側。拖曳分隔線即可調整面板闊度。

「**編輯 → 偏好設定**」（**Ctrl+,**）預設開啟可移動及調整大小的浮動視窗。按「停靠右側」可改用屬性檢視器的位置，按「浮動視窗」即可再次顯示屬性檢視器。按「套用並儲存偏好設定」可記住佈局。

在「路線大綱」選擇「所有項目」或自由物件、牆身、架空電纜支柱、軌道、月台、停車位置等類別，按名稱、指令或模型路徑搜尋整個類別。「鄰近物件」以上次跟隨軌道的里程為中心。

![物件預覽與偏好設定](docs/workspace-docks.png)

### 編輯 openBVE 1.14.1.4 路線

以下功能已加入 **main 分支**，v5.0.0 下載版尚未包含。詳見[指令清單及預覽限制](docs/openbve-compatibility.md)。

- **軌道與行車 → 軌道指令** 支援 77 個有效指令名稱（包括別名）。可試選 `Fog`，輸入範圍及顏色，預覽及套用後沿軌道移動檢查霧效。按 **Ctrl+Z** 復原。
- **軌道與行車 → 路線指令** 可編輯 70 項設定及宣告，包括單位、起始方向、列車設定、結構物件及循環。舊版 RW 請先轉換成 CSV 副本。
- **檔案 → 列車及路線設定檔** 支援 XML、CFG、DAT、AI、animated、CSV 及 B3D。可選取欄位或直接編輯原文，套用後另存副本，再另行修改引用路徑。
- 時間表新增 TFO 班距、顯示範圍及通過速度設定。按 **Tab** 可編輯動畫縮放、阻尼、音效，以及 CSV／B3D 的光照、第二組 UV 和標牌。請於 openBVE 測試副本的實際效果。

### 圖形設定

在「**編輯 → 偏好設定 → 圖形設定**」查看目前的顯示卡及圖形 API。預設為「自動」。Windows 可選 DirectX 12 或 Vulkan，Linux 可選 Vulkan，macOS 使用 Metal。切換後請儲存設定並重新啟動。「場景細節」提供 1.5、3 及 6 公里三種繪製距離，可在「疊加層」微調。

![Windows 支援 DLSS 版本的圖形設定](docs/graphics-zh.png)

預設使用原生解像度。啟用解像度提升後，可選「高畫質」、「平衡」或「高效能」。編輯本地網格及匯出 PNG 時維持原生解像度。

- **FSR 1.0** 會放大及銳化單一畫面。**FSR 3.1** 使用 [sp-fidelity 的 Rust／WGSL 移植版本](https://github.com/stevepryde/sp-fidelity)，結合前後畫格的資料重建影像。顯示卡須支援子群組運算及相應的紋理格式。DirectX 12 亦需要 Shader Model 6 和 DXC。如未能啟用，可改用 Vulkan 或 FSR 1.0。
- **DLSS 4.5 SR · M** 需要下方的特別編譯版本。三種畫質設定均會要求使用 NVIDIA 預設模型 M，驅動程式可能會覆寫此選擇。兩種時序解像度提升技術均使用鏡頭移動向量，移動中的物件或會留下殘影。
- **FSR 3.1 畫格生成** 是實驗功能，預設關閉。鏡頭移動時，程式會利用光流在兩個實際繪製的畫面之間插入一幀，介面會獨立繪製。此功能可配合原生解像度及各種放大模式使用，但會增加延遲，邊緣亦可能模糊。編輯、播放、載入或鏡頭跳轉時會暫停。現時未支援 NVIDIA 多畫格生成。

[RTX 5070 Ti 畫質及效能比較與測試步驟](docs/graphics-benchmark.md) · 在沙田站，原生解像度最快，DLSS 高畫質則最接近超取樣參考圖。兩個場景啟用畫格生成後，每秒輸出的畫格均減少。

<details>
<summary>於 x86-64 Windows 或 Linux 編譯支援 DLSS 的版本</summary>

需要相容的 RTX 顯示卡及 Vulkan。安裝 [NVIDIA SDK 310.5.3](https://github.com/NVIDIA/DLSS/tree/v310.5.3)、Vulkan SDK 及 libclang，設定 `DLSS_SDK` 與 `VULKAN_SDK` 至各自的根目錄。請參閱[編譯及發佈說明](https://docs.rs/crate/dlss_wgpu/4.0.0)及 NVIDIA 授權條款。

請使用 Python 3 執行以下指令。腳本會在 `target/ngx-preset-m` 準備 SDK 標頭檔及連結庫。若直接使用 Cargo 加上 `--features dlss` 編譯，則由驅動程式選擇預設模型。

```sh
python tools/dlss45.py build --locked --release -p bve-editor --features dlss
```

將 SDK 內的 `lib/Windows_x86_64/rel/nvngx_dlss.dll` 或 `lib/Linux_x86_64/rel/libnvidia-ngx-dlss.so.310.5.3` 放在執行檔旁。程式庫沒有附帶 NVIDIA 二進制檔案。這次只在 Windows 實測。

</details>

### 轉換舊版 BVE 路線

1. 開啟使用 `[Object]` 及 `[Railway]` 或 `[Track]` 的 `.rw` 路線，再選「檔案 → 轉換舊版 BVE 路線…」。亦可直接透過這項指令選取檔案。
2. 核對磁碟原檔的預覽、車站數目、缺少的物件檔及警告。未儲存的修改不會包括在內。
3. 按「另存新 CSV…」，選擇受保護的 UserData 以外可寫入的 `Railway/Route` 資料夾。請在 `Route` 同層保留對應的 `Object` 及 `Sound` 資料夾。轉換器只建立 UTF-8 路線副本，不會複製物件或音效或覆寫檔案。完成後重新開啟 CSV 核對場景。

MCP `convert_legacy_route` 使用 `path` 預覽，另加 `output_path` 才會建立新 CSV。這項功能適用於舊版 RW，不支援 BVE5 情境。原檔開首的路線簡介會轉成 CSV 註解，模擬器的路線選單不會顯示這段簡介。九廣東鐵 v2.5 測試載入 33.15 公里及 12 個車站。`Tr`、`Marker` 及 `Pattern` 保留原有指令，未有模擬。[openBVE 編輯功能差距](docs/openbve-compatibility.md) 列出可編輯的指令及預覽限制。

![九廣東鐵與 RW 轉換預覽](docs/legacy-route.png)

[舊版 Windows v4.2.1](https://github.com/EFour4/openbve-route-studio/releases/tag/v4.2.1) · [下一站廣播](#下一站廣播) · [MCP 實用範例](#mcp-實用範例)

[快速上手](#快速上手) · [路線編輯](#路線編輯) · [時間表與 AI 列車](#時間表與-ai-列車) · [主控台](#studio-主控台與終端機) · [MCP 設定](#連接-mcp-用戶端) · [編譯](#從原始碼編譯) · [驗證](#驗證) · [已知限制](#已知限制)

[![列車運行圖及 Studio 主控台](docs/m4_2_1-terminal-mcp-timetable.png)](docs/m4_2_1-terminal-mcp-timetable.png)

## 快速上手

1. 按上表選擇對應版本，解壓縮並啟動編輯器。路線、列車、物件和音效庫須另行準備。請保留路線套件原有的資料夾結構，方便編輯器尋找 `Railway/Object`、`Railway/Sound` 和 `Train`。
2. 選擇 **檔案 → 開啟路線…**，或將路線 `.csv` 檔拖進視窗。編輯器會先顯示線形和標記，再在背景載入模型及貼圖。主分支亦支援舊式 RW 路線。
3. 從上方工具列選擇車站，或輸入以米為單位的里程。點選場景物件，在右側的屬性檢視器查看來源檔、行號、原始指令和載入狀態。
4. 按 **Ctrl+S** 檢視差異。第一次試用時，建議選擇 **另存副本…**，並指定一個尚未建立的資料夾。詳情見[儲存與檔案保護](#儲存與檔案保護)。

按 **Ctrl+,** 開啟 **編輯 → 偏好設定**。在「介面」選擇繁體中文或 English，按需要將介面縮放調至系統 DPI 的 75% 至 200%，然後套用並儲存設定。Windows 的設定檔位於 `%APPDATA%\openBVE Studio\preferences.json`。

### 鏡頭及顯示

| 模式 | 操作 |
| --- | --- |
| 軌道跟隨 | 選擇軌道編號、里程及駕駛室或追蹤視角。選擇車站後，鏡頭會移至該站起點並選取車站標記。 |
| 自由飛行 | 按住滑鼠右鍵移動滑鼠環視，配合 **W/A/S/D** 移動，**Q/E** 下降或上升。滾輪調校飛行速度，範圍為 5 至 500 m/s。按住 **Shift** 可加速至四倍。 |
| 環繞 | 選取物件後按 **F** 聚焦，按住 **Alt** 拖曳滑鼠左鍵環視，滾輪縮放。 |
| 路線大綱 | 可查看所有項目，或按車站、信號機、軌道、牆身、自由物件等類別篩選。選取的物件會以黃色線框標示。 |

在 **路線佈局 → 疊加層 → 繪製距離** 調整第二行工具列的首個滑桿。預設距離為 3,000 米，可選範圍為 500 至 15,000 米。播放時沿用同一設定。時間表填滿工作區時會隱藏 3D 工具列。

## 版本進度

v4.2.1 改善了 Windows 短目錄名稱的處理。時間表的兩個班次選單會顯示 TrackFollowingObject（TFO）檔名。以[羅湖往金鐘的運行圖](docs/m4_2_1-timetable-cbtc-names.png)為例，選擇 **YH0147 · #4** 後，下方會顯示該班車的行車點。

| 里程碑 | 範圍 | 狀態 |
| --- | --- | --- |
| M1 | 路線語法及軌道幾何 | 已驗證 |
| M2 | 無損路線編輯、物件格式及網格操作 | 已驗證 |
| M3–M3.2.3 | 3D 視口、點選、路軌接縫、照明、路線瀏覽器及舊版 CSV 診斷 | 已驗證 |
| M4 | 物件擺放、信號、應答器資料及復原記錄 | 已驗證 |
| M4.1 | 編輯工作區、播放、匯入、樣條及列車運行 | 已驗證 |
| M4.2.1 | 共用剛性模型、彎軌預覽、道岔換軌、貼圖修復、時間表、診斷及 MCP | 已驗證 |
| [M5](#里程碑-5--編輯物件來源檔) | 在視口編輯網格、UV、法線、透明色及動畫，重新載入物件及透過 MCP 檢視物件 | 已在 Windows 驗證 |

[大圍](docs/m4_2_1-tmldn-taw.png) · [月台出口](docs/m4_2_1-tmldn-smooth-viaduct.png) · [跨河高架橋](docs/m4_2_1-tmldn-river.png) · [沙田站乘客資訊顯示屏](docs/m4_2_1-ver2022-sht-textures.png) · [落馬洲](docs/m4_2_1-ver2022-lmc.png) · [黃埔](docs/m4_2_1-kwun-tong.png)

## 里程碑 5 — 編輯物件來源檔

開啟路線並選取已擺放的模型，按 **Tab** 或在屬性檢視器選擇 **進入網格編輯 (Tab)**。鏡頭會切換至環繞模式，方便對照周圍景物。亦可從物件庫面板按 **進入網格編輯**。再按 **Tab** 返回路線。網格編輯可復原最近 64 步，與路線的復原記錄分開。每次連續拖曳算作一步。按 **Ctrl+Z** 復原，按 **Ctrl+Y** 重做。離開前如有尚未儲存的變更，可選擇繼續編輯或捨棄變更。

### 編輯靜態網格

![編輯沙田站站名牌並檢查 UV](docs/m5-tab-mesh-uv-editor.png)

1. 按 **1** 選頂點、**2** 選面或 **3** 選子網格。在視口點選或拖曳框選，按住 **Shift** 可增減選取項目。**Ctrl+A** 全選目前類型，**Alt+A** 清除選取，**F** 聚焦。macOS 的網格編輯快捷鍵使用 **Command** 代替 Ctrl。按 **W** 平移、**E** 旋轉或 **R** 縮放，再拖曳物件的彩色座標軸。按 **Esc** 取消操作。
2. 勾選 **顯示法線** 核對面的朝向。在 **面與法線** 翻轉面、重算法線或切換雙面設定（`AddFace2`／`Face2`）。在 **新增幾何圖形** 設定尺寸，加入長方體、平面或圓柱體。
3. 要細分直軌或牆身，先選取長條形的四邊形，再按 **沿 Z 軸細分**。例如把 **Z 最大間距** 設為 2.5 米，25 米長的面便會平分為十段，並自動計算新增頂點的 UV。設為 1 米則分成 25 段。
4. 在 **網格組材質** 輸入相對於模型的日間貼圖路徑並套用，亦可調整漫反射 RGBA、自發光 RGB、混合模式和光暈。點選貼圖上的像素，即可取其原始 RGB 值作為透明色鍵。按住 **Ctrl** 使用滾輪縮放，按住右鍵拖曳平移，拖曳預覽下緣調整高度。
5. 在 **UV 貼圖座標** 平移或縮放 UV，沿 X、Y 或 Z 軸作平面投影，或使用 **盒狀投影**。對照貼圖上的線框檢查結果。每個頂點只可儲存一組 UV，共用頂點以最後投影的面為準。

### 編輯動畫組件

![在沙田站預覽乘客資訊顯示屏的動畫狀態](docs/m5-animated-formula-editor.png)

開啟 `.animated` 物件，在 **動畫組件** 選取 `[Object]` 或 `[Include]` 區塊，拖曳平移軸改變位置。選取物件後可編輯狀態網格、更新間隔和函式。函式欄會顯示計算結果或錯誤位置。在測試台調整輸入值，指定預覽狀態或恢復自動選擇。**TrackFollower** 預覽假設軌道沿本地 +Z 軸直行。儲存前請套用修改或捨棄草稿。

### 選擇儲存方式

- **儲存物件**（**Ctrl+S**）會更新共用的物件檔。請先核對引用次數和檔案差異。編輯器會檢查檔案有否在外部變更，保留每個覆寫檔案的首份 `.bak` 備份，並在儲存後重新載入受影響的物件。
- **另存新物件…** 會寫入副本，編輯器繼續開啟原檔。靜態模型可選 CSV、B3D、OBJ 連 MTL 或文字 X。編輯二進制 X 模型後，請另選檔名儲存。輸出的 X 檔一律為文字格式。動畫組件沿用 `.animated` 格式。建議將工作副本存放在受保護的 `UserData` 以外。
- **另存為新物件並替換當前擺放…** 只適用於單一 `Track.FreeObj`。在路線的 Object 資料夾選擇未使用的檔名。編輯器會儲存物件、新增結構定義，並只修改該次擺放的引用。請另行儲存路線以保留變更。復原路線編輯時會還原引用，新物件檔仍會保留。

## 路線編輯

頂部頁籤可切換六個工作區。按 **T** 顯示或隱藏左側工具列。屬性檢視器的數值欄位可直接輸入或拖曳調整。標題列、工具列及路線大綱會以 `*`、檔案編號及名稱標示尚未儲存的檔案。

| 工作 | 操作 |
| --- | --- |
| 選取及變換 | **Q** 選取，**W** 平移，**E** 旋轉，**G** 沿軌滑動。拖曳彩色座標軸或圓環，按 **Esc** 取消。 |
| 方向和吸附 | 選擇軌道弦線或物件本地座標。距離步幅有 0.01、0.1、0.5 和 1 米，角度步幅有 1°、5° 和 15°。 |
| 複製及刪除 | **Ctrl+D** 在原位複製 `FreeObj`，再移動已選取的副本。**Delete** 刪除選取的 `FreeObj` 或應答器。 |
| 復原及重做 | **Ctrl+Z** 復原，**Ctrl+Y** 或 **Ctrl+Shift+Z** 重做。一次完整拖曳算一項操作，記憶體最多保留 64 項。 |

### 線形與換軌

點選路軌可編輯所在區塊，也可以輸入起訖里程。終點是恢復原有設定的首個區塊。紅色控制點調整曲線半徑，綠色調整坡度，藍色調整地面高度，金色菱形調整副軌。可在檢視器精確輸入超高及偏移量。編輯範圍達 75 米或以上時，預設會平滑過渡曲率和坡度。選擇 **在此軌道試乘**，設定大於零的巡航速度並開始播放，即可沿軌前進。

路軌、牆身和路基跨區塊共用原有模型，每個區塊沿所屬路軌兩端的三維弦線擺放。修改曲線後，可在「疊加層」啟用 **平滑直軌彎度預覽**。主軌 0 的模型須左右對稱，長度與區塊相符。頂點着色器只會移動現有頂點，因此僅在兩端設有頂點的模型仍會呈直線。點選判定、儲存的幾何資料及副軌均沿用弦線。

**建立道岔換軌**

1. 在主軌點選起始區塊，再點選前方至少 50 米處的目標副軌。
2. 在視口頂部調整起訖里程和目標軌道，沿綠色預覽帶檢查走線。
3. 套用後檢查接縫，尤其是軌道編號轉換或終止的位置。如有需要，按 **Ctrl+Z** 一次復原整項操作。

編輯器會以固定半徑的區塊近似平滑換軌曲線，調整副軌偏移量，再把沿線 `FreeObj` 的位置及角度換算至本地座標。由於原生區塊的弧長固定，不同半徑的軌道沿行車方向未必能逐點對齊。

### 物件、轉檔及連續樣條

- **物件庫面板** 可按編號或路徑搜尋已宣告的物件，亦可從 Object 物件庫登記新物件。拖曳轉台預覽以旋轉視角，滾輪縮放。擺放時以滾輪或 **[ / ]** 旋轉預覽物件，按住 **Shift** 拖曳調整偏移，連續點選路軌即可重複擺放。按 **Esc** 結束。
- **檔案 → 匯入／轉換 3D 物件…** 支援靜態 DirectX X、glTF/GLB、3DS、FBX、OBJ/MTL、USD、未加密的 OMSI O3D、CSV 及 B3D。選擇米、厘米或毫米，在[轉台](docs/m4_1-asset-importer.png)核對方向，再匯出至新的 B3D、CSV 或文字 X 物件套件。複雜的 FBX、USD 或 Blend 可透過偏好設定內的 Blender 路徑及命令列橋接匯入。轉檔保留靜態幾何及基礎色貼圖，骨架、動畫軌及完整 PBR 材質無法無損轉換。
- **OMSI O3D** 支援 v1 至 v3，以及檔頭金鑰欄為 `FF FF FF FF` 的未加密 v4、v5 和 v7。其他金鑰值（包括零）均會在讀取幾何資料前被拒絕。
- **O3D 自動轉檔** 預設啟用。按「瀏覽…」選取模型後，確認或修改建議的資料夾名稱，再選用 B3D 或 CSV。例如 `Sceneryobjects\kelvin1324\model\…` 內的 O3D，即使位於更深的子目錄，亦會建議使用 `kelvin1324`。MCP 以 `suggested_folder` 回傳建議名稱。若目的地已存在，請選用新名稱。若有 `UserData\LegacyContent\Railway\Object\<資料夾名稱>`，可選用該目錄。核對完整路徑後按「僅允許這次匯出」，即可建立物件資料夾並匯出模型及可用貼圖。取消則只保留預覽。MCP 無法代為確認。
- **連續樣條** 可點選兩個路軌區塊或輸入起訖里程。`FreeObj` 可設定間距、漸變偏移量及切線或弦線方向。`Wall` 和 `Dike` 採用左側定義，`Pole` 使用附加路軌數目為零的表格。套用前請先檢查現有的連續物件，以免重疊。
- 放樣工具提供五款預設截面，也接受 `-2,0;2,0;2,-0.3;-2,-0.3` 等自訂座標對。開啟即時預覽後才套用，可沿軌匯出分段物件。復原路線變更時，已匯出的物件套件仍會保留在磁碟上。

### 信號、應答器及動畫

選擇 **新增 → 應答器** 後點選路軌，指定應答器里程。原生應答器以軌道 0 為基準。啟用「閉塞區間分色」及信號圖層，可查看各區間及連線。選擇閉塞區間或 `SigF` 可即時預覽信號燈號。預覽狀態不會寫入路線或復原記錄。

應答器的有符號十進制、無符號十進制、十六進制和 32 個位元按鈕會同步更新。例如，只開啟第 31 位會得到 `0x80000000`，即 −2147483648。以下 JSON 僅供示範，實際位元分配須依照所用列車插件的規格。

```json
[
  {"name":"Speed (km/h)", "lsb":0, "msb":7, "scale":0.5},
  {"name":"Distance (m)", "lsb":8, "msb":23, "offset":-100},
  {"name":"PSD", "lsb":31, "msb":31, "labels":{"0":"Closed", "1":"Open"}}
]
```

位元編號由 0 至 31，範圍包括兩端，各欄位不可重疊。顯示值為 `原始值 × scale + offset`，比例和偏移量預設為 1 和 0。未分配的位元會保留原值。

選取動畫物件或開啟轉台，可獨立測試車門、幕門及顯示屏換頁。手動輸入優先，重設個別欄位後會恢復模擬數值。自動車門會參考同一軌道上 325 米範圍內的車站停車時間及 AI 列車停站狀態。

## 時間表與 AI 列車

時間表預設填滿中央工作區。選擇 **切換為浮動視窗** 可同時查看 3D 路線，選擇 **填滿工作區** 可停靠回原位。拖曳分隔線改變運行圖和表格的高度。按住 **Ctrl** 滾動滑鼠滾輪縮放，拖曳座標軸調整比例，以中鍵或右鍵拖曳平移。

- **行車時間表** 接受 `HH:MM:SS` 及路線慣用的時間格式，精確至秒。`18.5930` 加 45 秒會變成 `19.0015`。通宵班次可輸入 24 或以上的小時數。可平移整個班次、連動後續車站時間或按限速估算行車時間。紅色行車時間表示時間表或速度有衝突。按 **↗** 跳到該站，時鐘會設於到站前 15 秒。
- **前車跟馳** 可編輯 `Train.Folder`、`Train.Interval` 和 `Track.PreTrain`。輸入正負秒數可產生前車行車點。預覽會按照前車位置更新閉塞區間佔用狀態。班距檢查以相距 25 米及 60 秒內的行車點作估算。
- **沿線 AI 列車** 可載入路線引用的 [TrackFollowingObject XML](https://openbve-project.net/documentation_hugo/en/routes/xml/trackfollowingobject.html)。點選運行線或從[班次選單](docs/m4_2_1-timetable-tfo-selector.png)選車，再編輯編組、軌道、方向、停站時間、速度和加減速。兩個選單均顯示不連副檔名的 XML 檔名，並以編號區分同檔班次。將游標移至項目上，可查看路線引用。
- **套用 XML 及路線引用** 會產生有版本編號的 UTF-8 XML，並在同一項操作更新路線引用。原檔內的其他班次會保留。完成檢視並儲存後才寫入新 XML。
- **[停車標與時間表貼圖](docs/m4_2_1-timetable-tfo-stops.png)** 可編輯 `Track.Stop` 各欄位及預覽日夜貼圖。將游標移到項目上可查看原始 CSV 指令。

展開狀態列上方的「動畫與行車模擬台」，或按 **空白鍵** 播放和暫停。播放速度可選 0.25、1、2、5、10 或 30 倍。時鐘預設採用首站的到站或開車時間，缺少資料時採用 18:27:08。列車按各段加速、巡航及制動設定行駛，車身尺寸取自 `train.dat` 和 `extensions.cfg`。缺少車身資料時會以簡化模型代替。

### 下一站廣播

重新編譯的 v4.2.1 在 **時間表與 AI 列車** 加入第五個頁籤 **下一站廣播**。如找不到此頁籤，請更新執行檔或[從原始碼編譯](#從原始碼編譯)。本頁編輯生效中的 `Track.Announce` 和 `Track.AnnounceAll`。已註解的指令會保留原文。車站到站及開車音效則在行車時間表內設定。編輯器只修改音檔引用及觸發位置，請在 openBVE 內試聽。

以東鐵綫 TGMT-EX 落馬洲往紅磡（`ver2022 R.csv`）為例，主檔內的 `.announce` 指令均已註解。實際生效的廣播由 `$Include` 從 `RInfo_LMC-HUH2.csv` 載入。可用 `list_announcements` 查閱每則廣播的來源檔案及行號。

1. 按 **新增廣播** 或選擇現有廣播，指定 **下一站** 及 **提前距離**。例如，車站里程為 27,000 米，提前 300 米即在 26,700 米觸發廣播。也可選擇 **指定里程** 或 **使用鏡頭里程**。
2. 按 **選取廣播音檔…**，或輸入相對於 `Railway/Sound` 的路徑。**基準速度** 以 km/h 為單位，設為零即可保持音調不變。新增時勾選 **全列車廂** 可建立 `AnnounceAll` 指令。編輯已有廣播時會沿用原有指令類型。
3. 按 **在 3D 視口定位** 核對位置，再選擇 **插入廣播**、**套用變更** 或 **刪除廣播**。**重設草稿** 會放棄尚未套用的內容。套用後可透過路線的復原記錄回復變更。按 **Ctrl+S** 檢視差異後才儲存。

## 儲存與檔案保護

編輯器不會自動儲存路線。**Ctrl+S** 會顯示已修改的原始行及新增的列車 XML 引用。

- **另存副本** 會在新資料夾內保留主路線、已載入的引用檔及引用的 TFO XML 的相對路徑。物件、列車和音效庫沿用原來位置。路線資料夾以外的引用檔須另行處理。圖形介面預設會開啟副本並建立新的復原記錄，取消「儲存後立即切換至此副本繼續編輯」即可留在原文件。
- **原檔儲存** 前會檢查檔案有否被外部程式更改，以及原有編碼能否表示修改後的文字。預設會保留首次儲存時的 `.bak` 備份。程式在同一資料夾建立暫存檔，再逐一取代原檔。每個檔案可獨立完成原子取代，多檔儲存途中如發生磁碟錯誤，餘下檔案可能仍未儲存。
- **UserData 保護** 預設涵蓋 `F:\openBVE UserData` 和 `F:\openBVE\UserData`。圖形介面可授權一次解鎖並備份，偏好設定仍保持鎖定。MCP 只可在兩個受保護目錄以外另存新副本。
- 編輯時保留原有編碼、註解、條件指令及未改動的欄位。搬移指令時，編輯器會在主檔寫入完整的 Track 指令。同一來源被展開多次時，編輯器會拒絕搬移。`Limit`、`Stop` 和 `Sta` 的額外姿態會儲存在相鄰的 `;@studio-pose` 註解內，openBVE 會忽略這項編輯器資料。

## Studio 主控台與終端機

**Ctrl+Shift+L** 或 **視窗 → Studio 主控台** 可開啟底部面板，拖曳上緣調整高度。主控台可與[完整時間表](docs/m4_2_1-terminal-mcp-timetable.png)同時顯示。

- **即時日誌** 顯示最近 4,096 筆記錄，可按嚴重程度或子系統篩選、搜尋文字及複製篩選結果。「清除」只會清空目前的檢視。按來源連結可檢視對應行，有里程資料時會一併移動鏡頭。原始行如已改動，介面會提示你。
- **Studio 指令台** 接受下表的編輯器指令。按 **Tab** 補全指令，按 **↑/↓** 翻查記錄。含空格的路徑請用雙引號括起。

| 工作 | 指令 |
| --- | --- |
| 說明及診斷 | `help`、`status`、`warnings [limit]`、`inspect-block 27000` |
| 載入路線 | `open "F:\Routes\My Route.csv"`、`reload` |
| 鏡頭及選取 | `tp 27000 [rail]`、`station SHT`、`select FreeObj 123` |
| 模擬 | `set-time 10:54:42`、`play`、`pause` |
| 擷取及復原 | `snap "F:\Screenshots\SHT.png"`、`undo`、`redo` |

里程以米為單位，方括號代表可選參數。`select` 使用 `inspect-block` 列出的場景物件編號。儲存 PNG 時，請在現有資料夾指定未使用的檔名。

**F12**、**Ctrl + 反引號** 或 **視窗 → 終端機** 會在目前路線的目錄開啟獨立終端機。未開啟路線時使用編輯器的工作目錄。Windows 使用命令提示字元，macOS 使用「終端機」，Linux 使用已安裝的終端機程式。兩個 Unix 系統均使用 `/bin/bash`。

啟動訊息會列出路線、里程和 MCP 狀態。輸入 `studio help` 可列出編輯器指令。以東鐵線為例，`studio station SHT` 聚焦沙田站，`studio tp 27000` 跳至 27 公里，`studio status` 顯示即時選取、鏡頭及載入狀態。終端機只連接開啟它的編輯器，毋須啟用 MCP。重新啟動編輯器後請另開終端機。

其他輸入由系統殼層執行。MCP 和 Studio 指令台均無法啟動系統殼層。UserData 唯讀保護只適用於編輯器內的寫入操作，在 CMD 或 Bash 自行執行的程式仍可修改檔案。

### 日誌及診斷報告

圖形介面、無視窗檢查和獨立 MCP 工作區均以 UTC 時間記錄事件。預設同時寫入 `session-YYYYMMDD-HHMMSS.log` 及 `latest.log`，保留最近十次自動命名的工作階段。編輯器依次查看 `APPDATA`、`XDG_STATE_HOME` 和 `HOME`，將日誌存放在首個已設定目錄下的 `openBVE Studio/logs`。三者均未設定時，則使用系統臨時目錄下的同名資料夾。

「說明」、「偏好設定 → 系統與 MCP」和「Studio 主控台」均提供 **開啟日誌檔** 和 **複製診斷報告**。報告包括本機路徑、啟動環境、GPU 資料及最多 100 筆近期記錄，分享前請先核對內容。

```powershell
.\target\release\bve-editor.exe --log-level debug --log-file ".\target\studio.log"
```

`--log-file` 會在指定檔案末端加入記錄，並在同一目錄建立新的 `latest.log`。請將 `latest.log` 和 `session-…` 格式的檔名留作系統使用。其他自訂檔名不受自動清理影響。預設層級為 `info`，亦可選擇 `trace`、`debug`、`warn` 或 `error`。警告及錯誤會立即寫入。即時橋接的代理程式預設沿用圖形介面的日誌，亦可另行指定路徑。

## 連接 MCP 用戶端

用戶端透過 [MCP 標準輸入及輸出](https://modelcontextprotocol.io/specification/2024-11-05/basic/transports)啟動編輯器。每行 UTF-8 標準輸出均為一則 JSON-RPC 訊息。支援 [2025-03-26](https://modelcontextprotocol.io/specification/2025-03-26/basic/lifecycle) 及 2024-11-05 版本。完成 `initialize` 後，先傳送 `notifications/initialized`，才列出工具或讀取資源。

| 模式 | 設定及用途 |
| --- | --- |
| 獨立工作區 | 使用 `--mcp`。可加上 `--route` 及 CSV 絕對路徑，在啟動時載入路線。需要支援 wgpu 的顯示卡或軟件配接器。搜尋物件及擷取畫面會等候解碼完成。關閉標準輸入即可結束工作階段。 |
| 即時桌面橋接 | 在編輯器選擇 **編輯 → 偏好設定 → 系統與 MCP → 啟用即時 MCP 橋接**，用戶端使用 `--mcp --connect-gui`。工具直接操作已開啟的路線、鏡頭和復原記錄。 |

橋接預設使用 `127.0.0.1:19527`。如要更改連接埠，在偏好設定指定新號碼，並在用戶端參數加入例如 `"--mcp-port", "19528"`。程式只儲存連接埠號碼，每次啟動均預設關閉橋接。啟用期間，同一部電腦上的其他程式也可發出編輯請求。請只在可信任的電腦使用，完成後關閉。此連接埠供本機代理程式通訊，請設定用戶端啟動執行檔。

### Codex

在 [Codex](https://developers.openai.com/codex/mcp/) 的 `~/.codex/config.toml` 加入以下設定。

```toml
[mcp_servers.openbve]
command = 'F:\openBVE\target\release\bve-editor.exe'
args = ["--mcp", "--connect-gui"]
startup_timeout_sec = 60
tool_timeout_sec = 240
```

### Claude Code 及 Cursor

[Claude Code](https://code.claude.com/docs/en/mcp) 使用 `.mcp.json`，[Cursor](https://cursor.com/docs/context/mcp) 使用 `.cursor/mcp.json`。

```json
{
  "mcpServers": {
    "openbve": {
      "command": "F:\\openBVE\\target\\release\\bve-editor.exe",
      "args": ["--mcp", "--connect-gui"]
    }
  }
}
```

請將 `command` 改為實際的執行檔路徑。若使用獨立工作區，將 `args` 改為 `["--mcp"]` 或 `["--mcp", "--route", "F:/Routes/demo.csv"]`。

### 工具及資源

目前工作區提供 **48 個工具及六項資源**。資源 URI 包括 `bve://logs/latest`、`bve://route/summary`、`bve://route/warnings`、`bve://route/stations`、`bve://editor/selection` 和 `bve://asset/reload`。

要接收物件變更通知，請連接圖形介面橋接，以 `{"uri":"bve://asset/reload"}` 為參數發送 `resources/subscribe`。收到 `notifications/resources/updated` 後，以相同 URI 呼叫 `resources/read`，取得最新修訂編號、儲存路徑和受影響的物件數目。請在圖形介面編輯網格和動畫組件。MCP 用戶端可透過 `inspect_asset_mesh` 檢視內容。

| 工具 | 參數及結果 |
| --- | --- |
| `get_editor_status`、`open_route`、`reload` | 查看選取項目、鏡頭、GPU 和載入進度。以 `path` 開啟路線。如有未儲存的變更，編輯器會拒絕開啟或重新載入路線。 |
| `get_recent_logs`、`list_route_warnings` | 可用 `limit` 限制筆數。日誌另支援 `level` 和 `keyword`。 |
| `get_diagnostics`、`jump_to_source` | 取得診斷報告，或用已載入的來源檔路徑 `file` 及由 1 起算的行號 `line` 定位。 |
| `get_route_settings`、`edit_route_settings` | 查看路線單位、軌距、區塊長度、超高及閉塞區間模式、光照、物件顯示模式、路軌音效對照及信號限速。後三項請用 `edit_route_command` 修改。可修改軌距、區塊長度、模式及光照。 |
| `query_track_frame`、`teleport_camera` | 以 `track_pos` 指定里程。查詢傳回原生左手座標系的 `f64` 位置及方向、半徑、坡度、超高和有效軌道。移動鏡頭時可指定 `rail`。 |
| `inspect_block_entities` | 傳入 `start_m` 及 `end_m`，列出該範圍內的場景物件和來源指令，範圍包括兩端。 |
| `select_entity`、`clear_selection`、`pick_viewport` | 用 `id` 選取場景物件、取消選取，或以 `x`、`y`、`width` 和 `height` 指定視口像素。點選空白處會取消選取。 |
| `set_camera` | `mode` 支援 `free`、`orbit`、`cab`、`chase`、`focus`（聚焦選取項目）或 `station`（按站名定位）。自由飛行及環繞模式採用原生左手座標系，位置以米計，角度以度計。 |
| `configure_view`、`configure_workspace` | 調整 `upscaling`（native、fsr（3.1）、fsr1、dlss）、`quality`（quality、balanced、performance）、`frame_gen`、繪製距離、曝光、疊加層及圖層，或切換工作區、時間表頁籤、主控台、吸附及路線大綱設定。變更只套用至本次工作階段。 |
| `set_playback`、`animation_bench`、`preview_signal` | 設定時間、播放狀態、速度或車門，調整所選動畫的輸入值，或在指定 `section` 預覽信號燈號 `aspect`。閉塞區間編號由零起算，燈號設為零可重設預覽。 |
| `get_timetable`、`edit_timetable` | 查看時間表、停車位置、列車指令及班次。`edits` 陣列內的修改可一次套用和復原。 |
| `edit_train_service` | 新增、更新或複製 TFO 班次。`remove_reference` 會移除整項 XML 引用，連同該引用下的所有班次。 |
| `inspect_asset_mesh` | 指定物件路徑 `path` 或場景物件編號 `id`。兩者均省略時會檢視正在編輯的草稿或目前選取的物件。網格資料包括幾何、材質、來源行號及透明色鍵。動畫則傳回組件摘要。 |
| `search_assets` | 用 `keyword`、`missing_only` 及 `limit` 篩選已載入或缺少的網格和貼圖。 |
| `list_object_declarations`、`register_object` | 以 `kind` 及 `keyword` 篩選結構宣告，用 `offset` 和 `limit` 分頁，或以現有物件庫的相對路徑 `path` 登記新 FreeObj。 |
| `preview_object_import` | 查看靜態模型資料。即時橋接另開臨時轉台預覽，亦可要求傳回 CSV 或 B3D 文字。 |
| `convert_object_pack` | 轉換模型後重新解析以作核對。指定 `output_dir` 即會建立新套件，內含 `model.b3d` 或 `model.csv` 及相關貼圖。 |
| `list_route_commands`、`edit_route_command` | 列出宣告及欄位，以 `kind` 新增或以 `node_id` 更新及刪除。分別提供 `indices` 及 `arguments`。 |
| `edit_companion_fields` | 提供 `format` 及 `source` 列出欄位，加入 `index` 及 `value` 取得修改後的文字。工具不會讀寫檔案。 |
| `list_track_tools`、`edit_track_command` | 列出可用指令和欄位。用 `kind` 和 `track_pos` 插入指令，或用 `node_id` 更新、複製或刪除指令。 |
| `edit_alignment`、`create_crossover` | 按完整區塊調整線形，或建立連往 `target_rail` 的渡線。 |
| `edit_spline_run` | 預覽或套用整段 FreeObj、Wall、Dike、Pole 或 Rail。放樣模式會傳回各段的局部網格預覽。 |
| `capture_viewport_png` | 擷取目前視角，或提供 `track_pos` 及可選的 `rail` 指定駕駛室視角。`width` 和 `height` 各為 1 至 4,096 像素。以新檔案路徑 `path` 儲存完整 PNG。省略路徑時傳回最大 480×270 的 Base64 PNG 縮圖。設定 `thumbnail` 為 `true` 可同時取得兩者。 |
| `decode_or_pack_beacon` | 輸入 32 位元 `payload`。可提供 `schema` 陣列定義欄位，並以 `values` 物件按欄位名稱指定寫入的數值。 |
| `list_announcements`、`edit_announcement` | 列出或編輯[沿線廣播](#下一站廣播)，預設只預覽差異。 |
| `apply_route_cst_edit`、`undo`、`redo` | 預覽 Track 指令數值欄位的修改，或將變更加入共用的復原記錄。 |
| `review_changes`、`save_route_copy` | 檢視尚未儲存的差異和附屬檔案名稱。`path` 必須指向 UserData 保護範圍外的新資料夾。引用檔和相關 TFO XML 須位於路線套件內。 |

用戶端可透過 `tools/list` 查詢所安裝版本的工具參數。即時橋接擷取畫面前，請等候 `route.streaming` 變為 `false`。日誌、警告及物件搜尋預設最多傳回 100 筆，可用 `limit` 提高至 4,096 筆。

### 預覽及套用路線修改

先以 `inspect_block_entities` 查詢一小段路線，從 `commands` 選取指令的 `node_id`。它與場景物件的 `id` 用途不同。參數索引由 0 起算，`Curve` 的首個參數是半徑。以下是 `tools/call` 的參數範例，請替換為目前文件內的節點編號。

```json
{"name":"apply_route_cst_edit","arguments":{"node_id":17,"argument_index":0,"value":400,"dry_run":true}}
```

核對差異後，將 `dry_run` 改為 `false` 再次呼叫，變更會套用至記憶體內的路線。可按 **Ctrl+Z** 或呼叫 `undo` 復原。請先完成檢視器、列車班次及廣播的編輯，再以 `review_changes` 檢視所有變更。只有明確呼叫 `save_route_copy` 才會將路線寫入新資料夾，現有文件和原檔會保留。

MCP 無法執行系統指令、啟動 Blender、解除 UserData 保護、任意寫入檔案或覆寫路線。除了另存路線副本，亦可明確指定在 UserData 保護範圍外儲存新的視口 PNG 或物件套件。編輯器會自行管理日誌和臨時預覽檔案。透過 MCP 調整視圖或工作區時，程式不會自動儲存圖形介面的偏好設定。

新增廣播時，可用 `station` 指定站名及用 `before_m` 指定提前距離，或直接用 `track_pos` 指定絕對里程。請將以下範例的 `sound` 換成 `Railway/Sound` 內音檔的相對路徑。`speed_kph` 用於設定基準速度，`all_cars` 只在新增廣播時使用。

```json
{"name":"edit_announcement","arguments":{"action":"insert","station":"SHT","before_m":300,"sound":"announcements/SHT.wav","speed_kph":0,"all_cars":true,"dry_run":true}}
```

`list_announcements` 會列出每則廣播的 `node_id`、`sound`、`track_pos`、`speed_kph`、`all_cars` 及 `next_station`。更新或刪除時，將 `action` 設為 `update` 或 `delete`，並提供廣播的 `node_id`。預設只預覽差異，核對後才將 `dry_run` 設為 `false`。移動廣播後，請重新查詢最新的節點編號。

### MCP 實用範例

以下每個範例均為一次 `tools/call` 請求的 `params` 物件。請按實際路線替換範例中的路徑、編號和里程。路線修改預設只供預覽，鏡頭、播放和工作區設定則即時生效。匯出的物件套件並不屬於路線的復原記錄。

**1. 時間表**

先用 `get_timetable` 查閱車站次序。以下範例由第三站起，將到站和開車時間延後 45 秒。其他批次操作包括 `estimate` 和 `generate_pretrain`。可用 `kind` 和 `action` 新增、更新或刪除個別 `station`、`stop`、`pretrain`、`interval`、`folder`、`day` 或 `night` 項目。更新指定的行車間隔時，除 `node_id` 外，另提供由零起算的 `interval_index`。

```json
{"name":"edit_timetable","arguments":{"edits":[{"action":"shift","start_index":2,"seconds":45}],"dry_run":true}}
```

**2. AI 列車**

從 `get_timetable` 選取由零起算的 `service_index`。以下範例複製班次並更改出現時間，保留原有編組及行車點。若提供 `service.stops` 陣列，程式會替換整份行車點清單。如要修改共用 XML 檔內的單一班次，請用 `update`。

```json
{"name":"edit_train_service","arguments":{"action":"duplicate","service_index":0,"service":{"start":"10:42:30"},"dry_run":true}}
```

**3. 物件匯入及匯出**

以下範例轉換未加密的 OMSI O3D 模型，再重新解析輸出以作核對。`units` 可選 `m`、`cm` 或 `mm`，需要額外反轉 Z 軸時才使用 `flip_z`。`mesh_format` 預設為 `b3d`，亦可選 `csv`。省略 `output_dir` 可取得最多 512 KiB 的 `mesh_text`，超出上限時會傳回 `inline_limit_exceeded`。如需連同貼圖匯出套件，請加入 `"output_dir":"F:/Models/ShelterPack"`。上層資料夾必須已存在，套件資料夾則必須是新建的。如只想檢視靜態 3DS 等模型，可使用 `preview_object_import`。

```json
{"name":"convert_object_pack","arguments":{"path":"F:/Models/shelter.o3d","units":"m","mesh_format":"b3d"}}
```

**4. 擺放物件**

用 `list_object_declarations` 找出 FreeObj 編號。若模型已放在 `Railway/Object` 但尚未登記，先以 `register_object` 套用登記。以下範例將物件放在軌道 0 右方 2 米，偏航角為 20°。用 `list_track_tools` 查看其他欄位，套用後以 `inspect_block_entities` 找出新節點。

```json
{"name":"edit_track_command","arguments":{"action":"insert","kind":"FreeObj","track_pos":25,"fields":{"rail":0,"structure":7,"x":2,"yaw":20},"dry_run":true}}
```

**5. 動畫**

暫停在指定時間，打開車門，再呼叫 `capture_viewport_png`。將 `doors` 改為 `auto` 即可恢復按時間表開關車門。若要測試個別動畫物件，選取物件後以空白參數呼叫 `animation_bench`，再按傳回的 `names` 設定 `variables`。將 `reset` 設為 `true` 可取消手動覆蓋。只有即時圖形介面會推進播放時間，獨立工作區只繪製指定時刻的靜態畫面。

```json
{"name":"set_playback","arguments":{"time":"10:54:42","playing":false,"doors":"open","speed_kph":0}}
```

**6. 路線設定**

先以 `get_route_settings` 查看現有設定。以下範例預覽 1,435 毫米軌距及帶正負號的超高。其他設定包括 `block_length_m`、`simplified_sections`、以 RGB 數值表示的 `ambient` 和 `diffuse`，以及按俯仰角、偏航角順序排列的 `light_direction`（度）。

```json
{"name":"edit_route_settings","arguments":{"gauge_mm":1435,"signed_cant":true,"dry_run":true}}
```

**7. 線形過渡**

起訖里程須對齊路線區塊邊界。若每區塊長 25 米，以下範例會預覽四個區塊，曲線半徑為 300 米、超高為 20 毫米、坡度為 5‰。如需直接轉換，將 `hard` 設為 `true`。建立渡線前，先用 `query_track_frame` 核對軌道編號，再以 `start_m`、`end_m` 及有效副軌的 `target_rail` 呼叫 `create_crossover`。

```json
{"name":"edit_alignment","arguments":{"start_m":25,"end_m":125,"radius":300,"cant":20,"pitch":5,"hard":false,"dry_run":true}}
```

**8. 樣條放置及放樣**

以下範例每隔 5 米放置一個 FreeObj，橫向偏移量逐步增加。放置 Wall、Dike、Pole 或 Rail 時，須提供相應的 `structure_id`。只有 FreeObj 和 Pole 可設定 `step_m`。放樣只供預覽，請將 `kind` 設為 `loft`，省略 `structure_id`，並在 `profile` 選用 `box`、`trough`、`barrier`、`slab`、`platform` 或以分號分隔的 3 至 64 組 `x,y` 座標。每次預覽上限為 2,000 米和 512 段。指定 `mesh_format` 可取得各段的局部網格文字，合計最多 512 KiB。

```json
{"name":"edit_spline_run","arguments":{"kind":"freeobj","start_m":25,"end_m":125,"rail":0,"structure_id":7,"step_m":5,"x0":2,"x1":3,"tangent":true,"dry_run":true}}
```

## 從原始碼編譯

Windows 需要 Rust 1.96 或以上穩定版（MSVC 目標）、已安裝「使用 C++ 的桌面開發」的 Visual Studio Build Tools，以及最新的顯示卡驅動程式。編輯器和 GPU 測試需要 wgpu 配接器。系統若缺少「微軟正黑體」，請安裝 Windows 繁體中文補充字型。

在專案根目錄開啟 PowerShell。首兩行用於編譯及啟動編輯器。第三行是獨立的無視窗檢查，請先將範例路徑換成自己的 CSV 路線。

```powershell
cargo build --release --locked
cargo run --release -p bve-editor
cargo run --release -p bve-editor -- --route "path/to/route.csv" --headless-check
```

Windows 可能會阻止 Cargo 取代正在執行的檔案，重新編譯前請先關閉 `target\release\bve-editor.exe`。

### 工作區架構

| 模組 | 職責 |
| --- | --- |
| [bve-core](crates/bve-core/) | 保留原文的具體語法樹（CST）、編碼、物件表、軌道幾何和區塊積分 |
| [bve-formats](crates/bve-formats/) | MeshBuilder CSV、B3D、OBJ/MTL、動畫組件及公式、透明色處理 |
| [bve-fidelity](crates/bve-fidelity/) | FSR 3.1 時序解像度提升及光流畫格生成 |
| [bve-mesh-ops](crates/bve-mesh-ops/) | 網格變換、法線、UV、截面及沿軌放樣 |
| [bve-editor](crates/bve-editor/) | eframe/egui 工作區、wgpu 視口、背景載入、CPU 點選、復原記錄、日誌及 MCP |

路線和物件沿用 openBVE 原生左手座標系，X 正方向向右，Y 向上，Z 沿軌向前。積分和世界座標採用 `f64`。送往 GPU 前先扣除鏡頭位置，再轉換至右手座標系及 `f32`，減少長途路線的抖動。CST 保留原有編碼、換行、註解、`$Include`、條件指令及未支援的指令。

## 驗證

**主分支 · 2026 年 12 月 17 日**。Windows 工作區測試通過 537 項，預設略過八項。另透過標準輸入輸出及圖形介面橋接分別發出 229 及 228 個 MCP 請求，涵蓋全部 48 個工具及六項資源。使用 RTX 5070 Ti 載入九廣東鐵 v2.5 的全部 181 個物件檔，沒有 wgpu 驗證錯誤。工作室在 9.7 及 32.6 公里處分別比較 RW 原檔與匯出 CSV，兩者軌道位置、方向及 1280 × 720 PNG 截圖均完全相同。發佈路線前請另在 openBVE 實測。

**里程碑 5** 在 Windows 使用 RTX 5070 Ti 及 Vulkan 驗證。工作區有 498 項測試通過，預設略過五項測試或範例。另行執行的 MCP 測試透過標準輸入輸出及圖形介面橋接分別發出 160 個請求，涵蓋全部 44 個工具及六項資源。外置 Studio 指令及兩張沙田站截圖測試亦已通過。

測試在臨時路線實際操作 Tab、三種變換、Esc 取消、貼圖取色、復原及重做，逐像素核對畫面，並驗證 CSV、B3D 儲存及單一擺放替換。動畫測試涵蓋公式錯誤、來源編碼及逐位元組復原。東鐵線、屯馬線及觀塘線唯讀檢查均通過，wgpu 驗證錯誤為零。觀塘線錄得 17 項資源載入警告，包括缺少原始貼圖。

將 `BVE_EAST` 設為東鐵線 ver2022 R 路線，`BVE_SMOKE_EXE` 設為編譯後的編輯器。執行 `cargo test -p bve-editor --lib capture_m5 -- --ignored` 產生兩張沙田站截圖。執行 `cargo test -p bve-editor --lib external_studio_commands -- --ignored` 可驗證終端機用戶端，測試不會開啟系統殼層。

2026 年 12 月 17 日使用 Rust 1.98.1 在 Windows 驗證 v4.2.1。**468 項測試通過，零失敗**，預設略過三項。另行執行的 MCP 橋接測試及 22 班車 CBTC 路線截圖測試均已通過。餘下一項為放樣範例。格式、Clippy、文件和發行版編譯均已通過。

v4.2.1 的 [MCP 測試程式](crates/bve-editor/tests/mcp_smoke.py) 透過標準輸入輸出及獨立的圖形介面橋接測試了當時全部 43 個工具及五項資源，並確認無法覆寫已有目錄。另以羅湖往金鐘 CBTC 路線測試「另存新檔」，在新程序重新開啟副本，核對廣播、沙田站停站時間、AI 列車出現時間和環境光。22 班車均與編輯後的資料相符，原有 132 個 CSV 及 XML 檔案的 SHA-256 均沒有改變。

透過 MCP 抽查 120 個 OMSI 2 模型，成功匯入 114 個，另外六個加密 O3D 檔案被拒絕。另將五個未加密 O3D 模型分別轉換為 CSV 和 B3D，重新解析後確認沒有缺失貼圖。發行版不包含遊戲素材。

以下兩項 MCP 測試需先編譯編輯器及安裝 Python 3。

```powershell
cargo build --release --locked -p bve-editor
$env:BVE_SMOKE_EXE = (Resolve-Path target/release/bve-editor.exe).Path
python crates/bve-editor/tests/mcp_smoke.py $env:BVE_SMOKE_EXE
cargo test -p bve-editor --lib all_tools_over_gui_bridge -- --ignored --nocapture
```

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
$env:RUSTDOCFLAGS = '-D warnings'
cargo doc --workspace --no-deps
cargo build --release --locked -p bve-editor
```

- 執行 `cargo test -p bve-editor --test mcp_stdio`，檢查實際執行檔的 JSON-RPC 交握、資源、路線修改、另存副本、復原及擷取畫面。
- 執行 `cargo test -p bve-editor --lib repl_and_gui_dispatch_share_history`，檢查 Studio 指令台及即時橋接是否共用復原記錄。自動測試會檢查終端機快捷鍵，另可執行上述 `external_studio_commands` 測試驗證用戶端。若要手動檢查 Windows 終端機，請在編輯器按 **F12**，確認命令提示字元另開視窗。
- 將 `BVE_EAST_RAIL_ROUTE` 設為 2024 TGMT-EX 羅湖往金鐘路線的 `東鐵線南行 (羅湖→金鐘).csv` 完整路徑，可加入記憶體內的道岔測試。測試會調整 22,675 至 22,750 米的一段路軌，重建場景、核對 `FreeObj` 數量，然後復原。
- 另一次[唯讀路線庫檢查](README.md#m323--legacy-csv-loading-and-diagnostics)載入並積分了 562 個 CSV 檔，包括獨立片段。主檔及引用檔的 1,341 次逐位元組比較全部相符，剖析器共列出 22,381 項警告。可使用[唯讀診斷工具](crates/bve-core/examples/smoke_real_route.rs)檢查個別套件。

```powershell
cargo run -p bve-core --example smoke_real_route -- "F:\Routes\demo.csv"
```

### 實際路線測試

以下是發行版 `--headless-check` 的記錄。測試使用 NVIDIA GeForce RTX 5070 Ti、Vulkan、1600×900 畫面及 3,000 米繪製距離。四次測試的排程工作均全部完成，物件載入失敗、貼圖解碼失敗及 wgpu 驗證錯誤均為零。路線診斷包括已保留在 CST 內的未支援指令。

| 路線 | 已完成工作 | 已上載貼圖 | TFO 班次 | 路線診斷 | 啟動時間 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 東鐵綫落馬洲往紅磡 ver2022 R | 1,381 / 1,381 | 4,279 | 19 | 247 | 123.3 ms |
| 東鐵綫羅湖往金鐘 CBTC | 1,471 / 1,471 | 3,835 | 22 | 257 | 128.8 ms |
| 屯馬綫 TMLDN 20144 | 2,957 / 2,957 | 7,581 | 36 | 505 | 312.6 ms |
| 觀塘綫（2016） | 324 / 324 | 986 | 0 | 205 | 32.5 ms |

啟動時間由 GPU 初始化完成後開始計算，包括剖析路線、建立場景及繪製第一幀線形。背景載入會繼續進行。TMLDN 的啟動時間超出 200 ms 目標。班次數目取自獨立的時間表截圖測試。觀塘綫的 C-Train 模型另有 17 個貼圖引用在套件中找不到對應檔案，載入器會保留診斷訊息。

### 重現截圖及效能數據

將下列環境變數設為相應路線的完整路徑，再執行截圖測試。測試只讀取已設定的路線，並會更新 `docs/` 內的截圖。若沒有設定路徑，測試可能在沒有載入任何路線的情況下通過，請核對輸出的工作及班次數目。

| 環境變數 | 路線檔 |
| --- | --- |
| `BVE_EAST` | `東鐵線南行 (落馬洲→紅磡) ver2022 R.csv` |
| `BVE_CBTC` | `東鐵線南行 (羅湖→金鐘) [CBTC移動閉塞前車跟馳].csv` |
| `BVE_TML` | `TMLDN 20144.csv` |
| `BVE_KW` | `Kwun Tong Line(2016).csv` |

```powershell
cargo test --release -p bve-editor --lib capture_real -- --ignored --nocapture
```

在 `fd01780` 的離屏測試中，播放時鏡頭每幀前進 0.35 米，先預熱 30 幀，再量度 120 幀。沙田 27.047 公里的完整工作區由 77.2 提升至 108.1 FPS，大圍 47.000 公里由 64.0 提升至 83.1 FPS。實際幀率受顯示卡、驅動程式、畫面更新率、背景載入及場景複雜程度影響。[英文效能報告](README.md#viewport-benchmarks)另列出固定視角的完整重繪及暫停時介面合成數據。

## 已知限制

- 舊式 RW 路線的部分指令只會保留，請先檢查轉換警告。原生路線編碼支援 UTF-8、Big5-HKSCS 及 Shift-JIS。部分網格及 `.animated` 讀取器亦接受附 BOM 的 UTF-16。
- 物件來源檔編輯只支援替換單一 FreeObj 擺放。TrackFollower 預覽沿本地 +Z 軸直行。
- 形狀不規則的月台中央部分及軌道間填補物以四角擬合，接縫仍須人工核對。
- 貼圖採用單層線性過濾，舊式 `Transparent` 只比對完全相同的 RGB 值。DDS 支援 DXT1、DXT3、DXT5 及部分 16、24、32 位元 RGB 排列。半透明物件的前後次序屬近似排序。
- CPU 按物件包圍盒、鏡頭視錐及繪製距離剔除不可見物件，尚未實作整個物件的遮擋剔除。編輯器的全線線形疊加層會一直顯示。
- 列車通過行車點時的速度過渡和信號模擬屬近似計算。獨立擷取採用固定預覽狀態，圖形介面可隨模擬時鐘播放。

## 歷代技術文件

以下連結通往英文版的工程記錄，涵蓋各階段的檔案格式、演算法和驗證條件。

- [M2 路線編碼及物件表](README.md#legacy-route-encoding-round-trip) · [網格與材質](README.md#shared-mesh-model-and-encodings) · [動畫公式](README.md#animated-documents-and-formulas) · [沿軌放樣](README.md#track-spline-lofting)
- [M3 渲染及背景載入](README.md#renderer-and-streaming-architecture) · [M3.1 區塊接縫](README.md#milestone-31--block-joints) · [M3.2 路線瀏覽器](README.md#milestone-32--visual-checks-and-route-browser)
- [M4 互動編輯](README.md#milestone-4--interactive-route-editing) · [M4.1 路線工作區](README.md#milestone-41--route-authoring-workspaces) · [實際套件驗證](README.md#real-content-validation)

## 授權

原始碼以 [MIT](LICENSE-MIT) 或 [Apache 2.0](LICENSE-APACHE) 授權，由你選擇。第三方路線、列車及圖像的權利歸各自擁有人所有。另見[貢獻指南](CONTRIBUTING.md)及[持續整合設定](.github/workflows/ci.yml)。
