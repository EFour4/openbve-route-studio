//! Full-route filters. Cache only sorted entity IDs and format visible rows on demand.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum OutlinerTab {
    All,
    Stations,
    Sections,
    Signals,
    Beacons,
    Nearby,
    Objects,
    Walls,
    Poles,
    Rails,
    Dikes,
    Forms,
    Roofs,
    Cracks,
    Ground,
    Limits,
    Stops,
}
impl OutlinerTab {
    pub(super) const ALL: [Self; 17] = [
        Self::All,
        Self::Stations,
        Self::Sections,
        Self::Signals,
        Self::Beacons,
        Self::Nearby,
        Self::Objects,
        Self::Walls,
        Self::Poles,
        Self::Rails,
        Self::Dikes,
        Self::Forms,
        Self::Roofs,
        Self::Cracks,
        Self::Ground,
        Self::Limits,
        Self::Stops,
    ];
    pub(super) fn key(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Stations => "stations",
            Self::Sections => "sections",
            Self::Signals => "signals",
            Self::Beacons => "beacons",
            Self::Nearby => "nearby",
            Self::Objects => "objects",
            Self::Walls => "walls",
            Self::Poles => "poles",
            Self::Rails => "rails",
            Self::Dikes => "dikes",
            Self::Forms => "forms",
            Self::Roofs => "roofs",
            Self::Cracks => "cracks",
            Self::Ground => "ground",
            Self::Limits => "limits",
            Self::Stops => "stops",
        }
    }
    fn label(self, l: Locale) -> &'static str {
        match self {
            Self::All => tr(l, "All entities", "所有項目"),
            Self::Stations => tr(l, "Stations", "車站"),
            Self::Sections => tr(l, "Sections", "閉塞區間"),
            Self::Signals => tr(l, "Signals", "信號機"),
            Self::Beacons => tr(l, "Beacons", "應答器"),
            Self::Nearby => tr(l, "Nearby", "鄰近物件"),
            Self::Objects => tr(l, "Free objects", "自由物件"),
            Self::Walls => tr(l, "Walls", "牆身"),
            Self::Poles => tr(l, "Poles", "架空電纜支柱"),
            Self::Rails => tr(l, "Rails", "軌道"),
            Self::Dikes => tr(l, "Dikes", "路基"),
            Self::Forms => tr(l, "Platforms", "月台"),
            Self::Roofs => tr(l, "Roofs", "上蓋"),
            Self::Cracks => tr(l, "Track infills", "軌道間填補物"),
            Self::Ground => tr(l, "Ground", "地面"),
            Self::Limits => tr(l, "Speed limits", "速度限制"),
            Self::Stops => tr(l, "Stop positions", "停車位置"),
        }
    }
    fn for_kind(kind: EntityKind) -> Self {
        use EntityKind::*;
        match kind {
            Station => Self::Stations,
            Section => Self::Sections,
            SigF | FunctionalSignal => Self::Signals,
            Beacon => Self::Beacons,
            FreeObj => Self::Objects,
            Wall => Self::Walls,
            Pole => Self::Poles,
            Rail => Self::Rails,
            Dike => Self::Dikes,
            Form => Self::Forms,
            Roof => Self::Roofs,
            Crack => Self::Cracks,
            Ground => Self::Ground,
            Limit => Self::Limits,
            Stop => Self::Stops,
        }
    }
}

impl EditorApp {
    pub(super) fn outliner_rows(&self) -> Vec<EntityId> {
        let Some(route) = self.route.as_ref() else {
            return Vec::new();
        };
        let needle = self.outliner_filter.trim().to_lowercase();
        let matches = |entity: &Entity| -> bool {
            if needle.is_empty() {
                return true;
            }
            self.locale
                .entity(&entity.label)
                .to_lowercase()
                .contains(&needle)
                || entity.label.to_lowercase().contains(&needle)
                || entity.provenance.raw.to_lowercase().contains(&needle)
                || entity
                    .asset
                    .as_ref()
                    .is_some_and(|asset| asset.display_path().to_lowercase().contains(&needle))
        };
        let near = self.outliner_tab == OutlinerTab::Nearby;
        let order = |e: &Entity| {
            if near {
                (e.track_pos - self.reference_track_pos).abs()
            } else {
                e.track_pos
            }
        };
        let mut rows: Vec<_> = route
            .scene
            .entities
            .iter()
            .filter(|e| {
                let included = match self.outliner_tab {
                    OutlinerTab::All => true,
                    OutlinerTab::Nearby => order(e) <= self.nearby_radius,
                    category => category == OutlinerTab::for_kind(e.kind),
                };
                included && matches(e)
            })
            .map(|e| (order(e), e.id))
            .collect();
        rows.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        rows.into_iter().map(|(_, id)| id).collect()
    }

