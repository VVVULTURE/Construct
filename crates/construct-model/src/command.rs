//! Typed commands: the only way a document changes.
//!
//! The GUI, the CLI and scripts all build [`Command`]s; they serialise to JSON, so a list of
//! commands is a script (`construct run script.json`). [`History`] gives undo/redo by keeping
//! document snapshots, which is simple and exact; documents are small next to their geometry.

use crate::*;
use construct_params::Param;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Command {
    SetParam {
        name: String,
        expr: String,
        #[serde(default)]
        comment: String,
    },
    RenameParam {
        from: String,
        to: String,
    },
    RemoveParam {
        name: String,
    },
    /// Adds a feature at the end of the active timeline (or at `index`). The id is assigned.
    AddFeature {
        #[serde(default)]
        name: Option<String>,
        kind: FeatureKind,
        #[serde(default)]
        index: Option<usize>,
    },
    EditFeature {
        id: FeatureId,
        kind: FeatureKind,
    },
    RenameFeature {
        id: FeatureId,
        name: String,
    },
    SuppressFeature {
        id: FeatureId,
        suppressed: bool,
    },
    /// Deletes features; refused when other features depend on them unless `cascade`.
    DeleteFeatures {
        ids: Vec<FeatureId>,
        #[serde(default)]
        cascade: bool,
    },
    MoveFeature {
        id: FeatureId,
        to: usize,
    },
    SetRollback {
        at: Option<usize>,
    },
    SetBodyVisible {
        body: BodyId,
        visible: bool,
    },
    SetSketchVisible {
        sketch: FeatureId,
        visible: bool,
    },
    RenameBody {
        body: BodyId,
        name: String,
    },
    /// Sets a body's physical material by library name; empty clears it.
    /// Sets the wishes for the lightest shape, or takes them away.
    SetLightest {
        study: Option<crate::generative::LightestStudy>,
    },
    /// Replaces the studies that join places by a new part.
    SetJoins {
        joins: Vec<crate::generative::JoinStudy>,
    },
    /// Replaces what is kept of what join studies gave.
    SetOutcomes {
        outcomes: Vec<crate::generative::JoinOutcome>,
    },
    /// Replaces the document's stress studies.
    SetStudies {
        studies: Vec<StressStudy>,
    },
    /// Replaces the document's drawings.
    SetDrawings {
        drawings: Vec<crate::drawing::Drawing>,
    },
    /// Sets the rule sheet metal features use where a field is blank (none: the usual one).
    SetSheetRule {
        rule: Option<crate::sheetmetal::SheetRule>,
    },
    /// Sets what Design Advice asks of moulded parts (none: the usual rule).
    SetPlasticRule {
        rule: Option<crate::plastic::PlasticRule>,
    },
    /// Replaces the rules over the design's values.
    SetRules {
        rules: Vec<crate::rules::Rule>,
    },
    /// Replaces the document's configurations.
    SetConfigurations {
        configurations: Vec<Configuration>,
    },
    /// Records the current parameter values and feature suppression as a configuration
    /// (replacing one of the same name).
    CaptureConfiguration {
        name: String,
    },
    /// Sets the parameters and suppression a configuration holds.
    ApplyConfiguration {
        name: String,
    },
    /// Replaces the document's components.
    SetComponents {
        components: Vec<Component>,
    },
    /// Gives a component an origin of its own, in place of the one it may have.
    GiveOrigin {
        component: String,
        kind: FeatureKind,
    },
    /// Says in which component features were made, by the feature that is its origin.
    SetHome {
        ids: Vec<FeatureId>,
        #[serde(default)]
        origin: Option<FeatureId>,
    },
    /// Places a component once more, with what is in it: an Occurrence of its bodies, in
    /// components of their own.
    PlaceComponent {
        component: String,
        translate: [String; 3],
        axis: crate::OriginAxis,
        angle: String,
    },
    /// Replaces the document's thermal studies.
    SetThermalStudies {
        studies: Vec<ThermalStudyDef>,
    },
    SetBodyMaterial {
        body: BodyId,
        material: String,
    },
    SetBodyColour {
        body: BodyId,
        rgb: [f32; 3],
    },
    /// The body's appearance texture (one of `TEXTURES`), or "" for the material's own.
    SetBodyTexture {
        body: BodyId,
        texture: String,
    },
    /// Adds one of the user's own materials (empty `name`), changes the one called `name`, or
    /// deletes it (no `material`). A new name goes to everything made of it; one in use stays.
    SetMaterial {
        #[serde(default)]
        name: String,
        #[serde(default)]
        material: Option<crate::material::Material>,
    },
    /// A whole appearance (`look::library` has some), or none to look like its material.
    SetBodyLook {
        body: BodyId,
        look: Option<crate::look::Look>,
    },
    /// An appearance on one face, or none to look like the rest of its body.
    SetFaceLook {
        body: BodyId,
        face: String,
        look: Option<crate::look::Look>,
    },
    /// How the design is lit and seen in a render, or none for how it is without.
    SetRendering {
        rendering: Option<crate::rendering::Rendering>,
    },
    /// A picture all over a body, or none. Its file is attached before; a `picture-` or `decal-`
    /// file that nothing uses any more is dropped.
    SetBodyPicture {
        body: BodyId,
        picture: Option<crate::decal::BodyPicture>,
    },
    /// Replaces the pictures on faces, with their files as in SetBodyPicture.
    SetDecals {
        decals: Vec<crate::decal::Decal>,
    },
    /// Replaces a body's properties.
    SetBodyProperties {
        body: BodyId,
        properties: Vec<Property>,
    },
    /// Replaces the parts of the parts list that are not modelled.
    SetExtraParts {
        parts: Vec<crate::ExtraPart>,
    },
    /// Replaces the analyses kept with the design.
    SetAnalyses {
        analyses: Vec<crate::SavedAnalysis>,
    },
    /// Replaces the views kept with the design.
    SetNamedViews {
        views: Vec<crate::views::NamedView>,
    },
    /// Replaces the selections kept with the design.
    SetSelectionSets {
        sets: Vec<crate::SelectionSet>,
    },
    /// Replaces the design's storyboards.
    SetStoryboards {
        storyboards: Vec<crate::animation::Storyboard>,
    },
    /// Replaces the sizes, tolerances and notes on the model.
    SetCallouts {
        callouts: Vec<crate::callout::Callout>,
    },
    /// Replaces the design's motion studies.
    SetMotions {
        motions: Vec<crate::MotionStudy>,
    },
    SetUnits {
        units: LengthUnit,
    },
    SetMeta {
        name: String,
        #[serde(default)]
        description: String,
    },
    Attach {
        name: String,
        #[serde(with = "b64")]
        bytes: Vec<u8>,
    },
    /// Puts a base feature with these bodies in the place of these features.
    Bake {
        attachment: String,
        #[serde(with = "b64")]
        bytes: Vec<u8>,
        bodies: Vec<crate::BaseBody>,
        features: Vec<FeatureId>,
        /// Sketches, planes, axes, points and origins that stay, put where they are now.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        fixed: Vec<(FeatureId, FeatureKind)>,
    },
    /// Whether what is done to bodies is kept as history.
    SetDirect { on: bool },
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum CommandError {
    #[error("{0}")]
    Invalid(String),
    #[error("no feature {0}")]
    NoFeature(FeatureId),
    #[error("{what} is used by {users}; delete those too, or edit them first")]
    InUse { what: String, users: String },
}

/// The outcome of applying a command: e.g. the id of an added feature.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Applied {
    pub feature: Option<FeatureId>,
}

impl Command {
    /// Lets the step it adds or changes come to any number of triangles.
    pub fn allow_large(&mut self) {
        if let Command::AddFeature { kind, .. } | Command::EditFeature { kind, .. } = self
            && let Some(l) = kind.large_mut()
        {
            *l = Some(true);
        }
    }

    pub fn apply(&self, doc: &mut Document) -> Result<Applied, CommandError> {
        let was = doc.laid_out();
        let before = doc.places_again().then(|| (doc.components.clone(), doc.features.iter().map(|f| f.id).collect::<Vec<_>>()));
        let out = self.carry_out(doc)?;
        doc.follow_patterns(&was);
        if let Some((components, order)) = before {
            doc.follow_components(&components, &order);
        }
        Ok(out)
    }

