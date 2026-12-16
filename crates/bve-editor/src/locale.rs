//! The command language, authored identifiers and paths stay verbatim.
use eframe::egui::{self, FontFamily};

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Locale {
    #[default]
    ZhHantHk,
    En,
}

impl Locale {
    pub fn current(ui: &egui::Ui) -> Self {
        ui.ctx()
            .data(|d| d.get_temp("studio-locale".into()))
            .unwrap_or_default()
    }
    pub fn select(self, ctx: &egui::Context) {
        ctx.data_mut(|d| d.insert_temp("studio-locale".into(), self));
        let title = if self == Self::En {
            "openBVE 3D Route & Asset Studio"
        } else {
            "openBVE 3D 路線及資產工作室"
        };
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.into()));
    }
    pub fn tr(self, key: &str) -> &str {
        if self == Self::En {
            return key;
        }
        match key {
            "Undo" => "復原",
            "Redo" => "重做",
            "Save…" => "儲存…",
            "Save" => "儲存",
            "Save a copy…" => "另存副本…",
            "W Move" => "W 平移",
            "E Rotate" => "E 旋轉",
            "T Slide" => "T 沿軌滑動",
            "G Slide" => "G 沿軌滑動",
            "Track chord" => "軌道弦線",
            "Local" => "物件本地",
            "Snap" => "步進吸附",
            "Track handles" => "線形控制點",
            "Section colors" => "閉塞區間分色",
            "Asset palette" => "物件庫面板",
            "+ Beacon" => "＋應答器",
            "Pick rail · Esc cancel" => "點選軌道放置 · Esc 取消",
            "Duplicate" => "複製物件",
            "Delete" => "刪除",
            "Submeshes" => "子網格",
            "Mesh stats" => "網格統計",
            "Load on placement" => "放置時載入",
            "Review changes" => "檢視變更差異",
            "No changes" => "未有變更",
            "Keep first .bak" => "保留首次儲存的 .bak 備份",
            "New package folder" => "新路線副本資料夾",
            "Exported copy" => "已匯出副本",
            "Discard unsaved changes?" => "捨棄未儲存的變更？",
            "Discard" => "捨棄",
            "Live signal aspect" => "信號燈號即時預覽",
            "Aspect" => "燈號",
            "No governed section" => "未找到所屬閉塞區間",
            "TrackPos (m)" => "里程（米）",
            "Radius (m)" => "半徑（米）",
            "Cant (mm)" => "超高（毫米）",
            "Grade (‰)" => "坡度（‰）",
            "Ground height (m)" => "軌面離地高度（米）",
            "Aspects · separate with ;" => "燈號列表（以分號分隔）",
            "Structure" => "結構編號",
            "Signal index" => "信號機編號",
            "Beacon type" => "應答器類型",
            "Pose saved as an editor comment" => "姿態以編輯器註解儲存",
            "Yaw °" => "偏航角°",
            "Pitch °" => "俯仰角°",
            "Roll °" => "滾轉角°",
            "Beacon payload decoder" => "應答器數據解碼器",
            "Invalid hex" => "十六進制數值無效",
            "JSON schema · example" => "JSON位元定義及範例",
            "Load schema…" => "載入定義檔…",
            "Open Route…" => "開啟路線…",
            "Reload" => "重新載入",
            "Browse…" => "瀏覽檔案…",
            "Route" => "路線",
            "Paste a route or directory path" => "貼上路線檔案或資料夾路徑",
            "File found" => "檔案存在",
            "Folder" => "資料夾",
            "Choose a CSV or RW file" => "請選擇 CSV 或 RW 路線檔案",
            "Go" => "前往",
            "Load" => "載入",
            "Cancel" => "取消",
            "Refresh" => "重新整理",
            "Route folders" => "路線資料夾",
            "Recent routes" => "最近開啟的路線",
            "No routes here" => "此資料夾沒有路線檔案",
            "openBVE Route Studio" => "openBVE 路線工作室",
            "M4 viewport" => "3D 視窗",
            "Camera:" => "鏡頭",
            "Track-Follow" => "軌道跟隨",
            "Free-Fly" => "自由飛行",
            "Orbit" => "環繞",
            "Jump to station…" => "車站跳轉…",
            "No route loaded" => "尚未載入路線",
            "TrackPos (km)" => "里程 (km)",
            "Rail" => "軌道",
            "Cab" => "駕駛室",
            "Chase" => "追蹤",
            "WASD move · Q/E down/up · right-drag look" => "WASD 移動 · Q/E 下降／上升 · 按住右鍵環視",
            "Alt+left drag orbit · wheel zoom · F frame selected" => "Alt 加左鍵拖曳環繞 · 滾輪縮放 · F 聚焦選取項目",
            "Draw distance" => "繪製距離",
            "Grid" => "格線",
            "Procedural rails overlay" => "疊加程序生成軌道",
            "Notice:" => "提示",
            "Dismiss" => "關閉",
            "Route Outliner" => "路線大綱",
            "Filter label, raw command, asset path…" => "篩選名稱、原始指令或資產路徑…",
            "Radius" => "半徑",
            "Inspector" => "屬性檢視器",
            "READ-ONLY · domain + lossless CST provenance" => "唯讀 · 物件資料與無損語法樹來源",
            "Open a route to inspect its stations, sections, signals, beacons and placed objects." => "請開啟路線以檢視車站、閉塞區間、信號機、應答器及沿線物件。",
            "Selected entity no longer exists." => "所選物件已不存在。",
            "No camera pose available." => "無法取得鏡頭位置。",
            "Track-Follow · drag slider / Station Jump · click 3D objects to inspect · F frame selection" => "軌道跟隨 · 拖曳里程滑桿或跳轉車站 · 點選物件檢視屬性 · F 聚焦",
            "Free-Fly · WASD move · Q/E down/up · right-drag look · wheel / Shift speed (5–500 m/s)" => "自由飛行 · WASD 移動 · Q/E 下降／上升 · 按住右鍵環視 · 滾輪或 Shift 調速",
            "Orbit · Alt+left drag rotate · wheel zoom · click object to re-target · F frame selection" => "環繞 · Alt 加左鍵拖曳旋轉 · 滾輪縮放 · 點選物件切換目標 · F 聚焦",
            "Stations" => "車站",
            "Sections" => "閉塞區間",
            "Signals" => "信號機",
            "Beacons" => "應答器",
            "Nearby" => "鄰近物件",
            "Rails" => "軌道",
            "FreeObjs" => "自由物件",
            "Walls/Forms" => "沿線結構",
            "Signals/Sections" => "信號機／閉塞區間",
            "Brightness" => "亮度",
            "Fullbright" => "全亮模式",
            "Reset" => "重設",
            "Sky" => "天空",
            "Gradient" => "漸層天空",
            "Alignment" => "軌道中心線",
            "CST provenance" => "無損語法樹來源",
            "Raw CST expression" => "原始語法樹指令",
            "Command details" => "指令詳情",
            "Nothing selected. Click any placed object, block structure, beacon, signal, section gate, stop or station marker in the 3D viewport, or pick an entry from the outliner." => "尚未選取物件。請在 3D 視窗點選沿線結構、應答器、信號機、閉塞區間、停車位置或車站標記，亦可從路線大綱選取。",
            "Route summary" => "路線概要",
            "Decoder diagnostics" => "解碼診斷",
            "Controls" => "操作說明",
            "— (not pose-placed)" => "—（無獨立姿態）",
            "— (procedural marker)" => "—（程序生成標記）",
            "loaded (empty geometry)" => "已載入（沒有幾何資料）",
            "pending streaming / upload" => "等待載入或上傳",
            "unresolved (no asset file)" => "找不到資產檔案",
            " · animated" => " · 動態物件",
            "Beacon.Type" => "應答器類型",
            "Beacon.Section" => "所屬閉塞區間",
            "Beacon.Data" => "應答器資料",
            "Beacon.Structure" => "應答器模型",
            "Section.Index" => "閉塞區間編號",
            "Section.Aspects" => "信號顯示",
            "Section.Source" => "區間來源",
            "Station.Name" => "車站名稱",
            "Station.Arrival" => "到站時間",
            "Station.Departure" => "開車時間",
            "Station.Doors" => "開門方向",
            "Station.System" => "信號系統",
            "Station.StopDuration" => "停站時間",
            "Asset.Declared" => "指定路徑",
            "Asset.Resolved" => "實際路徑",
            "Asset.Exists" => "檔案狀態",
            "Mesh counts" => "網格統計",
            "Mesh load" => "網格載入",
            "TrackPos" => "里程",
            "TrackPos (authored)" => "原始里程",
            "RailIndex" => "軌道編號",
            "Pose" => "位置及姿態",
            "Asset" => "資產",
            "Picked hit" => "點選結果",
            "File" => "檔案",
            "Line (1-based)" => "行號（由 1 起）",
            "Command" => "指令",
            "Root encoding" => "主檔編碼",
            "Extent" => "路線長度",
            "Entities" => "物件數目",
            "Composition" => "物件分類",
            "Assets" => "資產",
            "Startup" => "啟動時間",
            "Camera" => "鏡頭",
            "FreeObj" => "自由物件",
            "Wall" => "牆身",
            "Pole" => "架空電纜支柱",
            "Dike" => "路基",
            "Form" => "月台",
            "Roof" => "上蓋",
            "Crack" => "軌道間填補物",
            "Ground" => "地面",
            "Beacon" => "應答器",
            "SigF" => "自訂信號機",
            "Signal" => "信號機",
            "Section" => "閉塞區間",
            "Limit" => "限速",
            "Stop" => "停車位置",
            "Station" => "車站",
            "Rail structure" => "軌道模型",
            "Block" => "區塊",
            "Block start" => "區塊起點",
            "Procedural fallback" => "替代模型",
            "shown when no custom mesh or overlay is enabled" => "沒有自訂網格或啟用疊加時顯示",
            "Rail 1" => "第一條軌道",
            "Rail 2" => "第二條軌道",
            "Crack structure" => "填補模型",
            "Location" => "橫向位置",
            "Interval" => "間距",
            "Type" => "類型",
            "Section offset" => "閉塞區間偏移",
            "Data decimal" => "十進制資料",
            "Data hex" => "十六進制資料",
            "SignalIndex" => "信號機編號",
            "Signal asset form" => "信號機模型類型",
            "Aspect code" => "信號顯示代碼",
            "Governed section" => "受控閉塞區間",
            "Unused" => "未使用",
            "Block section" => "閉塞區間",
            "Aspects" => "信號顯示",
            "Source" => "來源",
            "Speed" => "速度",
            "Post" => "標誌位置",
            "Course" => "方向",
            "Direction" => "方向",
            "Backward tolerance" => "未到位容許距離",
            "Forward tolerance" => "越位容許距離",
            "Cars" => "車卡數目",
            "Arrival" => "到站時間",
            "Departure" => "開車時間",
            "Doors" => "開門方向",
            "System" => "信號系統",
            "Stop duration" => "停站時間",
            "asset mesh" => "資產網格",
            "procedural marker" => "程序生成標記",
            "procedural rail ribbon" => "程序生成軌道",
            _ => key,
        }
    }
    pub fn entity(self, label: &str) -> String {
        if self == Self::En {
            return label.into();
        }
        let (kind, rest) = label.split_once(' ').unwrap_or((label, ""));
        if kind == "Station" {
            return format!("車站 {rest}");
        }
        let mut text = format!("{} {rest}", self.tr(kind));
        for (en, zh) in [
            (" · rail ", " · 軌道 "),
            (" · block ", " · 區塊 "),
            (" · rails ", " · 軌道 "),
            (" · procedural", " · 程序生成"),
            (" type ", " 類型 "),
            (" signal ", " 信號機 "),
            (" code ", " 代碼 "),
            ("Pole(", "架空電纜支柱("),
        ] {
            text = text.replace(en, zh);
        }
        text
    }
}

