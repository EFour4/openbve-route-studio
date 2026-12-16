//! Inspector drafts stay detached from the lossless CST until release.
use crate::{locale::Locale, payload::Decoder};
use anyhow::{Context, Result};
use bve_core::{
    CstNodeId, Pose6, RailAction, RailIndex, RouteCommandKind as K, RouteDocument, SectionIndex,
    SignalAspect, TrackPos,
};
use eframe::egui;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Draft {
    pub node: CstNodeId,
    pub kind: K,
    pub pos: TrackPos,
    pub pose: Pose6,
    pub list: String,
}

impl Draft {
    pub fn read(doc: &RouteDocument, node: CstNodeId) -> Option<Self> {
        let cmd = doc.index().command_at(node)?;
        let mut list = String::new();
        let pose = match &cmd.kind {
            K::FreeObj(v) => v.pose,
            K::SigF(v) => v.pose,
            K::Beacon(v) => v.pose,
            K::Stop(_) | K::Limit(_) | K::Station(_) => doc.marker_pose(node).unwrap_or_default(),
            K::Section(s) => {
                list = s
                    .aspects
                    .iter()
                    .map(|a| a.0.to_string())
                    .collect::<Vec<_>>()
                    .join(";");
                Pose6::default()
            }
            k if alignment(k) => Pose6::default(),
            _ => return None,
        };
        Some(Self {
            node,
            kind: cmd.kind.clone(),
            pos: cmd.track_pos,
            pose,
            list,
        })
    }
    pub fn rail(&self) -> RailIndex {
        match &self.kind {
            K::FreeObj(v) => v.rail,
            K::Rail(v) => v.rail,
            _ => RailIndex::PRIMARY,
        }
    }
    pub fn target(&self, doc: &RouteDocument) -> Option<SectionIndex> {
        let sections = &doc.index().sections;
        match &self.kind {
            K::Section(s) => Some(s.block_index),
            K::SigF(v) => v.resolved_section(sections),
            K::Beacon(v) => v.linked_section(sections),
            _ => None,
        }
    }
    pub fn apply(&self, doc: &mut RouteDocument) -> Result<CstNodeId> {
        let node = self.node;
        let old = Self::read(doc, node).context("Stale selection / 選取項目已失效")?;
        let mut args = vec![];
        macro_rules! patch {
            ($a:ident,$b:ident,$($i:literal=>$field:ident),*)=>{$(if $a.$field!=$b.$field {args.push(($i,$a.$field.0.to_string()));})*};
        }
        match (&self.kind, &old.kind) {
            (K::Rail(a), K::Rail(b)) => {
                patch!(a,b,1=>x,2=>y);
            }
            (K::Curve(a), K::Curve(b)) => {
                patch!(a,b,0=>radius,1=>cant);
            }
            (K::Pitch(a), K::Pitch(b)) => {
                patch!(a,b,0=>permille);
            }
            (K::Height(a), K::Height(b)) => {
                patch!(a,b,0=>height);
            }
            (K::Beacon(a), K::Beacon(b)) => {
                patch!(a,b,0=>beacon_type,1=>structure,2=>section_offset,3=>payload);
            }
            (K::FreeObj(a), K::FreeObj(b)) => {
                patch!(a,b,0=>rail,1=>structure);
            }
            (K::SigF(a), K::SigF(b)) => {
                patch!(a,b,0=>signal_index,1=>section_offset);
            }
            (K::Section(_), _) if self.list != old.list => {
                let aspects = self
                    .list
                    .split([';', ',', '；'])
                    .map(|s| s.trim().parse().map(SignalAspect))
                    .collect::<Result<Vec<_>, _>>()
                    .context("Invalid aspects / 燈號列表無效")?;
                doc.set_aspects(node, &aspects)?;
            }
            _ => {}
        }
        if self.pose != old.pose {
            if matches!(self.kind, K::Limit(_) | K::Station(_) | K::Stop(_)) {
                doc.set_entity_pose(node, self.pose)?;
            } else {
                let base = if matches!(self.kind, K::Beacon(_)) {
                    4
                } else {
                    2
                };
                let values = |v: Pose6| [v.x.0, v.y.0, v.yaw.0, v.pitch.0, v.roll.0];
                for (i, (a, b)) in values(self.pose)
                    .into_iter()
                    .zip(values(old.pose))
                    .enumerate()
                {
                    if a != b {
                        args.push((base + i, a.to_string()));
                    }
                }
            }
        }
        if !args.is_empty() {
            // Single authored lengths are expressed in the last UnitOfLength.
            let unit = doc
                .index()
                .options
                .units_of_length
                .last()
                .copied()
                .unwrap_or(1.);
            for (i, value) in &mut args {
                let length = match self.kind {
                    K::Curve(_) | K::Height(_) => *i == 0,
                    K::Rail(_) => matches!(*i, 1 | 2),
                    K::FreeObj(_) | K::SigF(_) => matches!(*i, 2 | 3),
                    K::Beacon(_) => matches!(*i, 4 | 5),
                    _ => false,
                };
                if length && unit != 1. {
                    *value = (value.parse::<f64>()? / unit).to_string();
                }
            }
            doc.set_arguments(node, &args)?;
        }
        if self.pos != old.pos {
            return doc
                .relocate_command(node, self.pos)?
                .get(1)
                .copied()
                .context("Relocation / 移動失敗");
        }
        Ok(node)
    }

