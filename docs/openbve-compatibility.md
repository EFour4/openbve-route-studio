# openBVE editing gaps · openBVE 編輯功能差距

Checked on 2026-12-17 against [openBVE source at 53eecb2][head]. The latest [release 1.14.1.4][release] was published on 11 November. **After release** marks changes added to the development branch since then. This is a source comparison of selected features. A command can survive a route save without appearing in the Outliner, changing the preview or having editable fields.

2026 年 12 月 17 日對照 [openBVE 原始碼 53eecb2][head]，抽查以下功能。[1.14.1.4 發行版][release]於 11 月 11 日推出。**發行後**表示其後才加入開發分支的功能。儲存路線時能保留原有指令，並不代表路線大綱、預覽或屬性編輯器已支援該指令。

## Routes and operations · 路線與行車

Studio sources · 編輯器原始碼　[Route parser · 路線解析](../crates/bve-core/src/route.rs) · [Track tools · 軌道工具](../crates/bve-editor/src/app/commands/route.rs) · [Settings · 設定](../crates/bve-editor/src/app/commands/settings.rs) · [Crossovers · 換軌](../crates/bve-editor/src/app/alignment.rs)

| Upstream feature · 原版功能 | Studio editing gap | 編輯器限制 |
| --- | --- | --- |
| [Track.RailStop][railstop] · [12 Nov][railstop-added] | **After release.** Stop and StopPos lack RailStop’s per-rail stop assignment. | **發行後**。停車位置可用 Stop 或 StopPos，尚未能按軌道指定 RailStop。 |
| [BVE5 variants · 9 Dec][variants] | **After release.** No BVE5 scenario editor or map variant picker. | **發行後**。未提供 BVE5 情境編輯器或多地圖版本選擇。 |
| [Options.StartingDirection][starting] · [1.13.0.6][direction-release] | No route setting for the initial direction vector. | 未能設定路線起始方向向量。 |
| [Switch, SwitchT, PlayerPath][switch] | The crossover tool edits rail geometry. It cannot author switch states or a player’s path through junctions. | 換軌工具可修改軌道幾何，未能編輯道岔狀態或玩家列車行車路徑。 |
| [RailLimit, RailBuffer, RailAccuracy, RailAdhesion][rail] | General speed limits are editable. No corresponding per-rail controls for limits, buffers, accuracy or adhesion. | 可編輯一般限速，未能逐軌設定限速、止衝擋、軌道精度或黏著力。 |
| [PowerSupply, PowerSupplyEnd][power] | No controls for supply spans, conductor type or AC/DC supply. | 未能設定供電區段、供電方式或交直流電。 |
| [SectionP, SectionS][section] | Command names and aspects are supported. The section model does not distinguish permissive operation or SectionS value-based behaviour. | 可編輯指令及燈號，但閉塞模型未區分容許進入模式或 SectionS 按數值判斷的行為。 |
| [Relay, Destination, Transponder, Tr, ATSSn, ATSP, Pattern, PLimit][signal] | Beacon and signal controls do not cover these specialised commands. | 應答器與信號機工具未涵蓋這些專用指令。 |
| [RailAnnounce, RailAnnounceAll][announce] · [RailSound][railsound] | Announce and AnnounceAll are editable. No rail-specific announcement editor or Hmmsim RailSound control. | 可編輯 Announce、AnnounceAll，未能逐軌設定廣播或編輯 Hmmsim RailSound。 |
| [Rain, Snow and lighting][light] · [Background XML][background] | No weather or lighting timeline for track events, or editor for timed background changes, transitions and fog distance. | 未能沿里程編排天氣與燈光事件，亦未能編輯背景切換時間、過渡效果或霧距。 |

## Stations and trains · 車站與列車

Studio sources · 編輯器原始碼　[Timetable · 時間表](../crates/bve-editor/src/app/commands/timetable.rs) · [AI services · AI 班次](../crates/bve-core/src/traffic.rs) · [Playback · 播放](../crates/bve-editor/src/app/playback.rs)

| Upstream feature · 原版功能 | Studio editing gap | 編輯器限制 |
| --- | --- | --- |
| [Track.Sta fields 13–16][sta] | Station fields end at timetable index. Door reopening probability, retry limit, interference and maximum object rate have no controls. | 欄位只到時間表索引，未能編輯車門重開機率、重試上限、夾物干擾及最大障礙物比率。 |
| [Track.StationXML][stationxml] · [RequestStop][request] | No station XML editor for request stops, AI behaviour, time-dependent messages or car limits. | 未提供車站 XML 編輯器以設定按需停站、AI 行為、不同時段訊息及車卡數限制。 |
| [TFO intervals][interval] · [appearance bounds][bounds] · [PassingSpeed][passing] | Route PreTrain and Train.Interval do not edit XML PreTrain or RunInterval. No start/end position fields for appearance. Point speed uses TargetSpeed and lacks separate PassingSpeed. | 路線前車與班距設定未涵蓋 XML 的 PreTrain 或 RunInterval。未能編輯出現位置範圍，通過點只有 TargetSpeed，缺少獨立 PassingSpeed。 |
| [Scripted TFO validation][endpoints] | Use at least two waypoints with Stop at both ends. Studio can accept a shorter list or a Point endpoint that openBVE rejects. | 請至少設定兩個行車點，首尾均須為 Stop。編輯器可能接受原版拒絕的單點班次或以 Point 為起終點的班次。 |
| [Train XML][train] · [ParticleSource][particle] | Consist preview reads train.dat and extensions.cfg. There is no train.xml editor for DriverBody, plugin LoadForAI or particle Function and EmitsAtIdle. | 列車編組預覽讀取 train.dat 及 extensions.cfg。未提供 train.xml 編輯器以設定駕駛員位置、AI 載入插件或粒子控制公式與怠速效果。 |