    fn carry_out(&self, doc: &mut Document) -> Result<Applied, CommandError> {
        let inv = |s: String| CommandError::Invalid(s);
        let mut out = Applied::default();
        match self {
            Command::SetParam {
                name,
                expr,
                comment,
            } => {
                let p = Param {
                    name: name.clone(),
                    expr: expr.clone(),
                    comment: comment.clone(),
                };
                let old = doc.params.get(name).map(|_| name.as_str());
                doc.params
                    .validate_change(old, &p, doc.units)
                    .map_err(inv)?;
                match doc.params.params.iter_mut().find(|q| q.name == *name) {
                    Some(q) => *q = p,
                    None => doc.params.params.push(p),
                }
            }
            Command::RenameParam { from, to } => {
                if !construct_params::is_valid_name(to) {
                    return Err(inv(format!("'{to}' is not a valid parameter name")));
                }
                if doc.params.get(to).is_some() {
                    return Err(inv(format!("a parameter named '{to}' already exists")));
                }
                let Some(p) = doc.params.params.iter_mut().find(|q| q.name == *from) else {
                    return Err(inv(format!("no parameter '{from}'")));
                };
                p.name = to.clone();
                // Rewrite references in parameters and every feature expression.
                for q in doc.params.params.iter_mut() {
                    q.expr = construct_params::rename(&q.expr, from, to);
                }
                for f in doc.features.iter_mut() {
                    for_each_expr_mut(&mut f.kind, &mut |e| *e = construct_params::rename(e, from, to));
                    if let FeatureKind::Derive { params, .. } = &mut f.kind {
                        params.iter_mut().filter(|p| p.to == *from).for_each(|p| p.to = to.clone());
                    }
                }
                for (_, e) in study_exprs(doc) {
                    *e = construct_params::rename(e, from, to);
                }
                for e in doc.configurations.iter_mut().flat_map(|c| &mut c.joints).flat_map(|j| &mut j.1) {
                    *e = construct_params::rename(e, from, to);
                }
                for (n, e) in doc.configurations.iter_mut().flat_map(|c| &mut c.params) {
                    if n == from {
                        n.clone_from(to);
                    }
                    *e = construct_params::rename(e, from, to);
                }
                for k in doc.motions.iter_mut().flat_map(|m| &mut m.tracks).flat_map(|t| &mut t.keys) {
                    k.value = construct_params::rename(&k.value, from, to);
                }
                for r in &mut doc.rules {
                    r.when = construct_params::rename(&r.when, from, to);
                }
                for e in doc.plastic_rule.iter_mut().flat_map(|r| r.expressions_mut()) {
                    *e = construct_params::rename(e, from, to);
                }
                if let Some(r) = &mut doc.sheet_rule {
                    for e in [&mut r.thickness, &mut r.bend_radius, &mut r.k_factor] {
                        *e = construct_params::rename(e, from, to);
                    }
                }
            }
            Command::RemoveParam { name } => {
                if doc.params.get(name).is_none() {
                    return Err(inv(format!("no parameter '{name}'")));
                }
                let users = doc.params.dependents(name);
                let mut feat_users = Vec::new();
                for f in &doc.features {
                    if f.kind.expressions().iter().any(|e| {
                        construct_params::Expr::parse(e)
                            .map(|x| x.references().contains(name))
                            .unwrap_or(false)
                    }) {
                        feat_users.push(f.name.clone());
                    }
                }
                for m in &doc.motions {
                    if m.tracks.iter().flat_map(|t| &t.keys).any(|k| construct_params::Expr::parse(&k.value).is_ok_and(|x| x.references().contains(name))) {
                        feat_users.push(m.name.clone());
                    }
                }
                if doc.sheet_rule.iter().flat_map(|r| r.expressions()).any(|e| construct_params::Expr::parse(e).is_ok_and(|x| x.references().contains(name))) {
                    feat_users.push("the sheet metal rule".into());
                }
                feat_users.extend(doc.rules.iter().filter(|r| uses(&r.when, name)).map(|r| format!("rule {}", r.name)));
                if doc.plastic_rule.iter().flat_map(|r| r.expressions()).any(|e| uses(e, name)) {
                    feat_users.push("the plastic rule".into());
                }
                let mut studies: Vec<String> = study_exprs(doc).into_iter().filter(|(_, e)| uses(e, name)).map(|s| s.0).collect();
                studies.dedup();
                feat_users.extend(studies);
                // a configuration that sets it just stops doing so; one that reads it does not
                feat_users.extend(doc.configurations.iter().filter(|c| c.params.iter().any(|(n, e)| n != name && uses(e, name)) || c.joints.iter().flat_map(|j| &j.1).any(|e| uses(e, name))).map(|c| format!("configuration {}", c.name)));
                if !users.is_empty() || !feat_users.is_empty() {
                    let mut all = users;
                    all.extend(feat_users);
                    return Err(CommandError::InUse {
                        what: format!("parameter '{name}'"),
                        users: all.join(", "),
                    });
                }
                doc.params.params.retain(|p| p.name != *name);
                doc.configurations.iter_mut().for_each(|c| c.params.retain(|p| p.0 != *name));
            }
            Command::AddFeature { name, kind, index } => {
                check_refs(doc, kind, index.unwrap_or(doc.active().len()))?;
                let id = FeatureId(doc.next_feature);
                doc.next_feature += 1;
                let name = name
                    .clone()
                    .unwrap_or_else(|| doc.next_name(kind.type_name()));
                let at = index.unwrap_or(doc.active().len()).min(doc.features.len());
                let mut kind = kind.clone();
                if let Some(l) = kind.large_mut() {
                    l.get_or_insert(false);
                }
                let rules = kind.rules();
                doc.features.insert(
                    at,
                    Feature {
                        id,
                        name,
                        suppressed: false,
                        kind,
                        home: None,
                        rules,
                        mends: Mends(MENDS),
                    },
                );
                if let Some(r) = doc.rollback.as_mut()
                    && at < *r + 1
                {
                    *r += 1;
                }
                doc.inherit(id);
                out.feature = Some(id);
            }
            Command::EditFeature { id, kind } => {
                let i = doc.index_of(*id).ok_or(CommandError::NoFeature(*id))?;
                if std::mem::discriminant(&doc.features[i].kind) != std::mem::discriminant(kind) {
                    return Err(inv("a feature's type cannot change".into()));
                }
                check_refs(doc, kind, i)?;
                let mut kind = kind.clone();
                // where nothing is said of it, it stays as allowed as it was
                if let (Some(new @ None), Some(old)) = (kind.large_mut(), doc.features[i].kind.large_mut()) {
                    *new = *old;
                }
                doc.features[i].kind = kind;
                doc.features[i].mends = Mends(MENDS);
                doc.inherit(*id);
                out.feature = Some(*id);
            }
            Command::RenameFeature { id, name } => {
                if name.trim().is_empty() {
                    return Err(inv("a name cannot be empty".into()));
                }
                doc.feature_mut(*id)
                    .ok_or(CommandError::NoFeature(*id))?
                    .name = name.trim().to_string();
            }
            Command::SuppressFeature { id, suppressed } => {
                doc.feature_mut(*id)
                    .ok_or(CommandError::NoFeature(*id))?
                    .suppressed = *suppressed;
            }
            Command::DeleteFeatures { ids, cascade } => {
                let mut all: BTreeSet<FeatureId> = ids.iter().copied().collect();
                for id in ids {
                    doc.index_of(*id).ok_or(CommandError::NoFeature(*id))?;
                    let deps: Vec<FeatureId> = doc
                        .dependents(*id)
                        .into_iter()
                        .filter(|d| !ids.contains(d))
                        .collect();
                    if !deps.is_empty() && !cascade {
                        let names: Vec<String> = deps
                            .iter()
                            .filter_map(|d| doc.feature(*d).map(|f| f.name.clone()))
                            .collect();
                        let what = doc.feature(*id).map(|f| f.name.clone()).unwrap_or_default();
                        return Err(CommandError::InUse {
                            what,
                            users: names.join(", "),
                        });
                    }
                    all.extend(deps);
                }
                let placed: BTreeSet<FeatureId> = doc.features.iter().filter(|f| all.contains(&f.id) && matches!(f.kind, crate::FeatureKind::Occurrence { .. })).map(|f| f.id).collect();
                crate::component::unplace(&mut doc.components, |b| placed.contains(&b.0));
                let before = doc.features.len();
                let active = doc.active().iter().filter(|f| all.contains(&f.id)).count();
                // the bodies a base feature has are of features that are not there
                let based: Vec<FeatureId> = doc.features.iter().filter(|f| all.contains(&f.id)).filter_map(|f| if let FeatureKind::Base { bodies, .. } = &f.kind { Some(bodies) } else { None }).flatten().map(|b| b.id.0).collect();
                doc.features.retain(|f| !all.contains(&f.id));
                doc.motions.iter_mut().for_each(|m| m.tracks.retain(|t| !all.contains(&t.joint)));
                doc.components.iter_mut().for_each(|c| c.origin = c.origin.filter(|o| !all.contains(o)));
                doc.features.iter_mut().for_each(|f| f.home = f.home.filter(|o| !all.contains(o)));
                if let Some(r) = doc.rollback.as_mut() {
                    *r = r.saturating_sub(active).min(doc.features.len());
                }
                debug_assert!(doc.features.len() < before);
                // ids are not used again: what was said of their bodies would only be in the way,
                // as a material in use, or a feature that a configuration is refused for
                all.extend(based);
                forget(doc, &all, |b| all.contains(&b.0));
            }
            Command::SetDirect { on } => doc.direct = *on,
            Command::Bake { attachment, bytes, bodies, features, fixed } => {
                let all: BTreeSet<FeatureId> = features.iter().copied().collect();
                let first = doc.features.iter().position(|f| all.contains(&f.id)).ok_or_else(|| inv("there is nothing to bake".into()))?;
                if let Some(id) = all.iter().find(|id| doc.index_of(**id).is_none()) {
                    return Err(CommandError::NoFeature(*id));
                }
                let kept: BTreeSet<BodyId> = bodies.iter().map(|b| b.id).collect();
                if kept.is_empty() || kept.len() != bodies.len() || bodies.iter().any(|b| b.faces.is_empty()) {
                    return Err(inv("a base feature needs bodies, each once and with its faces".into()));
                }
                // a body of a feature that stays is made by that
                if let Some(b) = kept.iter().find(|b| !all.contains(&doc.maker(b.0))) {
                    return Err(inv(format!("body {b} is not made by what is baked")));
                }
                if doc.attachments.contains_key(attachment) {
                    return Err(inv(format!("there is a file {attachment} already")));
                }
                Command::Attach { name: attachment.clone(), bytes: bytes.clone() }.apply(doc)?;
                let id = FeatureId(doc.next_feature);
                doc.next_feature += 1;
                let gone: Vec<Feature> = doc.features.iter().filter(|f| all.contains(&f.id)).cloned().collect();
                let active = doc.active().iter().filter(|f| all.contains(&f.id)).count();
                doc.features.retain(|f| !all.contains(&f.id));
                let kind = FeatureKind::Base { attachment: attachment.clone(), bodies: bodies.clone() };
                let rules = kind.rules();
                doc.features.insert(first, Feature { id, name: String::new(), suppressed: false, kind, home: None, rules, mends: Mends(MENDS) });
                doc.features[first].name = doc.next_name("Base");
                if let Some(r) = doc.rollback.as_mut() {
                    *r = (*r + 1).saturating_sub(active).min(doc.features.len());
                }
                doc.rollback = doc.rollback.filter(|r| *r < doc.features.len());
                for (id, kind) in fixed {
                    let f = doc.feature_mut(*id).ok_or(CommandError::NoFeature(*id))?;
                    if !(f.kind.is_reference() && kind.is_reference()) {
                        return Err(inv(format!("{} cannot be put where it is", f.name)));
                    }
                    f.kind = kind.clone();
                }
                // what stays has to have all it reads before it
                for (k, f) in doc.features.iter().enumerate() {
                    for d in doc.needs(&f.kind) {
                        if doc.index_of(d).is_none_or(|j| j >= k) {
                            let of = gone.iter().find(|g| g.id == d).map_or_else(|| d.to_string(), |g| g.name.clone());
                            return Err(inv(format!("{} uses {of}, which would be gone", f.name)));
                        }
                    }
                }
                doc.motions.iter_mut().for_each(|m| m.tracks.retain(|t| !all.contains(&t.joint)));
                doc.components.iter_mut().for_each(|c| c.origin = c.origin.filter(|o| !all.contains(o)));
                doc.features.iter_mut().for_each(|f| f.home = f.home.filter(|o| !all.contains(o)));
                doc.late.retain(|f, _| !all.contains(f));
                // bodies that were used up on the way; those there are keep all that is said of them
                forget(doc, &all, |b| all.contains(&b.0) && !kept.contains(b));
                // files only what is gone has read
                let files = |f: &Feature| match &f.kind {
                    FeatureKind::ImportStep { attachment } | FeatureKind::ImportMesh { attachment } | FeatureKind::Base { attachment, .. } | FeatureKind::Around { attachment, .. } | FeatureKind::Derive { attachment, .. } | FeatureKind::Insert { attachment, .. } => Some(attachment.clone()),
                    _ => None,
                };
                let still: BTreeSet<String> = doc.features.iter().filter_map(files).collect();
                gone.iter().filter_map(files).filter(|f| !still.contains(f)).for_each(|f| drop(doc.attachments.remove(&f)));
                out.feature = Some(id);
            }
            Command::MoveFeature { id, to } => {
                let i = doc.index_of(*id).ok_or(CommandError::NoFeature(*id))?;
                let to = (*to).min(doc.features.len() - 1);
                let mut trial = doc.features.clone();
                let f = trial.remove(i);
                trial.insert(to, f);
                // A feature may not move before what it reads, nor after what reads it.
                for (k, f) in trial.iter().enumerate() {
                    for d in doc.needs(&f.kind) {
                        if let Some(j) = trial.iter().position(|g| g.id == d)
                            && j > k
                        {
                            return Err(inv(format!(
                                "{} would come before {}, which it uses",
                                f.name, trial[j].name
                            )));
                        }
                    }
                }
                doc.features = trial;
                // the marker stays between the features it stood between
                if let Some(r) = doc.rollback.as_mut() {
                    match (i < *r, to < *r) {
                        (true, false) => *r -= 1,
                        (false, true) => *r += 1,
                        _ => {}
                    }
                }
            }
            Command::SetRollback { at } => {
                if let Some(a) = at
                    && *a > doc.features.len()
                {
                    return Err(inv(
                        "rollback position is past the end of the timeline".into()
                    ));
                }
                doc.rollback = at.filter(|a| *a < doc.features.len());
            }
            Command::SetSketchVisible { sketch, visible } => {
                if *visible {
                    doc.hidden_sketches.remove(sketch);
                } else {
                    doc.hidden_sketches.insert(*sketch);
                }
            }
            Command::SetBodyVisible { body, visible } => {
                if *visible {
                    doc.hidden_bodies.remove(body);
                } else {
                    doc.hidden_bodies.insert(*body);
                }
            }
            Command::RenameBody { body, name } => {
                doc.body_names.insert(*body, name.clone());
            }
            Command::SetBodyColour { body, rgb } => {
                for b in doc.alike(*body) {
                    doc.body_appearance.insert(b, *rgb);
                }
            }
            Command::SetBodyTexture { body, texture } => {
                if texture.is_empty() {
                    for b in doc.alike(*body) {
                        doc.body_textures.remove(&b);
                    }
                } else if crate::TEXTURES.contains(&texture.as_str()) {
                    for b in doc.alike(*body) {
                        doc.body_textures.insert(b, texture.clone());
                    }
                } else {
                    return Err(CommandError::Invalid(format!("unknown texture '{texture}' ({})", crate::TEXTURES.join(", "))));
                }
            }
            Command::SetBodyLook { body, look } => match look {
                Some(l) => {
                    l.check().map_err(CommandError::Invalid)?;
                    for b in doc.alike(*body) {
                        doc.body_appearance.insert(b, l.rgb);
                        doc.body_finishes.insert(b, l.surface);
                        doc.body_textures.insert(b, l.texture.clone());
                    }
                }
                None => {
                    for b in doc.alike(*body) {
                        doc.body_appearance.remove(&b);
                        doc.body_finishes.remove(&b);
                        doc.body_textures.remove(&b);
                    }
                }
            },
            Command::SetFaceLook { body, face, look } => match look {
                Some(l) => {
                    l.check().map_err(CommandError::Invalid)?;
                    if face.is_empty() {
                        return Err(CommandError::Invalid("which face is the appearance for?".into()));
                    }
                    for (b, face) in doc.alike_faces(*body, face) {
                        doc.face_looks.entry(b).or_default().insert(face, l.clone());
                    }
                }
                None => {
                    for (b, face) in doc.alike_faces(*body, face) {
                        if let Some(f) = doc.face_looks.get_mut(&b) {
                            f.remove(&face);
                        }
                    }
                    doc.face_looks.retain(|_, f| !f.is_empty());
                }
            },
            Command::SetRendering { rendering } => {
                if let Some(r) = rendering {
                    r.check().map_err(CommandError::Invalid)?;
                }
                doc.rendering = rendering.clone();
            }
            Command::SetDecals { decals } => {
                crate::decal::check(decals, doc).map_err(CommandError::Invalid)?;
                doc.tidy_pictures(|doc| doc.decals = decals.clone());
            }
            Command::SetBodyPicture { body, picture } => {
                if let Some(p) = picture {
                    p.check().map_err(CommandError::Invalid)?;
                    if !doc.attachments.contains_key(&p.picture) {
                        return Err(CommandError::Invalid(format!("the design has no file '{}'; attach it first", p.picture)));
                    }
                }
                doc.tidy_pictures(|doc| {
                    for b in doc.alike(*body) {
                        match picture {
                            Some(p) => drop(doc.body_pictures.insert(b, p.clone())),
                            None => drop(doc.body_pictures.remove(&b)),
                        }
                    }
                });
            }
            Command::SetBodyProperties { body, properties } => {
                crate::check_properties(properties).map_err(CommandError::Invalid)?;
                let tidy: Vec<Property> = properties.iter().map(|p| Property { name: p.name.trim().into(), value: p.value.trim().into(), listed: p.listed }).collect();
                for b in doc.alike(*body) {
                    if tidy.is_empty() {
                        doc.body_properties.remove(&b);
                    } else {
                        doc.body_properties.insert(b, tidy.clone());
                    }
                }
            }
            Command::SetExtraParts { parts } => {
                crate::check_extra_parts(parts).map_err(CommandError::Invalid)?;
                doc.extra_parts = parts.iter().cloned().map(crate::ExtraPart::tidy).collect();
            }
            Command::SetNamedViews { views } => {
                crate::views::check(views).map_err(CommandError::Invalid)?;
                doc.named_views = views.iter().map(|v| crate::views::NamedView { name: v.name.trim().into(), ..v.clone() }).collect();
            }
            Command::SetSelectionSets { sets } => {
                let mut names = BTreeSet::new();
                for s in sets {
                    if s.name.trim().is_empty() || !names.insert(s.name.trim()) {
                        return Err(CommandError::Invalid(format!("selection sets need names of their own, not empty ('{}')", s.name)));
                    }
                    if s.of.is_empty() {
                        return Err(CommandError::Invalid(format!("nothing is in the selection set {}", s.name)));
                    }
                }
                doc.selection_sets = sets.iter().map(|s| crate::SelectionSet { name: s.name.trim().into(), of: s.of.clone() }).collect();
            }
            Command::SetCallouts { callouts } => {
                crate::callout::check(callouts).map_err(CommandError::Invalid)?;
                let mut callouts = callouts.clone();
                crate::callout::number(&mut callouts, &doc.callouts, &doc.named_views);
                doc.callouts = callouts;
            }
            Command::SetAnalyses { analyses } => {
                crate::check_analyses(analyses).map_err(CommandError::Invalid)?;
                doc.analyses = analyses.iter().map(|a| crate::SavedAnalysis { name: a.name.trim().into(), kind: a.kind.clone() }).collect();
            }
            Command::SetStoryboards { storyboards } => {
                crate::animation::check_storyboards(storyboards).map_err(CommandError::Invalid)?;
                doc.storyboards = storyboards.iter().map(|s| crate::animation::Storyboard { name: s.name.trim().into(), ..s.clone() }).collect();
            }
            Command::SetMotions { motions } => {
                crate::motion::check_motions(motions, doc).map_err(CommandError::Invalid)?;
                doc.motions = motions.iter().map(|m| crate::MotionStudy { name: m.name.trim().into(), ..m.clone() }).collect();
            }
            Command::SetBodyMaterial { body, material } => {
                if material.is_empty() {
                    for b in doc.alike(*body) {
                        doc.body_materials.remove(&b);
                    }
                } else if doc.material(material).is_some() {
                    for b in doc.alike(*body) {
                        doc.body_materials.insert(b, material.clone());
                    }
                } else {
                    return Err(CommandError::Invalid(format!("unknown material '{material}'")));
                }
            }
            Command::SetMaterial { name, material } => set_material(doc, name, material.as_ref())?,
            Command::SetLightest { study } => {
                if let Some(s) = study {
                    s.wishes.check().map_err(inv)?;
                    parses(s.clone().wishes.expressions())?;
                }
                doc.lightest = study.clone();
            }
            Command::SetJoins { joins } => {
                let mut names = std::collections::BTreeSet::new();
                for j in joins {
                    j.check().map_err(inv)?;
                    if !names.insert(j.name.trim()) {
                        return Err(inv(format!("there are two studies called {}", j.name)));
                    }
                    if let Some(m) = std::iter::once(&j.material).chain(&j.tries.materials).find(|m| !m.is_empty() && doc.material(m).is_none()) {
                        return Err(CommandError::Invalid(format!("unknown material '{m}'")));
                    }
                    parses(j.clone().expressions())?;
                }
                doc.joins = joins.clone();
            }
            Command::SetOutcomes { outcomes } => {
                if outcomes.iter().filter_map(|o| o.shape.as_ref()).any(|s| s.cells().is_none()) {
                    return Err(inv("the shape of an outcome is damaged".into()));
                }
                doc.outcomes = outcomes.clone();
            }
            Command::SetStudies { studies } => {
                for st in studies {
                    if !st.material.is_empty() && doc.material(&st.material).is_none() {
                        return Err(CommandError::Invalid(format!("unknown material '{}'", st.material)));
                    }
                }
                doc.studies = studies.clone();
            }
            Command::SetDrawings { drawings } => {
                let mut names = std::collections::BTreeSet::new();
                for d in drawings {
                    if d.name.trim().is_empty() || !names.insert(&d.name) {
                        return Err(inv(format!("drawing names must be unique and not empty ('{}')", d.name)));
                    }
                    d.check()?;
                }
                doc.drawings = drawings.clone();
            }
            Command::SetSheetRule { rule } => {
                if let Some(r) = rule {
                    if r.name.trim().is_empty() {
                        return Err(inv("the sheet metal rule needs a name".into()));
                    }
                    for e in r.expressions() {
                        construct_params::Expr::parse(e).map_err(|err| inv(format!("sheet metal rule: '{e}': {err}")))?;
                    }
                }
                doc.sheet_rule = rule.clone();
            }
            Command::SetPlasticRule { rule } => {
                if let Some(r) = rule {
                    if r.name.trim().is_empty() {
                        return Err(inv("the plastic rule needs a name".into()));
                    }
                    r.values(&doc.params.evaluate(doc.units)).map_err(|e| inv(format!("plastic rule {e}")))?;
                }
                doc.plastic_rule = rule.clone();
            }
            Command::SetRules { rules } => {
                let mut names = BTreeSet::new();
                for r in rules {
                    r.check().map_err(inv)?;
                    if !names.insert(&r.name) {
                        return Err(inv(format!("there is more than one rule called {}", r.name)));
                    }
                    if let crate::rules::Then::Only(all) = &r.then
                        && let Some(f) = all.iter().find(|f| doc.feature(**f).is_none())
                    {
                        return Err(inv(format!("rule {}: no feature {f}", r.name)));
                    }
                }
                if let Some(why) = crate::rules::apply(rules, &doc.params.evaluate(doc.units)).broken.first() {
                    return Err(inv(why.clone()));
                }
                doc.rules = rules.clone();
            }
            Command::SetConfigurations { configurations } => {
                let mut names = std::collections::BTreeSet::new();
                for c in configurations {
                    if c.name.trim().is_empty() || !names.insert(c.name.clone()) {
                        return Err(inv(format!("configuration names must be unique and not empty ('{}')", c.name)));
                    }
                    for (p, _) in &c.params {
                        if doc.params.get(p).is_none() {
                            return Err(inv(format!("configuration {}: no parameter named {p}", c.name)));
                        }
                    }
                    for (f, _) in &c.suppressed {
                        if !doc.features.iter().any(|x| x.id == *f) {
                            return Err(inv(format!("configuration {}: no feature {f}", c.name)));
                        }
                    }
                    for (f, _) in &c.joints {
                        if !matches!(doc.feature(*f).map(|x| &x.kind), Some(FeatureKind::Joint { .. })) {
                            return Err(inv(format!("configuration {}: no joint {f}", c.name)));
                        }
                    }
                }
                for s in configurations.iter().flat_map(|c| c.styles.iter().flatten()) {
                    s.check().map_err(inv)?;
                    if let Some(m) = s.material.as_ref().filter(|m| doc.material(m).is_none()) {
                        return Err(inv(format!("unknown material '{m}'")));
                    }
                }
                doc.configurations = configurations.clone();
                if doc.active_configuration.as_ref().is_some_and(|a| !names.contains(a)) {
                    doc.active_configuration = None;
                }
            }
            Command::CaptureConfiguration { name } => {
                if name.trim().is_empty() {
                    return Err(inv("a configuration needs a name".into()));
                }
                let c = Configuration {
                    name: name.clone(),
                    params: doc.params.params.iter().map(|p| (p.name.clone(), p.expr.clone())).collect(),
                    suppressed: doc.features.iter().map(|f| (f.id, f.suppressed)).collect(),
                    styles: Some({
                        let ids: std::collections::BTreeSet<BodyId> = doc.body_materials.keys().chain(doc.body_appearance.keys()).chain(doc.body_finishes.keys()).chain(doc.body_textures.keys()).chain(doc.face_looks.keys()).copied().collect();
                        ids.into_iter()
                            .map(|b| crate::BodyStyle {
                                body: b,
                                material: doc.body_materials.get(&b).cloned(),
                                rgb: doc.body_appearance.get(&b).copied(),
                                finish: doc.body_finishes.get(&b).copied(),
                                texture: doc.body_textures.get(&b).cloned(),
                                faces: doc.face_looks.get(&b).cloned().unwrap_or_default(),
                            })
                            .collect()
                    }),
                    joints: doc.features.iter().filter_map(|f| match &f.kind {
                        FeatureKind::Joint { angle, offset, link: None, .. } => Some((f.id, [angle.clone(), offset.clone()])),
                        _ => None,
                    }).collect(),
                };
                match doc.configurations.iter_mut().find(|x| x.name == *name) {
                    Some(x) => *x = c,
                    None => doc.configurations.push(c),
                }
                doc.active_configuration = Some(name.clone());
            }
            Command::ApplyConfiguration { name } => {
                let c = doc.configurations.iter().find(|x| x.name == *name).cloned().ok_or_else(|| inv(format!("no configuration named {name}")))?;
                // all of them together: one by one, two that change places look like a circle
                let table = c.table(doc).map_err(inv)?;
                let now = table.evaluate(doc.units);
                for (pn, _) in &c.params {
                    if let Some(Err(e)) = now.values.get(pn) {
                        return Err(inv(format!("configuration {name}: {pn}: {e}")));
                    }
                }
                if let Some(why) = crate::rules::apply(&doc.rules, &now).refused.first() {
                    return Err(inv(format!("configuration {name} is not allowed: {why}")));
                }
                for (f, texts) in &c.joints {
                    let Some(name_of) = doc.feature(*f).map(|f| f.name.clone()) else { continue };
                    for (t, dim) in texts.iter().zip([construct_params::Dim::ANGLE, construct_params::Dim::LENGTH]).filter(|t| !t.0.trim().is_empty()) {
                        now.eval_field(t, dim).map_err(|e| inv(format!("configuration {name}: {name_of}: {e}")))?;
                    }
                }
                doc.params = table;
                for (fid, [a, o]) in &c.joints {
                    // (one that has been linked to another since follows that)
                    if let Some(FeatureKind::Joint { angle, offset, link: None, .. }) = doc.feature_mut(*fid).map(|f| &mut f.kind) {
                        (*angle, *offset) = (a.clone(), o.clone());
                    }
                }
                for (fid, sup) in &c.suppressed {
                    // features deleted since the configuration was captured are skipped
                    if let Some(f) = doc.features.iter_mut().find(|f| f.id == *fid) {
                        f.suppressed = *sup;
                    }
                }
                if let Some(styles) = &c.styles {
                    // bodies of features made since keep what they have
                    let later = |b: &BodyId| !c.suppressed.iter().any(|(f, _)| *f == b.0);
                    doc.body_materials.retain(|b, _| later(b));
                    doc.body_appearance.retain(|b, _| later(b));
                    doc.body_finishes.retain(|b, _| later(b));
                    doc.body_textures.retain(|b, _| later(b));
                    doc.face_looks.retain(|b, _| later(b));
                    for s in styles {
                        if let Some(m) = &s.material {
                            doc.body_materials.insert(s.body, m.clone());
                        }
                        if let Some(c) = s.rgb {
                            doc.body_appearance.insert(s.body, c);
                        }
                        if let Some(f) = s.finish {
                            doc.body_finishes.insert(s.body, f);
                        }
                        if let Some(t) = &s.texture {
                            doc.body_textures.insert(s.body, t.clone());
                        }
                        if !s.faces.is_empty() {
                            doc.face_looks.insert(s.body, s.faces.clone());
                        }
                    }
                }
                doc.active_configuration = Some(name.clone());
            }
            Command::SetComponents { components } => {
                crate::component::check(components).map_err(CommandError::Invalid)?;
                for c in components {
                    if c.origin.is_some_and(|o| !matches!(doc.feature(o).map(|f| &f.kind), Some(FeatureKind::ComponentOrigin { .. }))) {
                        return Err(inv(format!("the origin of {} is no such feature", c.name)));
                    }
                }
                let old = std::mem::replace(&mut doc.components, components.clone());
                // a body taken out of the component it was made in stays out
                for b in old.iter().flat_map(|c| &c.bodies) {
                    if doc.component_of(*b).is_none()
                        && let Some(f) = doc.feature_mut(b.0)
                    {
                        f.home = None;
                    }
                }
            }
            Command::GiveOrigin { component, kind } => {
                if !matches!(kind, FeatureKind::ComponentOrigin { .. }) {
                    return Err(inv("that is no origin".into()));
                }
                let at = doc.components.iter().position(|c| c.name == *component).ok_or_else(|| inv(format!("no component named {component}")))?;
                if doc.components[at].origin.is_some() {
                    return Err(inv(format!("{component} has an origin; edit that one")));
                }
                out = Command::AddFeature { name: Some(format!("{component} origin")), kind: kind.clone(), index: None }.apply(doc)?;
                doc.components[at].origin = out.feature;
                // shown when a plane is asked for, as the design's own origin is
                doc.hidden_sketches.extend(out.feature);
            }
            Command::SetHome { ids, origin } => {
                if let Some(o) = origin.filter(|o| doc.origin_of(*o).is_none()) {
                    return Err(inv(format!("{o} is not the origin of a component")));
                }
                for id in ids {
                    doc.feature_mut(*id).ok_or(CommandError::NoFeature(*id))?.home = *origin;
                }
            }
            Command::PlaceComponent { component, translate, axis, angle } => {
                let parts: Vec<Component> = crate::component::with_parts(&doc.components, component).into_iter().cloned().collect();
                let bodies: Vec<BodyId> = parts.iter().flat_map(|c| c.bodies.iter().copied()).collect();
                if parts.is_empty() {
                    return Err(inv(format!("no component named {component}")));
                }
                if bodies.is_empty() {
                    return Err(inv(format!("{component} has no bodies in it to place again")));
                }
                let kind = crate::FeatureKind::Occurrence { bodies: bodies.clone(), translate: translate.clone(), axis: *axis, angle: angle.clone() };
                let id = FeatureId(doc.next_feature);
                Command::AddFeature { name: None, kind, index: None }.apply(doc)?;
                crate::component::again(&mut doc.components, component, false, |b| bodies.iter().position(|x| *x == b).map(|i| BodyId(id, i as u32)));
                crate::component::check(&doc.components).map_err(CommandError::Invalid)?;
                out.feature = Some(id);
            }
            Command::SetThermalStudies { studies } => {
                for st in studies {
                    if !st.material.is_empty() && doc.material(&st.material).is_none() {
                        return Err(CommandError::Invalid(format!("unknown material '{}'", st.material)));
                    }
                }
                doc.thermal_studies = studies.clone();
            }
            Command::SetUnits { units } => doc.units = *units,
            Command::SetMeta { name, description } => {
                doc.meta.name = name.clone();
                doc.meta.description = description.clone();
            }
            Command::Attach { name, bytes } => {
                if name.contains('/')
                    || name.contains('\\')
                    || name.starts_with('.')
                    // what is refused on opening must not be saved
                    || name.contains("..")
                    || name.contains(':')
                    || name.is_empty()
                {
                    return Err(inv("attachment names must be plain file names".into()));
                }
                doc.attachments.insert(name.clone(), bytes.clone());
            }
        }
        Ok(out)
    }

