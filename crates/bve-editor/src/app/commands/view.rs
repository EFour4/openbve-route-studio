//! Session-scoped viewport, inspector, workspace and animation operations.
use super::*;
use crate::gizmo::Mode;

fn bounded(a: &Value, key: &str, current: f64, min: f64, max: f64) -> Result<f64> {
    if a.get(key).is_none() {
        return Ok(current);
    }
    let value = number(a, key)?;
    ensure!((min..=max).contains(&value), "{key} outside {min}..={max}");
    Ok(value)
}
fn choice(a: &Value, key: &str, items: &[&str]) -> Result<Option<usize>> {
    a.get(key)
        .map(|v| {
            items
                .iter()
                .position(|s| v == *s)
                .with_context(|| format!("bad {key}, choose {items:?}"))
        })
        .transpose()
}
fn toggle(a: &Value, key: &str, current: &mut bool) {
    if let Some(v) = a[key].as_bool() {
        *current = v;
    }
}

impl EditorApp {
    pub(super) fn playback_settings(&mut self, a: &Value) -> Result<Value> {
        let s = &mut self.studio;
        let time = if a.get("time").is_some() {
            let t = text(a, "time")?;
            ensure!(
                t.len() == 8
                    && t.split(':').count() == 3
                    && t.split(':')
                        .all(|p| p.len() == 2 && p.bytes().all(|b| b.is_ascii_digit())),
                "use HH:MM:SS"
            );
            Clock::parse(t).context("invalid time")?.0 as f64
        } else {
            s.time
        };
        let doors = ["auto", "closed", "open"];
        let index = choice(a, "doors", &doors)?;
        let rate = bounded(a, "rate", s.rate, 0.25, 30.)?;
        let speed = bounded(a, "speed_kph", s.speed, 0., 160.)?;
        let cruise = bounded(a, "cruise_kph", s.cruise, 0., 140.)?;
        let distance = bounded(a, "distance_m", s.distance, -500., 500.)?;
        let section = bounded(a, "section", s.section as f64, 0., 10.)?;
        if let Some(i) = index {
            s.manual = i > 0;
            s.doors = f64::from(i == 2);
        }
        s.time = time;
        s.rate = rate;
        s.speed = speed;
        s.cruise = cruise;
        s.distance = distance;
        s.section = section as u32;
        toggle(a, "playing", &mut s.play);
        Ok(
            json!({"playing":s.play,"time_seconds":s.time,"doors":if s.manual{if s.doors>0.{"open"}else{"closed"}}else{"auto"},"rate":s.rate,"speed_kph":s.speed,"cruise_kph":s.cruise,"distance_m":s.distance,"section":s.section}),
        )
    }

