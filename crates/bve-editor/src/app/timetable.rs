//! Clock, train graph and traffic transactions.
use super::*;
use bve_core::{
    traffic::{preceding, Service, Waypoint},
    CstNodeId, RouteIndex, Seconds,
};
use eframe::egui::Color32;
use std::collections::BTreeMap;
pub(super) struct Train {
    pub name: String,
    pub pos: TrackPos,
    pub rail: RailIndex,
    pub reverse: bool,
    pub back: bool,
    pub pre: bool,
}
#[derive(Default)]
pub(super) struct Table {
    pub open: bool,
    pub draft: Service,
    services: Vec<(Option<CstNodeId>, String, Service)>,
    editing: Option<CstNodeId>,
    page: usize,
    directives: Vec<bve_core::traffic::Directive>,
    graph_cache: Vec<Vec<(Clock, TrackPos)>>,
    player: Vec<(Clock, TrackPos)>,
    pre: Vec<(Clock, TrackPos)>,
    interval: Vec<i64>,
    folder: String,
    dirs: Vec<String>,
    headway: i64,
    delta: i64,
    ripple: bool,
    fields: Vec<[String; 12]>,
    mileage: Vec<f64>,
    pre_mileage: std::collections::HashMap<CstNodeId, f64>,
    message: String,
}
pub(super) fn token(t: &str) -> Option<Clock> {
    Clock::parse(
        t.split_once(':')
            .map(|(_, time)| time)
            .filter(|_| t.starts_with("S:") || t.starts_with("T:"))
            .unwrap_or(t),
    )
}
fn time_arg(s: &str, c: Clock) -> String {
    if let Some((mode, _)) = s
        .split_once(':')
        .filter(|(m, _)| m.chars().all(char::is_alphabetic))
    {
        format!("{mode}:{}", c.csv())
    } else {
        c.csv()
    }
}
fn shift(idx: &RouteIndex, start: usize, seconds: i64) -> Vec<Patch> {
    let mut ops = vec![];
    for s in idx.stations.iter().skip(start) {
        for (i, v) in [(1, &s.arrival_time), (2, &s.departure_time)] {
            if let Some(c) = token(v) {
                ops.push(Patch::Set(s.origin.node, i, time_arg(v, c.shift(seconds))))
            }
        }
    }
    ops
}
fn travel(idx: &RouteIndex, a: f64, b: f64) -> f64 {
    let mut x = a;
    let mut limit = 80.;
    let mut total = 0.;
    for l in idx.limits.iter().take_while(|l| l.track_pos.0 < b) {
        if l.track_pos.0 > x {
            total += (l.track_pos.0 - x) * 3.6 / limit;
            x = l.track_pos.0
        }
        limit = if l.speed.0 > 0. { l.speed.0 } else { 120. };
    }
    total + (b - x) * 3.6 / limit
}
impl Table {
    pub fn refresh(&mut self, d: &RouteDocument, files: &BTreeMap<String, String>) -> bool {
        self.message.clear();
        self.player.clear();
        self.fields.clear();
        self.mileage.clear();

        if self.headway == 0 {
            self.headway = -120
        }
        let idx = d.index();
        for s in &idx.stations {
            for text in [&s.arrival_time, &s.departure_time] {
                if let Some(t) = token(text) {
                    self.player.push((t, s.track_pos))
                }
            }
            let mut row = std::array::from_fn(|_| String::new());
            if let Some(expr) = d
                .file(s.origin.span.file)
                .and_then(|f| f.expr(s.origin.node))
            {
                if let Some(inv) = bve_core::parse_invocation(expr.raw()) {
                    for (i, v) in row.iter_mut().enumerate() {
                        *v = inv
                            .arg(expr.raw(), i)
                            .unwrap_or_default()
                            .trim()
                            .to_string();
                    }
                }
            }
            for time in &mut row[1..=2] {
                if let Some(c) = token(time) {
                    *time = c.display()
                }
            }
            self.fields.push(row);
            self.mileage.push(s.track_pos.0 / 1000.);
        }
        // Referenced XML versions have immutable names. Placement-only
        // transactions must not re-open trains or resample their full graphs.
        if self.directives == idx.traffic {
            return false;
        }
        self.directives.clone_from(&idx.traffic);
        self.services.clear();
        self.pre.clear();
        self.pre_mileage.clear();
        self.interval.clear();
        self.folder.clear();
        for cmd in &idx.traffic {
            let Some(val) = cmd.values.first() else {
                continue;
            };
            match cmd.name.as_str() {
                "train.folder" => self.folder = val.clone(),
                "train.interval" => {
                    self.interval = cmd.values.iter().filter_map(|s| s.parse().ok()).collect()
                }
                "track.pretrain" => {
                    if let Some(t) = Clock::parse(val) {
                        self.pre.push((t, cmd.position))
                    }
                }
                "route.tfoxml" | "track.tfoxml" => {
                    let path = d.asset_roots().route_dir().join(val.replace('\\', "/"));
                    let xml = files
                        .get(val)
                        .cloned()
                        .or_else(|| std::fs::read_to_string(path).ok());
                    if let Some(s) = xml.and_then(|xml| Service::parse(&xml).ok()) {
                        self.services.push((Some(cmd.origin.node), val.clone(), s))
                    } else {
                        self.message = format!("XML ? {val}")
                    }
                }
                _ => {}
            }
        }
        self.pre.sort_by_key(|p| p.0);
        self.graph_cache = self
            .services
            .iter()
            .map(|(_, _, s)| {
                let mut points = vec![];
                for i in 0..3600 {
                    let t = s.start.shift(i * 5);
                    if let Some((x, _, _)) = s.sample(Seconds(t.0 as f64)) {
                        points.push((t, x))
                    } else {
                        break;
                    }
                }
                points
            })
            .collect();
        true
    }
    pub fn trains(&self, time: Seconds) -> Vec<Train> {
        let mut result = vec![];
        let mut add = |pos| {
            result.push(Train {
                name: self.folder.clone(),
                pos,
                rail: RailIndex(0),
                back: false,
                reverse: false,
                pre: true,
            })
        };
        if let Some(p) = preceding(&self.pre, time) {
            add(p)
        }
        for dt in &self.interval {
            if let Some(p) = preceding(&self.player, Seconds(time.0 + *dt as f64)) {
                add(p)
            }
        }
        for (_, _, service) in &self.services {
            if let Some((pos, rail, back)) = service.sample(time) {
                result.push(Train {
                    name: service.directory.clone(),
                    pos,
                    rail,
                    back,
                    reverse: service.reversed,
                    pre: false,
                })
            }
        }
        result
    }
    fn graph(&self, ui: &mut egui::Ui, time: &mut f64, l: Locale) {
        let (rect, response) = ui.allocate_exact_size(
            egui::vec2(ui.available_width().max(480.), 178.),
            egui::Sense::click_and_drag(),
        );
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 3., Color32::from_rgb(22, 28, 36));
        use std::borrow::Cow;
        let mut series = vec![
            (Cow::Borrowed(self.player.as_slice()), Color32::LIGHT_BLUE),
            (Cow::Borrowed(self.pre.as_slice()), Color32::GOLD),
        ];
        for dt in &self.interval {
            series.push((
                self.player
                    .iter()
                    .map(|(t, x)| (t.shift(-dt), *x))
                    .collect(),
                Color32::LIGHT_GREEN,
            ))
        }
        for points in &self.graph_cache {
            series.push((Cow::Borrowed(points.as_slice()), Color32::LIGHT_RED))
        }
        let mut min = f64::MAX;
        let mut max = 0_f64;
        let mut end = 1_f64;
        for (c, x) in series.iter().flat_map(|v| v.0.iter()) {
            min = min.min(c.0 as f64);
            max = max.max(c.0 as f64);
            end = end.max(x.0)
        }
        if min > max {
            return;
        }
        let r = rect.shrink2(egui::vec2(43., 19.));
        let map = |a: f64, b: f64| {
            egui::pos2(
                r.left() + r.width() * ((a - min) / (max - min).max(1.)) as f32,
                r.bottom() - r.height() * (b / end) as f32,
            )
        };
        let mut conflict = false;
        for i in 0..=4 {
            let u = i as f64 / 4.;
            let x = min + (max - min) * u;
            p.line_segment([map(x, 0.), map(x, end)], (1., Color32::DARK_GRAY));
            p.text(
                map(x, 0.),
                egui::Align2::CENTER_TOP,
                Clock(x as u32).display(),
                egui::FontId::monospace(11.),
                Color32::LIGHT_GRAY,
            );
            p.text(
                map(min, u * end),
                egui::Align2::RIGHT_CENTER,
                format!("{:.1} ", u * end / 1000.),
                egui::FontId::monospace(11.),
                Color32::GRAY,
            );
        }
        for (i, (line, c)) in series.iter().enumerate() {
            for pair in line.windows(2) {
                let [(a, x), (b, y)] = [pair[0], pair[1]];
                p.line_segment([map(a.0 as f64, x.0), map(b.0 as f64, y.0)], (2., *c));
                if i > 0
                    && i <= self.interval.len() + 1
                    && self
                        .player
                        .iter()
                        .any(|(t, s)| (s.0 - x.0).abs() < 25. && t.0.abs_diff(a.0) < 60)
                {
                    conflict = true
                }
            }
        }
        if let Some(pos) = response.interact_pointer_pos() {
            *time = min + (max - min) * ((pos.x - r.left()) / r.width()).clamp(0., 1.) as f64
        }
        p.line_segment([map(*time, 0.), map(*time, end)], (1., Color32::WHITE));
        p.text(
            rect.left_top() + egui::vec2(6., 2.),
            egui::Align2::LEFT_TOP,
            tr(
                l,
                "km   • Player / PreTrain / Interval / TFO",
                "公里   • 玩家列車／前車／班距／鄰線列車",
            ),
            egui::FontId::proportional(12.),
            Color32::LIGHT_BLUE,
        );
        if conflict {
            ui.colored_label(
                Color32::GOLD,
                tr(l, "Headway under 60 seconds", "列車間距少於 60 秒"),
            );
        }
    }
}
fn num(ui: &mut egui::Ui, n: &mut f64) {
    ui.add(egui::DragValue::new(n).speed(0.1));
}
fn entry(ui: &mut egui::Ui, text: &mut String, width: f32) -> bool {
    ui.add_sized(
        [width, 20.],
        egui::TextEdit::singleline(text)
            .desired_width(width)
            .clip_text(false),
    )
    .lost_focus()
}
impl EditorApp {
    pub(super) fn timetable(&mut self, ctx: &egui::Context) {
        let Some(r) = self.route.as_mut() else { return };
        let l = self.locale;
        let t = |a, b| tr(l, a, b);
        let tab = &mut self.studio.table;
        if !tab.open {
            return;
        }
        let idx = r.history.doc.index();
        let mut ops = vec![];
        let mut jump = None;
        let mut moved = None;
        let mut applied_xml = None;
        let mut open = true;
        egui::Window::new(t("Timetable & Traffic", "時間表與 AI 列車"))
            .open(&mut open)
            .default_size([1060., 610.])
            .default_pos([220., 175.])
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    for (i, name) in [
                        t("Schedule", "行車時間表"),
                        t("Preceding trains", "前車跟馳"),
                        t("Track-following trains", "沿線 AI 列車"),
                        t("Stop markers & textures", "停車標與時間表貼圖"),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        ui.selectable_value(&mut tab.page, i, name);
                    }
                });
                tab.graph(ui, &mut self.studio.time, l);
                ui.separator();
                if tab.page == 0 {
                    ui.horizontal_wrapped(|ui| {
                        ui.add(
                            egui::DragValue::new(&mut tab.delta)
                                .suffix(" s")
                                .custom_formatter(|v, _| {
                                    format!(
                                        "{}{}",
                                        if v < 0. { "-" } else { "+" },
                                        Clock(v.abs() as u32).display()
                                    )
                                })
                                .custom_parser(|v| {
                                    Clock::parse(v.trim_start_matches(['+', '-'])).map(|c| {
                                        c.0 as f64 * if v.starts_with('-') { -1. } else { 1. }
                                    })
                                }),
                        );
                        if ui.button(t("Shift timetable", "全線班次平移")).clicked() {
                            ops = shift(idx, 0, tab.delta)
                        }
                        ui.checkbox(&mut tab.ripple, t("Ripple downstream", "後續車站連鎖順延"));
                        if ui
                            .button(t("Calculate from limits", "依限速推算行車時間"))
                            .clicked()
                        {
                            let mut prev = None;
                            for s in &idx.stations {
                                if let Some((p, clock)) = prev {
                                    let arrival: Clock = Clock(clock)
                                        .shift(travel(idx, p, s.track_pos.0).ceil() as i64);
                                    let departure =
                                        arrival.shift(s.stop_duration.map_or(20., |v| v.0) as i64);
                                    ops.push(Patch::Set(s.origin.node, 1, arrival.csv()));
                                    ops.push(Patch::Set(s.origin.node, 2, departure.csv()));
                                    prev = Some((s.track_pos.0, departure.0))
                                } else {
                                    prev = Some((
                                        s.track_pos.0,
                                        token(&s.departure_time)
                                            .or_else(|| token(&s.arrival_time))
                                            .unwrap_or(Clock(self.studio.time as u32))
                                            .0,
                                    ))
                                }
                            }
                        }
                        if ui.button(t("+ Station", "＋新增車站")).clicked() {
                            ops.push(Patch::Insert(
                                Some(TrackPos(self.track_pos)),
                                format!(
                                    "Track.Sta {};{};{};0;L;0;0;;20;100",
                                    t("Station", "車站"),
                                    Clock(self.studio.time as u32).csv(),
                                    Clock(self.studio.time as u32).shift(20).csv()
                                ),
                            ))
                        }
                    });
                    egui::ScrollArea::both()
                        .max_height(335.)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.set_min_width(1470.);
                            egui::Grid::new("schedule")
                                .striped(true)
                                .min_col_width(28.)
                                .show(ui, |ui| {
                                    for label in [
                                        "↗",
                                        t("Name", "車站名稱"),
                                        "km",
                                        "Δ m",
                                        t("Arrival", "到站"),
                                        t("Departure", "開車"),
                                        t("Dwell s", "停站秒數"),
                                        t("Run", "行車"),
                                        "km/h",
                                        t("Doors", "車門"),
                                        t("Red", "紅燈"),
                                        "%",
                                        t("Arrival sound", "到站音效"),
                                        t("Departure sound", "開車音效"),
                                        t("Pass alarm", "通過警報"),
                                        t("System", "系統"),
                                        t("Table", "時間表"),
                                    ] {
                                        ui.strong(label);
                                    }
                                    ui.end_row();
                                    for (i, s) in idx.stations.iter().enumerate() {
                                        let n = s.origin.node;
                                        let prev =
                                            i.checked_sub(1).and_then(|i| idx.stations.get(i));
                                        let dist =
                                            prev.map_or(0., |p| s.track_pos.0 - p.track_pos.0);
                                        let arrival = token(&s.arrival_time);
                                        let departure = token(&s.departure_time);
                                        let run = arrival
                                            .zip(prev.and_then(|v| token(&v.departure_time)))
                                            .map(|(a, b)| a.0 as i64 - b.0 as i64);
                                        if ui
                                            .button("↗")
                                            .on_hover_text(t(
                                                "Teleport & sync clock",
                                                "跳轉並同步預覽時間",
                                            ))
                                            .clicked()
                                        {
                                            jump = Some((i, arrival.or(departure)))
                                        }
                                        let row = &mut tab.fields[i];
                                        let mut commit = None;
                                        if entry(ui, &mut row[0], 92.) && row[0] != s.name {
                                            commit = Some(0)
                                        }
                                        let resp = ui.add(
                                            egui::DragValue::new(&mut tab.mileage[i])
                                                .speed(0.001)
                                                .fixed_decimals(3),
                                        );
                                        if (resp.drag_stopped() || resp.lost_focus())
                                            && (tab.mileage[i] * 1000. - s.track_pos.0).abs() > 1e-6
                                        {
                                            moved = Some((n, TrackPos(tab.mileage[i] * 1000.)))
                                        }
                                        ui.label(format!("{dist:.0}"));
                                        for j in [1, 2, 8] {
                                            if entry(
                                                ui,
                                                &mut row[j],
                                                if j == 8 { 44. } else { 78. },
                                            ) {
                                                commit = Some(j)
                                            }
                                        }
                                        if let Some(v) = run {
                                            let valid = v > 0
                                                && prev.is_some_and(|p| {
                                                    v as f64
                                                        >= travel(idx, p.track_pos.0, s.track_pos.0)
                                                })
                                                && departure
                                                    .is_none_or(|d| arrival.is_none_or(|a| a <= d));
                                            let color = if valid {
                                                Color32::LIGHT_GREEN
                                            } else {
                                                Color32::LIGHT_RED
                                            };
                                            ui.colored_label(
                                                color,
                                                format!("{}:{:02}", v / 60, v.abs() % 60),
                                            );
                                            ui.colored_label(
                                                color,
                                                format!("{:.1}", dist * 3.6 / v.max(1) as f64),
                                            );
                                        } else {
                                            ui.label("—");
                                            ui.label("—");
                                        }
                                        let sides = [
                                            ("L", t("Left", "左門")),
                                            ("R", t("Right", "右門")),
                                            ("B", t("Both", "雙側")),
                                            ("N", t("Pass", "通過")),
                                        ];
                                        let side = match row[4].as_str() {
                                            "L" | "-1" => 0,
                                            "R" | "1" => 1,
                                            "B" => 2,
                                            _ => 3,
                                        };
                                        egui::ComboBox::from_id_salt(("doors", i))
                                            .width(59.)
                                            .selected_text(sides[side].1)
                                            .show_ui(ui, |ui| {
                                                for (v, label) in sides {
                                                    if ui
                                                        .selectable_value(
                                                            &mut row[4],
                                                            v.into(),
                                                            label,
                                                        )
                                                        .changed()
                                                    {
                                                        commit = Some(4)
                                                    }
                                                }
                                            });
                                        let mut red = s.forced_red_signal;
                                        if ui.checkbox(&mut red, "").changed() {
                                            row[5] = u8::from(red).to_string();
                                            commit = Some(5)
                                        }
                                        for j in [9, 7, 10, 3, 6, 11] {
                                            if entry(
                                                ui,
                                                &mut row[j],
                                                if j == 7 || j == 10 { 130. } else { 46. },
                                            ) {
                                                commit = Some(j)
                                            }
                                        }
                                        if let Some(j) = commit {
                                            let mut value = row[j].clone();
                                            let mut delta = 0;
                                            if j == 1 || j == 2 {
                                                if let Some(c) = Clock::parse(&value) {
                                                    if Some(c)
                                                        == (if j == 1 {
                                                            arrival
                                                        } else {
                                                            departure
                                                        })
                                                    {
                                                        ui.end_row();
                                                        continue;
                                                    }
                                                    delta = c.0 as i64
                                                        - if j == 1 { arrival } else { departure }
                                                            .unwrap_or(c)
                                                            .0
                                                            as i64;
                                                    value = time_arg(
                                                        if j == 1 {
                                                            &s.arrival_time
                                                        } else {
                                                            &s.departure_time
                                                        },
                                                        c,
                                                    )
                                                } else {
                                                    tab.message =
                                                        t("Invalid time", "時間格式無效").into();
                                                    ui.end_row();
                                                    continue;
                                                }
                                            }
                                            if j == 8 {
                                                let Some(seconds) = value
                                                    .parse::<f64>()
                                                    .ok()
                                                    .filter(|s| s.is_finite() && *s >= 0.)
                                                else {
                                                    tab.message =
                                                        t("Invalid dwell", "停站時間無效").into();
                                                    ui.end_row();
                                                    continue;
                                                };
                                                delta = (seconds
                                                    - s.stop_duration.map_or(0., |v| v.0))
                                                .round()
                                                    as i64
                                            }
                                            ops.push(Patch::Set(n, j, value));
                                            if tab.ripple && delta != 0 {
                                                if j != 2 {
                                                    if let Some(d) = departure {
                                                        ops.push(Patch::Set(
                                                            n,
                                                            2,
                                                            time_arg(
                                                                &s.departure_time,
                                                                d.shift(delta),
                                                            ),
                                                        ))
                                                    }
                                                }
                                                ops.extend(shift(idx, i + 1, delta));
                                            }
                                        }
                                        if ui.button("×").clicked() {
                                            ops.push(Patch::Delete(n))
                                        }
                                        ui.end_row()
                                    }
                                });
                        });
                } else if tab.page == 1 {
                    ui.horizontal(|ui| {
                        ui.label(t("Headway", "前車時差"));
                        ui.add(egui::DragValue::new(&mut tab.headway).suffix(" s"));
                        if ui
                            .button(t("Generate from player", "按玩家時間表產生前車"))
                            .clicked()
                        {
                            for d in &idx.traffic {
                                if d.name == "track.pretrain" {
                                    ops.push(Patch::Delete(d.origin.node))
                                }
                            }
                            for s in &idx.stations {
                                if let Some(c) =
                                    token(&s.arrival_time).or_else(|| token(&s.departure_time))
                                {
                                    ops.push(Patch::Insert(
                                        Some(s.track_pos),
                                        format!("Track.PreTrain {}", c.shift(tab.headway).csv()),
                                    ))
                                }
                            }
                        }
                        if ui.button(t("+ Waypoint", "＋行車點")).clicked() {
                            ops.push(Patch::Insert(
                                Some(TrackPos(self.track_pos)),
                                format!("Track.PreTrain {}", Clock(self.studio.time as u32).csv()),
                            ))
                        }
                    });
                }
                if tab.page == 1 || tab.page == 3 {
                    if tab.page == 3 {
                        ui.horizontal(|ui| {
                            for name in ["Train.Timetable(0).Day", "Train.Timetable(0).Night"] {
                                if ui.button(format!("+ {name}")).clicked() {
                                    ops.push(Patch::Insert(None, format!("{name} timetable.png")))
                                }
                            }
                        });
                    } else {
                        ui.horizontal(|ui| {
                            for name in ["Train.Folder", "Train.Interval"] {
                                if !idx.traffic.iter().any(|d| d.name == name.to_lowercase())
                                    && ui.button(format!("+ {name}")).clicked()
                                {
                                    ops.push(Patch::Insert(
                                        None,
                                        format!(
                                            "{name} {}",
                                            if name == "Train.Interval" {
                                                "120"
                                            } else {
                                                "Train"
                                            }
                                        ),
                                    ))
                                }
                            }
                        });
                    }
                    egui::ScrollArea::vertical()
                        .max_height(320.)
                        .show(ui, |ui| {
                            for d in &idx.traffic {
                                if d.name.ends_with("tfoxml")
                                    || d.name.contains("timetable") != (tab.page == 3)
                                {
                                    continue;
                                }
                                ui.horizontal(|ui| {
                                    ui.label(&d.name);
                                    if d.name == "track.pretrain" {
                                        let x = tab
                                            .pre_mileage
                                            .entry(d.origin.node)
                                            .or_insert(d.position.0);
                                        let mileage = ui.add(
                                            egui::DragValue::new(&mut *x).speed(1.).suffix(" m"),
                                        );
                                        if (mileage.drag_stopped() || mileage.lost_focus())
                                            && *x != d.position.0
                                        {
                                            ops.push(Patch::Delete(d.origin.node));
                                            ops.push(Patch::Insert(
                                                Some(TrackPos(*x)),
                                                format!("Track.PreTrain {}", d.values.join(";")),
                                            ))
                                        }
                                    }
                                    for (j, val) in d.values.iter().enumerate() {
                                        if let Some(value) = buffer(ui, (d.origin.node, j), val) {
                                            if d.name == "track.pretrain" {
                                                if let Some(clock) = Clock::parse(&value) {
                                                    ops.push(Patch::Set(
                                                        d.origin.node,
                                                        j,
                                                        clock.csv(),
                                                    ));
                                                } else {
                                                    tab.message =
                                                        t("Invalid time", "時間格式無效").into();
                                                }
                                            } else {
                                                ops.push(Patch::Set(d.origin.node, j, value))
                                            }
                                        }
                                    }
                                    if ui.button("×").clicked() {
                                        ops.push(Patch::Delete(d.origin.node))
                                    }
                                });
                            }
                            if tab.page == 3 {
                                for stop in &idx.stops {
                                    ui.horizontal(|ui| {
                                        let label = idx
                                            .stations
                                            .iter()
                                            .rev()
                                            .find(|s| s.track_pos <= stop.track_pos)
                                            .map_or("—", |s| s.name.as_str());
                                        ui.label(format!("{label} • {:.1} m", stop.track_pos.0));
                                        for (j, val) in [
                                            stop.direction.to_string(),
                                            stop.backward_tolerance.0.to_string(),
                                            stop.forward_tolerance.0.to_string(),
                                            stop.cars.to_string(),
                                        ]
                                        .iter()
                                        .enumerate()
                                        {
                                            if let Some(value) =
                                                buffer(ui, (stop.origin.node, j), val)
                                            {
                                                ops.push(Patch::Set(stop.origin.node, j, value))
                                            }
                                        }
                                        if ui.button("×").clicked() {
                                            ops.push(Patch::Delete(stop.origin.node))
                                        }
                                    });
                                }
                                if ui.button("+ Track.Stop").clicked() {
                                    ops.push(Patch::Insert(
                                        Some(TrackPos(self.track_pos)),
                                        "Track.Stop 0;5;5;0".into(),
                                    ))
                                }
                            }
                        });
                }
                if tab.page == 2 {
                    ui.horizontal_wrapped(|ui| {
                        if ui.button(t("New", "新增")).clicked() {
                            tab.draft = Service::default();
                            tab.draft.start = Clock(self.studio.time as u32);
                            tab.editing = None
                        }
                        if ui.button(t("Duplicate", "複製")).clicked() {
                            tab.editing = None
                        }
                        if ui.button(t("Open XML…", "開啟 XML…")).clicked() {
                            if let Some(path) = rfd::FileDialog::new()
                                .add_filter("TFO", &["xml"])
                                .pick_file()
                            {
                                match std::fs::read_to_string(path)
                                    .map_err(|e| e.to_string())
                                    .and_then(|s| Service::parse(&s))
                                {
                                    Ok(s) => {
                                        tab.draft = s;
                                        tab.editing = None
                                    }
                                    Err(e) => tab.message = e,
                                }
                            }
                        }
                        let selected = tab
                            .services
                            .iter()
                            .find(|v| v.0 == tab.editing)
                            .map_or(t("Services", "班次"), |s| s.1.as_str());
                        egui::ComboBox::from_id_salt("service")
                            .selected_text(selected)
                            .width(340.)
                            .show_ui(ui, |ui| {
                                for (id, name, s) in &tab.services {
                                    if ui.selectable_label(tab.editing == *id, name).clicked() {
                                        tab.editing = *id;
                                        tab.draft = s.clone();
                                    }
                                }
                            });
                    });
                    let draft = &mut tab.draft;
                    ui.horizontal(|ui| {
                        ui.label(t("Appearance", "出現時間"));
                        clock(ui, &mut draft.start);
                        ui.label(t("Duration", "顯示時長"));
                        clock(ui, &mut draft.leave);
                        ui.checkbox(&mut draft.reversed, t("Reverse consist", "反向編組"));
                        ui.text_edit_singleline(&mut draft.directory);
                        if ui.button(t("Discover trains", "搜尋列車")).clicked() {
                            tab.dirs = r
                                .history
                                .doc
                                .asset_roots()
                                .train_roots()
                                .iter()
                                .filter_map(|p| p.read_dir().ok())
                                .flatten()
                                .flatten()
                                .filter(|e| e.path().is_dir())
                                .map(|e| e.file_name().to_string_lossy().into_owned())
                                .collect()
                        }
                        egui::ComboBox::from_id_salt("trains")
                            .selected_text(t("Consist", "列車編組"))
                            .show_ui(ui, |ui| {
                                for dir in &tab.dirs {
                                    ui.selectable_value(&mut draft.directory, dir.clone(), dir);
                                }
                            });
                    });
                    egui::ScrollArea::both().max_height(250.).show(ui, |ui| {
                        egui::Grid::new("points").striped(true).show(ui, |ui| {
                            for name in [
                                "m",
                                t("Rail", "軌道"),
                                t("Dwell", "停站時間"),
                                t("Doors", "車門"),
                                "±",
                                "km/h",
                                t("Accel.", "加速"),
                                t("Brake", "減速"),
                                t("Point", "通過點"),
                            ] {
                                ui.strong(name);
                            }
                            ui.end_row();
                            let mut remove = None;
                            for (i, w) in draft.stops.iter_mut().enumerate() {
                                num(ui, &mut w.pos.0);
                                ui.add(egui::DragValue::new(&mut w.rail.0));
                                clock(ui, &mut w.dwell);
                                entry(ui, &mut w.doors, 42.);
                                if ui.button(w.direction.to_string()).clicked() {
                                    w.direction *= -1
                                }
                                num(ui, &mut w.speed.0);
                                num(ui, &mut w.rates[0]);
                                num(ui, &mut w.rates[1]);
                                ui.checkbox(&mut w.point, "");
                                if ui.button("×").clicked() {
                                    remove = Some(i)
                                }
                                ui.end_row();
                            }
                            if let Some(i) = remove {
                                draft.stops.remove(i);
                            }
                        });
                    });
                    ui.horizontal(|ui| {
                        if ui.button(t("+ Waypoint", "＋行車點")).clicked() {
                            draft.stops.push(Waypoint {
                                pos: TrackPos(self.track_pos),
                                rail: RailIndex(self.track_rail),
                                ..Default::default()
                            })
                        }
                        ui.toggle_value(
                            &mut self.studio.pick_stop,
                            t("Pick rail in viewport", "於視口選取軌道"),
                        );
                        if ui
                            .add_enabled(
                                draft.stops.len() >= 2 && !draft.directory.is_empty(),
                                egui::Button::new(t(
                                    "Apply XML & reference",
                                    "套用 XML 及路線引用",
                                )),
                            )
                            .clicked()
                        {
                            let mut i = 1;
                            let name = loop {
                                let name = format!("traffic-{i}.xml");
                                if !r.history.companions.contains_key(&name)
                                    && !r.history.doc.asset_roots().route_dir().join(&name).exists()
                                {
                                    break name;
                                }
                                i += 1
                            };
                            let xml = draft.xml();
                            if Service::parse(&xml).is_err() {
                                tab.message = t("Invalid XML", "XML 格式無效").into();
                                return;
                            }
                            applied_xml = Some(name.clone());
                            r.history.companions.insert(name.clone(), xml);
                            ops.push(if let Some(id) = tab.editing {
                                Patch::Set(id, 0, name)
                            } else {
                                Patch::Insert(None, format!("Route.TfoXML {name}"))
                            });
                        }
                        if let Some(n) = tab.editing {
                            if ui.button(t("Remove reference", "刪除引用")).clicked() {
                                ops.push(Patch::Delete(n));
                                tab.editing = None
                            }
                        }
                    });
                }
                if !tab.message.is_empty() {
                    ui.colored_label(Color32::GOLD, &tab.message);
                }
            });
        tab.open = open;
        if let Some((i, time)) = jump {
            self.jump_to_station(i);
            if let Some(time) = time {
                self.studio.time = time.0.saturating_sub(15) as f64
            }
        }
        if let Some((n, p)) = moved {
            let result = (|| -> Result<()> {
                let Some(r) = self.route.as_mut() else {
                    return Ok(());
                };
                let mut doc = r.history.doc.clone();
                doc.relocate_command(n, p)?;
                let scene = RouteScene::build(&doc)?;
                r.history.commit(doc, Some(n))?;
                self.present(scene, None);
                Ok(())
            })();
            if let Err(e) = result {
                self.last_error = Some(e.to_string())
            }
        }
        self.apply(ops);
        if let Some(name) = applied_xml {
            let tab = &mut self.studio.table;
            if let Some((id, _, service)) = tab.services.iter().find(|s| s.1 == name) {
                tab.editing = *id;
                tab.draft = service.clone();
            }
        }
    }
}
fn buffer(ui: &mut egui::Ui, key: (CstNodeId, usize), value: &str) -> Option<String> {
    let id = ui.make_persistent_id(key);
    let mut s = ui
        .data_mut(|d| d.get_temp::<String>(id))
        .unwrap_or_else(|| value.to_owned());
    let lost = entry(ui, &mut s, 120.);
    ui.data_mut(|d| {
        if lost || s == value {
            d.remove::<String>(id)
        } else {
            d.insert_temp(id, s.clone());
        }
    });
    (lost && s != value).then_some(s)
}
fn clock(ui: &mut egui::Ui, c: &mut Clock) {
    let mut v = c.0 as f64;
    if studio::clock_ui(ui, &mut v).changed() {
        c.0 = v.round() as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn service_draft_and_copy_preserve_route_references() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let original = temp.path().join("Railway/Route");
        std::fs::create_dir_all(&original)?;
        std::fs::create_dir_all(temp.path().join("Railway/Object"))?;
        std::fs::create_dir_all(temp.path().join("Train/EMU"))?;
        let source = original.join("demo.csv");
        std::fs::write(&source, "With Track\n0,.Pitch 0\n200,.PreTrain 00.0100")?;
        let mut h = crate::edits::History::new(RouteDocument::load(&source)?);
        let mut tab = Table::default();
        let mut d = h.doc.clone();
        d.batch(&[
            Patch::Insert(None, "Route.TfoXML service.xml".into()),
            Patch::Insert(Some(TrackPos(100.)), "Track.PreTrain 00.0030".into()),
        ])?;
        assert!(d.render_root().find("00.0030") < d.render_root().find("00.0100"));
        let xml="<openBVE><TrackFollowingObject><Definition><AppearanceTime>00.0000</AppearanceTime></Definition><Train><Directory>EMU</Directory></Train><Stops><Stop><Position>0</Position><Rail>10002</Rail><TargetSpeed>36</TargetSpeed></Stop><Point><Position>100</Position></Point></Stops></TrackFollowingObject></openBVE>";
        h.companions.insert("service.xml".into(), xml.into());
        h.commit(d, None)?;
        assert!(tab.refresh(&h.doc, &h.companions));
        assert!(tab
            .trains(Seconds(5.))
            .iter()
            .any(|t| t.rail == RailIndex(10002) && t.pos.0 == 50.));
        let copy = temp.path().join("copy");
        h.save(Some(&copy), true)?;
        assert_eq!(std::fs::read_to_string(copy.join("service.xml"))?, xml);
        let roots = bve_core::AssetRoots::discover(
            &copy.join("demo.csv"),
            Some(&temp.path().join("Railway/Object")),
        );
        assert!(roots.train_roots().iter().any(|r| r.join("EMU").is_dir()));
        h.step(false, None)?;
        assert!(tab.refresh(&h.doc, &h.companions));
        assert!(tab.services.is_empty());
        assert!(!original.join("service.xml").exists());
        Ok(())
    }
    #[test]
    fn shift_seconds_and_preserve_every_other_token() -> Result<()> {
        let source="With Track\r\n0,.Sta A;18.3200;18.3300;0;L;0;0;;20;100\r\n100,.Sta B;18.5930;19.0100;0;R;0;0;a.wav;20;75;b.wav;3,.Stop 0;5;5;8\r\n";
        let mut d = RouteDocument::from_text("time.csv", source)?;
        let mut other = d.clone();
        other.batch(&[Patch::Insert(
            None,
            "Train.Timetable(3).Day light.png".into(),
        )])?;
        assert_eq!(other.index().traffic[0].values, ["light.png"]);
        other.batch(&[Patch::Set(
            other.index().traffic[0].origin.node,
            0,
            "new.png".into(),
        )])?;
        assert!(other
            .render_root()
            .starts_with("Train.Timetable(3).Day new.png"));
        d.batch(&shift(d.index(), 1, 45))?;
        assert_eq!(
            d.render_root(),
            source.replace("18.5930;19.0100", "19.0015;19.0145")
        );
        Ok(())
    }
}