    pub fn label(&self) -> String {
        match self {
            Command::SetParam { name, .. } => format!("Set {name}"),
            Command::RenameParam { from, to } => format!("Rename {from} to {to}"),
            Command::RemoveParam { name } => format!("Remove {name}"),
            Command::AddFeature { kind, .. } => format!("Add {}", kind.type_name()),
            Command::EditFeature { .. } => "Edit feature".into(),
            Command::RenameFeature { .. } => "Rename feature".into(),
            Command::SuppressFeature { suppressed, .. } => if *suppressed {
                "Suppress"
            } else {
                "Unsuppress"
            }
            .into(),
            Command::DeleteFeatures { .. } => "Delete".into(),
            Command::MoveFeature { .. } => "Reorder".into(),
            Command::SetRollback { .. } => "Move rollback marker".into(),
            Command::SetBodyVisible { .. } => "Show/hide body".into(),
            Command::SetSketchVisible { .. } => "Show/hide sketch".into(),
            Command::RenameBody { .. } => "Rename body".into(),
            Command::SetBodyColour { .. } => "Body colour".into(),
            Command::SetBodyTexture { .. } => "Body texture".into(),
            Command::SetBodyMaterial { .. } => "Body material".into(),
            Command::SetMaterial { .. } => "Material".into(),
            Command::SetFaceLook { .. } => "Appearance".into(),
            Command::SetRendering { .. } => "Render settings".into(),
            Command::SetDecals { .. } => "Decal".into(),
            Command::SetBodyPicture { .. } => "Body picture".into(),
            Command::SetBodyLook { .. } => "Appearance".into(),
            Command::SetBodyProperties { .. } => "Properties".into(),
            Command::SetExtraParts { .. } => "Parts list".into(),
            Command::SetAnalyses { .. } => "Analyses".into(),
            Command::SetNamedViews { .. } => "Named views".into(),
            Command::SetSelectionSets { .. } => "Selection sets".into(),
            Command::SetStoryboards { .. } => "Animation".into(),
            Command::SetCallouts { .. } => "Annotations".into(),
            Command::SetMotions { .. } => "Motion study".into(),
            Command::SetLightest { .. } => "Lightest shape".into(),
            Command::SetJoins { .. } => "Join places".into(),
            Command::SetOutcomes { .. } => "Outcomes".into(),
            Command::SetStudies { .. } => "Stress study".into(),
            Command::SetThermalStudies { .. } => "Thermal study".into(),
            Command::SetDrawings { .. } => "Drawing".into(),
            Command::SetSheetRule { .. } => "Sheet metal rule".into(),
            Command::SetPlasticRule { .. } => "Plastic rule".into(),
            Command::SetRules { .. } => "Rules".into(),
            Command::SetComponents { .. } => "Components".into(),
            Command::GiveOrigin { component, .. } => format!("Origin of {component}"),
            Command::SetHome { .. } => "Component of features".into(),
            Command::PlaceComponent { component, .. } => format!("Place {component} again"),
            Command::SetConfigurations { .. } => "Configurations".into(),
            Command::CaptureConfiguration { name } => format!("Capture configuration {name}"),
            Command::ApplyConfiguration { name } => format!("Configuration {name}"),
            Command::SetUnits { .. } => "Change units".into(),
            Command::SetMeta { .. } => "Document properties".into(),
            Command::Attach { .. } => "Embed file".into(),
            Command::Bake { .. } => "Bake history".into(),
            Command::SetDirect { on } => if *on { "Work without history" } else { "Keep history" }.into(),
        }
    }
}