    pub fn inspector(&mut self, ui: &mut egui::Ui, decoder: &mut Decoder) -> bool {
        let lang = Locale::current(ui);
        let mut save = false;
        ui.strong(self.kind.canonical_name());
        macro_rules! field {
            ($key:literal,$value:expr,$step:expr,$range:expr) => {{
                ui.horizontal(|ui| {
                    ui.label(lang.tr($key));
                    let r = ui.add(
                        egui::DragValue::new(&mut $value)
                            .speed($step)
                            .range($range)
                            .clamp_existing_to_range(false)
                            .max_decimals(7),
                    );
                    save |= committed(&r);
                });
            }};
        }
        field!("TrackPos (m)", self.pos.0, 0.01, 0.0..=1_000_000.);
        match &mut self.kind {
            K::Curve(c) => {
                field!("Radius (m)", c.radius.0, 1., -1e8..=1e8);
                field!("Cant (mm)", c.cant.0, 0.5, -1000.0..=1000.);
            }
            K::Height(c) => field!("Ground height (m)", c.height.0, 0.01, -1e5..=1e5),
            K::Pitch(c) => field!("Grade (‰)", c.permille.0, 0.1, -1e4..=1e4),
            K::Rail(c) => {
                ui.label(format!("{} {}", lang.tr("Rail"), c.rail));
                field!("X", c.x.0, 0.01, -1e5..=1e5);
                field!("Y", c.y.0, 0.01, -1e5..=1e5);
            }
            K::Section(_) => {
                ui.label(lang.tr("Aspects · separate with ;"));
                let r = ui.text_edit_singleline(&mut self.list);
                save |= r.lost_focus();
            }
            K::FreeObj(v) => {
                field!("Rail", v.rail.0, 1., 0..=u32::MAX);
                field!("Structure", v.structure.0, 1., 0..=i32::MAX);
            }
            K::SigF(v) => {
                field!("Signal index", v.signal_index.0, 1., 0..=i32::MAX);
                field!("Section offset", v.section_offset.0, 1., 0..=i32::MAX);
            }
            K::Beacon(v) => {
                field!("Beacon type", v.beacon_type.0, 1., i32::MIN..=i32::MAX);
                field!("Structure", v.structure.0, 1., -1..=i32::MAX);
                field!("Section offset", v.section_offset.0, 1., -1..=i32::MAX);
                save |= decoder.show(ui, &mut v.payload);
            }
            _ => {}
        }
        if !alignment(&self.kind) && !matches!(self.kind, K::Section(_)) {
            if matches!(self.kind, K::Limit(_) | K::Station(_) | K::Stop(_)) {
                ui.small(lang.tr("Pose saved as an editor comment"));
            }
            field!("X", self.pose.x.0, 0.01, -1e5..=1e5);
            field!("Y", self.pose.y.0, 0.01, -1e5..=1e5);
            field!("Yaw °", self.pose.yaw.0, 0.1, -1e6..=1e6);
            field!("Pitch °", self.pose.pitch.0, 0.1, -1e6..=1e6);
            field!("Roll °", self.pose.roll.0, 0.1, -1e6..=1e6);
        }
        save
    }
}

pub fn alignment(k: &K) -> bool {
    matches!(k, K::Curve(_) | K::Pitch(_) | K::Height(_))
        || matches!(k,K::Rail(r) if r.action!=RailAction::TypeChange)
}
pub fn committed(r: &egui::Response) -> bool {
    r.drag_stopped() || r.lost_focus() || (r.changed() && !r.dragged() && !r.has_focus())
}
