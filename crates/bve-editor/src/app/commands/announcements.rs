//! MCP access to the same announcement patches and undo stack as the timetable.
use super::*;
use bve_core::{
    traffic::{announcement_patches, announcement_position, Patch},
    Meters, SpeedKph,
};

impl EditorApp {
    pub(super) fn list_announcements(&self) -> Result<Value> {
        let doc = &self.loaded()?.history.doc;
        let index = doc.index();
        let mut cues = Vec::new();
        for d in index.traffic.iter().filter(|d| d.is_announcement()) {
            let station = index.stations.iter().find(|s| s.track_pos >= d.position);
            let file = doc
                .file(d.origin.span.file)
                .context("announcement source")?;
            cues.push(json!({
                "node_id":d.origin.node.0, "sound":d.values.first(),
                "track_pos":d.position.0, "speed_kph":d.announcement_speed(doc).map(|s|s.0),
                "all_cars":d.name=="track.announceall",
                "next_station":station.map(|s|&s.name),
                "before_m":station.map(|s|s.track_pos.0-d.position.0),
                "file":file.path(),"line":file.line_number_of_node(d.origin.node)
            }));
        }
        Ok(Value::Array(cues))
    }

    pub(super) fn edit_announcement(&mut self, a: &Value) -> Result<Value> {
        self.require_idle()?;
        let route = self.loaded()?;
        let doc = &route.history.doc;
        let index = doc.index();
        let dry = a["dry_run"].as_bool().unwrap_or(true);
        let action = text(a, "action")?;
        let original = match action {
            "insert" => {
                ensure!(a.get("node_id").is_none(), "omit node_id when inserting");
                None
            }
            "update" | "delete" => {
                ensure!(a.get("all_cars").is_none(), "all_cars is insert-only");
                let node = CstNodeId(a["node_id"].as_u64().context("expected node_id")?);
                let mut matches = index
                    .traffic
                    .iter()
                    .filter(|d| d.origin.node == node && d.is_announcement());
                let cue = matches.next().context("unknown announcement")?;
                ensure!(
                    matches.next().is_none(),
                    "announcement appears in multiple includes"
                );
                Some(cue)
            }
            _ => bail!("expected insert, update or delete"),
        };
        let ops = if action == "delete" {
            ensure!(
                a.as_object().is_some_and(|o| o
                    .keys()
                    .all(|k| matches!(k.as_str(), "action" | "dry_run" | "node_id"))),
                "delete only accepts node_id and dry_run"
            );
            vec![Patch::Delete(
                original.context("missing announcement")?.origin.node,
            )]
        } else {
            let position = if a.get("station").is_some() {
                ensure!(a.get("track_pos").is_none(), "use station or track_pos");
                let name = text(a, "station")?;
                let mut stations = index
                    .stations
                    .iter()
                    .filter(|s| s.name.eq_ignore_ascii_case(name));
                let station = stations.next().context("unknown station")?;
                ensure!(
                    stations.next().is_none(),
                    "ambiguous station, use track_pos"
                );
                let before = Meters(a["before_m"].as_f64().unwrap_or(0.));
                announcement_position(station.track_pos, before).map_err(anyhow::Error::msg)?
            } else {
                ensure!(a.get("before_m").is_none(), "before_m requires station");
                a["track_pos"]
                    .as_f64()
                    .map(TrackPos)
                    .or_else(|| original.map(|d| d.position))
                    .context("expected track_pos or station")?
            };
            ensure!(
                (0.0..=route.scene.extent).contains(&position.0),
                "outside route"
            );
            let sound = a["sound"]
                .as_str()
                .or_else(|| original?.values.first().map(String::as_str))
                .context("expected sound")?;
            let speed = match (a["speed_kph"].as_f64(), original) {
                (Some(v), _) => SpeedKph(v),
                (_, Some(d)) => d
                    .announcement_speed(doc)
                    .context("supply a valid speed_kph")?,
                _ => SpeedKph(0.),
            };
            let all = original.map_or_else(
                || a["all_cars"].as_bool().unwrap_or(false),
                |d| d.name == "track.announceall",
            );
            announcement_patches(
                doc,
                original.map(|d| d.origin.node),
                position,
                sound,
                speed,
                all,
            )
            .map_err(anyhow::Error::msg)?
        };
        let mut next = doc.clone();
        next.batch(&ops)?;
        let scene = RouteScene::build(&next)?;
        let moved = ops
            .iter()
            .filter_map(|op| match op {
                Patch::Delete(n) => Some(*n),
                _ => None,
            })
            .collect::<Vec<_>>();
        let diff = route.history.preview(next.clone(), &moved)?;
        if !dry && !diff.is_empty() {
            self.route
                .as_mut()
                .context("route")?
                .history
                .transaction(next, None, &moved)?;
            self.present(scene, None);
        }
        Ok(json!({"dry_run":dry,"changed":!diff.is_empty(),"diff":diff}))
    }
}