    pub(super) fn draw_outliner(&mut self, ui: &mut egui::Ui) {
        let lang = self.locale;
        ui.add_space(4.0);
        ui.heading(lang.tr("Route Outliner"));
        self.dirty_label(ui);
        ui.add(
            egui::TextEdit::singleline(&mut self.outliner_filter)
                .hint_text(lang.tr("Filter label, raw command, asset path…"))
                .desired_width(f32::INFINITY),
        );
        egui::ComboBox::from_id_salt("outliner-kind")
            .width(ui.available_width())
            .selected_text(self.outliner_tab.label(lang))
            .show_ui(ui, |ui| {
                for tab in OutlinerTab::ALL {
                    ui.selectable_value(&mut self.outliner_tab, tab, tab.label(lang));
                }
            });
        if self.outliner_tab == OutlinerTab::Nearby {
            ui.horizontal_wrapped(|ui| {
                ui.label(lang.tr("Radius"));
                if ui.small_button(lang.tr("Reset")).clicked() {
                    self.nearby_radius = NEARBY_DEFAULT_M;
                }
                ui.add(
                    egui::Slider::new(&mut self.nearby_radius, 25.0..=2000.0)
                        .suffix(" m")
                        .fixed_decimals(0),
                );
            });
            ui.small(local!(
                lang,
                "Around TrackPos {:.3} km (last Track-Follow position)",
                "里程 {:.3} km 附近（上次跟隨位置）",
                self.reference_track_pos / 1000.0
            ));
        }
        let key = OutlinerKey {
            tab: self.outliner_tab,
            locale: self.locale,
            filter: self.outliner_filter.clone(),
            nearby: (self.outliner_tab == OutlinerTab::Nearby)
                .then_some((self.reference_track_pos, self.nearby_radius)),
        };
        if self
            .panels
            .rows
            .as_ref()
            .is_none_or(|cached| cached.key != key)
        {
            self.panels.rows = Some(OutlinerRows {
                key,
                rows: self.outliner_rows(),
            });
        }
        let Some(OutlinerRows { rows, .. }) = &self.panels.rows else {
            return;
        };
        ui.separator();
        ui.small(local!(
            lang,
            "{} item(s) · click to select",
            "共 {} 項 · 按一下選取",
            rows.len()
        ));
        let mut clicked: Option<EntityId> = None;
        let Some(route) = &self.route else { return };
        egui::ScrollArea::vertical()
            .id_salt(("outliner-list", self.outliner_tab, &self.outliner_filter))
            .auto_shrink([false, false])
            .show_rows(ui, ui.spacing().interact_size.y, rows.len(), |ui, range| {
                for id in &rows[range] {
                    let Some(entity) = route.scene.entity(*id) else {
                        continue;
                    };
                    let label = lang.entity(&entity.label);
                    let selected = self.selected == Some(*id);
                    let response = ui
                        .push_id(*id, |ui| {
                            ui.add(egui::Button::selectable(selected, label.as_str()).truncate())
                        })
                        .inner;
                    if response
                        .on_hover_ui(|ui| {
                            ui.label(&label);
                            if let Some(asset) = &entity.asset {
                                ui.label(asset.display_path());
                            }
                            let p = &entity.provenance;
                            if p.is_present() {
                                ui.monospace(format!("{}:{}\n{}", p.file.display(), p.line, p.raw));
                            } else {
                                ui.label(&p.canonical);
                            }
                        })
                        .clicked()
                    {
                        clicked = Some(*id)
                    }
                }
            });
        if let Some(id) = clicked {
            self.selected = Some(id);
            self.select_entity();
            self.selected_hit = None;
            let station_index = self.route.as_ref().and_then(|route| {
                route
                    .scene
                    .station_jumps
                    .iter()
                    .position(|station| station.entity == id)
            });
            self.selected_jump = station_index;
        }
    }
}
