//! Offline lessons. Navigation never selects a tool or alters an open document.
use super::*;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(super) enum Topic {
    #[default]
    Start,
    Camera,
    Move,
    Save,
    Place,
    Import,
    Alignment,
    Crossover,
    Spline,
    Signals,
    Traffic,
    Announce,
    Mesh,
    Animation,
    Legacy,
    Settings,
    Console,
    Commands,
    Companion,
    Graphics,
}
use Topic::*;

type Text = (&'static str, &'static str);
struct Lesson {
    title: Text,
    steps: [Text; 3],
}

impl Topic {
    const ALL: &[Self] = &[
        Start, Camera, Move, Save, Place, Import, Alignment, Crossover, Spline, Signals, Traffic,
        Announce, Mesh, Animation, Legacy, Settings, Console, Commands, Companion, Graphics,
    ];

    fn lesson(self) -> Lesson {
        let (title, steps) = match self {
            Commands => (("Edit openBVE commands", "編輯 openBVE 指令"), [
                ("Open Track & Traffic → Track commands. Choose Fog and enter its start and end distances.", "開啟「軌道與行車 → 軌道指令」，選擇 Fog，輸入起點和終點距離。"),
                ("Set the mileage, preview changes and add the command. Ctrl+Z undoes it.", "設定里程，預覽變更後新增指令。按 Ctrl+Z 復原。"),
                ("Switch to Route commands for declarations. Test simulator effects in openBVE.", "切換至「路線指令」編輯宣告。請在 openBVE 檢查模擬效果。"),
            ]),
            Companion => (("Edit a companion file", "編輯列車及路線設定檔"), [
                ("Use File → Train & route files. Open a station XML or train.dat.", "選擇「檔案 → 列車及路線設定檔」，開啟車站 XML 或 train.dat。"),
                ("Find a field, change its value and apply. Use Edit source to add entries.", "搜尋欄位，改值後套用。要新增項目，請用「編輯原文」。"),
                ("Save a new copy outside UserData. Route saves do not include this draft.", "另存新副本到 UserData 以外的資料夾。儲存路線時不會一併儲存此草稿。"),
            ]),
            Graphics => (("Tune the 3D view", "調整 3D 畫面"), [
                ("Open Edit → Preferences → Graphics. Save and restart to switch graphics API.", "選擇「編輯 → 偏好設定 → 圖形設定」。切換圖形 API 後請儲存設定並重新啟動。"),
                ("Choose FSR or supported DLSS and try Balanced. Compare fine rails with Native.", "選擇 FSR 或支援的 DLSS，試用「平衡」並與原生畫面比較路軌細節。"),
                ("Test Frame Gen during gentle camera moves. Disable it if edges smear.", "慢慢移動鏡頭測試畫格生成。如邊緣有拖影，請停用此功能。"),
            ]),
            Start => (("Open your first route", "開啟第一條路線"), [
                ("Choose File → Open route, or drop a .csv or .rw route into the viewport.", "選擇「檔案 → 開啟路線」，或將 .csv 或 .rw 路線檔拖進視口。"),
                ("Pick a file in Railway/Route. Keep the Object and Sound folders alongside Route so Studio can find the scenery and audio.", "在 Railway/Route 選取路線檔。讓 Object 和 Sound 資料夾與 Route 並列，方便載入物件和音效。"),
                ("Wait for loading to finish. Check the station list on the left. Keep UserData protected while practising.", "待載入完成後，查看左側的車站清單。練習期間請保持 UserData 唯讀保護。"),
            ]),
            Camera => (("Explore the route", "沿線查看"), [
                ("Select Track-Follow. Pick a station in Jump to station, or drag Mileage to travel along the rail.", "選擇「軌道跟隨」，在「車站跳轉」選站，或拖曳「里程」沿軌道移動。"),
                ("Switch to Free-Fly. Hold the right mouse button to look around, move with WASD and scroll to change speed.", "切換至「自由飛行」，按住滑鼠右鍵環視，以 WASD 移動，滾動滾輪調速。"),
                ("Select an object and press F to frame it. In Orbit, hold Alt and drag with the left button. Scroll to zoom.", "選取物件後按 F 聚焦。在「環繞」模式按住 Alt 並以左鍵拖曳，滾動滾輪縮放。"),
            ]),
            Move => (("Move an object and undo", "移動物件及復原"), [
                ("Choose Layout → Route. In the Route Outliner, choose Free objects and click a row. Press F to find it in 3D.", "選擇「路線佈局 → 路線」。在路線大綱選「自由物件」，點選一行後按 F 聚焦。"),
                ("Press W and drag the X or Y axis a little. Release it and check the X or Y value in the Inspector.", "按 W，沿 X 或 Y 軸稍微拖曳。放開後，在屬性檢視器核對 X 或 Y 的變化。"),
                ("Press Ctrl+Z once to restore the position. Try E to rotate or G to slide along the rail. Undo each practice edit.", "按一次 Ctrl+Z 復原位置。試用 E 旋轉或 G 沿軌滑動。每次練習後記得復原。"),
            ]),
            Save => (("Review and save a copy", "核對變更並另存副本"), [
                ("Apply any pending timetable or announcement drafts you want to keep. Return to Layout. Press Ctrl+S to review route changes.", "先套用要保留的時間表或廣播草稿。返回「路線佈局」，按 Ctrl+S 檢視路線變更。"),
                ("Check the files and changed lines. Choose Cancel to keep practising without writing, or Save a copy to use a new folder outside UserData.", "核對檔案和修改行。按「取消」可繼續練習而不寫入檔案，或按「另存副本」並在 UserData 外指定新資料夾。"),
                ("Check which route is active before editing further. Shared object files are saved separately. Keep the original library available.", "繼續編輯前先核對目前路線。共用物件檔須另外儲存，請保留原有物件庫。"),
            ]),
            Place => (("Place a free object", "擺放自由物件"), [
                ("Open Assets on the left. Filter by filename or ID, expand a group and click the numbered object entry.", "開啟左側「物件庫」，以檔名或編號篩選。展開群組，點選帶編號的物件。"),
                ("Move over the track and scroll to turn the preview. Click once to place one copy. Esc ends placement.", "將滑鼠移到軌道上，滾動滾輪旋轉預覽。按一下放置一個物件，再按 Esc 結束擺放。"),
                ("Check the position in 3D. Undo with Ctrl+Z if this was a practice placement.", "在 3D 視口核對位置。如屬練習，按 Ctrl+Z 復原擺放。"),
            ]),
            Import => (("Import a model", "匯入模型"), [
                ("Select Import on the left. Browse to an OBJ or O3D model. For a preview only, turn off automatic O3D conversion first.", "選擇左側「匯入」，瀏覽 OBJ 或 O3D 模型。如只想預覽，請先關閉 O3D 自動轉換。"),
                ("Choose the source unit and load the 3D preview. Check the model size, textures and orientation before exporting.", "選擇原始單位，載入三維預覽。匯出前核對大小、貼圖及方向。"),
                ("To export, choose a new pack folder and CSV or B3D. Check the destination before confirming. Route undo cannot remove exported files.", "如要匯出，指定新的物件套件資料夾並選 CSV 或 B3D。確認前核對目的地。復原路線操作不會刪除匯出的檔案。"),
            ]),
            Alignment => (("Adjust a curve or grade", "調整彎道或坡度"), [
                ("Open Alignment and click a rail block. Check the start and end mileages in the Inspector.", "選擇「線形與換軌」，點選軌道區塊，在屬性檢視器核對起點及終點里程。"),
                ("Use whole blocks. Set the radius in metres, cant in mm or grade in ‰. A zero radius makes a straight section.", "選取完整區塊。以米設定半徑、毫米設定超高或千分率設定坡度。半徑為零表示直線。"),
                ("Apply to range and inspect both joints in Track-Follow. Use Ctrl+Z to undo the range edit.", "按「套用至範圍」，以「軌道跟隨」查看兩端接駁位。按 Ctrl+Z 復原整段修改。"),
            ]),
            Crossover => (("Preview a crossover", "預覽道岔換軌"), [
                ("Choose Track & Traffic → Track crossover on a section with a second rail.", "在有副軌的路段選擇「軌道與行車 → 道岔換軌」。"),
                ("Click a start block on rail 0, then a secondary rail at least 50 m ahead.", "點選主軌 0 的起點區塊，再點選前方至少 50 米的副軌。"),
                ("Check the green path and target rail in the banner. Press Esc to cancel the preview or apply to change the geometry.", "核對綠色路徑及提示列的目標軌道。按 Esc 取消預覽，或套用以修改軌道線形。"),
            ]),
            Spline => (("Repeat objects along a rail", "沿軌道重複擺放物件"), [
                ("Choose Spline → FreeObj. Enter a registered object ID and spacing in metres.", "選擇「連續樣條 → FreeObj」，輸入已登記的物件編號及間距（米）。"),
                ("Click the start and end on the same rail. Turn on Live preview and inspect the offsets.", "在同一軌道上點選起點及終點，開啟「即時預覽」核對偏移量。"),
                ("Use tangent alignment to follow bends. Press Esc to cancel, or Commit run to place the entire row.", "選用「切線對齊」讓物件沿彎道轉向。按 Esc 取消，或按「套用整段」放置整排物件。"),
            ]),
            Signals => (("Inspect signals and beacons", "檢查信號機及應答器"), [
                ("Choose Signalling. Select a signal in the Route Outliner and press F to locate it.", "選擇「信號與應答器」。在路線大綱點選信號機並按 F 聚焦。"),
                ("Compare the section reference in the Inspector with the original command and its source line.", "在屬性檢視器核對閉塞區間編號、原始指令及所在行號。"),
                ("Switch the list to Beacons. Check the type and payload against the train plugin documentation before changing them.", "將清單切換至「應答器」。修改前，先按列車插件說明核對類型及傳送數值。"),
            ]),
            Traffic => (("Read a timetable and AI service", "查看時間表和 AI 班次"), [
                ("Open Timetable & Traffic. Time runs left to right. Ctrl+wheel zooms and middle-drag pans the graph.", "開啟「時間表與 AI 列車」。時間軸由左至右。按住 Ctrl 滾動滾輪縮放，以中鍵拖曳平移。"),
                ("Choose Track-following trains. Select a service by its XML name or click its line to see the stops. Some routes have no AI trains.", "選擇「沿線 AI 列車」。按 XML 名稱選班次，或點選運行線查看停車點。部分路線沒有 AI 列車。"),
                ("Check the rail, stop duration and door side. Use Float window to see the route alongside the timetable.", "核對軌道、停站時間及開門方向。按「切換為浮動視窗」可同時查看路線及時間表。"),
            ]),
            Announce => (("Set a next-station announcement", "設定下一站廣播"), [
                ("In Timetable & Traffic → Next station announcements, select a cue or start a new one.", "在「時間表與 AI 列車 → 下一站廣播」選取現有廣播或新增一項。"),
                ("Choose a station and distance before it. For a station at 27,000 m, 300 m places the cue at 26,700 m.", "選擇車站及站前距離。例如車站在 27,000 米，站前 300 米即在 26,700 米觸發。"),
                ("Choose audio relative to Railway/Sound. Verify the position in 3D, then insert or apply. Listen to the saved copy in openBVE.", "選取相對於 Railway/Sound 的音檔。在 3D 視口核對位置，再插入或套用。以 openBVE 開啟副本試聽。"),
            ]),
            Mesh => (("Edit a mesh and its UVs", "編輯網格與 UV"), [
                ("Select a static object. Press Tab to edit the shared model. Use 1 for vertices, 2 for faces or 3 for submeshes.", "選取靜態物件，按 Tab 編輯共用模型。按 1 選頂點、2 選面、3 選子網格。"),
                ("Select a face and try planar UV projection. Inspect the texture preview. Ctrl+Z undoes the mesh edit separately.", "選一個面試用 UV 平面投影，查看貼圖預覽。按 Ctrl+Z 可獨立復原網格修改。"),
                ("Use Save as for a new model. Press Tab to return to the route. Saving the shared file affects every placement that uses it.", "用「另存新物件」建立新模型。按 Tab 返回路線。儲存共用物件檔會影響所有引用它的位置。"),
            ]),
            Animation => (("Preview an animated object", "預覽動畫物件"), [
                ("Select an .animated placement and press Tab. Choose an [Object] block in the assembly.", "選取 .animated 物件後按 Tab，在動畫組件清單選擇 [Object] 區塊。"),
                ("Preview a state. Change a test input such as the door position and watch the formula result.", "預覽其中一個狀態。試調車門位置等測試數值，觀察公式結果。"),
                ("Resolve any formula errors before applying. Discard practice changes and press Tab to return to the route.", "套用前先修正公式錯誤。捨棄練習時的修改後，按 Tab 返回路線。"),
            ]),
            Legacy => (("Convert a legacy RW route", "轉換舊版 RW 路線"), [
                ("Open the original .rw route. Choose File → Convert legacy BVE route.", "開啟原有 .rw 路線，選「檔案 → 轉換舊版 BVE 路線」。"),
                ("Review the preview and warnings. Unsupported commands may be preserved without appearing in the viewport.", "核對預覽及警告。即使保留了未支援的指令，視口也未必會顯示其效果。"),
                ("Save a new CSV outside UserData. Keep the original object and sound libraries. Check the result in openBVE.", "在 UserData 外另存新 CSV，保留原有物件及音效庫，再用 openBVE 核對結果。"),
            ]),
            Settings => (("Arrange your workspace", "調整工作區"), [
                ("In route mode, choose Edit → Preferences (Ctrl+,). Drag the title bar to move it or choose Dock right.", "在路線模式按 Ctrl+, 開啟偏好設定。拖曳標題列移動視窗，或選擇「停靠右側」。"),
                ("Use Interface to set language, scale and icon-only tools. The chevrons on the shelf also toggle labels.", "在「介面」設定語言、比例及純圖示工具列。工具列上的雙箭嘴亦可切換文字標籤。"),
                ("Choose Apply & save preferences to remember the layout. To free the Inspector again, choose Float and save.", "按「套用並儲存偏好設定」記住佈局。如要再次騰出屬性檢視器，選「浮動視窗」後儲存。"),
            ]),
            Console => (("Diagnose missing scenery", "找出缺少的物件"), [
                ("In route mode, press Ctrl+Shift+L. Filter the Live log by asset or warning and search for the filename.", "在路線模式按 Ctrl+Shift+L。按資源或警告篩選即時日誌，再搜尋檔名。"),
                ("Compare the attempted path with the file in Railway/Object. Follow a linked source line when available.", "將日誌中的路徑與 Railway/Object 下的檔案比較。如有原始碼行號連結，可點選跳轉。"),
                ("In Studio REPL, enter status or warnings 10. Check local paths before sharing a diagnostic report.", "在「Studio 指令台」輸入 status 或 warnings 10。分享診斷報告前先核對本機路徑。"),
            ]),
        };
        Lesson { title, steps }
    }
}

