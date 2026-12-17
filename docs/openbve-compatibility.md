# Editing for openBVE 1.14.1.4 · 編輯功能對照

This page compares the Studio **main branch** with the [1.14.1.4 release][tag]. The two command editors cover **77 active Track spellings** (including aliases) and **70 canonical declarations**. These numbers count editable source forms. They do not measure simulator fidelity. Check the saved copy in openBVE before distribution.

本頁對照工作室 **main 分支** 及 [openBVE 1.14.1.4][tag]。兩個指令編輯器涵蓋 **77 個有效 Track 指令名稱**（包括別名）及 **70 項設定與宣告**（別名不另計）。數字代表可編輯的指令，模擬效果仍須在 openBVE 核對。以下功能尚未包含在 v5.0.0 下載版。

## How to edit · 操作方法

1. Open a CSV. For a legacy RW file, first convert a copy to CSV for the full declaration editor. Keep the original folder layout so relative paths resolve.
2. Choose **Track & Traffic → Track commands** for mileage-based events or **Route commands** for declarations. Pick an existing entry or a command to add. Check the source and preview the change before applying. Undo with **Ctrl+Z**.
3. For a referenced XML or train configuration, use **File → Train & route files**. Apply the field or source change and save a new copy. Update the referring path separately. Check the copy in the simulator.

1. 開啟 CSV。舊版 RW 請先轉換成 CSV 副本，便可使用完整的宣告編輯器。保留原有資料夾結構，以便讀取相對路徑。
2. 在「軌道與行車」選擇「軌道指令」編輯沿線事件，或選擇「路線指令」編輯設定與宣告。選取現有項目或新增指令，預覽後套用，按 **Ctrl+Z** 復原。
3. 在「檔案 → 列車及路線設定檔」開啟相關 XML 或列車設定檔。套用欄位或原文修改後另存副本，另行更新引用路徑，再於模擬器檢查。

Computed expressions and repeated includes can refer to multiple locations. Studio blocks ambiguous command edits. The file editor has separate undo history, checks XML syntax and preserves encoding. It does not validate every simulator schema or overwrite an existing file.

運算式及重複引用的檔案可能對應多個位置。未能確定唯一來源時，工作室會阻止修改。設定檔編輯器提供獨立復原記錄，檢查 XML 語法及保留編碼，只會另存新檔。各項模擬器設定的實際效用仍須另行核對。

## Track

[Tagged dispatcher][track] · [Studio forms and round-trip tests](../crates/bve-editor/src/app/track_editor.rs)

| Group · 類別 | Track commands · 軌道指令 |
| --- | --- |
| Rails and alignment · 軌道及線形 | `RailStart`, `Rail`, `RailEnd`, `RailType`, `Accuracy`, `Pitch`, `Curve`, `Turn`, `Adhesion` |
| Lighting and fog · 照明及霧 | `Brightness`, `Fog` |
| Signals and safety · 信號及安全 | `Section`, `SectionS`, `SectionP`, `SigF`, `Signal`, `Sig`, `Relay`, `Destination`, `Beacon`, `Transponder`, `Tr`, `ATSSn`, `ATSP`, `Pattern`, `PLimit`, `Limit` |
| Stations and structures · 車站及結構 | `Stop`, `StopPos`, `Sta`, `Station`, `StationXML`, `Buffer`, `Form`, `Pole`, `PoleEnd`, `Wall`, `WallEnd`, `Dike`, `DikeEnd`, `Marker`, `TextMarker`, `Height`, `Ground`, `Crack`, `FreeObj`, `Back`, `Background` |
| Sound, traffic and markers · 音效、行車及標記 | `Announce`, `AnnounceAll`, `RailAnnounce`, `RailAnnounceAll`, `Doppler`, `DopplerAll`, `MicSound`, `PreTrain`, `PointOfInterest`, `POI`, `HornBlow` |
| Weather and lighting · 天氣及照明 | `Rain`, `Snow`, `DynamicLight`, `DirectionalLight`, `AmbientLight`, `LightDirection` |
| Patterns, switches and rail systems · 重複物件、道岔及軌道系統 | `PatternObj`, `PatternEnd`, `Switch`, `SwitchT`, `PlayerPath`, `RailLimit`, `RailBuffer`, `RailAccuracy`, `RailAdhesion`, `PowerSupply`, `PowerSupplyEnd`, `RailSound` |

The other two cases in the tagged dispatcher, `CurveTransition` and `PitchTransition`, issue an unimplemented-command warning in openBVE itself. `RailStop` is outside this release. The editor’s alignment tools can generate ordinary curve and grade commands.

此版本的 `CurveTransition` 及 `PitchTransition` 會在模擬器顯示尚未實作的警告。`RailStop` 不屬於此版本。工作室的線形工具可產生一般曲線及坡度指令。

## Declarations · 設定與宣告

[Tagged parsers][fields] · [Studio schemas, aliases and tests](../crates/bve-editor/src/app/commands/fields.rs)