## Assets and animation · 物件與動畫

**Save a copy first.** Studio rebuilds static models on export. Commands it skips on import can disappear from the exported mesh. Compare the copy with the original in openBVE before replacing a shared model.

**請先另存副本。** 編輯器匯出時會重新建立靜態網格。匯入時略過的指令可能不會寫回。替換共用模型前，請在 openBVE 比較原檔及副本。

| Upstream feature · 原版功能 | Studio editing gap | 編輯器限制 |
| --- | --- | --- |
| [CSV/B3D materials][materials] · [CrossFading fix][crossfade] | The [mesh reader and writer](../crates/bve-formats/src/csv_b3d.rs) lack light maps, secondary UVs, text, wrap mode, shadow flags and texture crossfading. | 網格讀寫未涵蓋光照貼圖、第二組 UV、文字、紋理包覆、陰影設定及貼圖交叉淡化。 |
| [Animated objects][animated] · [sound blocks][sound] | The [patcher](../crates/bve-formats/src/animated.rs) preserves extra keys and sound blocks. No dedicated fields for scale functions, damping, axles, timetable overrides, Sound or StateChangeSound. | 可保留其他欄位和聲音區塊，但未提供縮放公式、阻尼、輪軸、時間表覆蓋、Sound 或 StateChangeSound 編輯欄位。 |
| [TotalStates, RailNumber, TrackNumber][variables] | The [test bench](../crates/bve-editor/src/app/local/animation.rs) accepts manual inputs. It does not automatically derive these values from the consist or state list. | 測試台可手動輸入變數，未會按列車編組或狀態清單自動計算。 |
| [Animated GIF][gif] · [LokSim][loksim] · [MSTS][msts] | [Texture preview](../crates/bve-formats/src/texture.rs) uses the first GIF frame. The [importer](../crates/bve-formats/src/interchange.rs) lacks native LokSim and MSTS object support. | GIF 貼圖只顯示首幀，未支援直接匯入 LokSim 或 MSTS 物件。 |