/// Drops what is said of features and bodies that are gone.
fn forget(doc: &mut Document, all: &BTreeSet<FeatureId>, gone: impl Fn(&BodyId) -> bool) {
    doc.hidden_bodies.retain(|b| !gone(b));
    doc.hidden_sketches.retain(|f| !all.contains(f));
    doc.body_names.retain(|b, _| !gone(b));
    doc.body_appearance.retain(|b, _| !gone(b));
    doc.face_looks.retain(|b, _| !gone(b));
    doc.tidy_pictures(|doc| {
        doc.decals.retain(|d| !gone(&d.body));
        doc.body_pictures.retain(|b, _| !gone(b));
    });
    doc.body_materials.retain(|b, _| !gone(b));
    doc.body_textures.retain(|b, _| !gone(b));
    doc.body_finishes.retain(|b, _| !gone(b));
    doc.body_properties.retain(|b, _| !gone(b));
    for r in &mut doc.rules {
        if let crate::rules::Then::Only(of) = &mut r.then {
            of.retain(|f| !all.contains(f));
        }
    }
    doc.rules.retain(|r| !matches!(&r.then, crate::rules::Then::Only(of) if of.is_empty()));
    for s in &mut doc.selection_sets {
        s.of.retain(|x| !x.body().is_some_and(|b| gone(&b)) && !matches!(x, crate::Chosen::Feature(f) if all.contains(f)));
    }
    doc.selection_sets.retain(|s| !s.of.is_empty());
    for c in &mut doc.configurations {
        c.suppressed.retain(|(f, _)| !all.contains(f));
        c.joints.retain(|(f, _)| !all.contains(f));
        c.styles.iter_mut().for_each(|s| s.retain(|s| !gone(&s.body)));
    }
}