| Namespace · 類別 | Names · 名稱 |
| --- | --- |
| Route | `Comment`, `DeveloperID`, `Image`, `TimeTable`, `Change`, `Gauge`, `Signal`, `AccelerationDueToGravity`, `StartTime`, `LoadingScreen`, `DisplaySpeed`, `Briefing`, `Elevation`, `Temperature`, `Pressure`, `AmbientLight`, `DirectionalLight`, `LightDirection`, `DynamicLight`, `InitialViewPoint`, `TfoXML` |
| Options | `BlockLength`, `XParser`, `ObjParser`, `UnitOfLength`, `UnitOfSpeed`, `ObjectVisibility`, `SectionBehavior`, `CantBehavior`, `FogBehavior`, `EnableBveTsHacks`, `ReverseDirection`, `CompatibleTransparencyMode`, `StartingDirection` |
| Train | `Interval`, `Velocity`, `Folder`, `Run`, `Flange`, `Timetable.Day`, `Timetable.Night`, `Destination`, `DownloadLocation` |
| Structure | `Rail`, `Beacon`, `Pole`, `Ground`, `WallL`, `WallR`, `DikeL`, `DikeR`, `FormL`, `FormR`, `FormCL`, `FormCR`, `RoofL`, `RoofR`, `RoofCL`, `RoofCR`, `CrackL`, `CrackR`, `FreeObj`, `Back`, `Back.X`, `Back.Aspect`, `Weather`, `DynamicLight` |
| Signal | `Signal` |
| Cycle | `Ground`, `Rail` |

## Preview limits · 預覽限制

| Area · 項目 | Studio | 仍須於 openBVE 核對 |
| --- | --- | --- |
| Route · 路線 | Starting direction affects track geometry. Fog and static lighting follow nearby track samples in steps. Check interpolation, weather, dynamic XML backgrounds, sounds, safety plugins, power and switch behaviour in the simulator. | 起始方向會影響軌道線形，霧及靜態照明按鄰近軌道取樣點分段切換。漸變、天氣、動態背景、聲音、安全插件、供電及道岔行車邏輯須實測。 |
| [AI traffic][tfo] · AI 列車 | Edit scripted, interval and preceding-train services, visibility bounds and passing speeds. Interval previews estimate player movement from the timetable. | 可編輯腳本、班距、前車、顯示範圍及通過速度。班距預覽按時間表估算本車位置，實際行車及安全系統反應須實測。 |
| [Animation][animated] · 動畫 | Tab supports 13 formula keys including scale, plus axles, total states, damping, texture overrides and sound blocks. Check damping, audio, timetable overrides and external scripts in openBVE. | 可編輯 13 種函式（包括縮放）、車軸、狀態總數、阻尼、貼圖覆寫及音效區塊。阻尼、聲音、時間表貼圖及外部腳本須實測。 |
| [CSV/B3D][materials] · 模型 | Edit light maps, secondary UVs, night textures, sign text, wrapping, shadows and crossfading. Keep CSV/B3D for these extensions. The viewport and OBJ/X exports omit some effects. | 可編輯光照貼圖、第二組 UV、夜間貼圖、標牌文字、重複方式、陰影及淡入淡出。請保留 CSV／B3D，部分效果未能預覽或匯出至 OBJ／X。 |
| Companion files · 設定檔 | XML, DAT, AI, CFG, animated, CSV and B3D use field or source editing. Cab layouts, train dynamics, particle effects and sound playback still need simulator testing. | 支援欄位及原文修改。駕駛室佈局、列車物理、粒子及音效須於模擬器測試。 |

BVE5 scenarios, LokSim and MSTS model import, executable plugins and animated GIF playback are outside these editors. No end-to-end simulator certification was performed.

這些編輯器未涵蓋 BVE5 情境、LokSim 及 MSTS 模型匯入、可執行插件或 GIF 動畫播放。尚未在模擬器逐項完成端對端驗證。

## MCP

Use `list_track_tools` and `list_route_commands` to discover schemas. Preview with `edit_track_command` or `edit_route_command`. Set `dry_run` to `false` to apply to the route’s undo stack. `edit_companion_fields` accepts supplied text and returns fields or updated source, with no file access. The [smoke test](../crates/bve-editor/tests/mcp_smoke.py) saves and reopens a temporary route copy.

先以 `list_track_tools` 或 `list_route_commands` 查看欄位。用 `edit_track_command` 或 `edit_route_command` 預覽，將 `dry_run` 設為 `false` 後才會套用至路線。`edit_companion_fields` 只處理傳入的文字，傳回欄位或修改後的原文，不會讀寫檔案。

[tag]: https://github.com/leezer3/OpenBVE/releases/tag/1.14.1.4
[track]: https://github.com/leezer3/OpenBVE/blob/1.14.1.4/source/Plugins/Route.CsvRw/Namespaces/Track/Track.cs
[fields]: https://github.com/leezer3/OpenBVE/tree/1.14.1.4/source/Plugins/Route.CsvRw/Namespaces/NonTrack
[tfo]: https://github.com/leezer3/OpenBVE/blob/1.14.1.4/source/OpenBVE/Parsers/Script/TrackFollowingObjectParser.cs
[animated]: https://github.com/leezer3/OpenBVE/blob/1.14.1.4/source/Plugins/Object.Animated/Plugin.Parser.cs
[materials]: https://github.com/leezer3/OpenBVE/blob/1.14.1.4/source/Plugins/Object.CsvB3d/Plugin.NewParser.cs