[head]: https://github.com/leezer3/OpenBVE/tree/53eecb218882bf58d9c0ad2329cda4ce9b6c85a2
[release]: https://github.com/leezer3/OpenBVE/releases/tag/1.14.1.4
[railstop-added]: https://github.com/leezer3/OpenBVE/commit/81e4ff087ffdbcf203ceaeb37316c0623706eb43
[variants]: https://github.com/leezer3/OpenBVE/commit/5f30188e8df3edeba557e3d144b99a882323cf49
[direction-release]: https://github.com/leezer3/OpenBVE/releases/tag/1.13.0.6
[crossfade]: https://github.com/leezer3/OpenBVE/commit/3db42a7727b2d1a77a2346cbab71764389b61344
[variables]: https://github.com/leezer3/OpenBVE/commit/ca665b6bbf0d31b8bc79cf0f06b21503d7aad92b
[railstop]: https://github.com/leezer3/OpenBVE/blob/53eecb218882bf58d9c0ad2329cda4ce9b6c85a2/source/Plugins/Route.CsvRw/Namespaces/Track/Track.cs#L1040-L1095
[switch]: https://github.com/leezer3/OpenBVE/blob/53eecb218882bf58d9c0ad2329cda4ce9b6c85a2/source/Plugins/Route.CsvRw/Namespaces/Track/Track.cs#L3234-L3453
[rail]: https://github.com/leezer3/OpenBVE/blob/53eecb218882bf58d9c0ad2329cda4ce9b6c85a2/source/Plugins/Route.CsvRw/Namespaces/Track/Track.cs#L3454-L3570
[power]: https://github.com/leezer3/OpenBVE/blob/53eecb218882bf58d9c0ad2329cda4ce9b6c85a2/source/Plugins/Route.CsvRw/Namespaces/Track/Track.cs#L3571-L3716
[section]: https://github.com/leezer3/OpenBVE/blob/53eecb218882bf58d9c0ad2329cda4ce9b6c85a2/source/Plugins/Route.CsvRw/Namespaces/Track/Track.cs#L466-L550
[signal]: https://github.com/leezer3/OpenBVE/blob/53eecb218882bf58d9c0ad2329cda4ce9b6c85a2/source/Plugins/Route.CsvRw/Namespaces/Track/Track.cs#L695-L954
[announce]: https://github.com/leezer3/OpenBVE/blob/53eecb218882bf58d9c0ad2329cda4ce9b6c85a2/source/Plugins/Route.CsvRw/Namespaces/Track/Track.cs#L2652-L2702
[railsound]: https://github.com/leezer3/OpenBVE/blob/53eecb218882bf58d9c0ad2329cda4ce9b6c85a2/source/Plugins/Route.CsvRw/Namespaces/Track/Track.cs#L3717-L3729
[light]: https://github.com/leezer3/OpenBVE/blob/53eecb218882bf58d9c0ad2329cda4ce9b6c85a2/source/Plugins/Route.CsvRw/Namespaces/Track/Track.cs#L2923-L3119
[sta]: https://github.com/leezer3/OpenBVE/blob/53eecb218882bf58d9c0ad2329cda4ce9b6c85a2/source/Plugins/Route.CsvRw/Namespaces/Track/Track.cs#L1388-L1455
[stationxml]: https://github.com/leezer3/OpenBVE/blob/53eecb218882bf58d9c0ad2329cda4ce9b6c85a2/source/Plugins/Route.CsvRw/Namespaces/Track/Track.cs#L1673-L1694
[starting]: https://github.com/leezer3/OpenBVE/blob/53eecb218882bf58d9c0ad2329cda4ce9b6c85a2/source/Plugins/Route.CsvRw/CsvRwRouteParser.PreprocessOptions.cs#L288-L310
[background]: https://github.com/leezer3/OpenBVE/blob/53eecb218882bf58d9c0ad2329cda4ce9b6c85a2/source/Plugins/Route.CsvRw/XML/DynamicBackground.cs#L39-L64
[request]: https://github.com/leezer3/OpenBVE/blob/53eecb218882bf58d9c0ad2329cda4ce9b6c85a2/source/Plugins/Route.CsvRw/XML/StationXml.cs#L169-L235
[interval]: https://github.com/leezer3/OpenBVE/blob/53eecb218882bf58d9c0ad2329cda4ce9b6c85a2/source/OpenBVE/Parsers/Script/TrackFollowingObjectParser.cs#L51-L55
[bounds]: https://github.com/leezer3/OpenBVE/blob/53eecb218882bf58d9c0ad2329cda4ce9b6c85a2/source/OpenBVE/Parsers/Script/TrackFollowingObjectParser.cs#L183-L186
[passing]: https://github.com/leezer3/OpenBVE/blob/53eecb218882bf58d9c0ad2329cda4ce9b6c85a2/source/OpenBVE/Parsers/Script/TrackFollowingObjectParser.cs#L391-L400
[endpoints]: https://github.com/leezer3/OpenBVE/blob/53eecb218882bf58d9c0ad2329cda4ce9b6c85a2/source/OpenBVE/Parsers/Script/TrackFollowingObjectParser.cs#L86-L102
[train]: https://github.com/leezer3/OpenBVE/blob/53eecb218882bf58d9c0ad2329cda4ce9b6c85a2/source/Plugins/Train.OpenBve/Train/XML/TrainXmlParser.cs#L109-L165
[particle]: https://github.com/leezer3/OpenBVE/blob/53eecb218882bf58d9c0ad2329cda4ce9b6c85a2/source/Plugins/Train.OpenBve/Train/XML/TrainXmlParser.CarNode.cs#L440-L470
[materials]: https://github.com/leezer3/OpenBVE/blob/53eecb218882bf58d9c0ad2329cda4ce9b6c85a2/source/Plugins/Object.CsvB3d/Plugin.NewParser.cs#L294-L392
[animated]: https://github.com/leezer3/OpenBVE/blob/53eecb218882bf58d9c0ad2329cda4ce9b6c85a2/source/Plugins/Object.Animated/Plugin.Parser.cs#L152-L202
[sound]: https://github.com/leezer3/OpenBVE/blob/53eecb218882bf58d9c0ad2329cda4ce9b6c85a2/source/Plugins/Object.Animated/Plugin.Parser.cs#L302-L368
[gif]: https://github.com/leezer3/OpenBVE/blob/53eecb218882bf58d9c0ad2329cda4ce9b6c85a2/source/Plugins/Texture.BmpGifJpegPngTiff/Plugin.Parser.cs#L46-L94
[loksim]: https://github.com/leezer3/OpenBVE/blob/53eecb218882bf58d9c0ad2329cda4ce9b6c85a2/source/Plugins/Object.LokSim/Plugin.cs
[msts]: https://github.com/leezer3/OpenBVE/blob/53eecb218882bf58d9c0ad2329cda4ce9b6c85a2/source/Plugins/Object.Msts/Plugin.cs