/// A feature may only refer to features before position `at`.
fn check_refs(doc: &Document, kind: &FeatureKind, at: usize) -> Result<(), CommandError> {
    let before: BTreeSet<FeatureId> = doc.features[..at.min(doc.features.len())]
        .iter()
        .map(|f| f.id)
        .collect();
    for d in doc.needs(kind) {
        if !before.contains(&d) {
            return Err(CommandError::Invalid(format!(
                "this feature refers to {d}, which is not earlier in the timeline"
            )));
        }
    }
    match kind {
        // faces as profiles: no sketch needed
        FeatureKind::Extrude { faces, .. } | FeatureKind::Revolve { faces, .. } if !faces.is_empty() => {}
        FeatureKind::Extrude { sketch, .. }
        | FeatureKind::Revolve { sketch, .. }
        | FeatureKind::SurfaceExtrude { sketch, .. }
        | FeatureKind::SurfaceRevolve { sketch, .. }
        | FeatureKind::Emboss { sketch, .. }
        | FeatureKind::Patch { sketch, .. } => {
            if !matches!(
                doc.feature(*sketch).map(|f| &f.kind),
                Some(FeatureKind::Sketch { .. })
            ) {
                return Err(CommandError::Invalid(format!("{sketch} is not a sketch")));
            }
        }
        FeatureKind::Sketch { sketch, .. } => {
            sketch
                .validate()
                .map_err(|e| CommandError::Invalid(e.to_string()))?;
        }
        FeatureKind::Base { attachment, .. } | FeatureKind::Around { attachment, .. } | FeatureKind::ImportStep { attachment } | FeatureKind::ImportMesh { attachment } => {
            if !doc.attachments.contains_key(attachment) {
                return Err(CommandError::Invalid(format!(
                    "no embedded file named {attachment}"
                )));
            }
        }
        _ => {}
    }
    // Expressions must at least parse; values are checked at recompute, where errors show
    // on the feature instead of blocking the edit.
    for e in kind.expressions() {
        construct_params::Expr::parse(e)
            .map_err(|err| CommandError::Invalid(format!("'{e}': {err}")))?;
    }
    Ok(())
}