#[derive(Default)]
pub(super) struct Tutorial {
    pub(super) open: bool,
    topic: Option<Topic>,
}

impl Tutorial {
    pub(super) fn start(&mut self) {
        self.topic = Some(Start);
        self.open = true;
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, l: Locale, current: Topic) {
        if !self.open {
            return;
        }
        let t = |a, b| tr(l, a, b);
        let label = |topic: Topic| {
            let (en, zh) = topic.lesson().title;
            t(en, zh)
        };
        let topic = self.topic.get_or_insert(current);
        let accent = egui::Color32::from_rgb(98, 213, 244);
        let max_height = (ui.available_height() * 0.38).clamp(105., 280.);
        egui::Panel::bottom("studio-tutorial")
            .resizable(true)
            .size_range(90.0..=max_height)
            .default_size(108.)
            .frame(
                egui::Frame::new()
                    .inner_margin(8.)
                    .fill(egui::Color32::from_rgb(22, 31, 42)),
            )
            .show(ui, |ui| {
                ui.visuals_mut().override_text_color = Some(egui::Color32::from_rgb(216, 228, 238));
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.heading(
                                egui::RichText::new(t("Tutorial", "使用教學")).color(accent),
                            );
                            let count = Topic::ALL.len();
                            let index = Topic::ALL
                                .iter()
                                .position(|x| x == topic)
                                .unwrap_or_default();
                            ui.monospace(format!("{:02} / {count}", index + 1));
                            egui::ComboBox::from_id_salt("lesson")
                                .width(254.)
                                .selected_text(label(*topic))
                                .show_ui(ui, |ui| {
                                    for &item in Topic::ALL {
                                        ui.selectable_value(topic, item, label(item));
                                    }
                                });
                            if ui
                                .add_enabled(index > 0, egui::Button::new(t("Previous", "上一課")))
                                .clicked()
                            {
                                *topic = Topic::ALL[index - 1];
                            }
                            if index + 1 < count {
                                if ui.button(t("Next lesson", "下一課")).clicked() {
                                    *topic = Topic::ALL[index + 1];
                                }
                            } else if ui.button(t("Restart", "從頭開始")).clicked() {
                                *topic = Start;
                            }
                            ui.separator();
                            if ui
                                .button(t("Current tool", "目前工具"))
                                .on_hover_text(label(current))
                                .clicked()
                            {
                                *topic = current;
                            }
                            if ui.button(t("Close    F1", "關閉    F1")).clicked() {
                                self.open = false;
                            }
                        });
                        ui.add_space(7.);
                        let steps = topic.lesson().steps;
                        let step = |ui: &mut egui::Ui, i: usize| {
                            let (en, zh) = steps[i];
                            ui.horizontal_top(|ui| {
                                ui.colored_label(
                                    accent,
                                    egui::RichText::new(format!("{:02}", i + 1))
                                        .monospace()
                                        .strong(),
                                );
                                ui.add(egui::Label::new(t(en, zh)).wrap());
                            });
                        };
                        if ui.available_width() >= 900. {
                            ui.columns(3, |cols| {
                                for (i, col) in cols.iter_mut().enumerate() {
                                    step(col, i);
                                }
                            });
                        } else {
                            for i in 0..3 {
                                step(ui, i);
                            }
                        }
                    });
            });
    }
}

