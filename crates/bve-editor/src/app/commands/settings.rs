//! Route settings are reversible CST edits, separate from renderer preferences.
use super::*;
use bve_core::{CantBehavior, SectionBehavior};

fn snapshot(doc: &RouteDocument) -> Value {
    let index = doc.index();
    let opt = &index.options;
    let light = &index.environment;
    json!({"gauge_mm":opt.gauge.0*1000.,"block_length_m":opt.block_length.0,"units_of_length":opt.units_of_length,
        "unit_of_speed":opt.unit_of_speed,"signed_cant":opt.cant_behavior==CantBehavior::Signed,
        "simplified_sections":opt.section_behavior==SectionBehavior::Simplified,
        "object_visibility":opt.object_visibility,"run_sounds":opt.run_sounds,
        "flange_sounds":opt.flange_sounds,"signal_speeds":opt.signal_speeds,
        "ambient":light.ambient,"diffuse":light.diffuse,"light_direction":[light.pitch.0,light.yaw.0],
        "sources":index.settings.iter().map(|(key,src)|json!({"name":key,"node_id":src.node.0})).collect::<Vec<_>>()})
}

fn change(doc: &RouteDocument, a: &Value) -> Result<RouteDocument> {
    let index = doc.index();
    let mut ops = Vec::new();
    for (key, command) in [
        ("gauge_mm", "Route.Gauge"),
        ("block_length_m", "Options.BlockLength"),
        ("signed_cant", "Options.CantBehavior"),
        ("simplified_sections", "Options.SectionBehavior"),
        ("ambient", "Route.AmbientLight"),
        ("diffuse", "Route.DirectionalLight"),
        ("light_direction", "Route.LightDirection"),
    ] {
        let Some(raw) = a.get(key) else { continue };
        let previous = index
            .settings
            .iter()
            .rev()
            .find(|(n, _)| n.eq_ignore_ascii_case(command))
            .map(|(_, v)| v.node);
        let values = match key {
            "signed_cant" | "simplified_sections" => {
                vec![u8::from(raw.as_bool().context("expected boolean")?).to_string()]
            }
            "ambient" | "diffuse" => {
                let rgb = raw.as_array().context("expected RGB")?;
                ensure!(
                    rgb.len() == 3 && rgb.iter().all(|v| v.as_u64().is_some_and(|n| n <= 255)),
                    "expected three integer channels in 0..255"
                );
                rgb.iter().map(Value::to_string).collect()
            }
            "light_direction" => {
                let angles = raw.as_array().context("expected pitch and yaw")?;
                ensure!(
                    angles.len() == 2
                        && angles
                            .iter()
                            .all(|v| v.as_f64().is_some_and(|n| n.abs() <= 360.)),
                    "expected pitch and yaw in degrees"
                );
                angles.iter().map(Value::to_string).collect()
            }
            "block_length_m" => {
                let length = number(a, key)?;
                ensure!(
                    (1.0..=10000.).contains(&length) && index.extent().0 / length <= 2_000_000.,
                    "block length outside supported bounds"
                );
                let unit = if previous.is_some() {
                    index.options.units_of_length.last().copied().unwrap_or(1.)
                } else {
                    1.
                };
                vec![(length / unit).to_string()]
            }
            _ => {
                let gauge = number(a, key)?;
                ensure!(
                    (1.0..=10000.).contains(&gauge),
                    "gauge outside supported bounds"
                );
                vec![gauge.to_string()]
            }
        };
        if let Some(id) = previous {
            ensure!(
                index.settings.iter().filter(|(_, v)| v.node == id).count() == 1,
                "setting repeated in multiple includes"
            );
            for (i, v) in values.into_iter().enumerate() {
                ops.push(Patch::Set(id, i, v));
            }
        } else {
            ops.push(Patch::Insert(
                None,
                format!("{command} {}", values.join(";")),
            ));
        }
    }
    ensure!(!ops.is_empty(), "supply at least one setting");
    let mut next = doc.clone();
    next.batch(&ops)?;
    let applied = snapshot(&next);
    for (key, value) in a.as_object().context("settings")? {
        if key == "dry_run" {
            continue;
        }
        let matched = match (value.as_f64(), applied[key].as_f64()) {
            (Some(x), Some(y)) => (x - y).abs() < 1e-7,
            _ if key == "light_direction" => {
                (0..2).all(|i| value[i].as_f64() == applied[key][i].as_f64())
            }
            _ => *value == applied[key],
        };
        ensure!(matched, "{key} overridden or ambiguous in this route");
    }
    Ok(next)
}
impl EditorApp {
    pub(super) fn route_settings(&self) -> Result<Value> {
        Ok(snapshot(&self.loaded()?.history.doc))
    }
    pub(super) fn edit_settings(&mut self, a: &Value) -> Result<Value> {
        self.require_idle()?;
        let h = &self.loaded()?.history;
        let next = change(&h.doc, a)?;
        let scene = RouteScene::build(&next)?;
        let diff = h.preview(next.clone(), &[])?;
        let dry = a["dry_run"].as_bool().unwrap_or(true);
        let settings = snapshot(&next);
        if !dry && !diff.is_empty() {
            self.route
                .as_mut()
                .context("route")?
                .history
                .commit(next, None)?;
            self.present(scene, None);
        }
        Ok(json!({"dry_run":dry,"changed":!diff.is_empty(),"diff":diff,"settings":settings}))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn settings_patch_last_active_expression_and_preserve_comments() -> Result<()> {
        let doc=RouteDocument::from_text("settings.csv","With Route\n.Gauge 1000\n.Gauge 1435,;keep\nLight.Ambient 1;2;3\nWith Track\n0,.Pitch 0\n200,.Pitch 1\n")?;
        let next = change(
            &doc,
            &json!({"gauge_mm":1520,"signed_cant":true,"block_length_m":50,"ambient":[7,8,9],"light_direction":[35,-42]}),
        )?;
        assert!(next
            .render_root()
            .contains(".Gauge 1000\n.Gauge 1520,;keep\nLight.Ambient 7;8;9"));
        assert!(change(&doc, &json!({"ambient":[256,0,0]})).is_err());
        assert!(doc.render_root().contains(".Gauge 1435"));
        Ok(())
    }
}