pub(crate) fn install_cjk(ctx: &egui::Context) -> bool {
    let windows = std::env::var_os("WINDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| r"C:\Windows".into())
        .join("Fonts");
    let candidates = [
        "msjh.ttc",
        "msjh.ttf",
        "msyh.ttc",
        "mingliu.ttc",
        "simsun.ttc",
    ]
    .map(|f| windows.join(f));
    let others = [
        "/System/Library/Fonts/PingFang.ttc",
        "/System/Library/Fonts/LanguageSupport/PingFang.ttc",
        "/System/Library/Fonts/STHeiti Medium.ttc",
        "/System/Library/Fonts/Supplemental/Songti.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/google-noto-sans-cjk-ttc-fonts/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/google-noto-sans-cjk-tc-fonts/NotoSansCJKtc-Regular.otf",
        "/usr/share/fonts/opentype/noto/NotoSansCJKtc-Regular.otf",
        "/usr/share/fonts/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
        "/usr/share/fonts/wenquanyi/wqy-zenhei/wqy-zenhei.ttc",
    ];
    for path in candidates.into_iter().filter(|_| cfg!(windows)).chain(
        others
            .map(std::path::PathBuf::from)
            .into_iter()
            .filter(|_| !cfg!(windows)),
    ) {
        let Ok(data) = std::fs::read(&path) else {
            continue;
        };
        let mut font = egui::FontData::from_owned(data);
        // Traditional Chinese is face 3 in the Noto CJK collection.
        if path.ends_with("NotoSansCJK-Regular.ttc") {
            font.index = 3;
        }
        let mut fonts = egui::FontDefinitions::default();
        fonts.font_data.insert("studio-cjk".into(), font.into());
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            fonts
                .families
                .entry(family)
                .or_default()
                .push("studio-cjk".into());
        }
        ctx.set_fonts(fonts);
        return true;
    }
    false
}

#[test]
fn live_locale_switch() {
    let ctx = egui::Context::default();
    let _ = ctx.run_ui(Default::default(), |ui| {
        assert_eq!(Locale::current(ui).tr("Inspector"), "屬性檢視器");
        Locale::En.select(ui.ctx());
        assert_eq!(Locale::current(ui).tr("Inspector"), "Inspector");
        Locale::ZhHantHk.select(ui.ctx());
        assert_eq!(Locale::current(ui).entity("Station 大學"), "車站 大學");
    });
}

#[test]
#[cfg(windows)]
fn windows_cjk_in_both_families() {
    let ctx = egui::Context::default();
    assert!(install_cjk(&ctx));
    let _ = ctx.run_ui(Default::default(), |ui| {
        ui.ctx().fonts_mut(|fonts| {
            for family in [FontFamily::Proportional, FontFamily::Monospace] {
                // has_glyph treats every character on the replacement face as
                // missing. Check the fallback chain's actual Unicode maps instead.
                let mut font = fonts.fonts.font(&family);
                let chars = font.characters();
                for c in "港鐵東鐵線（羅湖→金鐘）繁體中文🌐📁".chars() {
                    assert!(chars.contains_key(&c), "{family:?} missing {c}");
                }
            }
        });
    });
}