impl EditorApp {
    pub(super) fn tutorial_panel(&mut self, ui: &mut egui::Ui) {
        let s = &mut self.studio;
        let current = if s.settings && s.category == 8 {
            Graphics
        } else if s.settings {
            Settings
        } else if self.companion.open {
            Companion
        } else if s.converter.is_some() {
            Legacy
        } else if self.command_tab.is_some() {
            Commands
        } else if self.console.open {
            Console
        } else if s.objects.import {
            Import
        } else if s.objects.spline {
            Spline
        } else if s.align.crossing() {
            Crossover
        } else if s.table.open && s.table.page == 4 {
            Announce
        } else if self.work.palette {
            Place
        } else if self.route.is_none() {
            Start
        } else {
            match s.page {
                1 => Alignment,
                2 => Signals,
                3 => Traffic,
                _ if self.selected.is_some() => Move,
                _ => Camera,
            }
        };
        s.tutorial.show(ui, self.locale, current);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lessons_are_distinct_and_bilingual() {
        for (i, topic) in Topic::ALL.iter().enumerate() {
            assert!(!Topic::ALL[..i].contains(topic));
            let lesson = topic.lesson();
            for (en, zh) in std::iter::once(lesson.title).chain(lesson.steps) {
                assert!(en.len() > 6 && !zh.is_ascii(), "{topic:?}");
            }
        }
    }
    #[test]
    fn preference_layout_upgrades_and_round_trips() -> Result<()> {
        let mut p: studio::Prefs = serde_json::from_str(r#"{"ui_scale":1.25}"#)?;
        assert!(!p.dock_preferences && p.protect);
        p.dock_preferences = true;
        let saved: studio::Prefs = serde_json::from_slice(&serde_json::to_vec(&p)?)?;
        assert!(saved.dock_preferences && saved.protect && saved.ui_scale == 1.25);
        Ok(())
    }
}