    fn camera_settings(&mut self, a: &Value) -> Result<Value> {
        self.require_idle()?;
        self.loaded()?;
        match text(a, "mode")? {
            mode @ ("free" | "orbit") => {
                let point = DVec3::new(number(a, "x")?, number(a, "y")?, number(a, "z")?);
                ensure!(
                    point.abs().max_element() <= 1e8,
                    "camera position out of range"
                );
                let yaw = bounded(a, "yaw_deg", 0., -360., 360.)?.to_radians();
                let pitch = bounded(
                    a,
                    "pitch_deg",
                    0.,
                    -MAX_PITCH_RAD.to_degrees(),
                    MAX_PITCH_RAD.to_degrees(),
                )?
                .to_radians();
                if mode == "free" {
                    self.fly = FreeFlyState {
                        position: point,
                        yaw,
                        pitch,
                    };
                    self.mode = CameraMode::FreeFly;
                } else {
                    self.orbit = OrbitState {
                        target: point,
                        distance: bounded(a, "distance_m", 25., 0.5, 120000.)?,
                        yaw,
                        pitch,
                    };
                    self.mode = CameraMode::Orbit;
                }
            }
            mode @ ("cab" | "chase") => {
                self.mode = CameraMode::TrackFollow;
                self.track_view = if mode == "cab" {
                    TrackView::Cab
                } else {
                    TrackView::Chase
                };
            }
            "focus" => self.frame_entity(self.selected.context("select an entity first")?),
            "station" => {
                let name = text(a, "station")?;
                let mut matches = self
                    .loaded()?
                    .scene
                    .station_jumps
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.name.eq_ignore_ascii_case(name));
                let (index, _) = matches.next().context("unknown station")?;
                ensure!(
                    matches.next().is_none(),
                    "ambiguous station, use teleport_camera"
                );
                self.jump_to_station(index);
            }
            _ => bail!("unknown camera mode"),
        }
        self.mode_before_ui = self.mode;
        self.cached_pose = self.current_pose();
        Ok(self.status())
    }

    fn configure_view(&mut self, a: &Value) -> Result<Value> {
        use graphics::{Quality, Upscale};
        let mut graphics = self.studio.prefs.graphics;
        if let Some(i) = choice(a, "upscaling", &["native", "fsr", "dlss", "fsr1"])? {
            graphics.upscale = [
                Upscale::Native,
                Upscale::Fsr,
                Upscale::Dlss,
                Upscale::Spatial,
            ][i];
            if graphics.upscale == Upscale::Dlss {
                ensure!(
                    self.graphics.available(),
                    "DLSS requires Vulkan and the RTX build"
                );
            }
        }
        if let Some(i) = choice(a, "quality", &["quality", "balanced", "performance"])? {
            graphics.quality = [Quality::High, Quality::Balanced, Quality::Performance][i];
        }
        toggle(a, "frame_gen", &mut graphics.generate);
        ensure!(
            !(graphics.generate || graphics.upscale == Upscale::Fsr)
                || graphics::supports_fsr(&self.wgpu_state.device),
            "FSR 3.1 requires subgroup and texture support"
        );
        let r = &mut self.settings;
        let distance = bounded(
            a,
            "draw_distance_m",
            r.draw_distance_m,
            MIN_DRAW_DISTANCE_M,
            MAX_DRAW_DISTANCE_M,
        )?;
        r.exposure = bounded(a, "exposure", r.exposure as f64, 0.5, 2.5)? as f32;
        self.studio.prefs.graphics = graphics;
        r.draw_distance_m = distance;
        toggle(a, "grid", &mut r.visibility.show_grid);
        toggle(
            a,
            "rail_overlay",
            &mut r.visibility.procedural_rails_overlay,
        );
        toggle(a, "sky", &mut r.sky);
        toggle(a, "fullbright", &mut r.fullbright);
        toggle(a, "gradient_only", &mut r.gradient_only);
        toggle(a, "alignment", &mut r.alignment);
        toggle(a, "smooth_straight", &mut r.smooth_straight);
        toggle(a, "compass", &mut self.studio.prefs.compass);
        let l = &mut r.visibility.layers;
        toggle(a, "rails", &mut l.rails);
        toggle(a, "free_objects", &mut l.free_objects);
        toggle(a, "scenery", &mut l.scenery);
        toggle(a, "beacons", &mut l.beacons);
        toggle(a, "signals_sections", &mut l.signals_sections);
        toggle(a, "stations", &mut l.stations);
        Ok(
            json!({"graphics":graphics,"backend":format!("{:?}",self.wgpu_state.adapter.get_info().backend),"dlss_available":self.graphics.available(),"fsr31_available":graphics::supports_fsr(&self.wgpu_state.device),"graphics_error":self.graphics.error,"draw_distance_m":distance,"exposure":r.exposure,"grid":r.visibility.show_grid,
            "rail_overlay":r.visibility.procedural_rails_overlay,"sky":r.sky,"fullbright":r.fullbright,"gradient_only":r.gradient_only,
            "alignment":r.alignment,"smooth_straight":r.smooth_straight,"compass":self.studio.prefs.compass,
            "rails":l.rails,"free_objects":l.free_objects,"scenery":l.scenery,"beacons":l.beacons,"signals_sections":l.signals_sections,"stations":l.stations}),
        )
    }

    fn configure_workspace(&mut self, a: &Value) -> Result<Value> {
        self.require_idle()?;
        let pages = [
            "route",
            "alignment",
            "signals",
            "timetable",
            "spline",
            "objects",
        ];
        let tabs = ["schedule", "pretrain", "services", "stops", "announcements"];
        let tools = ["select", "translate", "rotate", "slide"];
        let lists = OutlinerTab::ALL.map(OutlinerTab::key);
        let page = choice(a, "workspace", &pages)?;
        let tab = choice(a, "timetable_tab", &tabs)?;
        ensure!(
            page.is_none_or(|p| p == 3) || tab.is_none(),
            "choose the timetable workspace"
        );
        let tool = choice(a, "tool", &tools)?;
        let list = choice(a, "outliner", &lists)?;
        let step = bounded(a, "step_m", self.work.gizmo.step, 0.001, 1000.)?;
        let angle = bounded(a, "angle_deg", self.work.gizmo.angle, 0.01, 180.)?;
        if let Some(p) = page.or(tab.map(|_| 3)) {
            self.workspace(p);
        }
        if let Some(i) = tab {
            self.studio.table.page = i;
        }
        if let Some(i) = list {
            self.outliner_tab = OutlinerTab::ALL[i];
        }
        if let Some(q) = a["filter"].as_str() {
            self.outliner_filter = q.into();
        }
        toggle(a, "console", &mut self.console.open);
        toggle(a, "icon_only", &mut self.studio.prefs.icon_only);
        toggle(a, "floating", &mut self.studio.table.floating);
        let g = &mut self.work.gizmo;
        if let Some(i) = tool {
            self.studio.select = i == 0;
            g.mode = match i {
                2 => Mode::Rotate,
                3 => Mode::Slide,
                _ => Mode::Translate,
            };
        }
        toggle(a, "local", &mut g.local);
        toggle(a, "snap", &mut g.snap);
        g.step = step;
        g.angle = angle;
        let mode = if self.studio.select {
            0
        } else {
            match g.mode {
                Mode::Translate => 1,
                Mode::Rotate => 2,
                Mode::Slide => 3,
            }
        };
        Ok(
            json!({"workspace":pages.get(self.studio.page),"timetable_tab":tabs.get(self.studio.table.page),"floating":self.studio.table.floating,"console":self.console.open,
            "tool":tools[mode],"local":g.local,"snap":g.snap,"step_m":g.step,"angle_deg":g.angle,"filter":self.outliner_filter,"icon_only":self.studio.prefs.icon_only,"outliner":self.outliner_tab.key()}),
        )
    }

    pub(super) fn view_operation(&mut self, name: &str, a: &Value) -> Result<Value> {
        match name {
            "set_camera" => self.camera_settings(a),
            "configure_view" => self.configure_view(a),
            "configure_workspace" => self.configure_workspace(a),
            "clear_selection" => {
                self.require_idle()?;
                self.selected = None;
                self.selected_hit = None;
                self.select_entity();
                self.console.location = None;
                Ok(json!({"selection":self.selection()}))
            }
            "pick_viewport" => {
                self.require_idle()?;
                let size = DVec2::new(number(a, "width")?, number(a, "height")?);
                let pixel = DVec2::new(number(a, "x")?, number(a, "y")?);
                ensure!(
                    size.max_element() <= 16384.
                        && pixel.min_element() >= 0.
                        && pixel.cmplt(size).all(),
                    "outside viewport"
                );
                let ray = self
                    .current_pose()
                    .context("no camera")?
                    .pixel_ray(pixel, size)
                    .context("invalid pixel ray")?;
                self.pick_at(&ray);
                Ok(
                    json!({"selection":self.selection(),"hit":self.selected_hit.as_ref().map(|h|json!({"point":h.point,"distance":h.distance,"normal":h.normal,"kind":hit_kind_label(h.hit_kind)}))}),
                )
            }
            "get_diagnostics" => Ok(json!({"report":logging::report(),"status":self.status()})),
            "review_changes" => {
                let h = &self.loaded()?.history;
                Ok(
                    json!({"dirty":self.is_dirty(),"diff":h.diff(),"companions":h.companions.keys().collect::<Vec<_>>()}),
                )
            }
            "jump_to_source" => {
                self.require_idle()?;
                let requested = Path::new(text(a, "file")?);
                let canonical = requested.canonicalize().ok();
                let line = usize::try_from(a["line"].as_u64().context("expected line")?)?;
                let doc = &self.loaded()?.history.doc;
                let f = doc
                    .files()
                    .find(|f| f.path() == requested || canonical.as_deref() == Some(f.path()))
                    .context("file is not part of this route")?;
                let source = f
                    .line(line.checked_sub(1).context("one-based line")?)
                    .context("unknown line")?
                    .content()
                    .to_owned();
                let pos = doc
                    .index()
                    .commands
                    .iter()
                    .find(|c| {
                        c.origin.span.file == f.id()
                            && f.line_number_of_node(c.origin.node) == Some(line)
                    })
                    .map(|c| c.track_pos);
                self.jump_to_log(logging::Location {
                    file: f.path().to_owned(),
                    line,
                    source: source.clone(),
                    pos,
                })?;
                Ok(json!({"source":source,"selection":self.selection(),"track_pos":self.track_pos}))
            }
            "preview_signal" => {
                let section = bve_core::SectionIndex(usize::try_from(
                    a["section"].as_u64().context("section")?,
                )?);
                let value = u32::try_from(a["aspect"].as_u64().context("aspect")?)?;
                let r = self.route.as_mut().context("open a route first")?;
                let idx = r.history.doc.index();
                let info = idx.sections.get(section.0).context("unknown section")?;
                ensure!(
                    value == 0 || info.aspects.iter().any(|v| v.0 == value),
                    "aspect unavailable"
                );
                self.renderer.invalidate_view();
                if let Some((old, _)) = self.work.preview.filter(|(p, _)| *p != section) {
                    crate::live::aspect(&mut r.scene, idx, old, 0);
                }
                let keys = crate::live::aspect(&mut r.scene, idx, section, value);
                r.load_missing(keys);
                r.scene.refresh_bounds(&r.library);
                self.work.preview = Some((section, value));
                self.pick_stale = true;
                Ok(json!({"section":section.0,"aspect":value}))
            }
            "animation_bench" => {
                ensure!(!self.streaming, "wait for assets to load");
                let r = self.route.as_mut().context("open a route first")?;
                let key = r
                    .scene
                    .entity(self.selected.context("select an animated object")?)
                    .and_then(|e| e.asset.as_ref()?.key.clone())
                    .context("no selected asset")?;
                self.studio.live.prepare(r, &key);
                self.studio
                    .bench
                    .operation(&key, &self.studio.live, self.studio.time, a)
            }
            _ => bail!("unknown operation"),
        }
    }
}
