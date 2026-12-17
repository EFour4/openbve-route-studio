//! Clock, train graph and traffic transactions.
use super::*;
mod announcements;
use bve_core::{
    traffic::{preceding, Service, ServiceMode, Waypoint},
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
    pub floating: bool,
    texture_index: u32,
    thumbnails: BTreeMap<String, Option<egui::TextureHandle>>,
    announcements: announcements::Panel,
    stop_fields: std::collections::HashMap<(CstNodeId, usize), String>,
    pub draft: Service,
    pub services: Vec<(Option<CstNodeId>, String, Service)>,
    editing: Option<CstNodeId>,
    selected_service: Option<usize>,
    pub(super) page: usize,
    directives: Vec<bve_core::traffic::Directive>,
    graph: Diagram,
    graph_cache: Vec<Vec<(Clock, TrackPos)>>,
    player: Vec<(Clock, TrackPos)>,
    pub pre: Vec<(Clock, TrackPos)>,
    pub interval: Vec<i64>,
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
pub(super) fn shift(idx: &RouteIndex, start: usize, seconds: i64) -> Vec<Patch> {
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
pub(super) fn estimate(idx: &RouteIndex, fallback: Clock) -> Vec<Patch> {
    let mut ops = Vec::new();
    let mut prev = None;
    for s in &idx.stations {
        if let Some((p, clock)) = prev {
            let arrival: Clock = Clock(clock).shift(travel(idx, p, s.track_pos.0).ceil() as i64);
            let departure = arrival.shift(s.stop_duration.map_or(20., |v| v.0) as i64);
            ops.push(Patch::Set(s.origin.node, 1, arrival.csv()));
            ops.push(Patch::Set(s.origin.node, 2, departure.csv()));
            prev = Some((s.track_pos.0, departure.0))
        } else {
            prev = Some((
                s.track_pos.0,
                token(&s.departure_time)
                    .or_else(|| token(&s.arrival_time))
                    .unwrap_or(fallback)
                    .0,
            ))
        }
    }

    ops
}
pub(super) fn generate_pretrain(idx: &RouteIndex, seconds: i64) -> Vec<Patch> {
    let mut ops = Vec::new();
    for d in &idx.traffic {
        if d.name == "track.pretrain" {
            ops.push(Patch::Delete(d.origin.node))
        }
    }
    for s in &idx.stations {
        if let Some(c) = token(&s.arrival_time).or_else(|| token(&s.departure_time)) {
            ops.push(Patch::Insert(
                Some(s.track_pos),
                format!("Track.PreTrain {}", c.shift(seconds).csv()),
            ))
        }
    }

    ops
}
pub(super) fn next_xml_name(doc: &RouteDocument, companions: &BTreeMap<String, String>) -> String {
    let mut i = 1;
    loop {
        let name = format!("traffic-{i}.xml");
        if !companions.contains_key(&name)
            && !doc.asset_roots().route_dir().join(&name).exists()
            && !doc.index().traffic.iter().any(|d| {
                d.name.ends_with(".tfoxml")
                    && d.values
                        .first()
                        .is_some_and(|v| v.eq_ignore_ascii_case(&name))
            })
        {
            return name;
        }
        i += 1;
    }
}
impl Table {
    #[cfg(test)]
    pub(super) fn select_first_announcement(&mut self, doc: &RouteDocument) {
        self.announcements.select_first(doc);
    }
    pub(super) fn pending_announcement(&self) -> bool {
        self.announcements.pending()
    }
    pub(super) fn pending_service(&self) -> bool {
        let default = Service::default();
        let original = self
            .selected_service
            .and_then(|i| self.services.get(i))
            .map_or(&default, |s| &s.2);
        let d = &self.draft;
        d.mode != original.mode
            || d.interval != original.interval
            || d.appearance != original.appearance
            || d.directory != original.directory
            || d.stops != original.stops
            || d.start != original.start
            || d.leave != original.leave
            || d.reversed != original.reversed
    }
    pub fn refresh(&mut self, d: &RouteDocument, files: &BTreeMap<String, String>) -> bool {
        self.message.clear();
        self.stop_fields.clear();
        self.thumbnails.clear();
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
        // A token edit before a traffic directive may shift its byte range.
        // Only semantic changes require replacing the active service draft.
        // Announcement changes should not discard the active train draft or
        // resample every service graph.
        self.announcements.refresh();
        let train_directives = idx.traffic.iter().filter(|d| !d.is_announcement());
        if self.directives.len() == train_directives.clone().count()
            && self
                .directives
                .iter()
                .zip(train_directives.clone())
                .all(|(a, b)| {
                    a.origin.node == b.origin.node
                        && a.origin.span.file == b.origin.span.file
                        && a.name == b.name
                        && a.values == b.values
                        && a.position == b.position
                })
        {
            return false;
        }
        // An unrelated edit (such as a new PreTrain) can invalidate the graph
        // while a service is being authored. Identify its XML sibling by source,
        // never by a row number that might have shifted since the last refresh.
        let pending = self.pending_service();
        let previous = self.selected_service.and_then(|i| {
            let (id, file, _) = self.services.get(i)?;
            let ordinal = self.services[..i].iter().filter(|s| s.0 == *id).count();
            Some((*id, file.clone(), ordinal))
        });
        self.graph.selected = None;
        self.directives = train_directives.cloned().collect();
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
                    let name = val
                        .trim_matches(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ';'))
                        .replace('\\', "/");
                    let source = d.file(cmd.origin.span.file).and_then(|f| f.path().parent());
                    let xml = files
                        .get(val)
                        .or_else(|| files.get(&name))
                        .cloned()
                        .or_else(|| {
                            source
                                .into_iter()
                                .chain([d.asset_roots().route_dir()])
                                .find_map(|dir| {
                                    let path =
                                        bve_core::resolve_case_insensitive_path(&dir.join(&name))?;
                                    bve_formats::read_text_file(&path, None)
                                        .ok()
                                        .map(|f| f.text)
                                })
                        });
                    if let Some(services) = xml.and_then(|xml| Service::parse_all(&xml).ok()) {
                        self.services.extend(
                            services
                                .into_iter()
                                .map(|s| (Some(cmd.origin.node), val.clone(), s)),
                        );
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
        let retained = previous.and_then(|(id, file, ordinal)| {
            self.services
                .iter()
                .enumerate()
                .filter(|(_, s)| s.0 == id && s.1 == file)
                .nth(ordinal)
                .map(|(i, _)| i)
        });
        if pending {
            if self.editing.is_some() && retained.is_none() {
                // The source reference has disappeared (e.g. Undo). A draft can
                // still be inserted as a new service, but must not replace a peer.
                self.draft.detach();
            }
            self.selected_service = retained;
            self.editing = retained.and_then(|i| self.services[i].0);
        } else {
            self.selected_service = retained;
            self.discard_service_draft();
        }
        true
    }

    fn discard_service_draft(&mut self) {
        let i = self.selected_service.unwrap_or(0);
        self.editing = None;
        self.selected_service = None;
        self.draft = Service::default();
        self.select_service(i, false);
        self.graph.selected = None;
    }

    fn select_service(&mut self, i: usize, focus: bool) {
        let Some((id, _, service)) = self.services.get(i) else {
            return;
        };
        self.selected_service = Some(i);
        self.editing = *id;
        self.draft = service.clone();
        if focus {
            self.page = 2;
            self.graph.selected = Some(2 + self.interval.len() + i);
            let category = if service.mode == ServiceMode::Scripted {
                2 + usize::from(service.stops.first().is_some_and(|p| p.direction < 0))
            } else {
                1
            };
            self.graph.visible[category] = true;
        }
    }

    fn select_graph_line(&mut self, id: usize) {
        if let Some(i) = id.checked_sub(2 + self.interval.len()) {
            if self.pending_service() {
                self.graph.selected = self.selected_service.map(|i| 2 + self.interval.len() + i);
                self.page = 2;
                return;
            }
            self.select_service(i, true)
        }
    }

    fn label(&self, i: usize, l: Locale) -> String {
        let (_, reference, s) = &self.services[i];
        // Route references may use either separator on every host.
        let file = reference
            .trim_matches(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ';'))
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or_default();
        let name = file
            .rsplit_once('.')
            .filter(|(_, ext)| ext.eq_ignore_ascii_case("xml"))
            .map_or(file, |(stem, _)| stem);
        if s.mode != ServiceMode::Scripted {
            return format!(
                "{name} · #{} [{} {:+} s] ({})",
                i + 1,
                s.mode.key(),
                s.interval.0,
                s.directory
            );
        }
        let stop = s.stops.first();
        let rail = stop.map_or(0, |p| p.rail.0);
        let dir = if stop.is_some_and(|w| w.direction < 0) {
            tr(l, "Opposing", "逆行")
        } else {
            tr(l, "Following", "順行")
        };
        let end = if s.leave.0 > 0 {
            s.start.shift(s.leave.0 as i64)
        } else {
            self.graph_cache[i].last().map_or(s.start, |p| p.0)
        };
        let hm = |v: Clock| format!("{:02}:{:02}", v.0 / 3600, v.0 % 3600 / 60);
        let folder = s
            .directory
            .trim_end_matches(['/', '\\'])
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or("");
        format!(
            "{name} · #{} [{} {rail} · {dir}] {}–{} ({folder})",
            i + 1,
            tr(l, "Rail", "軌道"),
            hm(s.start),
            hm(end)
        )
    }
    // The position window only gates introduction. Compute the first
    // crossing from the timetable so scrubbing works in both directions.
    fn spawn_delay(&self, service: &Service) -> Option<f64> {
        let start = f64::from(service.start.0);
        if self.player.is_empty() || service.appearance == [TrackPos::ZERO; 2] {
            return Some(0.);
        }
        let (first, x) = self.player[0];
        if start <= f64::from(first.0) && service.can_appear(x) {
            return Some(0.);
        }
        for pair in self.player.windows(2) {
            let [(a, x), (b, y)] = [pair[0], pair[1]];
            let (a, b) = (f64::from(a.0), f64::from(b.0));
            if b < start || b <= a {
                continue;
            }
            let earliest = start.max(a);
            let pos = x.0 + (y.0 - x.0) * (earliest - a) / (b - a);
            if service.can_appear(TrackPos(pos)) {
                return Some(earliest - start);
            }
            let [low, high] = service.appearance;
            let entry = if pos < low.0 && y >= low {
                low
            } else if high > low && pos > high.0 && y <= high {
                high
            } else {
                continue;
            };
            return Some((a + (entry.0 - x.0) * (b - a) / (y.0 - x.0) - start).max(0.));
        }
        let (last, y) = *self.player.last()?;
        service
            .can_appear(y)
            .then_some((f64::from(last.0) - start).max(0.))
    }
    pub(super) fn sample_service(
        &self,
        service: &Service,
        time: Seconds,
    ) -> Option<(TrackPos, RailIndex, bool)> {
        if service.mode != ServiceMode::Scripted {
            return None;
        }
        service.sample(Seconds(time.0 - self.spawn_delay(service)?))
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
            if service.mode != ServiceMode::Scripted {
                if let Some(pos) = preceding(&self.player, Seconds(time.0 + service.interval.0)) {
                    result.push(Train {
                        name: service.directory.clone(),
                        pos,
                        rail: RailIndex(0),
                        back: false,
                        reverse: service.reversed,
                        pre: true,
                    });
                }
            } else if let Some((pos, rail, back)) = self.sample_service(service, time) {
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
    fn graph(&mut self, ui: &mut egui::Ui, time: &mut f64, l: Locale, idx: &RouteIndex) {
        let t = |a, b| tr(l, a, b);
        let cats = [
            t("Player", "本車"),
            t("Preceding", "前車跟馳"),
            t("Following", "順行鄰線"),
            t("Opposing", "逆行交會"),
        ];
        let colors = [
            Color32::from_rgb(76, 220, 255),
            Color32::from_rgb(255, 189, 73),
            Color32::from_rgb(63, 219, 161),
            Color32::from_rgb(192, 138, 255),
        ];
        let names: Vec<_> = (0..self.services.len()).map(|i| self.label(i, l)).collect();
        let mut picked = None;
        let extent = idx.extent().0.max(2000.);
        let empty = Vec::new();
        let mut lines = vec![
            (0, cats[0].to_owned(), &self.player, 0.),
            (1, cats[1].to_owned(), &self.pre, 0.),
        ];
        for dt in &self.interval {
            lines.push((1, format!("{} −{dt} s", cats[1]), &self.player, *dt as f64))
        }
        let first_service = lines.len();
        for ((_, _, s), (points, name)) in
            self.services.iter().zip(self.graph_cache.iter().zip(names))
        {
            let dir = usize::from(s.stops.first().is_some_and(|w| w.direction < 0));
            if s.mode == ServiceMode::Scripted {
                if let Some(delay) = self.spawn_delay(s) {
                    lines.push((2 + dir, name, points, -delay));
                } else {
                    lines.push((2 + dir, name, &empty, 0.));
                }
            } else {
                lines.push((1, name, &self.player, s.interval.0));
            }
        }
        let d = &mut self.graph;
        if d.span[0] == 0. {
            let first = self.player.first().map_or(*time, |v| v.0 .0 as f64);
            let last = self.player.last().map_or(first + 3600., |v| v.0 .0 as f64);
            d.span = [(last - first + 480.).clamp(300., 14400.), extent];
            d.start = [first - 240., 0.];
        }
        ui.horizontal_wrapped(|ui| {
            for i in 0..4 {
                ui.checkbox(
                    &mut d.visible[i],
                    egui::RichText::new(cats[i]).color(colors[i]),
                );
            }
            ui.separator();
            let all = t("All services", "全部班次");
            egui::ComboBox::from_id_salt("diagram-filter")
                .width(400.)
                .selected_text(
                    d.selected
                        .and_then(|id| lines.get(id))
                        .map_or(all, |v| &v.1),
                )
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut d.selected, None, all);
                    for (i, (cat, name, _, _)) in lines.iter().enumerate() {
                        let row = ui.selectable_value(&mut d.selected, Some(i), name.as_str());
                        let clicked = row.clicked();
                        if let Some(index) = i.checked_sub(first_service) {
                            row.on_hover_text(&self.services[index].1);
                        }
                        if clicked {
                            d.visible[*cat] = true;
                            picked = Some(i);
                        }
                    }
                });
            ui.checkbox(&mut d.solo, t("Solo", "僅顯示選中班次"));
            if ui.button(t("Reset view", "重設視圖")).clicked() {
                *d = Diagram::default();
            }
        });
        if d.span[0] == 0. {
            return;
        }
        let available = ui.available_height().max(1.);
        let height = (available * d.fraction).clamp(105., (available - 170.).max(105.));
        let (rect, res) = ui.allocate_exact_size(
            egui::vec2(ui.available_width().max(420.), height),
            egui::Sense::click_and_drag(),
        );
        let r = egui::Rect::from_min_max(
            rect.min + egui::vec2(108., 13.),
            rect.max - egui::vec2(12., 29.),
        );
        let pointer = res
            .interact_pointer_pos()
            .or_else(|| res.hover_pos())
            .unwrap_or(r.center());
        let anchor = [
            ((pointer.x - r.left()) / r.width()).clamp(0., 1.) as f64,
            ((r.bottom() - pointer.y) / r.height()).clamp(0., 1.) as f64,
        ];
        let delta = res.drag_delta();
        if res.dragged_by(egui::PointerButton::Middle)
            || res.dragged_by(egui::PointerButton::Secondary)
        {
            d.start[0] -= d.span[0] * (delta.x / r.width()) as f64;
            d.start[1] += d.span[1] * (delta.y / r.height()) as f64;
        } else if res.dragged() {
            let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or(pointer);
            if origin.x < r.left() {
                d.zoom(1, (delta.y as f64 * 0.01).exp(), anchor[1], extent)
            } else if origin.y > r.bottom() {
                d.zoom(0, (-delta.x as f64 * 0.01).exp(), anchor[0], extent)
            } else {
                *time = (d.start[0] + d.span[0] * anchor[0]).max(0.)
            }
        }
        if res.hovered() {
            let factor = ui.input(|i| i.zoom_delta()) as f64;
            if factor != 1. {
                if pointer.x >= r.left() {
                    d.zoom(0, 1. / factor, anchor[0], extent)
                }
                if pointer.y <= r.bottom() {
                    d.zoom(1, 1. / factor, anchor[1], extent)
                }
            }
        }
        d.start[1] = d.start[1].clamp(0., (extent - d.span[1]).max(0.));
        let map = |a: f64, x: f64| {
            egui::pos2(
                r.left() + r.width() * ((a - d.start[0]) / d.span[0]) as f32,
                r.bottom() - r.height() * ((x - d.start[1]) / d.span[1]) as f32,
            )
        };
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 4., Color32::from_rgb(19, 27, 37));
        let grid = Color32::from_rgb(49, 64, 80);
        let text = Color32::from_rgb(183, 203, 225);
        let step = [30., 60., 120., 300., 600., 1200., 1800., 3600.]
            .into_iter()
            .find(|n| *n / d.span[0] * r.width() as f64 >= 74.)
            .unwrap_or(3600.);
        for i in 0..=(d.span[0] / step).ceil() as usize {
            let a = (d.start[0] / step).ceil() * step + i as f64 * step;
            let x = map(a, 0.).x;
            if x > r.right() {
                continue;
            }
            p.vline(x, r.y_range(), (1., grid));
            let m = (a / 60.).floor() as i64;
            let stamp = if step < 60. {
                Clock(a.max(0.) as u32).display()
            } else {
                format!("{:02}:{:02}", m.div_euclid(60), m.rem_euclid(60))
            };
            p.text(
                egui::pos2(x.min(rect.right() - 33.), r.bottom() + 5.),
                egui::Align2::CENTER_TOP,
                stamp,
                egui::FontId::monospace(13.),
                text,
            );
        }
        let mut last = f32::INFINITY;
        for station in &idx.stations {
            let y = map(0., station.track_pos.0).y;
            if !r.y_range().contains(y) {
                continue;
            }
            p.hline(r.x_range(), y, (1., grid));
            if last - y >= 17. {
                let label = format!(
                    "{}  {:.1}",
                    station.name.chars().take(6).collect::<String>(),
                    station.track_pos.0 / 1000.
                );
                p.text(
                    egui::pos2(r.left() - 8., y),
                    egui::Align2::RIGHT_CENTER,
                    label,
                    egui::FontId::monospace(13.),
                    text,
                );
                last = y;
            }
        }
        p.text(
            egui::pos2(rect.left() + 12., r.bottom() + 5.),
            egui::Align2::LEFT_TOP,
            "km / h:m",
            egui::FontId::monospace(13.),
            text,
        );
        let clipped = ui.painter_at(r);
        let mut best = (49., None);
        let mut conflict = false;
        for (id, (cat, _, points, offset)) in lines.iter().enumerate() {
            let Some(alpha) = d.alpha(*cat, id) else {
                continue;
            };
            let color = colors[*cat].gamma_multiply(alpha);
            let mut path = Vec::<egui::Pos2>::new();
            for &(a, x) in *points {
                let clock = a.0 as f64 - offset;
                let pt = map(clock, x.0);
                if *cat == 1
                    && self
                        .player
                        .iter()
                        .any(|(b, y)| (x.0 - y.0).abs() < 25. && (clock - b.0 as f64).abs() < 60.)
                {
                    conflict = true;
                }
                if let Some(&prev) = path.last() {
                    let v: egui::Vec2 = pt - prev;
                    let k = ((pointer - prev).dot(v) / v.length_sq().max(1e-8)).clamp(0., 1.);
                    let dist = pointer.distance_sq(prev + v * k);
                    if dist < best.0 {
                        best = (dist, Some(id))
                    }
                }
                path.push(pt);
            }
            if path.len() > 1 {
                clipped.add(egui::Shape::line(
                    path,
                    (if d.selected == Some(id) { 3. } else { 1.7 }, color),
                ));
            }
        }
        if res.clicked() && r.contains(pointer) {
            d.selected = best.1;
            picked = best.1;
            if best.1.is_none() {
                *time = (d.start[0] + anchor[0] * d.span[0]).max(0.)
            }
        }
        clipped.vline(map(*time, 0.).x, r.y_range(), (1., Color32::WHITE));
        let (bar, split) =
            ui.allocate_exact_size(egui::vec2(rect.width(), 10.), egui::Sense::drag());
        ui.painter().hline(
            bar.center().x - 40.0..=bar.center().x + 40.,
            bar.center().y,
            (3., text),
        );
        if split.dragged() {
            d.fraction = ((height + split.drag_delta().y) / available).clamp(0.15, 0.8);
        }
        split.on_hover_cursor(egui::CursorIcon::ResizeVertical);
        ui.horizontal_wrapped(|ui|{
 ui.label(t("Ctrl + wheel zoom · Drag axes to scale · Middle / right drag pan · Click service to isolate","Ctrl + 滾輪縮放 · 拖曳座標軸調整比例 · 中鍵／右鍵拖移 · 點選班次聚焦"));
 if conflict{ui.colored_label(Color32::GOLD,t("Headway < 60 s","列車間距少於 60 秒"));}
 });
        if let Some(id) = picked {
            self.select_graph_line(id)
        }
    }
}
struct Diagram {
    span: [f64; 2],
    start: [f64; 2],
    visible: [bool; 4],
    selected: Option<usize>,
    solo: bool,
    fraction: f32,
}
impl Default for Diagram {
    fn default() -> Self {
        Self {
            span: [0.; 2],
            start: [0.; 2],
            visible: [true; 4],
            selected: None,
            solo: false,
            fraction: 0.39,
        }
    }
}
impl Diagram {
    fn zoom(&mut self, i: usize, factor: f64, anchor: f64, extent: f64) {
        let old = self.span[i];
        self.span[i] = if i == 0 {
            (old * factor).clamp(300., 14400.)
        } else {
            (old * factor).clamp(2000., extent)
        };
        self.start[i] += anchor * (old - self.span[i]);
    }
    fn alpha(&self, cat: usize, id: usize) -> Option<f32> {
        if !self.visible[cat] {
            return None;
        }
        if self.selected.is_none_or(|s| s == id) {
            Some(1.)
        } else if self.solo {
            None
        } else {
            Some(0.15)
        }
    }
}
#[test]
fn diagram_limits_and_solo() {
    let mut d = Diagram {
        span: [3600., 42000.],
        ..Default::default()
    };
    d.zoom(0, 0.01, 0.5, 42000.);
    d.zoom(1, 0.01, 0., 42000.);
    assert_eq!(d.span, [300., 2000.]);
    assert_eq!(d.start[0], 1650.);
    d.visible[3] = false;
    assert_eq!(d.alpha(3, 3), None);
    d.selected = Some(2);
    assert_eq!(d.alpha(1, 1), Some(0.15));
    d.solo = true;
    assert_eq!(d.alpha(1, 1), None);
    assert_eq!(d.alpha(2, 2), Some(1.));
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
    pub(super) fn timetable(&mut self, parent: &mut egui::Ui) {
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
        let mut announcement = None;
        let mut open = true;
        let mut locate = None;
        let floating = tab.floating;
        let mut contents = |ui: &mut egui::Ui| {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .button(if floating {
                        t("Fill workspace", "填滿工作區")
                    } else {
                        t("Float window", "切換為浮動視窗")
                    })
                    .on_hover_text(t(
                        "Switch between a dock and a floating editor",
                        "在工作區與浮動視窗之間切換",
                    ))
                    .clicked()
                {
                    tab.floating = !floating;
                }
                ui.separator();
                for (i, name) in [
                    t("Schedule", "行車時間表"),
                    t("Preceding trains", "前車跟馳"),
                    t("Track-following trains", "沿線 AI 列車"),
                    t("Stop markers & textures", "停車標與時間表貼圖"),
                    t("Next station announcements", "下一站廣播"),
                ]
                .into_iter()
                .enumerate()
                {
                    ui.selectable_value(&mut tab.page, i, name);
                }
            });
            if tab.page == 4 {
                ui.separator();
                announcement =
                    tab.announcements
                        .show(ui, l, &r.history.doc, TrackPos(self.track_pos));
                return;
            }
            tab.graph(ui, &mut self.studio.time, l, idx);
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
                                Clock::parse(v.trim_start_matches(['+', '-']))
                                    .map(|c| c.0 as f64 * if v.starts_with('-') { -1. } else { 1. })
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
                        ops = estimate(idx, Clock(self.studio.time as u32));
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
                    .id_salt("schedule-scroll")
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
                                    let prev = i.checked_sub(1).and_then(|i| idx.stations.get(i));
                                    let dist = prev.map_or(0., |p| s.track_pos.0 - p.track_pos.0);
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
                                        if entry(ui, &mut row[j], if j == 8 { 44. } else { 78. }) {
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
                                                    .selectable_value(&mut row[4], v.into(), label)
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
                                                    == (if j == 1 { arrival } else { departure })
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
                                            delta = (seconds - s.stop_duration.map_or(0., |v| v.0))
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
                                                        time_arg(&s.departure_time, d.shift(delta)),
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
                        ops = generate_pretrain(idx, tab.headway);
                    }
                    if ui.button(t("+ Waypoint", "＋行車點")).clicked() {
                        ops.push(Patch::Insert(
                            Some(TrackPos(self.track_pos)),
                            format!("Track.PreTrain {}", Clock(self.studio.time as u32).csv()),
                        ))
                    }
                });
            }
            if tab.page == 3 {
                locate = tab.stop_page(ui, l, &r.history.doc, TrackPos(self.track_pos), &mut ops);
            }
            if tab.page == 1 {
                {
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
                egui::ScrollArea::both()
                    .auto_shrink([false, false])
                    .id_salt("pre-scroll")
                    .show(ui, |ui| {
                        for d in &idx.traffic {
                            if d.is_announcement()
                                || d.name.ends_with("tfoxml")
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
                                    let mileage = ui
                                        .add(egui::DragValue::new(&mut *x).speed(1.).suffix(" m"));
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
                                                ops.push(Patch::Set(d.origin.node, j, clock.csv()));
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
                    });
            }
            if tab.page == 2 {
                if tab.pending_service() {
                    ui.horizontal_wrapped(|ui| {
                        ui.colored_label(
                            Color32::GOLD,
                            t(
                                "Apply or discard this draft before switching services.",
                                "切換班次前，請先套用或捨棄這份草稿。",
                            ),
                        );
                        if ui.button(t("Discard draft", "捨棄草稿")).clicked() {
                            tab.discard_service_draft();
                            self.studio.pick_stop = false;
                        }
                    });
                }
                let pending = tab.pending_service();
                ui.horizontal_wrapped(|ui| {
                    if pending {
                        ui.disable();
                    }
                    if ui.button(t("New", "新增")).clicked() {
                        tab.selected_service = None;
                        tab.draft = Service::default();
                        tab.draft.start = Clock(self.studio.time as u32);
                        tab.editing = None
                    }
                    if ui.button(t("Duplicate", "複製")).clicked() {
                        tab.selected_service = None;
                        tab.draft.detach();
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
                                    tab.selected_service = None;
                                    tab.draft = s;
                                    tab.editing = None
                                }
                                Err(e) => tab.message = e,
                            }
                        }
                    }
                    ui.strong(format!(
                        "{} ({})",
                        t("Services", "班次"),
                        tab.services.len()
                    ));
                    let selected = tab
                        .selected_service
                        .map(|i| tab.label(i, l))
                        .unwrap_or_else(|| t("New service", "新增班次").into());
                    egui::ComboBox::from_id_salt("tfo-editor-service")
                        .selected_text(selected)
                        .width(400.)
                        .height(320.)
                        .show_ui(ui, |ui| {
                            for i in 0..tab.services.len() {
                                if ui
                                    .selectable_label(
                                        tab.selected_service == Some(i),
                                        tab.label(i, l),
                                    )
                                    .on_hover_text(&tab.services[i].1)
                                    .clicked()
                                {
                                    tab.select_service(i, true);
                                }
                            }
                        });
                });
                let draft = &mut tab.draft;
                ui.horizontal_wrapped(|ui| {
                    ui.label(t("Control", "行車模式"));
                    let editable = draft.detached() && draft.stops.is_empty();
                    ui.add_enabled_ui(editable, |ui| {
                        egui::ComboBox::from_id_salt("tfo-mode")
                            .selected_text(draft.mode.key())
                            .show_ui(ui, |ui| {
                                for mode in [
                                    ServiceMode::Scripted,
                                    ServiceMode::RunInterval,
                                    ServiceMode::PreTrain,
                                ] {
                                    ui.selectable_value(&mut draft.mode, mode, mode.key());
                                }
                            });
                    })
                    .response
                    .on_disabled_hover_text(t(
                        "Choose New to select the XML mode before adding waypoints.",
                        "請按「新增」，先選擇 XML 行車模式，再加入行車點。",
                    ));
                    ui.checkbox(&mut draft.reversed, t("Reverse consist", "反向編組"));
                    ui.label(t("Train folder", "列車資料夾"));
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
                let scripted = draft.mode == ServiceMode::Scripted;
                if scripted {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(t("Appearance", "出現時間"));
                        clock(ui, &mut draft.start);
                        ui.label(t("Duration", "顯示時長"));
                        clock(ui, &mut draft.leave);
                        ui.label(t("Player from", "本車起點"));
                        ui.add(egui::DragValue::new(&mut draft.appearance[0].0).suffix(" m"));
                        ui.label(t("to", "終點"));
                        ui.add(egui::DragValue::new(&mut draft.appearance[1].0).suffix(" m"));
                        ui.label(t(
                            "End ≤ start disables the upper bound",
                            "終點 ≤ 起點時不限終點",
                        ));
                    });
                } else {
                    self.studio.pick_stop = false;
                    ui.horizontal_wrapped(|ui| {
                        ui.label(t("Timetable offset", "與本車時間差"));
                        ui.add(
                            egui::DragValue::new(&mut draft.interval.0)
                                .speed(0.1)
                                .suffix(" s"),
                        );
                        ui.label(t(
                            "Positive values run earlier. This train follows the player timetable.",
                            "正數表示提早開出，列車按本車時間表行駛。",
                        ));
                    });
                }
                if scripted {
                    egui::ScrollArea::both()
                        .auto_shrink([false, false])
                        .id_salt("tfo-points")
                        .max_height((ui.available_height() - 42.).max(70.))
                        .show(ui, |ui| {
                            egui::Grid::new("points").striped(true).show(ui, |ui| {
                                for name in [
                                    t("Position (m)", "里程 (m)"),
                                    t("Rail", "軌道"),
                                    t("Dwell", "停站時間"),
                                    t("Doors", "車門"),
                                    t("Direction", "方向"),
                                    t("Target km/h", "目標 km/h"),
                                    t("Pass km/h", "通過 km/h"),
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
                                    if w.point {
                                        for _ in 0..3 {
                                            ui.label("—");
                                        }
                                    } else {
                                        clock(ui, &mut w.dwell);
                                        entry(ui, &mut w.doors, 42.);
                                        if ui.button(w.direction.to_string()).clicked() {
                                            w.direction *= -1
                                        }
                                    }
                                    num(ui, &mut w.speed.0);
                                    if w.point {
                                        num(ui, &mut w.passing_speed.0);
                                    } else {
                                        ui.label("—");
                                    }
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
                }
                ui.horizontal_wrapped(|ui| {
                    if scripted {
                        if ui.button(t("+ Waypoint", "＋行車點")).clicked() {
                            draft.stops.push(Waypoint {
                                pos: TrackPos(self.track_pos),
                                rail: RailIndex(self.track_rail),
                                ..Default::default()
                            })
                        }
                        if ui
                            .toggle_value(
                                &mut self.studio.pick_stop,
                                t("Pick rail in viewport", "於視口選取軌道"),
                            )
                            .changed()
                            && self.studio.pick_stop
                        {
                            tab.floating = true;
                        }
                    }
                    let valid = draft.validate();
                    if ui
                        .add_enabled(
                            valid.is_ok(),
                            egui::Button::new(t("Apply XML & reference", "套用 XML 及路線引用")),
                        )
                        .on_disabled_hover_text(valid.err().unwrap_or_default())
                        .clicked()
                    {
                        let name = next_xml_name(&r.history.doc, &r.history.companions);
                        let xml = draft.xml();
                        if Service::parse(&xml).is_err() {
                            tab.message = t("Invalid XML", "XML 格式無效").into();
                            return;
                        }
                        let ordinal = tab.selected_service.map_or(0, |i| {
                            tab.services[..i]
                                .iter()
                                .filter(|v| v.0 == tab.editing)
                                .count()
                        });
                        applied_xml = Some((name.clone(), ordinal));
                        r.history.companions.insert(name.clone(), xml);
                        ops.push(if let Some(id) = tab.editing {
                            Patch::Set(id, 0, name)
                        } else {
                            Patch::Insert(None, format!("Route.TfoXML {name}"))
                        });
                    }
                    if let Err(reason) = valid {
                        let (en, zh) = reason.split_once(" / ").unwrap_or((reason, reason));
                        ui.colored_label(Color32::GOLD, t(en, zh));
                    }
                    if let Some(n) = tab.editing {
                        if ui
                            .add_enabled(
                                !pending,
                                egui::Button::new(t("Remove reference", "刪除引用")),
                            )
                            .clicked()
                        {
                            ops.push(Patch::Delete(n));
                        }
                    }
                });
            }
            if !tab.message.is_empty() {
                ui.colored_label(Color32::GOLD, &tab.message);
            }
        };
        if floating {
            egui::Window::new(t("Timetable & Traffic", "時間表與 AI 列車"))
                .id("traffic-window".into())
                .open(&mut open)
                .resizable(true)
                .default_size([1200., 780.])
                .min_size([640., 400.])
                .show(parent.ctx(), contents);
        } else {
            contents(parent);
        }
        tab.open = open;
        if let Some(action) = announcement {
            self.announcement_action(action);
            return;
        }
        if locate.is_some() || jump.is_some() {
            tab.floating = true
        }
        if let Some(pos) = locate {
            self.mode = CameraMode::TrackFollow;
            self.track_rail = 0;
            self.track_pos = pos.0;
            self.reference_track_pos = pos.0;
            self.selected_jump = None;
            self.selected = r
                .scene
                .entities
                .iter()
                .find(|e| e.kind == EntityKind::Stop && e.track_pos == pos.0)
                .map(|e| e.id);
            self.select_entity();
        }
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
        if let Err(err) = self.try_apply(&ops) {
            if let (Some((name, _)), Some(route)) = (applied_xml, self.route.as_mut()) {
                route.history.companions.remove(&name);
            }
            self.last_error = Some(err.to_string());
            return;
        }
        if let Some((name, ordinal)) = applied_xml {
            let tab = &mut self.studio.table;
            if let Some((i, _)) = tab
                .services
                .iter()
                .enumerate()
                .filter(|(_, s)| s.1 == name)
                .nth(ordinal)
            {
                tab.select_service(i, true);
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
    fn tfo_crossing_starts_late_and_outlives_player_window() {
        let table = Table {
            player: vec![(Clock(0), TrackPos(0.)), (Clock(100), TrackPos(500.))],
            ..Default::default()
        };
        let mut s = Service::default();
        s.stops = vec![
            Waypoint {
                dwell: Clock(5),
                ..Default::default()
            },
            Waypoint {
                pos: TrackPos(1000.),
                ..Default::default()
            },
        ];
        s.appearance = [TrackPos(100.), TrackPos(120.)];
        assert_eq!(table.spawn_delay(&s), Some(20.));
        assert!(table.sample_service(&s, Seconds(19.)).is_none());
        assert_eq!(
            table.sample_service(&s, Seconds(22.)).map(|t| t.0),
            Some(TrackPos(0.))
        );
        assert!(table.sample_service(&s, Seconds(35.)).is_some());
        s.start = Clock(25);
        assert_eq!(table.spawn_delay(&s), None);
        s.mode = ServiceMode::RunInterval;
        s.interval = Seconds(-10.5);
        s.stops.clear();
        let mut table = table;
        table.services.push((None, "ai.xml".into(), s));
        let trains = table.trains(Seconds(20.5));
        assert_eq!(trains.len(), 1);
        assert_eq!(trains[0].pos, TrackPos(50.));
    }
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

#[test]
fn included_services_select_and_patch_one_sibling() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let cfg = dir.path().join("Config");
    std::fs::create_dir(&cfg)?;
    let node="<TrackFollowingObject><Train><Directory>EMU</Directory></Train><Stops><Stop><Rail>3</Rail><Direction>-1</Direction><StopPosition>42</StopPosition></Stop></Stops></TrackFollowingObject>";
    let xml = format!(
        "<openBVE>{node}<!--retain-->{}</openBVE>",
        node.replace("EMU", "B")
    );
    std::fs::write(cfg.join("both.xml"), &xml)?;
    std::fs::write(cfg.join("list.csv"), "Route.TfoXML both.xml")?;
    let mut d = RouteDocument::from_text(
        dir.path().join("main.csv"),
        "$Include(Config/list.csv)\n$Include(extra.xml)\nWith Track\n0,.Pitch 0\n100,.Pitch 0",
    )?;
    let files = BTreeMap::from([(
        "extra.xml".to_string(),
        format!("<openBVE>{node}</openBVE>"),
    )]);
    let mut tab = Table::default();
    tab.refresh(&d, &files);
    assert_eq!(tab.services.len(), 3);
    assert!(tab.label(0, Locale::En).starts_with("both · #1 [Rail 3"));
    assert!(tab.label(2, Locale::En).starts_with("extra · #3 "));
    let reference = std::mem::replace(&mut tab.services[2].1, r#""Config\R/YH.0147.XML";"#.into());
    assert!(tab.label(2, Locale::En).starts_with("YH.0147 · #3 "));
    tab.services[2].1 = reference;
    assert_eq!(tab.draft.directory, "EMU");
    // Exercise real egui pointer hit testing on the second service.
    tab.graph_cache[1] = vec![
        (Clock(100), TrackPos(1000.)),
        (Clock(1200), TrackPos(1000.)),
    ];
    let ctx = egui::Context::default();
    let mut time = 0.;
    let mut draw = |events| {
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200., 720.),
                )),
                events,
                ..Default::default()
            },
            |ui| tab.graph(ui, &mut time, Locale::En, d.index()),
        )
    };
    let out = draw(vec![]);
    let pos = out
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Path(path) if path.points.len() == 2 => {
                Some(path.points[0].lerp(path.points[1], 0.5))
            }
            _ => None,
        })
        .context("service line")?;
    for pressed in [true, false] {
        draw(vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
    }
    assert_eq!(tab.page, 2);
    assert_eq!(tab.draft.directory, "B");
    assert!(tab
        .label(1, Locale::ZhHantHk)
        .starts_with("both · #2 [軌道 3 · 逆行]"));
    assert!(!tab.pending_service());
    tab.draft.directory = "Edited".into();
    assert!(tab.pending_service());
    assert_eq!(tab.draft.xml(), xml.replace(">B<", ">Edited<"));
    tab.select_graph_line(4);
    assert_eq!(tab.draft.directory, "Edited");
    assert_eq!(tab.selected_service, Some(1));
    d.batch(&[Patch::Insert(None, "Train.Interval 120".into())])?;
    assert!(tab.refresh(&d, &files));
    assert_eq!(tab.draft.directory, "Edited");
    assert_eq!(tab.selected_service, Some(1));
    tab.discard_service_draft();
    assert_eq!(tab.draft.directory, "B");
    assert!(!tab.pending_service());
    tab.select_graph_line(5);
    d.batch(&[Patch::Set(
        tab.editing.context("direct XML")?,
        0,
        "test.xml".into(),
    )])?;
    assert!(d.render_root().contains("$Include(test.xml)"));
    Ok(())
}