/// Refuses text that is no expression; empty ones stand for nothing asked.
fn parses(all: Vec<&mut String>) -> Result<(), CommandError> {
    for e in all.into_iter().filter(|e| !e.trim().is_empty()) {
        construct_params::Expr::parse(e).map_err(|err| CommandError::Invalid(format!("'{e}': {err}")))?;
    }
    Ok(())
}

/// Every expression of the design's studies, and the names of the studies they are in.
fn study_exprs(doc: &mut Document) -> Vec<(String, &mut String)> {
    let mut v: Vec<(String, &mut String)> = Vec::new();
    for s in &mut doc.studies {
        let mut t = vec![&mut s.cell, &mut s.delta_t];
        t.extend(s.thermal.iter_mut().map(|t| &mut t.1));
        for l in &mut s.loads {
            match l {
                StudyLoad::Force { force, .. } => t.extend(force),
                StudyLoad::Pressure { pressure, .. } => t.push(pressure),
                StudyLoad::Square { amount, turn, .. } => t.extend(std::iter::once(amount).chain(turn)),
                StudyLoad::Gravity { acceleration } => t.extend(acceleration),
                StudyLoad::Remote { force, at, .. } => t.extend(force.iter_mut().chain(at)),
            }
        }
        v.extend(t.into_iter().map(|t| (s.name.clone(), t)));
    }
    for s in &mut doc.thermal_studies {
        let mut t = vec![&mut s.cell];
        for l in &mut s.loads {
            match l {
                ThermalLoadDef::Temperature { celsius, .. } => t.push(celsius),
                ThermalLoadDef::HeatFlow { watts, .. } => t.push(watts),
                ThermalLoadDef::Convection { coefficient, ambient, .. } => t.extend([coefficient, ambient]),
            }
        }
        v.extend(t.into_iter().map(|t| (s.name.clone(), t)));
    }
    if let Some(s) = &mut doc.lightest {
        v.extend(s.wishes.expressions().into_iter().map(|t| ("Lightest shape".to_string(), t)));
    }
    for s in &mut doc.joins {
        let name = s.name.clone();
        v.extend(s.expressions().into_iter().map(|t| (name.clone(), t)));
    }
    v
}

fn uses(text: &str, name: &str) -> bool {
    construct_params::Expr::parse(text).is_ok_and(|x| x.references().contains(name))
}

fn set_material(doc: &mut Document, name: &str, material: Option<&crate::material::Material>) -> Result<(), CommandError> {
    let no = CommandError::Invalid;
    let at = doc.materials.iter().position(|m| m.name == name);
    if at.is_none() && (!name.is_empty() || material.is_none()) {
        return Err(no(format!("the design has no material of its own called '{name}'")));
    }
    if let Some(m) = material {
        m.check().map_err(no)?;
        if doc.materials.iter().enumerate().any(|(i, o)| Some(i) != at && o.name.eq_ignore_ascii_case(&m.name)) {
            return Err(no(format!("there is a material called {} already", m.name)));
        }
    }
    let called = |n: &str| !name.is_empty() && n.eq_ignore_ascii_case(name);
    let mut users: Vec<String> = doc.body_materials.iter().filter(|(_, m)| called(m)).map(|(b, _)| doc.body_names.get(b).cloned().unwrap_or_else(|| format!("body {b}"))).collect();
    users.extend(doc.studies.iter().filter(|s| called(&s.material)).map(|s| s.name.clone()));
    users.extend(doc.thermal_studies.iter().filter(|s| called(&s.material)).map(|s| s.name.clone()));
    users.extend(doc.joins.iter().filter(|s| called(&s.material) || s.tries.materials.iter().any(|m| called(m))).map(|s| s.name.clone()));
    users.extend(doc.configurations.iter().filter(|c| c.styles.iter().flatten().any(|s| s.material.as_deref().is_some_and(called))).map(|c| format!("configuration {}", c.name)));
    match (at, material) {
        (Some(_), None) if !users.is_empty() => return Err(CommandError::InUse { what: name.into(), users: users.join(", ") }),
        (Some(i), None) => drop(doc.materials.remove(i)),
        (None, Some(m)) => doc.materials.push(m.clone()),
        (Some(i), Some(m)) => {
            doc.materials[i] = m.clone();
            let studies = doc.studies.iter_mut().map(|s| &mut s.material).chain(doc.thermal_studies.iter_mut().map(|s| &mut s.material)).chain(doc.joins.iter_mut().flat_map(|s| std::iter::once(&mut s.material).chain(&mut s.tries.materials)));
            let styles = doc.configurations.iter_mut().flat_map(|c| c.styles.iter_mut().flatten()).filter_map(|s| s.material.as_mut());
            for n in doc.body_materials.values_mut().chain(studies).chain(styles).filter(|n| called(n)) {
                *n = m.name.to_string();
            }
        }
        (None, None) => {}
    }
    Ok(())
}