impl Table {
    fn stop_page(
        &mut self,
        ui: &mut egui::Ui,
        l: Locale,
        doc: &RouteDocument,
        pos: TrackPos,
        ops: &mut Vec<Patch>,
    ) -> Option<TrackPos> {
        let t = |a, b| tr(l, a, b);
        let idx = doc.index();
        let mut target = None;
        let unit = idx.options.units_of_length.last().copied().unwrap_or(1.);
        let texture_help = t("Choose a day and night image for the driving cab. Match i to the timetable index on the station's Track.Sta command.","選擇駕駛室顯示的日間／夜間時刻表圖片。編號 i 對應車站 Track.Sta 的「時間表索引」。");
        let marker_help = t("Set the driver's stopping point and the allowed distance before and beyond it in metres. Use 0 for all train lengths, or 9 or 12 for that car count only.","設定司機到站對位停車點及前後容許距離（米）。車卡數填 0 適用於所有編組，填 9 或 12 則只適用於該車卡數的列車。");
        egui::ScrollArea::both()
            .id_salt("stop-page")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let width = ui.available_width().max(1000.);
                egui::Frame::new()
                    .fill(Color32::from_rgb(27, 48, 62))
                    .inner_margin(10.)
                    .corner_radius(5.)
                    .show(ui, |ui| {
                        ui.set_width(width - 22.);
                        ui.strong(t(
                            "Cab timetable textures · Train.Timetable(i).Day / .Night",
                            "司機室時間表貼圖 · Train.Timetable(i).Day / .Night",
                        ));
                        ui.colored_label(Color32::from_rgb(214, 232, 241), texture_help);
                        ui.add_space(4.);
                        ui.strong(t(
                            "Platform stop markers · Track.Stop",
                            "月台停車位置標 · Track.Stop",
                        ));
                        ui.colored_label(Color32::from_rgb(214, 232, 241), marker_help);
                    });
                ui.add_space(6.);
                ui.horizontal(|ui| {
                    ui.label(t("Timetable index", "時間表索引"));
                    ui.add(egui::DragValue::new(&mut self.texture_index));
                    for (period, label) in [
                        ("Day", t("Day image…", "瀏覽日間貼圖…")),
                        ("Night", t("Night image…", "瀏覽夜間貼圖…")),
                    ] {
                        let name = format!("Train.Timetable({}).{period}", self.texture_index);
                        if ui.button(label).on_hover_text(&name).clicked() {
                            if let Some(file) = browse_image(doc) {
                                if let Some(d) = idx
                                    .traffic
                                    .iter()
                                    .find(|d| d.name.eq_ignore_ascii_case(&name))
                                {
                                    ops.push(Patch::Set(d.origin.node, 0, file))
                                } else {
                                    ops.push(Patch::Insert(None, format!("{name} {file}")))
                                }
                            }
                        }
                    }
                });
                for d in idx.traffic.iter().filter(|d| d.name.contains("timetable")) {
                    let Some(val) = d.values.first() else {
                        continue;
                    };
                    let node = d.origin.node;
                    ui.horizontal(|ui| {
                        ui.label(&d.name);
                        if let Some(value) = buffer(ui, (node, 0), val) {
                            ops.push(Patch::Set(node, 0, value))
                        }
                        if ui.button(t("Browse…", "瀏覽…")).clicked() {
                            if let Some(file) = browse_image(doc) {
                                ops.push(Patch::Set(node, 0, file))
                            }
                        }
                        let image = self.thumbnails.entry(val.clone()).or_insert_with(|| {
                            let dir = doc.file(d.origin.span.file)?.path().parent()?;
                            let file = LoadContext::from_document(doc).resolve_reference(
                                dir,
                                val,
                                &["png", "bmp", "jpg", "tga", "tif", "dds"],
                            )?;
                            let img = bve_formats::load_texture(&file).ok()?;
                            let color = egui::ColorImage::from_rgba_unmultiplied(
                                [img.width as usize, img.height as usize],
                                &img.rgba,
                            );
                            Some(
                                ui.ctx()
                                    .load_texture(val, color, egui::TextureOptions::LINEAR),
                            )
                        });
                        if let Some(tex) = image {
                            ui.add(egui::Image::new(&*tex).max_size(egui::vec2(140., 64.)))
                                .on_hover_text(val);
                        } else {
                            ui.colored_label(Color32::GOLD, t("Image unavailable", "未能載入貼圖"))
                                .on_hover_text(val);
                        }
                        if ui.button(t("Remove", "刪除")).clicked() {
                            ops.push(Patch::Delete(node))
                        }
                    });
                }
                ui.separator();
                ui.horizontal(|ui| {
                    ui.heading(t("Platform stop markers", "月台停車位置標"));
                    if ui
                        .button(t("+ Add at cursor", "＋ 在目前里程新增停車標"))
                        .on_hover_text("Track.Stop 0;5;5;0")
                        .clicked()
                    {
                        ops.push(Patch::Insert(
                            Some(pos),
                            format!("Track.Stop 0;{0};{0};0", 5. / unit),
                        ))
                    }
                });
                let sides = [
                    t("Left −1", "左方 -1"),
                    t("Hidden / centre 0", "不顯示或置中 0"),
                    t("Right +1", "右方 +1"),
                ];
                egui::Grid::new("track-stops")
                    .striped(true)
                    .spacing([((width - 780.) / 9.).clamp(16., 65.), 5.])
                    .min_row_height(25.)
                    .show(ui, |ui| {
                        for header in [
                            t("Station / position (m)", "所屬車站 / 里程 (m)"),
                            t("Marker side", "標誌擺放方向"),
                            t("Before (m)", "後方容許誤差 (m)"),
                            t("Beyond (m)", "前方容許誤差 (m)"),
                            t("Cars (0 = all)", "適用車卡數 (0=全部通用)"),
                            t("Viewport", "視口定位"),
                            t("Remove", "刪除"),
                        ] {
                            ui.strong(header);
                        }
                        ui.end_row();
                        for stop in &idx.stops {
                            let id = stop.origin.node;
                            let raw = doc
                                .file(stop.origin.span.file)
                                .and_then(|f| f.expr(id))
                                .map_or("Track.Stop", |e| e.raw());
                            let station = idx
                                .stations
                                .iter()
                                .rev()
                                .find(|s| s.track_pos <= stop.track_pos)
                                .map_or("—", |s| s.name.as_str());
                            ui.label(format!("{station}   {:.1} m", stop.track_pos.0))
                                .on_hover_text(raw);
                            let mut side = stop.direction;
                            egui::ComboBox::from_id_salt(("stop-side", id))
                                .width(146.)
                                .selected_text(sides[(side.clamp(-1, 1) + 1) as usize])
                                .show_ui(ui, |ui| {
                                    for (i, name) in sides.into_iter().enumerate() {
                                        ui.selectable_value(&mut side, i as i8 - 1, name);
                                    }
                                })
                                .response
                                .on_hover_text(raw);
                            if side != stop.direction {
                                ops.push(Patch::Set(id, 0, side.to_string()))
                            }
                            for (j, val) in [
                                stop.backward_tolerance.0,
                                stop.forward_tolerance.0,
                                stop.cars as f64,
                            ]
                            .into_iter()
                            .enumerate()
                            {
                                let key = (id, j + 1);
                                let text = val.to_string();
                                let field =
                                    self.stop_fields.entry(key).or_insert_with(|| text.clone());
                                let response = ui
                                    .add(
                                        egui::TextEdit::singleline(field)
                                            .id_salt(key)
                                            .desired_width(104.),
                                    )
                                    .on_hover_text(raw);
                                if response.lost_focus() && *field != text {
                                    let parsed = if j == 2 {
                                        field.trim().parse::<u16>().ok().map(|v| v.to_string())
                                    } else {
                                        field
                                            .trim()
                                            .parse::<f64>()
                                            .ok()
                                            .filter(|v| v.is_finite() && *v >= 0.)
                                            .map(|v| (v / unit).to_string())
                                    };
                                    if let Some(value) = parsed {
                                        ops.push(Patch::Set(id, j + 1, value))
                                    } else {
                                        *field = text;
                                        self.message =
                                            t("Check stop value", "請檢查停車標數值").into()
                                    }
                                }
                            }
                            if ui
                                .button(t("↗ Locate", "↗ 視口定位"))
                                .on_hover_text(raw)
                                .clicked()
                            {
                                target = Some(stop.track_pos)
                            }
                            if ui.button(t("Delete", "刪除")).on_hover_text(raw).clicked() {
                                ops.push(Patch::Delete(id))
                            }
                            ui.end_row();
                        }
                    });
            });
        target
    }
}