fn for_each_expr_mut(kind: &mut FeatureKind, f: &mut dyn FnMut(&mut String)) {
    match kind {
        FeatureKind::Sketch { sketch, projected, .. } => {
            for p in projected.iter_mut() {
                if let crate::ProjectRef::MeshSection { offset, tolerance, .. } = p {
                    f(offset);
                    f(tolerance);
                }
            }
            for c in sketch.constraints.iter_mut() {
                if let Some(t) = c.kind.value_text_mut() {
                    f(t);
                }
            }
        }
        FeatureKind::ConstructionPlane { offset, .. } => f(offset),
        FeatureKind::ConstructionPlaneBy { def } => match def {
            PlaneDef::ThreePoints(a, b, c) => a.iter_mut().chain(b.iter_mut()).chain(c.iter_mut()).for_each(&mut *f),
            PlaneDef::AtAngle { angle, .. } | PlaneDef::Tangent { angle, .. } => f(angle),
            PlaneDef::AlongPath { at, .. } => f(at),
            PlaneDef::Points(a, b, c) => [a, b, c].into_iter().flat_map(|o| o.texts_mut()).for_each(&mut *f),
            PlaneDef::Midplane(..) => {}
        },
        FeatureKind::ConstructionAxis { def } => match def {
            AxisDef::TwoPoints(a, b) => a.iter_mut().chain(b.iter_mut()).for_each(&mut *f),
            AxisDef::Points(a, b) => [a, b].into_iter().flat_map(|o| o.texts_mut()).for_each(&mut *f),
            _ => {}
        },
        FeatureKind::ConstructionPoint { def } => match def {
            PointDef::On(o) => o.texts_mut().iter_mut().for_each(&mut *f),
            PointDef::AlongPath { at, .. } => f(at),
            _ => {}
        },
        FeatureKind::Primitive { kind, origin, .. } | FeatureKind::SurfacePrimitive { kind, origin, .. } => {
            match kind {
                PrimitiveKind::Box { x, y, z } => [x, y, z].into_iter().for_each(&mut *f),
                PrimitiveKind::Cylinder { radius, height } => {
                    [radius, height].into_iter().for_each(&mut *f)
                }
                PrimitiveKind::Sphere { radius } => f(radius),
                PrimitiveKind::Cone { r1, r2, height } => {
                    [r1, r2, height].into_iter().for_each(&mut *f)
                }
                PrimitiveKind::Torus { major, minor } => {
                    [major, minor].into_iter().for_each(&mut *f)
                }
            }
            origin.iter_mut().for_each(&mut *f);
        }
        FeatureKind::Extrude { extent, taper, wall, .. } => {
            if let Some(w) = wall {
                f(&mut w.thickness);
            }
            match extent {
                Extent::Distance(d) | Extent::Symmetric(d) => f(d),
                Extent::TwoSides(a, b) => {
                    f(a);
                    f(b);
                }
                Extent::ToFace { .. } => {}
            }
            if !taper.is_empty() {
                f(taper);
            }
        }
        FeatureKind::Hole { place, kind, diameter, depth, tip_angle, .. } => {
            place.iter_mut().flat_map(|p| p.texts_mut()).for_each(&mut *f);
            f(diameter);
            match kind {
                HoleKind::Simple => {}
                HoleKind::Counterbore { diameter, depth } => {
                    f(diameter);
                    f(depth);
                }
                HoleKind::Countersink { diameter, angle } => {
                    f(diameter);
                    f(angle);
                }
            }
            if let HoleDepth::Distance(d) = depth {
                f(d);
            }
            if !tip_angle.is_empty() {
                f(tip_angle);
            }
        }
        FeatureKind::Draft { angle, .. } => f(angle),
        FeatureKind::Lip { width, height, gap, .. } => [width, height, gap].into_iter().for_each(&mut *f),
        FeatureKind::GeometricPattern { spacing, spokes, sizes, spread, angle, offset, margin, depth, .. } => {
            [spacing, spokes, spread, angle, margin, depth].into_iter().chain(sizes).chain(offset).filter(|s| !s.trim().is_empty()).for_each(&mut *f);
        }
        FeatureKind::Custom { values, .. } => values.iter_mut().map(|v| &mut v.1).filter(|t| construct_params::Expr::parse(t).is_ok()).for_each(&mut *f),
        FeatureKind::Snap { shape, .. } => shape.texts_mut().into_iter().for_each(&mut *f),
        FeatureKind::Boss { shape, .. } => shape.texts_mut().into_iter().for_each(&mut *f),
        FeatureKind::Emboss { depth, shift, turn, .. } => {
            f(depth);
            shift.iter_mut().chain([turn]).filter(|s| !s.trim().is_empty()).for_each(f);
        }
        FeatureKind::Rest { thickness, offset, draft, .. } => {
            f(thickness);
            [offset, draft].into_iter().filter(|s| !s.is_empty()).for_each(f);
        }
        FeatureKind::Rib { thickness, .. } => f(thickness),
        FeatureKind::SurfaceExtrude { distance, .. } => f(distance),
        FeatureKind::SurfaceRevolve { angle, .. } => f(angle),
        FeatureKind::Stitch { tolerance, .. } => f(tolerance),
        FeatureKind::Repair { gap, .. } => f(gap),
        FeatureKind::Constrain { constraints, .. } => {
            for c in constraints {
                if !c.value.trim().is_empty() {
                    f(&mut c.value);
                }
            }
        }
        FeatureKind::Patch { .. }
        | FeatureKind::ReverseNormal { .. }
        | FeatureKind::BoundaryPatch { .. }
        | FeatureKind::Trim { .. }
        | FeatureKind::Unstitch { .. } => {}
        FeatureKind::ContourFlange { thickness, bend_radius, width, .. } => {
            f(thickness);
            f(bend_radius);
            f(width);
        }
        FeatureKind::Unfold { k_factor, .. } => f(k_factor),
        FeatureKind::EdgeFlange { length, angle, bend_radius, k_factor, insets, relief, .. } => {
            f(length);
            f(angle);
            f(bend_radius);
            f(k_factor);
            insets.iter_mut().chain(relief).for_each(f);
        }
        FeatureKind::JoinByBend { bend_radius, .. } => f(bend_radius),
        FeatureKind::CornerClosure { gap, overlap, relief, .. } => {
            f(gap);
            f(overlap);
            f(relief);
        }
        FeatureKind::Rip { along, gap, .. } => {
            f(gap);
            if let crate::RipAlong::Points { from, to } = along {
                f(&mut from.at);
                f(&mut to.at);
            }
        }
        FeatureKind::Bend { angle, bend_radius, k_factor, .. } => {
            f(angle);
            f(bend_radius);
            f(k_factor);
        }
        FeatureKind::Thicken { thickness, .. } => f(thickness),
        FeatureKind::Joint { on_moving, target, angle, offset, slide, tilt, limits, link, .. } => {
            link.iter_mut().flat_map(|l| [&mut l.moves, &mut l.by]).for_each(&mut *f);
            limits.angle.iter_mut().chain(limits.offset.iter_mut()).chain(limits.rest.iter_mut()).filter(|s| !s.trim().is_empty()).for_each(&mut *f);
            for o in [on_moving, target] {
                o.texts_mut().iter_mut().for_each(&mut *f);
            }
            f(angle);
            f(offset);
            slide.iter_mut().for_each(&mut *f);
            f(tilt);
        }
        FeatureKind::CloseLoop { a, b, .. } => [a, b].into_iter().for_each(|o| o.texts_mut().iter_mut().for_each(&mut *f)),
        FeatureKind::OffsetBody { distance, .. } | FeatureKind::OffsetSurface { distance, .. } => f(distance),
        FeatureKind::Text { position, height, stroke, depth, .. } => {
            position.iter_mut().for_each(&mut *f);
            f(height);
            f(stroke);
            f(depth);
        }
        FeatureKind::Pipe { diameter, wall, .. } => {
            f(diameter);
            if !wall.is_empty() {
                f(wall);
            }
        }
        FeatureKind::Coil { pitch, turns, taper, .. } => {
            f(pitch);
            f(turns);
            if !taper.trim().is_empty() {
                f(taper);
            }
        }
        FeatureKind::Loft { way, .. } => way.ends.iter_mut().flatten().for_each(&mut *f),
        FeatureKind::Sweep { way, .. } => [&mut way.twist, &mut way.scale, &mut way.distance].into_iter().filter(|t| !t.trim().is_empty()).for_each(&mut *f),
        FeatureKind::Thread { pitch, .. } => f(pitch),
        FeatureKind::PressPull { distance, .. } => f(distance),
        FeatureKind::Scale { factor, point, xyz, .. } => {
            f(factor);
            point.iter_mut().for_each(&mut *f);
            xyz.iter_mut().flatten().for_each(&mut *f);
        }
        FeatureKind::DeleteFace { .. } | FeatureKind::ReplaceFace { .. } | FeatureKind::Split { .. } | FeatureKind::SilhouetteSplit { .. } | FeatureKind::BoundaryFill { .. } => {}
        FeatureKind::Revolve { angle, .. } => f(angle),
        FeatureKind::Fillet { radius, radius_end, how, .. } => {
            f(radius);
            if !radius_end.trim().is_empty() {
                f(radius_end);
            }
            for s in &mut how.sets {
                f(&mut s.size);
            }
            for k in std::iter::once(&mut how.kind).chain(how.sets.iter_mut().map(|s| &mut s.kind)) {
                if let crate::RoundKind::Sides { second, rho, .. } = k {
                    f(second);
                    if !rho.trim().is_empty() {
                        f(rho);
                    }
                }
            }
        }
        FeatureKind::Extend { distance, .. } => f(distance),
        FeatureKind::Blend { weight, .. } => weight.iter_mut().filter(|w| !w.trim().is_empty()).for_each(f),
        FeatureKind::Ruled { distance, angle, .. } => {
            f(distance);
            if !angle.trim().is_empty() {
                f(angle);
            }
        }
        FeatureKind::Untrim { distance, .. } => {
            if !distance.trim().is_empty() {
                f(distance);
            }
        }
        FeatureKind::SplitFace { .. } => {}
        FeatureKind::Align { from, to, offset, angle, .. } => {
            [from, to].into_iter().flat_map(|o| o.texts_mut()).for_each(&mut *f);
            for t in [offset, angle] {
                if !t.trim().is_empty() {
                    f(t);
                }
            }
        }
        FeatureKind::Chamfer { distance, second, .. } => {
            f(distance);
            if !second.trim().is_empty() {
                f(second);
            }
        }
        FeatureKind::Shell { thickness, .. } => f(thickness),
        FeatureKind::MoveFaces { translate, angle, .. } | FeatureKind::Move { translate, angle, .. } | FeatureKind::Occurrence { translate, angle, .. } | FeatureKind::ComponentOrigin { translate, angle, .. } | FeatureKind::Derive { place: Some(Placed { translate, angle, .. }), .. } => {
            translate.iter_mut().for_each(&mut *f);
            f(angle);
        }
        FeatureKind::MeshEdit { op: MeshOp::Smooth { iterations, factor }, .. } => {
            f(iterations);
            f(factor);
        }
        FeatureKind::MeshEdit { op: MeshOp::Reduce { cell }, .. } => f(cell),
        FeatureKind::MeshEdit { op: MeshOp::Simplify { off, left }, .. } => [off, left].into_iter().filter(|t| !t.trim().is_empty()).for_each(f),
        FeatureKind::MeshEdit { op: MeshOp::FaceGroups { angle }, .. } => f(angle),
        FeatureKind::MeshEdit { op: MeshOp::PlaneCut { offset, .. }, .. } => f(offset),
        FeatureKind::MeshEdit { op: MeshOp::Lattice { cell, wall, skin, detail, .. }, .. } => {
            f(cell);
            f(wall);
            f(skin);
            if !detail.trim().is_empty() {
                f(detail);
            }
        }
        FeatureKind::Pattern { kind, .. } | FeatureKind::OccurrencePattern { kind, .. } | FeatureKind::ConstructionPattern { kind, .. } | FeatureKind::FeaturePattern { kind, .. } => match kind {
            PatternKind::Linear { count, spacing, second, .. } => {
                f(count);
                f(spacing);
                if let Some(s) = second {
                    f(&mut s.count);
                    f(&mut s.spacing);
                }
            }
            PatternKind::Circular { count, angle, .. } => {
                f(count);
                f(angle);
            }
            PatternKind::Path { count, distance, run, .. } => {
                f(count);
                if !run.start.trim().is_empty() {
                    f(&mut run.start);
                }
                if !distance.trim().is_empty() {
                    f(distance);
                }
            }
            PatternKind::Mirror { .. } => {}
        },
        FeatureKind::Mirror { gap, .. } => {
            if !gap.trim().is_empty() {
                f(gap);
            }
        }
        FeatureKind::Combine { .. }
        | FeatureKind::Form { .. }
        | FeatureKind::FeatureMirror { .. }
        | FeatureKind::SurfaceLoft { .. }
        | FeatureKind::SurfaceSweep { .. }
        | FeatureKind::MeshEdit { op: MeshOp::Repair | MeshOp::FillHoles | MeshOp::CombineGroups { .. } | MeshOp::DeleteGroups { .. }, .. }
        | FeatureKind::Base { .. }
        | FeatureKind::Around { .. }
        | FeatureKind::ImportStep { .. }
        | FeatureKind::Derive { .. }
        | FeatureKind::Insert { .. }
        | FeatureKind::MeshToBrep { .. }
        | FeatureKind::ImportMesh { .. } => {}
    }
}