fn browse_image(doc: &RouteDocument) -> Option<String> {
    let dir = doc.asset_roots().route_dir();
    let file = rfd::FileDialog::new()
        .set_directory(dir)
        .add_filter(
            "Image",
            &[
                "png", "bmp", "gif", "jpg", "jpeg", "tga", "tif", "tiff", "dds",
            ],
        )
        .pick_file()?;
    Some(
        file.strip_prefix(dir)
            .unwrap_or(&file)
            .to_string_lossy()
            .into_owned(),
    )
}

#[test]
fn stop_and_timetable_fields_round_trip() -> Result<()> {
    let input="; preserved\nTrain.Timetable(3).Day old.png\nTrain.Timetable(3).Night moon.png\nWith Track\n0,.Sta A\n25,.Stop -1;5;5;0,.Fog 20;100\n";
    let mut d = RouteDocument::from_text("test.csv", input)?;
    let idx = d.index();
    let stop = idx.stops[0].origin.node;
    let mut edits = vec![
        Patch::Set(idx.traffic[0].origin.node, 0, "day.png".into()),
        Patch::Set(idx.traffic[1].origin.node, 0, "night.png".into()),
    ];
    for (i, v) in ["1", "3.5", "2", "9"].into_iter().enumerate() {
        edits.push(Patch::Set(stop, i, v.into()))
    }
    d.batch(&edits)?;
    assert_eq!(
        d.render_root(),
        input
            .replace("old.png", "day.png")
            .replace("moon.png", "night.png")
            .replace("-1;5;5;0", "1;3.5;2;9")
    );
    assert_eq!(d.index().stops[0].cars, 9);
    Ok(())
}