/// Snapshot undo/redo.
#[derive(Debug, Default)]
pub struct History {
    undo: Vec<(String, Kept)>,
    redo: Vec<(String, Kept)>,
    /// The embedded files as last seen, for steps to share.
    files: Files,
    pub limit: usize,
    /// Increments on every change; the GUI compares it to decide when to recompute/save.
    pub revision: u64,
}

type Files = std::collections::BTreeMap<String, std::sync::Arc<Vec<u8>>>;

/// A design at one step. An embedded file can be large, so steps share theirs: 200 steps beside
/// a file of 40 MB would be 8 GB otherwise.
#[derive(Debug)]
struct Kept {
    /// Without its files.
    doc: Document,
    files: Files,
}

impl Kept {
    fn put_back(self, doc: &mut Document) {
        let mut now = std::mem::replace(doc, self.doc).attachments;
        doc.attachments = self
            .files
            .into_iter()
            .map(|(n, k)| {
                let b = now.remove(&n).filter(|b| *b == *k).unwrap_or_else(|| k.to_vec());
                (n, b)
            })
            .collect();
    }
}

impl History {
    pub fn new() -> Self {
        History {
            limit: 200,
            ..Default::default()
        }
    }
    /// The design as it is now, without another copy of files that a step has already.
    fn keep(&mut self, doc: &mut Document) -> Kept {
        let files = std::mem::take(&mut doc.attachments);
        let bare = doc.clone();
        self.files = files
            .iter()
            .map(|(n, b)| {
                let same = self.files.get(n).filter(|k| ***k == *b).cloned();
                (n.clone(), same.unwrap_or_else(|| std::sync::Arc::new(b.clone())))
            })
            .collect();
        doc.attachments = files;
        Kept { doc: bare, files: self.files.clone() }
    }
    fn record(&mut self, label: String, before: Kept) {
        self.undo.push((label, before));
        if self.undo.len() > self.limit.max(1) {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.revision += 1;
    }
    /// Applies `cmd`; on success records an undo step. On failure the document is unchanged.
    pub fn apply(&mut self, doc: &mut Document, cmd: &Command) -> Result<Applied, CommandError> {
        let before = self.keep(doc);
        match cmd.apply(doc) {
            Ok(a) => {
                self.record(cmd.label(), before);
                Ok(a)
            }
            Err(e) => {
                before.put_back(doc);
                Err(e)
            }
        }
    }
    /// Applies `cmd` as part of the last undo step, as while a slider is dragged.
    pub fn amend(&mut self, doc: &mut Document, cmd: &Command) -> Result<Applied, CommandError> {
        let before = self.keep(doc);
        let done = cmd.apply(doc);
        match done {
            Ok(_) => {
                // what was undone led on from another design than this one
                self.redo.clear();
                self.revision += 1;
            }
            Err(_) => before.put_back(doc),
        }
        done
    }
    /// Applies several commands as one undo step; all or nothing, and no step for none.
    pub fn apply_all(
        &mut self,
        doc: &mut Document,
        label: &str,
        cmds: &[Command],
    ) -> Result<Vec<Applied>, CommandError> {
        if cmds.is_empty() {
            return Ok(vec![]);
        }
        let before = self.keep(doc);
        let mut outs = Vec::new();
        for c in cmds {
            match c.apply(doc) {
                Ok(a) => outs.push(a),
                Err(e) => {
                    before.put_back(doc);
                    return Err(e);
                }
            }
        }
        self.record(label.to_string(), before);
        Ok(outs)
    }
    pub fn undo(&mut self, doc: &mut Document) -> Option<String> {
        let (label, prev) = self.undo.pop()?;
        let cur = self.keep(doc);
        prev.put_back(doc);
        self.redo.push((label.clone(), cur));
        self.revision += 1;
        Some(label)
    }
    pub fn redo(&mut self, doc: &mut Document) -> Option<String> {
        let (label, next) = self.redo.pop()?;
        let cur = self.keep(doc);
        next.put_back(doc);
        self.undo.push((label.clone(), cur));
        self.revision += 1;
        Some(label)
    }
    /// How many undo steps are recorded.
    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }
    pub fn can_undo(&self) -> Option<&str> {
        self.undo.last().map(|(l, _)| l.as_str())
    }
    pub fn can_redo(&self) -> Option<&str> {
        self.redo.last().map(|(l, _)| l.as_str())
    }
}

/// Base64 for embedded bytes in JSON scripts.
mod b64 {
    use serde::{Deserialize, Deserializer, Serializer};
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    pub fn serialize<S: Serializer>(b: &[u8], s: S) -> Result<S::Ok, S::Error> {
        let mut out = String::new();
        for c in b.chunks(3) {
            let n = (c[0] as u32) << 16
                | (*c.get(1).unwrap_or(&0) as u32) << 8
                | *c.get(2).unwrap_or(&0) as u32;
            for i in 0..4 {
                if i <= c.len() {
                    out.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
                } else {
                    out.push('=');
                }
            }
        }
        s.serialize_str(&out)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let s = String::deserialize(d)?;
        let mut out = Vec::new();
        let mut buf = 0u32;
        let mut bits = 0;
        for ch in s.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=') {
            let v = A
                .iter()
                .position(|a| *a == ch)
                .ok_or_else(|| serde::de::Error::custom("invalid base64"))?
                as u32;
            buf = buf << 6 | v;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((buf >> bits & 0xff) as u8);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_share_a_file_that_did_not_change() {
        let (mut h, mut d) = (History::new(), Document::new("x"));
        d.attachments.insert("big.step".into(), vec![7; 1000]);
        for i in 0..5 {
            h.apply(&mut d, &Command::SetMeta { name: i.to_string(), description: String::new() }).unwrap();
        }
        let at = |i: usize| &h.undo[i].1.files["big.step"];
        assert!((1..5).all(|i| std::sync::Arc::ptr_eq(at(0), at(i)) && h.undo[i].1.doc.attachments.is_empty()));
        // one that did is another
        h.apply(&mut d, &Command::Attach { name: "big.step".into(), bytes: vec![8; 10] }).unwrap();
        h.apply(&mut d, &Command::Attach { name: "small.stl".into(), bytes: vec![1] }).unwrap();
        assert_eq!(h.undo[6].1.files["big.step"].len(), 10);
        h.undo(&mut d).unwrap();
        h.undo(&mut d).unwrap();
        assert!(d.attachments.len() == 1 && d.attachments["big.step"] == vec![7; 1000]);
    }
}
