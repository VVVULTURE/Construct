//! The Drawing workspace: the sheet on screen, its views, sections, details and dimensions.
//! The kernel works the views out on a thread of its own; placing things on the sheet needs
//! only what it sent back.

use super::*;
use construct_drawing::sheet::{Along, Break, Part};
use construct_drawing::{AnnotationKind, Anchor, Characteristic, MaterialCondition, Removal, Revision, WeldKind, DetailDef, DimDir, Item, Page, Pen, Placed, Projection, SectionDef, SheetSize, ViewKind, sheet};
use construct_io::drawing::{Cache, Drawn};
use construct_model::drawing::{BalloonPlace, Template, DimKind, Drawing, DrawingDim, DrawingNote, ListOn, NoteAt, PointRef, next_datum, next_letter};
use std::sync::mpsc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SheetTool {
    Dim,
    /// Dimensions end to end, all from one point, or written at the points' own lines: the
    /// first is placed, then every point clicked adds one in line with it.
    Chain,
    Baseline,
    Ordinate,
    Section,
    /// A section whose line steps aside, to go through things that are not in line.
    Offset,
    /// A section whose line has a bend, seen with both legs in one plane.
    Aligned,
    /// A view square to a line, usually a slanted edge.
    Auxiliary,
    /// The length along an arc.
    Arc,
    Chamfer,
    /// A radius whose centre is far off.
    Jogged,
    /// A stretch of a long part left out.
    Break,
    Detail,
    Note,
    Table,
    Holes,
    Frame,
    Datum,
    Texture,
    Weld,
    Revision,
}

impl SheetTool {
    fn of(key: &str) -> SheetTool {
        match key {
            "draw_chain" => SheetTool::Chain,
            "draw_baseline" => SheetTool::Baseline,
            "draw_ordinate" => SheetTool::Ordinate,
            "draw_section" => SheetTool::Section,
            "draw_offset" => SheetTool::Offset,
            "draw_aligned" => SheetTool::Aligned,
            "draw_aux" => SheetTool::Auxiliary,
            "draw_arc" => SheetTool::Arc,
            "draw_chamfer" => SheetTool::Chamfer,
            "draw_jog" => SheetTool::Jogged,
            "draw_break" => SheetTool::Break,
            "draw_detail" => SheetTool::Detail,
            "draw_note" => SheetTool::Note,
            "draw_table" => SheetTool::Table,
            "draw_holes" => SheetTool::Holes,
            "draw_frame" => SheetTool::Frame,
            "draw_datum" => SheetTool::Datum,
            "draw_texture" => SheetTool::Texture,
            "draw_weld" => SheetTool::Weld,
            "draw_revision" => SheetTool::Revision,
            _ => SheetTool::Dim,
        }
    }

    /// What a symbol tool places, to be filled in afterwards.
    fn symbol(self, d: &Drawing) -> Option<AnnotationKind> {
        Some(match self {
            SheetTool::Note => AnnotationKind::Note { text: "NOTE".into() },
            SheetTool::Holes => AnnotationKind::Holes,
            SheetTool::Table => AnnotationKind::Table { rows: vec![vec!["ITEM".into(), "VALUE".into()], vec![String::new(); 2], vec![String::new(); 2]] },
            SheetTool::Frame => AnnotationKind::FeatureControl { characteristic: Characteristic::Position, tolerance: "0.1".into(), diameter: false, condition: None, datums: vec![] },
            SheetTool::Revision => AnnotationKind::Revision { rev: d.spec.revisions.last().map_or("A".into(), |r| r.rev.clone()) },
            SheetTool::Datum => AnnotationKind::Datum { letter: next_datum(d).to_string() },
            SheetTool::Texture => AnnotationKind::SurfaceTexture { roughness: "Ra 3.2".into(), removal: Removal::Required },
            SheetTool::Weld => AnnotationKind::Weld { kind: WeldKind::Fillet, size: "3".into(), arrow_side: true, other_side: false, all_around: false },
            SheetTool::Dim | SheetTool::Arc | SheetTool::Chamfer | SheetTool::Jogged | SheetTool::Break | SheetTool::Chain | SheetTool::Baseline | SheetTool::Ordinate | SheetTool::Section | SheetTool::Offset | SheetTool::Aligned | SheetTool::Auxiliary | SheetTool::Detail => return None,
        })
    }
}

const SHAPES: [(Characteristic, &str); 14] = [
    (Characteristic::Straightness, "Straightness"),
    (Characteristic::Flatness, "Flatness"),
    (Characteristic::Circularity, "Circularity"),
    (Characteristic::Cylindricity, "Cylindricity"),
    (Characteristic::ProfileOfLine, "Profile of a line"),
    (Characteristic::ProfileOfSurface, "Profile of a surface"),
    (Characteristic::Angularity, "Angularity"),
    (Characteristic::Perpendicularity, "Perpendicularity"),
    (Characteristic::Parallelism, "Parallelism"),
    (Characteristic::Position, "Position"),
    (Characteristic::Concentricity, "Concentricity"),
    (Characteristic::Symmetry, "Symmetry"),
    (Characteristic::CircularRunout, "Circular runout"),
    (Characteristic::TotalRunout, "Total runout"),
];

/// Something on a view a dimension can start from.
#[derive(Debug, Clone, PartialEq)]
enum Pick {
    Point(PointRef, DVec2),
    /// An edge, by its place in `Drawn::edges`.
    Edge(usize, EdgeRef),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Grab {
    View(ViewKind, DVec2),
    Dim(usize, DVec2),
    Mark(usize, DVec2),
    Balloon(usize, DVec2),
}

struct Ask {
    model: Option<Document>,
    drawing: Drawing,
    number: u64,
}

type Answer = (u64, Result<Drawn, String>);

#[derive(Default)]
pub(crate) struct SheetUi {
    /// Which of the document's drawings is on screen.
    active: usize,
    worker: Option<(mpsc::Sender<Ask>, mpsc::Receiver<Answer>)>,
    /// What was last asked for, and the document revision it was asked at.
    asked: Option<Drawing>,
    asked_rev: Option<u64>,
    model: Option<Document>,
    number: u64,
    done: u64,
    drawn: Option<Arc<Drawn>>,
    error: Option<String>,
    /// The sheet as laid out, for this drawing and answer.
    page: Option<(Drawing, u64, Result<(Page, Vec<(Part, String)>), String>)>,
    /// The sheets before one with the parts list alone, when its page was made.
    listed: Vec<Drawing>,
    /// Sheet point at the middle of the canvas, and points per sheet mm.
    centre: DVec2,
    zoom: f64,
    fitted: Option<DVec2>,
    tool: Option<SheetTool>,
    view: Option<ViewKind>,
    picks: Vec<Pick>,
    /// The dimensions a chain, baseline or ordinate tool has placed so far, by number.
    run: Vec<usize>,
    /// A section's or detail's first point, in its view's coordinates.
    from: Option<DVec2>,
    /// The corners of an offset section's line so far, after its first point.
    corners: Vec<DVec2>,
    grab: Option<Grab>,
    /// Changes not yet in the document (a drag or a text field still being used).
    draft: Option<Drawing>,
    sel: Option<Part>,
    /// What the symbol being placed points at.
    mark: Option<NoteAt>,
    /// The name being typed for a new template.
    template: String,
    /// Put the keyboard in the new symbol's first field.
    focus: bool,
}

impl SheetUi {
    pub(crate) fn busy(&self) -> bool {
        self.number != self.done
    }
    /// Takes back where the balloon at this place in the list was moved to.
    fn put_back(&self, d: &mut Drawing, i: usize) {
        if let Some(bodies) = self.drawn.as_ref().and_then(|w| w.ballooned.get(i)) {
            let view = self.drawn.as_ref().and_then(|w| w.balloons.get(i)).map(|b| b.view);
            d.balloons.retain(|b| Some(b.view) != view || !bodies.contains(&b.body));
        }
    }
    /// Puts the balloon at this place in the list somewhere else, or nowhere.
    fn put(&self, d: &mut Drawing, i: usize, offset: Option<[f64; 2]>) {
        self.put_back(d, i);
        if let Some(w) = &self.drawn
            && let (Some(b), Some(body)) = (w.balloons.get(i), w.ballooned.get(i).and_then(|b| b.first()))
        {
            d.balloons.push(BalloonPlace { view: b.view, body: *body, offset });
        }
    }
    fn drop_tool(&mut self) {
        self.tool = None;
        self.view = None;
        self.picks.clear();
        self.run.clear();
        self.corners.clear();
        self.from = None;
        self.mark = None;
    }
}

/// Keeps a kernel session and the views already worked out between requests.
fn worker(ctx: egui::Context) -> (mpsc::Sender<Ask>, mpsc::Receiver<Answer>) {
    let (tx, asks) = mpsc::channel::<Ask>();
    let (answers, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut engine = construct_model::engine::Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
        construct_io::wire_engine(&mut engine);
        engine.tessellate = false;
        let mut cache = Cache::new();
        let mut scene = Scene::default();
        let mut doc = Document::default();
        while let Ok(mut ask) = asks.recv() {
            // only the newest request matters, with the newest model any of them brought
            while let Ok(next) = asks.try_recv() {
                let model = next.model.or(ask.model);
                ask = Ask { model, ..next };
            }
            if let Some(m) = ask.model {
                // the places of annotations are on the faces as they are drawn
                engine.tessellate = !m.callouts.is_empty();
                scene = engine.recompute(&m);
                doc = m;
                cache.clear();
            }
            let r = construct_io::drawing::draw(&mut engine, &scene, &doc, &ask.drawing, &mut cache);
            if answers.send((ask.number, r)).is_err() {
                return;
            }
            ctx.request_repaint();
        }
    });
    (tx, rx)
}

/// Takes views off the sheet, with their details and what is drawn on them.
fn drop_views(d: &mut Drawing, mut dead: Vec<ViewKind>) {
    let s = &mut d.spec;
    dead.extend(s.details.iter().filter(|x| dead.contains(&x.of)).map(|x| ViewKind::Detail(x.name)).collect::<Vec<_>>());
    s.sections.retain(|x| !dead.contains(&ViewKind::Section(x.name)));
    s.details.retain(|x| !dead.contains(&ViewKind::Detail(x.name)));
    s.named.retain(|x| !dead.contains(&ViewKind::Named(x.id)));
    s.placed.retain(|p| !dead.contains(&p.0));
    d.balloons.retain(|b| !dead.contains(&b.view));
    d.balloon_views.retain(|v| !dead.contains(v));
    d.dims.retain(|x| !dead.contains(&x.view));
    d.notes.retain(|x| x.at.view().is_none_or(|v| !dead.contains(&v)));
}

/// What of a drawing the kernel's answer depends on.
fn needs(d: &Drawing) -> Drawing {
    let mut n = Drawing::new("", "");
    n.parts_list = d.parts_list;
    if d.parts_list && d.list == ListOn::Alone {
        n.list = d.list;
        return n;
    }
    if d.parts_list {
        n.balloon_views = d.balloon_views.clone();
        n.spec.breaks = d.spec.breaks.clone();
        n.spec.details = d.spec.details.iter().filter(|x| d.balloon_views.contains(&ViewKind::Detail(x.name))).cloned().collect();
    }
    n.spec.sections = d.spec.sections.clone();
    n.spec.named = d.spec.named.clone();
    n.spec.omit = d.spec.omit.clone();
    n.spec.explode = d.spec.explode;
    // holes are looked for when a table lists them, wherever it stands
    if d.notes.iter().any(|x| x.kind == AnnotationKind::Holes) {
        n.notes = vec![DrawingNote { at: NoteAt::Sheet, offset: [0.0; 2], kind: AnnotationKind::Holes }];
    }
    n
}

/// The dimension two or fewer picks make with the pointer at `cursor` (sheet mm), its offset
/// not yet set.
fn measure(drawn: &Drawn, d: &Drawing, v: &Placed, tool: SheetTool, picks: &[Pick], cursor: DVec2) -> Option<DrawingDim> {
    let kind = match picks {
        [Pick::Edge(_, e)] if tool == SheetTool::Arc => DimKind::Arc { edge: e.clone() },
        [Pick::Edge(_, e)] if tool == SheetTool::Jogged => DimKind::Round { edge: e.clone(), diameter: false, jog: true },
        [Pick::Edge(_, e), Pick::Edge(_, base)] if tool == SheetTool::Chamfer => DimKind::Chamfer { edge: e.clone(), base: base.clone() },
        _ if matches!(tool, SheetTool::Arc | SheetTool::Jogged | SheetTool::Chamfer) => return None,
        [Pick::Point(a, pa), Pick::Point(b, pb)] => {
            let (low, high) = (pa.min(*pb), pa.max(*pb));
            let out = (low - cursor).max(cursor - high);
            let (flat, upright) = (high.y - low.y < 1e-6, high.x - low.x < 1e-6);
            let dir = match () {
                _ if flat => DimDir::Horizontal,
                _ if upright => DimDir::Vertical,
                // beside the two points: up and down; above or below them: across; between: straight
                _ if out.max_element() <= 0.0 => DimDir::Aligned,
                _ if out.y > out.x => DimDir::Horizontal,
                _ => DimDir::Vertical,
            };
            DimKind::Linear { a: a.clone(), b: b.clone(), dir, jog: false }
        }
        [Pick::Edge(i, _)] => {
            let e = &drawn.edges[*i];
            match e.info.circle {
                // a whole circle or more than half of one by its diameter, an arc by its radius
                Some((_, _, r)) => DimKind::Round { edge: e.to_ref(), diameter: drawn.round_length(e) > std::f64::consts::PI * r * 1.001, jog: false },
                None => DimKind::Linear { a: drawn.end_ref(*i, false), b: drawn.end_ref(*i, true), dir: DimDir::Aligned, jog: false },
            }
        }
        [Pick::Edge(i, a), Pick::Edge(j, b)] => {
            let ax = sheet::axes(&d.spec, v.kind).ok()?;
            let way = |k: &usize| ax.unfold_all(drawn.edges[*k].ends()).map(|[p, q]| ax.project(q - p).normalize_or_zero()).ok();
            let (da, db) = (way(i)?, way(j)?);
            if da.perp_dot(db).abs() < 1e-6 { DimKind::Between { a: a.clone(), b: b.clone(), jog: false } } else { DimKind::Angle { a: a.clone(), b: b.clone() } }
        }
        _ => return None,
    };
    Some(DrawingDim { view: v.kind, kind, offset: [0.0, 0.0], prefix: String::new(), suffix: String::new(), tolerance: None })
}

/// A row of a symbol's fields. Wrapped: one wider than the panel would widen it and shift the
/// sheet.
fn row(ui: &mut egui::Ui, l: &str, add: &mut dyn FnMut(&mut egui::Ui)) {
    ui.horizontal_wrapped(|ui| {
        ui.add_sized([70.0, 18.0], egui::Label::new(l));
        add(ui);
    });
}

/// What a geometric tolerance is called.
pub(super) fn shape_name(c: Characteristic) -> &'static str {
    SHAPES.iter().find(|x| x.0 == c).map_or("", |x| x.1)
}

/// The fields of a note, a tolerance frame, a datum, a surface texture or a weld; with `focus`
/// the first takes the keyboard.
pub(super) fn symbol_ui(ui: &mut egui::Ui, kind: &mut AnnotationKind, marks: &mut Vec<(String, egui::Rect)>, focus: bool) {
    let first = |marks: &mut Vec<(String, egui::Rect)>, r: egui::Response| {
        marks.push(("sheet-symbol".into(), r.rect));
        if focus {
            r.request_focus();
        }
    };
    match kind {
        AnnotationKind::Note { text } => {
            let r = ui.add(egui::TextEdit::multiline(text).desired_rows(3).desired_width(200.0));
            first(marks, r);
        }
        AnnotationKind::FeatureControl { characteristic, tolerance, diameter, condition, datums } => {
            row(ui, "Controls", &mut |ui| {
                let name = SHAPES.iter().find(|x| x.0 == *characteristic).map_or("", |x| x.1);
                egui::ComboBox::from_id_salt("frame-kind").selected_text(name).show_ui(ui, |ui| {
                    for (k, l) in SHAPES {
                        ui.selectable_value(characteristic, k, l);
                    }
                });
            });
            row(ui, "Tolerance", &mut |ui| {
                ui.checkbox(diameter, "Ø").on_hover_text("a round zone");
                let r = ui.add(egui::TextEdit::singleline(tolerance).desired_width(60.0));
                first(marks, r);
            });
            row(ui, "Condition", &mut |ui| {
                ui.selectable_value(condition, None, "None");
                ui.selectable_value(condition, Some(MaterialCondition::Mmc), "MMC").on_hover_text("at maximum material");
                ui.selectable_value(condition, Some(MaterialCondition::Lmc), "LMC").on_hover_text("at least material");
            });
            row(ui, "Datums", &mut |ui| {
                let mut three: [String; 3] = std::array::from_fn(|k| datums.get(k).cloned().unwrap_or_default());
                let mut changed = false;
                let filled = datums.len();
                for (k, t) in three.iter_mut().enumerate() {
                    // (one after the other: a letter in a later box would jump to the first empty one)
                    let r = ui.add_enabled(k <= filled, egui::TextEdit::singleline(t).desired_width(24.0));
                    marks.push((format!("sheet-datum{k}"), r.rect));
                    changed |= r.changed();
                }
                if changed {
                    *datums = three.into_iter().map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect();
                }
            });
        }
        AnnotationKind::Datum { letter } => row(ui, "Letter", &mut |ui| {
            let r = ui.add(egui::TextEdit::singleline(letter).desired_width(30.0));
            first(marks, r);
        }),
        AnnotationKind::SurfaceTexture { roughness, removal } => {
            row(ui, "Roughness", &mut |ui| {
                let r = ui.add(egui::TextEdit::singleline(roughness).desired_width(80.0));
                first(marks, r);
            });
            row(ui, "Machining", &mut |ui| {
                for (k, l) in [(Removal::Any, "Any"), (Removal::Required, "Required"), (Removal::Prohibited, "Not allowed")] {
                    ui.selectable_value(removal, k, l);
                }
            });
        }
        AnnotationKind::Weld { kind, size, arrow_side, other_side, all_around } => {
            row(ui, "Weld", &mut |ui| {
                let names = [(WeldKind::Fillet, "Fillet"), (WeldKind::SquareGroove, "Square groove"), (WeldKind::VGroove, "V groove"), (WeldKind::BevelGroove, "Bevel groove")];
                egui::ComboBox::from_id_salt("weld-kind").selected_text(names.iter().find(|n| n.0 == *kind).map_or("", |n| n.1)).show_ui(ui, |ui| {
                    for (k, l) in names {
                        ui.selectable_value(kind, k, l);
                    }
                });
            });
            row(ui, "Size", &mut |ui| {
                let r = ui.add(egui::TextEdit::singleline(size).desired_width(60.0));
                first(marks, r);
            });
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(arrow_side, "Arrow side");
                ui.checkbox(other_side, "Other side");
                ui.checkbox(all_around, "All round");
            });
        }
        _ => {}
    }
}

/// Draws what is on a sheet, `k` pixels to a millimetre, each place where `to` has it.
pub(super) fn paint_items(painter: &egui::Painter, standard: construct_drawing::Standard, items: &[Item], ink: Color32, k: f64, to: &dyn Fn(DVec2) -> Pos2) {
    for it in items {
        match it {
            Item::Line { pts, pen } => {
                let w = (pen.width(standard) * k) as f32;
                // thin lines are drawn one pixel wide and fainter rather than vanishing
                let s = egui::Stroke::new(w.max(1.0), if w < 1.0 { ink.gamma_multiply(w.clamp(0.45, 1.0)) } else { ink });
                let p: Vec<Pos2> = pts.iter().map(|p| to(*p)).collect();
                if *pen == Pen::Hidden {
                    painter.extend(egui::Shape::dashed_line(&p, s, (2.0 * k) as f32, (1.0 * k) as f32));
                } else {
                    painter.add(egui::Shape::line(p, s));
                }
            }
            Item::Fill { pts } => {
                painter.add(egui::Shape::convex_polygon(pts.iter().map(|p| to(*p)).collect(), ink, egui::Stroke::NONE));
            }
            Item::Image { lo, hi, logo } => {
                let id = egui::Id::unique(("sheet-logo", logo.png()));
                let held = painter.ctx().data(|d| d.get_temp::<egui::TextureHandle>(id));
                let t = held.unwrap_or_else(|| {
                    let (w, h) = logo.size();
                    let t = painter.ctx().load_texture("sheet-logo", egui::ColorImage::from_rgb([w as usize, h as usize], &logo.rgb()), egui::TextureOptions::LINEAR);
                    painter.ctx().data_mut(|d| d.insert_temp(id, t.clone()));
                    t
                });
                let whole = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                painter.image(t.id(), egui::Rect::from_two_pos(to(*lo), to(*hi)), whole, Color32::WHITE);
            }
            Item::Text { at, height, text, anchor, turn } => {
                let size = (height * k) as f32;
                if size < 2.0 {
                    continue;
                }
                let a = match anchor {
                    Anchor::Start => egui::Align2::LEFT_BOTTOM,
                    Anchor::Middle => egui::Align2::CENTER_BOTTOM,
                    Anchor::End => egui::Align2::RIGHT_BOTTOM,
                };
                let down = egui::vec2(0.0, size * 0.24);
                if *turn == 0.0 {
                    painter.text(to(*at) + down, a, text, egui::FontId::proportional(size), ink);
                } else {
                    let g = painter.layout_no_wrap(text.clone(), egui::FontId::proportional(size), ink);
                    let turn = egui::emath::Rot2::from_angle(-*turn as f32);
                    // where its top left corner comes to lie
                    let corner = a.anchor_size(Pos2::ZERO, g.size()).min.to_vec2() + down;
                    painter.add(egui::epaint::TextShape::new(to(*at) + turn * corner, g, ink).with_angle(turn.angle()));
                }
            }
        }
    }
}

/// What a dimension allows: nothing said, ±, two deviations, two limits or a fit.
pub(super) fn tolerance_ui(ui: &mut egui::Ui, tolerance: &mut Option<construct_drawing::Tolerance>, angle: bool, fits: bool, unit: &str, marks: &mut Vec<(String, egui::Rect)>) {
    use construct_drawing::Tolerance as T;
    let per = if angle { 1.0 } else { construct_drawing::unit_mm(unit).unwrap_or(1.0) };
    // what there was carries over to the next kind
    let (upper, lower) = match tolerance {
        Some(T::Equal(t)) => (*t, -*t),
        Some(T::Deviations { upper, lower } | T::Limits { upper, lower }) => (*upper, *lower),
        _ => (0.1, -0.1),
    };
    let kinds = [
        ("None", None),
        ("± both ways", Some(T::Equal(upper.abs().max(lower.abs())))),
        ("Upper and lower", Some(T::Deviations { upper, lower })),
        ("Limits", Some(T::Limits { upper, lower })),
        ("Fit", Some(T::Fit { class: "H7".into(), figures: false })),
    ];
    let same = |a: &Option<T>, b: &Option<T>| a.as_ref().map(std::mem::discriminant) == b.as_ref().map(std::mem::discriminant);
    ui.horizontal(|ui| {
        ui.label("Tolerance");
        let now = kinds.iter().find(|k| same(&k.1, tolerance)).map_or("", |k| k.0);
        let r = egui::ComboBox::from_id_salt("dim-tolerance").selected_text(now).show_ui(ui, |ui| {
            for (i, (name, k)) in kinds.iter().enumerate() {
                if matches!(k, Some(T::Fit { .. })) && !fits {
                    continue;
                }
                let r = ui.selectable_label(same(k, tolerance), *name);
                marks.push((format!("tol-{i}"), r.rect));
                if r.clicked() && !same(k, tolerance) {
                    *tolerance = k.clone();
                }
            }
        });
        marks.push(("tol-kind".into(), r.response.rect));
    });
    let amount = |ui: &mut egui::Ui, marks: &mut Vec<(String, egui::Rect)>, key: &str, label: &str, v: &mut f64, least: f64| {
        ui.label(label);
        let mut x = *v / per;
        let r = ui.add(egui::DragValue::new(&mut x).range(least..=f64::INFINITY).speed(0.001).max_decimals(6).suffix(if angle { "°" } else { "" }));
        marks.push((format!("tol-{key}"), r.rect));
        if r.changed() {
            *v = x * per;
        }
    };
    ui.horizontal(|ui| match tolerance {
        None => {}
        Some(T::Equal(t)) => amount(ui, marks, "equal", "±", t, 0.0),
        Some(T::Deviations { upper, lower } | T::Limits { upper, lower }) => {
            amount(ui, marks, "upper", "Upper", upper, f64::NEG_INFINITY);
            amount(ui, marks, "lower", "Lower", lower, f64::NEG_INFINITY);
        }
        Some(T::Fit { class, figures }) => {
            ui.label("Class");
            marks.push(("tol-class".into(), ui.add(egui::TextEdit::singleline(class).desired_width(60.0).hint_text("H7")).rect));
            let r = ui.checkbox(figures, "Figures").on_hover_text("also write how far the size may be off, from ISO 286 (up to 400 mm)");
            marks.push(("tol-figures".into(), r.rect));
        }
    });
}

/// The dimension with its text at `cursor`, and how it looks there.
/// The columns of the parts list: which, and in what order.
fn list_columns(ui: &mut egui::Ui, s: &mut construct_drawing::Spec, parts: &[construct_drawing::PartRow], marks: &mut Vec<(String, egui::Rect)>) {
    use construct_drawing::{COLUMNS, Column, columns, property_names};
    let now = columns(&s.columns, parts);
    let head = egui::CollapsingHeader::new("Columns of the list").id_salt("sheet-columns").show(ui, |ui| {
        let mut new = now.clone();
        for (i, c) in now.iter().enumerate() {
            ui.horizontal(|ui| {
                for (key, label, tip, can) in [("up", "Up", "further left in the list", i > 0), ("down", "Down", "further right in the list", i + 1 < now.len())] {
                    let r = ui.add_enabled(can, egui::Button::new(label).small()).on_hover_text(tip);
                    marks.push((format!("column-{key}{i}"), r.rect));
                    if r.clicked() {
                        new.swap(i, if key == "up" { i - 1 } else { i + 1 });
                    }
                }
                let r = ui.add_enabled(now.len() > 1, egui::Button::new("×").small()).on_hover_text("leave out");
                marks.push((format!("column-out{i}"), r.rect));
                if r.clicked() {
                    new.remove(i);
                }
                ui.label(c.heading());
            });
        }
        let named = property_names(parts.iter().map(|p| &p.properties[..])).into_iter().map(|n| Column::Property(n.into()));
        let out: Vec<Column> = Column::OWN.into_iter().chain(named).filter(|c| !now.iter().any(|x| x.same(c))).collect();
        if now.len() >= COLUMNS {
            ui.label(RichText::new(format!("{COLUMNS} columns at most.")).small().weak());
        } else if !out.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label("Add");
                for (i, c) in out.into_iter().enumerate() {
                    let r = ui.small_button(c.heading());
                    marks.push((format!("column-add{i}"), r.rect));
                    if r.clicked() {
                        new.push(c);
                    }
                }
            });
        }
        if new != now {
            s.columns = new;
        }
        if !s.columns.is_empty() {
            let r = ui.small_button("The usual columns");
            marks.push(("column-usual".into(), r.rect));
            if r.clicked() {
                s.columns.clear();
            }
        }
    });
    marks.push(("sheet-columns".into(), head.header_response.rect));
}

fn placed_at(drawn: &Drawn, d: &Drawing, v: &Placed, mut x: DrawingDim, cursor: DVec2) -> Result<(DrawingDim, Vec<Item>), String> {
    let mut r = drawn.resolve(&d.spec, 0, &x)?;
    let (_, b) = sheet::dimension(&d.spec, v, &r)?;
    r.offset = cursor - b.anchor;
    x.offset = r.offset.to_array();
    Ok((x, sheet::dimension(&d.spec, v, &r)?.0))
}

/// The first dimensions of a chain, baseline or ordinate run between two points, their text
/// level with the pointer.
fn run_start(drawn: &Drawn, d: &Drawing, v: &Placed, tool: SheetTool, picks: &[Pick], cursor: DVec2) -> Option<Vec<DrawingDim>> {
    let [Pick::Point(_, pa), Pick::Point(_, pb)] = picks else { return None };
    let mut x = measure(drawn, d, v, SheetTool::Dim, picks, cursor)?;
    let DimKind::Linear { a, b, dir, .. } = &mut x.kind else { return None };
    if *dir == DimDir::Aligned {
        let w = (*pb - *pa).abs();
        *dir = if w.x >= w.y { DimDir::Horizontal } else { DimDir::Vertical };
    }
    if tool != SheetTool::Ordinate {
        return Some(vec![x]);
    }
    let (origin, at, dir) = (a.clone(), b.clone(), *dir);
    let one = |at: PointRef, p: DVec2| {
        let level = if dir == DimDir::Horizontal { DVec2::new(0.0, cursor.y - p.y) } else { DVec2::new(cursor.x - p.x, 0.0) };
        DrawingDim { view: v.kind, kind: DimKind::Ordinate { origin: origin.clone(), at, dir }, offset: level.to_array(), prefix: String::new(), suffix: String::new(), tolerance: None }
    };
    Some(vec![one(origin.clone(), *pa), one(at, *pb)])
}

/// The next dimension of a run, to the point `to` at `at` on the sheet, in line with the ones
/// in `run`; with how it looks.
fn run_next(drawn: &Drawn, d: &Drawing, v: &Placed, page: &Page, run: &[usize], tool: SheetTool, to: &PointRef, at: DVec2) -> Result<(DrawingDim, Vec<Item>), String> {
    let gone = || "the dimension before it is gone".to_string();
    let (first, last) = (*run.first().ok_or_else(gone)?, *run.last().ok_or_else(gone)?);
    let boxed = |i: usize| page.dims.iter().find(|b| b.id == i).ok_or_else(gone);
    let (lead, line) = (boxed(first)?, boxed(last)?);
    let (from, dir) = match (&d.dims.get(if tool == SheetTool::Chain { last } else { first }).ok_or_else(gone)?.kind, tool) {
        (DimKind::Linear { b, dir, .. }, SheetTool::Chain) => (b, *dir),
        (DimKind::Linear { a, dir, .. }, SheetTool::Baseline) => (a, *dir),
        (DimKind::Ordinate { origin, dir, .. }, SheetTool::Ordinate) => (origin, *dir),
        _ => return Err(gone()),
    };
    let (u, n) = if dir == DimDir::Horizontal { (DVec2::X, DVec2::Y) } else { (DVec2::Y, DVec2::X) };
    let start = v.to_sheet(sheet::axes(&d.spec, v.kind)?.see(drawn.point(from)?));
    // the points it has are level with nothing new
    let ax = sheet::axes(&d.spec, v.kind)?;
    let taken = run.iter().filter_map(|i| match &d.dims.get(*i)?.kind {
        DimKind::Linear { b, .. } => Some(b),
        DimKind::Ordinate { at, .. } => Some(at),
        _ => None,
    });
    if taken.filter_map(|r| drawn.point(r).ok()).any(|q| (v.to_sheet(ax.see(q)) - at).dot(u).abs() < 1e-6) {
        return Err("Already measured: click the next corner or centre, Esc when done".into());
    }
    let new = |kind| DrawingDim { view: v.kind, kind, offset: [0.0, 0.0], prefix: String::new(), suffix: String::new(), tolerance: None };
    if tool != SheetTool::Ordinate {
        let mut level = line.centre.dot(n);
        if tool == SheetTool::Baseline {
            // the next line out from the part, clear of the text on this one
            let out = if (lead.centre - lead.anchor).dot(n) < 0.0 { -1.0 } else { 1.0 };
            level += out * (2.0 * line.half.dot(n) + 2.0).max(8.0);
        }
        let x = new(DimKind::Linear { a: from.clone(), b: to.clone(), dir, jog: false });
        return placed_at(drawn, d, v, x, u * (start + at).dot(u) / 2.0 + n * level);
    }
    let x = new(DimKind::Ordinate { origin: from.clone(), at: to.clone(), dir });
    let goal = u * at.dot(u) + n * line.centre.dot(n);
    // beside its point where the one before it stands in the way
    let half = {
        let mut r = drawn.resolve(&d.spec, 0, &x)?;
        r.offset = goal - at;
        sheet::dimension(&d.spec, v, &r)?.1.half
    };
    let free = |p: DVec2| run.iter().filter_map(|i| page.dims.iter().find(|b| b.id == *i)).all(|b| (p - b.centre).abs().cmpge(b.half + half - 0.8).any());
    let shift = (0..=40).flat_map(|i| [i as f64, -(i as f64)]).find(|s| free(goal + u * *s)).unwrap_or(0.0);
    placed_at(drawn, d, v, x, goal + u * shift)
}

/// What is under the pointer on a view: the nearest point within `reach` sheet mm, else the
/// nearest edge, the front one when several lie on top of each other.
fn snap(drawn: &Drawn, d: &Drawing, v: &Placed, at: DVec2, reach: f64, edges: bool) -> Option<Pick> {
    let ax = sheet::axes(&d.spec, v.kind).ok()?;
    let detail = if let ViewKind::Detail(n) = v.kind { d.spec.details.iter().find(|x| x.name == n) } else { None };
    let base = detail.map_or(v.kind, |x| x.of);
    let section = if let ViewKind::Section(n) = base { d.spec.sections.iter().find(|s| s.name == n) } else { None };
    let shown = |p: DVec3| {
        // a section does not show what is cut away, nor a detail what is outside its circle
        !section.is_some_and(|s| s.takes(&d.spec, p)) && detail.is_none_or(|x| ax.see(p).distance(DVec2::from(x.at)) <= x.radius + 1e-9)
    };
    let on = |p: DVec3| v.to_sheet(ax.see(p));
    let near = |p: DVec3| ax.unfold(p).dot(ax.eye);
    let better = |best: &Option<(f64, f64, Pick)>, dist: f64, depth: f64| best.as_ref().is_none_or(|b| dist < b.0 - 1e-6 || (dist < b.0 + 1e-6 && depth > b.1 + 1e-9));
    let mut best: Option<(f64, f64, Pick)> = None;
    for (i, e) in drawn.edges.iter().enumerate() {
        let ends = if e.info.circle.is_some() && e.info.start.distance(e.info.end) < 1e-9 { vec![] } else { vec![(e.info.start, Some(false)), (e.info.end, Some(true))] };
        // where two arcs of one circle join there is no corner
        let joint = |p: DVec3| e.info.circle.is_some() && drawn.rim(e).any(|o| !std::ptr::eq(o, e) && o.ends().iter().any(|q| q.distance(p) < 1e-6));
        let ends = ends.into_iter().filter(|(p, _)| !joint(*p));
        for (p, end) in ends.chain(e.info.circle.map(|c| (c.0, None))) {
            let dist = on(p).distance(at);
            if dist <= reach && shown(p) && !v.hides(ax.see(p)) && better(&best, dist, near(p)) {
                let r = end.map_or_else(|| PointRef::Centre(e.to_ref()), |end| drawn.end_ref(i, end));
                best = Some((dist, near(p), Pick::Point(r, on(p))));
            }
        }
    }
    // the centre of a small circle is in reach from its rim, which then goes by what is closer
    let round = |p: &Pick| match p {
        Pick::Point(PointRef::Centre(e), _) => drawn.find(e).filter(|e| e.info.circle.is_some_and(|c| c.1.dot(ax.eye).abs() > 0.5)),
        _ => None,
    };
    let centre = best.as_ref().and_then(|b| round(&b.2).map(|e| (b.0, e)));
    if !edges || best.is_some() && centre.is_none() {
        return best.map(|b| b.2);
    }
    let point = best.take();
    for (i, e) in drawn.edges.iter().enumerate() {
        if !(e.straight() || e.info.circle.is_some()) {
            continue;
        }
        for w in e.line.windows(2).filter(|w| shown(w[0]) && shown(w[1])) {
            // one that goes round the bend of a section is in two places: no edge to measure
            let Ok(ends) = ax.unfold_all([w[0], w[1]]) else { continue };
            for piece in v.pieces(&ends.map(|p| ax.project(p))) {
                let (p, q) = (v.to_sheet(piece[0]), v.to_sheet(piece[piece.len() - 1]));
                let t = ((at - p).dot(q - p) / (q - p).length_squared()).clamp(0.0, 1.0);
                // an edge seen end on is a point, with nothing to measure along it
                if !t.is_finite() || p.distance(q) < 1e-6 {
                    continue;
                }
                let dist = (p + (q - p) * t).distance(at);
                if dist <= reach * 0.8 && better(&best, dist, ends[0].dot(ax.eye)) {
                    best = Some((dist, ends[0].dot(ax.eye), Pick::Edge(i, e.to_ref())));
                }
            }
        }
    }
    if let Some((dist, e)) = centre {
        let rim = |p: &Pick| matches!(p, Pick::Edge(i, _) if drawn.rim(e).any(|o| std::ptr::eq(o, &drawn.edges[*i])));
        if !best.as_ref().is_some_and(|b| b.0 < dist && rim(&b.2)) {
            best = point;
        }
    }
    best.map(|b| b.2)
}

/// How far along an edge (0 to 1) the pointer is on a view.
fn part_way(drawn: &Drawn, d: &Drawing, v: &Placed, edge: usize, at: DVec2) -> f64 {
    let Ok(ax) = sheet::axes(&d.spec, v.kind) else { return 0.5 };
    let line = &drawn.edges[edge].line;
    // in the view's own coordinates, where a break takes nothing out
    let at = v.to_view(at);
    let (mut best, mut gone, mut found) = (f64::MAX, 0.0, 0.0);
    for w in line.windows(2) {
        let Ok([p, q]) = ax.unfold_all([w[0], w[1]]).map(|e| e.map(|p| ax.project(p))) else {
            gone += w[0].distance(w[1]);
            continue;
        };
        let t = ((at - p).dot(q - p) / (q - p).length_squared().max(1e-18)).clamp(0.0, 1.0);
        let l = w[0].distance(w[1]);
        let dist = (p + (q - p) * t).distance(at);
        if dist < best {
            (best, found) = (dist, gone + l * t);
        }
        gone += l;
    }
    if gone > 0.0 { (found / gone).clamp(0.0, 1.0) } else { 0.5 }
}

impl App {
    /// The drawing on screen: the saved one with the change being made, or a first sheet that
    /// is saved once something on it is changed.
    fn current_drawing(&self) -> Drawing {
        if let Some(d) = &self.sheet.draft {
            return d.clone();
        }
        self.doc.drawings.get(self.sheet.active).or(self.doc.drawings.first()).cloned().unwrap_or_else(|| self.blank_drawing("Sheet 1"))
    }

    fn blank_drawing(&self, name: &str) -> Drawing {
        let mut d = Drawing::new(name, self.doc.meta.name.clone());
        d.spec.unit = self.doc.units.symbol().to_string();
        if construct_drawing::unit_mm(&d.spec.unit).is_none() {
            d.spec.unit = "mm".into();
        }
        // a parts list once there is more than one part
        d.parts_list = self.scene.as_ref().is_some_and(|s| s.bodies.iter().filter(|b| b.visible && matches!(b.kind, SceneBodyKind::Solid { .. })).count() > 1);
        if let Some(t) = self.ui_cfg.new_sheets.as_ref().and_then(|n| self.ui_cfg.sheet_templates().into_iter().find(|t| t.name == *n)) {
            t.apply(&mut d);
        }
        d
    }

    fn store_drawing(&mut self, d: Drawing) {
        let mut all = self.doc.drawings.clone();
        let i = self.sheet.active.min(all.len());
        if all.get(i) == Some(&d) {
            return;
        }
        if i < all.len() { all[i] = d } else { all.push(d) }
        self.sheet.active = i;
        self.apply(Command::SetDrawings { drawings: all });
    }

    /// Whether the sheet takes the place of the model.
    pub(super) fn sheet_shown(&self) -> bool {
        self.ui_cfg.space == Space::Drawing && self.sketch.is_none() && self.dialog.is_none() && !self.home
    }

    /// Whether the sheet on screen is not that of the drawing yet.
    #[cfg(test)]
    pub(super) fn sheet_waits(&self) -> bool {
        self.sheet_shown() && self.sheet.done != self.sheet.number
    }

    pub(super) fn sheet_tool(&mut self, k: &str) {
        self.set_space(Space::Drawing);
        self.sheet.drop_tool();
        self.sheet.sel = None;
        self.sheet.tool = Some(SheetTool::of(k));
    }

    /// Makes the offset section whose line has been clicked.
    fn finish_offset(&mut self) {
        let (Some(of), Some(from), [first, rest @ ..]) = (self.sheet.view, self.sheet.from, &self.sheet.corners[..]) else { return };
        // every other corner starts a stretch further on
        let steps: Vec<[f64; 2]> = rest.iter().step_by(2).map(|p| p.to_array()).collect();
        if steps.is_empty() {
            return self.info("Click how far it steps aside first, or use Section for a straight line.");
        }
        let mut d = self.current_drawing();
        let Some(name) = next_letter(&d.spec) else { return self.error("Every letter is used: delete a section or detail first.") };
        d.spec.sections.push(SectionDef { name, of, line: [from.to_array(), first.to_array()], flip: false, half: false, uncut: false, steps, bend: None });
        self.store_drawing(d);
        self.sheet.drop_tool();
    }

    /// Keys on the sheet; true when it was one of its own.
    pub(super) fn sheet_key(&mut self, k: egui::Key) -> bool {
        match k {
            egui::Key::Escape => {
                if self.sheet.picks.is_empty() && self.sheet.from.is_none() && self.sheet.mark.is_none() && self.sheet.run.is_empty() {
                    self.sheet.tool = None;
                    self.sheet.sel = None;
                }
                self.sheet.picks.clear();
                self.sheet.run.clear();
                self.sheet.corners.clear();
                self.sheet.from = None;
                self.sheet.mark = None;
                self.sheet.view = None;
            }
            egui::Key::Enter if self.sheet.tool == Some(SheetTool::Offset) => self.finish_offset(),
            egui::Key::Delete => {
                let Some(i) = self.sheet.sel.take() else { return false };
                let mut d = self.current_drawing();
                match i {
                    Part::Dim(i) if i < d.dims.len() => drop(d.dims.remove(i)),
                    Part::Mark(i) if i < d.notes.len() => drop(d.notes.remove(i)),
                    Part::Balloon(i) => self.sheet.put(&mut d, i, None),
                    _ => return true,
                }
                self.store_drawing(d);
            }
            egui::Key::F => self.sheet.fitted = None,
            egui::Key::D => self.sheet_tool("draw_dim"),
            // the modelling keys do nothing here
            egui::Key::E | egui::Key::S | egui::Key::L | egui::Key::R | egui::Key::C | egui::Key::A | egui::Key::P | egui::Key::X => {}
            _ => return false,
        }
        true
    }

    /// Asks the kernel for what the drawing needs and takes in what it sent.
    fn sheet_pump(&mut self, ctx: &egui::Context, d: &Drawing) {
        let rev = self.hist.revision;
        let mut model = None;
        if self.sheet.asked_rev != Some(rev) {
            self.sheet.asked_rev = Some(rev);
            let mut m = self.doc.clone();
            m.drawings.clear();
            if self.sheet.model.as_ref() != Some(&m) {
                self.sheet.model = Some(m.clone());
                model = Some(m);
            }
        }
        let want = needs(d);
        if model.is_some() || self.sheet.asked.as_ref() != Some(&want) {
            let w = self.sheet.worker.get_or_insert_with(|| worker(ctx.clone()));
            self.sheet.number += 1;
            if w.0.send(Ask { model, drawing: want.clone(), number: self.sheet.number }).is_err() {
                self.sheet.error = Some("the drawing could not be worked out; reopen the design and try again".into());
                self.sheet.done = self.sheet.number;
            }
            self.sheet.asked = Some(want);
        }
        while let Some((n, r)) = self.sheet.worker.as_ref().and_then(|w| w.1.try_recv().ok()) {
            self.sheet.done = n;
            match r {
                Ok(x) => {
                    self.sheet.drawn = Some(Arc::new(x));
                    self.sheet.error = None;
                }
                Err(e) => self.sheet.error = Some(e),
            }
        }
        // the rows of a list alone hang on the sheets before it too
        let before = &self.doc.drawings[..self.sheet.active.min(self.doc.drawings.len())];
        let alone = d.list == ListOn::Alone;
        if (self.sheet.page.as_ref().is_none_or(|(p, n, _)| *n != self.sheet.done || p != d) || (alone && self.sheet.listed != before))
            && let Some(x) = &self.sheet.drawn
        {
            self.sheet.page = Some((d.clone(), self.sheet.done, x.page_after(d, before)));
            self.sheet.listed = if alone { before.to_vec() } else { vec![] };
        }
    }

    fn sheet_point(&self, p: DVec2) -> Pos2 {
        let q = (p - self.sheet.centre) * self.sheet.zoom;
        self.viewport_rect.center() + egui::vec2(q.x as f32, -q.y as f32)
    }

    /// Where scripted input means: "sheet:X Y" in sheet mm, "view:NAME X Y" in a view's own
    /// coordinates, or "balloon:N", counted from 0.
    pub(super) fn sheet_target(&self, n: &str) -> Option<Pos2> {
        let nums = |s: &str| {
            let mut it = s.split(' ').map(|v| v.parse::<f64>());
            Some(DVec2::new(it.next()?.ok()?, it.next()?.ok()?))
        };
        if let Some(s) = n.strip_prefix("sheet:") {
            return Some(self.sheet_point(nums(s)?));
        }
        if let Some(i) = n.strip_prefix("balloon:") {
            let (_, _, Ok((page, _))) = self.sheet.page.as_ref()? else { return None };
            return Some(self.sheet_point(page.balloons.iter().find(|b| i.parse() == Ok(b.id))?.centre));
        }
        let (name, at) = n.strip_prefix("view:")?.split_once(' ')?;
        let (_, _, Ok((page, _))) = self.sheet.page.as_ref()? else { return None };
        let v = page.views.iter().find(|v| v.kind.label().to_lowercase().replace(' ', "-") == name)?;
        Some(self.sheet_point(v.to_sheet(nums(at)?)))
    }

    /// The sheet, in place of the model view.
    pub(super) fn sheet_view(&mut self, ui: &mut egui::Ui) {
        let (rect, resp) = ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
        self.viewport_rect = rect;
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, Color32::from_rgb(58, 62, 70));
        let mut d = self.current_drawing();
        self.sheet_pump(&ui.ctx().clone(), &d);
        let size = d.spec.size();
        if self.sheet.fitted != Some(size) {
            self.sheet.fitted = Some(size);
            self.sheet.centre = size / 2.0;
            self.sheet.zoom = ((rect.width() as f64 - 40.0) / size.x).min((rect.height() as f64 - 40.0) / size.y).max(0.1);
        }
        let (scroll, hover, delta, middle, right) = ui.input(|i| (i.smooth_scroll_delta().y, self.shot.as_ref().and_then(|s| s.hover).or(i.pointer.hover_pos()), i.pointer.delta(), i.pointer.middle_down(), i.pointer.secondary_down()));
        let to_sheet = |s: &SheetUi, p: Pos2| s.centre + DVec2::new((p.x - rect.center().x) as f64, -(p.y - rect.center().y) as f64) / s.zoom;
        if resp.hovered()
            && scroll != 0.0
            && let Some(p) = hover
        {
            let before = to_sheet(&self.sheet, p);
            self.sheet.zoom = (self.sheet.zoom / self.ui_cfg.zoom_by(scroll)).clamp(0.2, 200.0);
            let after = to_sheet(&self.sheet, p);
            self.sheet.centre += before - after;
        }
        if resp.dragged() && (middle || right) {
            self.sheet.centre -= DVec2::new(delta.x as f64, -delta.y as f64) / self.sheet.zoom;
        }
        let page = match &self.sheet.page {
            Some((_, _, Ok((p, _)))) => Some(p.clone()),
            _ => None,
        };
        let drawn = self.sheet.drawn.clone();
        let cursor = hover.filter(|p| rect.contains(*p) && (resp.hovered() || self.sheet.grab.is_some())).map(|p| to_sheet(&self.sheet, p));
        let reach = 8.0 / self.sheet.zoom;

        // the paper
        let paper = egui::Rect::from_two_pos(self.sheet_point(DVec2::ZERO), self.sheet_point(size));
        painter.rect_filled(paper.translate(egui::vec2(4.0, 4.0)), 0.0, Color32::from_black_alpha(70));
        painter.rect_filled(paper, 0.0, Color32::WHITE);
        let black = Color32::from_gray(15);
        let blue = Color32::from_rgb(0, 102, 204);
        let orange = Color32::from_rgb(222, 120, 10);
        if let Some(p) = &page {
            self.sheet_items(&painter, p.standard, &p.items, black);
        }

        let mut status = None;
        if let (Some(page), Some(drawn), Some(c)) = (&page, &drawn, cursor) {
            let over = |p: DVec2| page.views.iter().find(|v| p.cmpge(v.at - 4.0).all() && p.cmple(v.at + v.size + 4.0).all()).copied();
            let view = self.sheet.view.and_then(|k| page.views.iter().find(|v| v.kind == k).copied());
            let click = resp.clicked_by(egui::PointerButton::Primary);
            match self.sheet.tool {
                Some(tool @ (SheetTool::Dim | SheetTool::Arc | SheetTool::Chamfer | SheetTool::Jogged)) => {
                    let v = view.or(over(c));
                    let iso = |k: ViewKind| d.spec.is_pictorial(k);
                    let second = matches!(&self.sheet.picks[..], [Pick::Point(..)]);
                    let line = matches!(&self.sheet.picks[..], [Pick::Edge(i, _)] if drawn.edges[*i].straight());
                    let found = v.filter(|v| !iso(v.kind)).filter(|_| self.sheet.picks.is_empty() || second || line).and_then(|v| snap(drawn, &d, &v, c, reach, !second));
                    let found = found.filter(|p| match (p, self.sheet.picks.first()) {
                        (_, None) => true,
                        (Pick::Point(_, at), Some(Pick::Point(_, from))) => at.distance(*from) > 1e-6,
                        (Pick::Edge(i, _), Some(Pick::Edge(j, _))) => i != j && drawn.edges[*i].straight(),
                        _ => false,
                    });
                    // the special kinds take one sort of edge each
                    let found = found.filter(|p| match (tool, p) {
                        (SheetTool::Dim, _) => true,
                        (SheetTool::Chamfer, Pick::Edge(i, _)) => drawn.edges[*i].straight(),
                        (_, Pick::Edge(i, _)) => drawn.edges[*i].info.circle.is_some() && (tool == SheetTool::Jogged || drawn.arc_ends(&drawn.edges[*i]).is_some()),
                        _ => false,
                    });
                    if let (Some(p), Some(v)) = (&found, v) {
                        self.sheet_pick(&painter, drawn, &d, &v, p, orange);
                    }
                    if let Some(v) = v {
                        for p in &self.sheet.picks {
                            self.sheet_pick(&painter, drawn, &d, &v, p, blue);
                        }
                    }
                    let ready = v.filter(|_| found.is_none()).and_then(|v| Some((v, measure(drawn, &d, &v, tool, &self.sheet.picks, c)?)));
                    let shown = ready.map(|(v, x)| placed_at(drawn, &d, &v, x, c));
                    match &shown {
                        Some(Ok((_, items))) => self.sheet_items(&painter, d.spec.standard, items, blue),
                        Some(Err(e)) => status = Some(e.clone()),
                        None if v.is_some_and(|v| iso(v.kind)) => status = Some("Lengths are not true in an isometric or named view: use another view".into()),
                        None => {}
                    }
                    if click {
                        match (found, shown) {
                            (Some(p), _) => {
                                self.sheet.view = v.map(|v| v.kind);
                                self.sheet.picks.push(p);
                            }
                            (None, Some(Ok((x, _)))) => {
                                d.dims.push(x);
                                self.sheet.sel = Some(Part::Dim(d.dims.len() - 1));
                                self.sheet.picks.clear();
                                self.sheet.view = None;
                                self.store_drawing(d.clone());
                            }
                            _ => {}
                        }
                    }
                    status = status.or(Some(
                        match self.sheet.picks.len() {
                            0 if tool == SheetTool::Arc => "Arc length: click an arc",
                            0 if tool == SheetTool::Chamfer => "Chamfer: click the slanted edge",
                            1 if tool == SheetTool::Chamfer => "Click the straight edge beside it, which the size and angle are measured from",
                            0 if tool == SheetTool::Jogged => "Jogged radius: click an arc or circle",
                            1 if tool == SheetTool::Jogged => "Click where the text goes, inside the arc",
                            1 if tool == SheetTool::Arc => "Click where the dimension goes",
                            0 => "Dimension: click an edge, a corner or the centre of a circle",
                            1 if second => "Click the second point",
                            1 => "Click where the dimension goes, or a second edge for a distance or angle",
                            _ => "Click where the dimension goes",
                        }
                        .into(),
                    ));
                }
                Some(tool @ (SheetTool::Chain | SheetTool::Baseline | SheetTool::Ordinate)) => {
                    // it goes on from what is left of it after an undo
                    if self.sheet.run.iter().any(|i| *i >= d.dims.len()) {
                        self.sheet.run.retain(|i| *i < d.dims.len());
                        if self.sheet.run.is_empty() {
                            self.sheet.view = None;
                        }
                    }
                    let view = self.sheet.view.and_then(|k| page.views.iter().find(|v| v.kind == k).copied());
                    let v = view.or(over(c));
                    let iso = |k: ViewKind| d.spec.is_pictorial(k);
                    let going = !self.sheet.run.is_empty();
                    let found = v.filter(|v| !iso(v.kind) && (going || self.sheet.picks.len() < 2)).and_then(|v| snap(drawn, &d, &v, c, reach, false));
                    let found = found.filter(|p| !matches!((p, self.sheet.picks.first()), (Pick::Point(_, at), Some(Pick::Point(_, from))) if at.distance(*from) < 1e-6));
                    if let Some(v) = v {
                        for (p, ink) in found.iter().map(|p| (p, orange)).chain(self.sheet.picks.iter().map(|p| (p, blue))) {
                            self.sheet_pick(&painter, drawn, &d, &v, p, ink);
                        }
                    }
                    if going {
                        if let (Some(Pick::Point(to, at)), Some(v)) = (&found, v) {
                            match run_next(drawn, &d, &v, page, &self.sheet.run, tool, to, *at) {
                                Ok((x, items)) => {
                                    self.sheet_items(&painter, d.spec.standard, &items, blue);
                                    if click {
                                        d.dims.push(x);
                                        self.sheet.run.push(d.dims.len() - 1);
                                        self.store_drawing(d.clone());
                                    }
                                }
                                Err(e) => status = Some(e),
                            }
                        }
                    } else if let (Some(p), Some(v)) = (&found, v) {
                        if click {
                            self.sheet.view = Some(v.kind);
                            self.sheet.picks.push(p.clone());
                        }
                    } else if let Some(v) = v
                        && let Some(xs) = run_start(drawn, &d, &v, tool, &self.sheet.picks, c)
                    {
                        let placed: Result<Vec<_>, String> = xs
                            .into_iter()
                            .map(|x| if let DimKind::Ordinate { .. } = x.kind { Ok((sheet::dimension(&d.spec, &v, &drawn.resolve(&d.spec, 0, &x)?)?.0, x)) } else { placed_at(drawn, &d, &v, x, c).map(|(x, i)| (i, x)) })
                            .collect();
                        match placed {
                            Ok(xs) => {
                                for (items, _) in &xs {
                                    self.sheet_items(&painter, d.spec.standard, items, blue);
                                }
                                if click {
                                    for (_, x) in xs {
                                        d.dims.push(x);
                                        self.sheet.run.push(d.dims.len() - 1);
                                    }
                                    self.sheet.picks.clear();
                                    self.store_drawing(d.clone());
                                }
                            }
                            Err(e) => status = Some(e),
                        }
                    }
                    if v.is_some_and(|v| iso(v.kind)) {
                        status = Some("Lengths are not true in an isometric or named view: use another view".into());
                    }
                    status = status.or(Some(
                        match (tool, going, self.sheet.picks.len()) {
                            (_, true, _) => "Click the next corner or centre; Esc when done",
                            (SheetTool::Chain, _, 0) => "Chain: click the first corner or centre",
                            (SheetTool::Baseline, _, 0) => "Baseline: click the corner or centre all are measured from",
                            (_, _, 0) => "Ordinate: click the corner or centre that counts as 0",
                            (_, _, 1) => "Click the next corner or centre",
                            _ => "Click where the numbers go: above or below for across, beside for up",
                        }
                        .into(),
                    ));
                }
                Some(tool) if tool.symbol(&d).is_some() => {
                    let Some(kind) = tool.symbol(&d) else { return };
                    let mut done = None;
                    if let Some(at) = self.sheet.mark.clone() {
                        let tip = drawn.note_point(&at).ok().flatten().and_then(|(k, p)| {
                            let v = page.views.iter().find(|v| v.kind == k)?;
                            Some(v.to_sheet(sheet::axes(&d.spec, k).ok()?.see(p)))
                        });
                        match tip {
                            Some(tip) => {
                                if let Ok((items, _)) = sheet::mark(d.spec.standard, Some(tip), 0, c - tip, &kind) {
                                    self.sheet_items(&painter, d.spec.standard, &items, blue);
                                }
                                if click && tip.distance(c) > 1.0 {
                                    done = Some(DrawingNote { at, offset: (c - tip).to_array(), kind });
                                }
                            }
                            None => self.sheet.mark = None,
                        }
                        status = Some("Click where it goes".into());
                    } else {
                        let v = over(c);
                        let found = match tool {
                            SheetTool::Table => None,
                            // measured from a point, in a view that shows holes end on
                            SheetTool::Holes => v.filter(|v| !matches!(v.kind, ViewKind::Iso | ViewKind::Named(_) | ViewKind::Detail(_)) && !d.spec.cuts(v.kind)).and_then(|v| snap(drawn, &d, &v, c, reach, false)),
                            _ => v.and_then(|v| snap(drawn, &d, &v, c, reach, true)),
                        };
                        if tool == SheetTool::Table && let Ok((items, _)) = sheet::mark(d.spec.standard, None, 0, c, &kind) {
                            self.sheet_items(&painter, d.spec.standard, &items, blue);
                        }
                        if let (Some(p), Some(v)) = (&found, v) {
                            self.sheet_pick(&painter, drawn, &d, &v, p, orange);
                            if click {
                                self.sheet.mark = Some(match p {
                                    Pick::Point(r, _) => NoteAt::Point(v.kind, r.clone()),
                                    Pick::Edge(i, e) => NoteAt::Edge(v.kind, e.clone(), part_way(drawn, &d, &v, *i, c)),
                                });
                            }
                        } else if click && matches!(tool, SheetTool::Note | SheetTool::Table | SheetTool::Revision) && c.cmpge(DVec2::ZERO).all() && c.cmple(size).all() {
                            done = Some(DrawingNote { at: NoteAt::Sheet, offset: c.to_array(), kind });
                        }
                        status = Some(match tool {
                            SheetTool::Revision => "Click the edge or corner that changed, or an empty place on the sheet",
                            SheetTool::Note => "Click the edge or corner it is about, or an empty place on the sheet",
                            SheetTool::Table => "Click where its top left corner goes",
                            SheetTool::Holes => "Hole table: click the corner or centre that counts as 0, on the view that shows the holes",
                            _ => "Click the edge or corner it belongs to",
                        }.into());
                    }
                    if let Some(n) = done {
                        d.notes.push(n);
                        self.sheet.drop_tool();
                        self.sheet.sel = Some(Part::Mark(d.notes.len() - 1));
                        self.sheet.focus = true;
                        self.store_drawing(d.clone());
                    }
                }
                Some(SheetTool::Break) => {
                    let v = view.or(over(c)).filter(|v| !matches!(v.kind, ViewKind::Iso | ViewKind::Named(_) | ViewKind::Detail(_)));
                    status = Some(match (&v, self.sheet.from) {
                        (None, _) => "Break: click where the part is to be broken off, on the front, top or right view or a section".to_string(),
                        (_, None) => "Break: click where the part is to be broken off".into(),
                        _ => "Click where it goes on".into(),
                    });
                    if let (Some(v), Ok(ax)) = (v, v.map_or(Err(String::new()), |v| sheet::axes(&d.spec, v.kind))) {
                        let to = v.to_view(c);
                        let from = self.sheet.from.unwrap_or(to);
                        // across or up, whichever it goes further
                        let w = (v.to_sheet(to) - v.to_sheet(from)).abs();
                        let i = if w.x >= w.y { 0 } else { 1 };
                        let mark = |x: f64| {
                            let p = |j: f64| if i == 0 { DVec2::new(x, j) } else { DVec2::new(j, x) };
                            let j = 1 - i;
                            let (a, b) = (v.at[j] - 3.0, v.at[j] + v.size[j] + 3.0);
                            painter.line_segment([self.sheet_point(p(a)), self.sheet_point(p(b))], egui::Stroke::new(2.0, blue));
                        };
                        if self.sheet.from.is_some() {
                            mark(v.to_sheet(from)[i]);
                            mark(c[i]);
                            let way = ax.way(i).unwrap_or_default();
                            let along = [Along::X, Along::Y, Along::Z].into_iter().find(|a| a.dir().dot(way).abs() > 1.0 - 1e-9);
                            let (lo, hi) = (v.lo[i], v.lo[i] + v.true_size()[i]);
                            let (p, q) = (from[i].min(to[i]), from[i].max(to[i]));
                            let fault = match along {
                                None => Some("This view is turned: break one that looks along X, Y or Z"),
                                _ if p <= lo || q >= hi => Some("Keep both ends of the break on the part, so an end shows on either side"),
                                _ if (q - p) * v.scale <= sheet::BREAK => Some("Too short a break to save room: click further along"),
                                _ => None,
                            };
                            if let Some(f) = fault {
                                status = Some(f.into());
                            } else if let Some(along) = along.filter(|_| click) {
                                let s = along.dir().dot(way).signum();
                                let (p, q) = (p * s, q * s);
                                d.spec.breaks.push(Break { along, from: p.min(q), to: p.max(q) });
                                self.store_drawing(d.clone());
                                self.sheet.drop_tool();
                            }
                        } else if click {
                            self.sheet.view = Some(v.kind);
                            self.sheet.from = Some(to);
                        }
                    }
                }
                Some(tool) => {
                    let fits = |k: ViewKind| match tool {
                        SheetTool::Section | SheetTool::Offset | SheetTool::Aligned | SheetTool::Auxiliary => match k {
                            ViewKind::Section(n) => d.spec.sections.iter().any(|s| s.name == n && s.bend.is_none()),
                            k => matches!(k, ViewKind::Front | ViewKind::Top | ViewKind::Right),
                        },
                        _ => !matches!(k, ViewKind::Detail(_)),
                    };
                    let v = view.or(over(c)).filter(|v| fits(v.kind));
                    status = Some(match (tool, v, self.sheet.from) {
                        (SheetTool::Section, None, _) => "Section: draw its line across the front, top or right view, or another section".into(),
                        (SheetTool::Section, _, None) => "Section: click where the cut line starts".into(),
                        (SheetTool::Section, ..) => "Click where the cut line ends".into(),
                        (SheetTool::Offset, None, _) => "Offset section: start its line on the front, top or right view".into(),
                        (SheetTool::Offset, _, None) => "Offset section: click where the cut line starts".into(),
                        (SheetTool::Offset, ..) => match self.sheet.corners.len() {
                            0 => "Click where the line steps aside",
                            1 => "Click what it should go through next, or how far it steps",
                            n if n % 2 == 0 => "Press Enter to finish, or click where it steps aside again",
                            _ => "Click how far it steps, or press Enter to finish",
                        }.into(),
                        (SheetTool::Aligned, None, _) => "Aligned section: start its line on the front, top or right view".into(),
                        (SheetTool::Aligned, _, None) => "Aligned section: click where the cut line starts; the view lies in this first leg".into(),
                        (SheetTool::Aligned, ..) => if self.sheet.corners.is_empty() { "Click where the line bends, such as the middle of a round part" } else { "Click where its second leg goes" }.into(),
                        (SheetTool::Auxiliary, None, _) => "Auxiliary view: click along a slanted edge on the front, top or right view".into(),
                        (SheetTool::Auxiliary, _, None) => "Auxiliary view: click one end of the slanted edge".into(),
                        (SheetTool::Auxiliary, ..) => "Click the other end of the edge".into(),
                        (_, None, _) => "Detail: click the middle of what to enlarge, on any view".to_string(),
                        (_, _, None) => "Detail: click the middle of what to enlarge".into(),
                        _ => "Click how far the detail reaches".into(),
                    });
                    if let Some(v) = v {
                        // a centre or corner near the pointer, else the pointer itself
                        let mut at = match snap(drawn, &d, &v, c, reach, false) {
                            Some(Pick::Point(_, p)) => {
                                painter.circle_stroke(self.sheet_point(p), 5.0, egui::Stroke::new(2.0, orange));
                                p
                            }
                            _ => c,
                        };
                        if let (SheetTool::Offset, Some(from)) = (tool, self.sheet.from) {
                            let path: Vec<DVec2> = std::iter::once(from).chain(self.sheet.corners.iter().copied()).map(|p| v.to_sheet(p)).collect();
                            let stroke = egui::Stroke::new(2.0, blue);
                            for w in path.windows(2) {
                                painter.line_segment([self.sheet_point(w[0]), self.sheet_point(w[1])], stroke);
                            }
                            let last = path[path.len() - 1];
                            // the first stretch gives the way; then across and along in turn
                            let fine = match path.get(1) {
                                None => {
                                    let w = (at - last).abs();
                                    if w.y < w.x * 0.12 {
                                        at.y = last.y;
                                    } else if w.x < w.y * 0.12 {
                                        at.x = last.x;
                                    }
                                    true
                                }
                                Some(second) => {
                                    let along = (*second - path[0]).normalize_or_zero();
                                    let on = path.len() % 2 == 1;
                                    let u = if on { along } else { along.perp() };
                                    at = last + u * (at - last).dot(u);
                                    !on || (at - last).dot(along) > 0.0
                                }
                            };
                            if fine {
                                painter.line_segment([self.sheet_point(last), self.sheet_point(at)], stroke);
                            }
                            if click && fine && last.distance(at) > 1.0 {
                                self.sheet.corners.push(v.to_view(at));
                            }
                        } else if let (SheetTool::Aligned, Some(from)) = (tool, self.sheet.from) {
                            let path: Vec<DVec2> = std::iter::once(from).chain(self.sheet.corners.first().copied()).map(|p| v.to_sheet(p)).collect();
                            let last = path[path.len() - 1];
                            let w = (at - last).abs();
                            if w.y < w.x * 0.12 {
                                at.y = last.y;
                            } else if w.x < w.y * 0.12 {
                                at.x = last.x;
                            }
                            for w in path.iter().chain([&at]).collect::<Vec<_>>().windows(2) {
                                painter.line_segment([self.sheet_point(*w[0]), self.sheet_point(*w[1])], egui::Stroke::new(2.0, blue));
                            }
                            if click && last.distance(at) > 1.0 {
                                let to = v.to_view(at);
                                if let Some(bend) = self.sheet.corners.first().copied() {
                                    let s = next_letter(&d.spec).map(|name| SectionDef { name, of: v.kind, line: [from.to_array(), bend.to_array()], flip: false, half: false, uncut: false, steps: vec![], bend: Some(to.to_array()) });
                                    match s.map(|s| s.axes(&d.spec).map(|_| s)) {
                                        None => self.error("Every letter is used: delete a section or detail first."),
                                        Some(Err(e)) => self.error(e),
                                        Some(Ok(s)) => {
                                            d.spec.sections.push(s);
                                            self.store_drawing(d.clone());
                                        }
                                    }
                                    self.sheet.drop_tool();
                                } else {
                                    self.sheet.corners.push(to);
                                }
                            }
                        } else if let Some(from) = self.sheet.from {
                            let a = v.to_sheet(from);
                            if matches!(tool, SheetTool::Section | SheetTool::Auxiliary) {
                                // nearly level or upright lines are made so
                                let w = (at - a).abs();
                                if w.y < w.x * 0.12 {
                                    at.y = a.y;
                                } else if w.x < w.y * 0.12 {
                                    at.x = a.x;
                                }
                                painter.line_segment([self.sheet_point(a), self.sheet_point(at)], egui::Stroke::new(2.0, blue));
                            } else {
                                painter.circle_stroke(self.sheet_point(a), (a.distance(at) * self.sheet.zoom) as f32, egui::Stroke::new(2.0, blue));
                            }
                            if click && a.distance(at) > 1.0 {
                                if let Some(name) = next_letter(&d.spec) {
                                    let to = v.to_view(at);
                                    if tool != SheetTool::Detail {
                                        let mut s = SectionDef { name, of: v.kind, line: [from.to_array(), to.to_array()], flip: false, half: false, uncut: tool == SheetTool::Auxiliary, steps: vec![], bend: None };
                                        // a slanted side is looked at from outside the part
                                        let of = sheet::axes(&d.spec, v.kind);
                                        if s.uncut && let (Ok(x), Ok(of)) = (s.axes(&d.spec), of) {
                                            s.flip = of.project(x.eye).dot(v.to_view(v.centre()) - from) > 1e-6;
                                        }
                                        d.spec.sections.push(s);
                                    } else {
                                        d.spec.details.push(DetailDef { name, of: v.kind, at: from.to_array(), radius: from.distance(to), factor: 2.0 });
                                    }
                                    self.store_drawing(d.clone());
                                } else {
                                    self.error("Every letter is used: delete a section or detail first.");
                                }
                                self.sheet.drop_tool();
                            }
                        } else if click {
                            self.sheet.view = Some(v.kind);
                            self.sheet.from = Some(v.to_view(at));
                        }
                    }
                }
                None => {
                    // dimensions and views are dragged where they should go
                    let inside = |b: &&sheet::DimBox, p: DVec2| (p - b.centre).abs().cmple(b.half + 1.0).all();
                    let on_text = |p: DVec2| page.marks.iter().find(|b| inside(b, p)).map(|b| (Part::Mark(b.id), b)).or_else(|| page.dims.iter().find(|b| inside(b, p)).map(|b| (Part::Dim(b.id), b))).or_else(|| page.balloons.iter().find(|b| inside(b, p)).map(|b| (Part::Balloon(b.id), b)));
                    if resp.drag_started_by(egui::PointerButton::Primary) {
                        // where the button went down, not where the pointer was once it counted as a drag
                        let start = ui.input(|i| i.pointer.press_origin()).map(|p| to_sheet(&self.sheet, p)).unwrap_or(c);
                        self.sheet.grab = match (on_text(start), over(start)) {
                            (Some((part, b)), _) => {
                                self.sheet.sel = Some(part);
                                match part {
                                    Part::Dim(i) => Some(Grab::Dim(i, b.centre - start - b.anchor)),
                                    Part::Mark(i) => d.notes.get(i).map(|n| Grab::Mark(i, DVec2::from(n.offset) - start)),
                                    Part::Balloon(i) => Some(Grab::Balloon(i, b.centre - start - b.anchor)),
                                }
                            }
                            (None, Some(v)) => Some(Grab::View(v.kind, v.centre() - start)),
                            _ => None,
                        };
                    }
                    if click {
                        self.sheet.sel = on_text(c).map(|b| b.0);
                    }
                    match self.sheet.grab {
                        Some(Grab::Dim(i, off)) if resp.dragged() => {
                            // a dimension whose place did not resolve has no anchor and is not here
                            if let Some(x) = d.dims.get_mut(i) {
                                x.offset = (c + off).to_array();
                                self.sheet.draft = Some(d.clone());
                            }
                        }
                        Some(Grab::Mark(i, off)) if resp.dragged() => {
                            if let Some(x) = d.notes.get_mut(i) {
                                x.offset = (c + off).to_array();
                                self.sheet.draft = Some(d.clone());
                            }
                        }
                        Some(Grab::Balloon(i, off)) if resp.dragged() => {
                            self.sheet.put(&mut d, i, Some((c + off).to_array()));
                            self.sheet.draft = Some(d.clone());
                        }
                        Some(Grab::View(k, off)) if resp.dragged() => {
                            let at = (c + off).clamp(DVec2::ZERO, size).to_array();
                            match d.spec.placed.iter_mut().find(|p| p.0 == k) {
                                Some(p) => p.1 = at,
                                None => d.spec.placed.push((k, at)),
                            }
                            self.sheet.draft = Some(d.clone());
                        }
                        _ => {}
                    }
                    if let Some((_, b)) = on_text(c) {
                        self.sheet_box(&painter, b.centre - b.half, b.centre + b.half, orange);
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
                    } else if let Some(v) = over(c) {
                        self.sheet_box(&painter, v.at - 3.0, v.at + v.size + 3.0, orange);
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
                    }
                }
            }
            let chosen = match self.sheet.sel {
                Some(Part::Dim(i)) => page.dims.iter().find(|b| b.id == i),
                Some(Part::Mark(i)) => page.marks.iter().find(|b| b.id == i),
                Some(Part::Balloon(i)) => page.balloons.iter().find(|b| b.id == i),
                None => None,
            };
            if let Some(b) = chosen {
                self.sheet_box(&painter, b.centre - b.half, b.centre + b.half, blue);
            }
        }
        if resp.drag_stopped() {
            self.sheet.grab = None;
        }
        // a change goes into the document, and the undo list, once it is finished
        if self.sheet.grab.is_none() && !ui.ctx().egui_is_using_pointer() && !ui.ctx().egui_wants_keyboard_input()
            && let Some(x) = self.sheet.draft.take()
        {
            self.store_drawing(x);
        }

        let failed = match &self.sheet.page {
            Some((_, _, Err(e))) => Some(e.clone()),
            _ => None,
        };
        let (text, colour) = match (self.sheet.error.clone().or(failed), status) {
            (Some(e), _) => (Some(e), Color32::from_rgb(240, 140, 110)),
            (None, Some(s)) => (Some(s), Color32::WHITE),
            _ if self.sheet.busy() => (Some("Working out the views…".into()), Color32::WHITE),
            _ => (None, Color32::WHITE),
        };
        if let Some(t) = text {
            let g = painter.layout_no_wrap(t, egui::FontId::proportional(14.0), colour);
            let r = egui::Rect::from_center_size(egui::pos2(rect.center().x, rect.top() + 22.0), g.size() + egui::vec2(20.0, 10.0));
            painter.rect_filled(r, 6.0, Color32::from_rgba_unmultiplied(24, 26, 32, 235));
            painter.galley(r.min + egui::vec2(10.0, 5.0), g, colour);
        }
    }

    fn sheet_box(&self, painter: &egui::Painter, a: DVec2, b: DVec2, c: Color32) {
        painter.rect_stroke(egui::Rect::from_two_pos(self.sheet_point(a), self.sheet_point(b)).expand(2.0), 2.0, egui::Stroke::new(1.0, c), egui::StrokeKind::Outside);
    }

    fn sheet_pick(&self, painter: &egui::Painter, drawn: &Drawn, d: &Drawing, v: &Placed, p: &Pick, c: Color32) {
        match p {
            Pick::Point(_, at) => {
                painter.circle_filled(self.sheet_point(*at), 5.0, c);
            }
            Pick::Edge(i, _) => {
                let Ok(ax) = sheet::axes(&d.spec, v.kind) else { return };
                let e = &drawn.edges[*i];
                for o in std::iter::once(e).chain(drawn.rim(e)) {
                    for run in v.pieces(&o.line.iter().map(|p| ax.see(*p)).collect::<Vec<_>>()) {
                        let pts = run.iter().map(|p| self.sheet_point(v.to_sheet(*p))).collect();
                        painter.add(egui::Shape::line(pts, egui::Stroke::new(3.0, c)));
                    }
                }
            }
        }
    }

    fn sheet_items(&self, painter: &egui::Painter, standard: construct_drawing::Standard, items: &[Item], ink: Color32) {
        paint_items(painter, standard, items, ink, self.sheet.zoom, &|p| self.sheet_point(p));
    }

    pub(super) fn drawing_panel(&mut self, ui: &mut egui::Ui) {
        let mut d = self.current_drawing();
        let before = d.clone();
        let mut marks: Vec<(String, egui::Rect)> = Vec::new();
        let names: Vec<String> = self.doc.drawings.iter().map(|d| d.name.clone()).collect();
        ui.heading("Drawing");
        let mut go = None;
        let mut gone = false;
        ui.horizontal(|ui| {
            if names.len() > 1 {
                egui::ComboBox::from_id_salt("drawing-pick").selected_text(&d.name).show_ui(ui, |ui| {
                    for (i, n) in names.iter().enumerate() {
                        if ui.selectable_label(i == self.sheet.active, n).clicked() {
                            go = Some(i);
                        }
                    }
                });
            }
            let r = ui.button("New sheet").on_hover_text("another drawing of this design");
            marks.push(("sheet-new".into(), r.rect));
            if r.clicked() {
                go = Some(names.len().max(1));
            }
            if !names.is_empty() {
                let r = ui.button("Delete").on_hover_text("take this drawing out of the design (undo brings it back)");
                marks.push(("sheet-delete".into(), r.rect));
                gone = r.clicked();
            }
        });
        let mut keep = None;
        let head = egui::CollapsingHeader::new("Templates").id_salt("sheet-templates").show(ui, |ui| {
            let all = self.ui_cfg.sheet_templates();
            ui.label("Set this sheet up as");
            for (i, t) in all.iter().enumerate() {
                ui.horizontal(|ui| {
                    let r = ui.button(&t.name).on_hover_text("size, scale, projection, standard, units, views, company and tolerances; what is drawn on the sheet stays");
                    marks.push((format!("sheet-template{i}"), r.rect));
                    if r.clicked() {
                        t.apply(&mut d);
                    }
                    if self.ui_cfg.templates.contains(t) && ui.button("×").on_hover_text("delete this template").clicked() {
                        keep = Some((None, t.name.clone()));
                    }
                });
            }
            ui.horizontal(|ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut self.sheet.template).desired_width(130.0).hint_text("name"));
                marks.push(("sheet-template-name".into(), r.rect));
                let r = ui.add_enabled(!self.sheet.template.trim().is_empty(), egui::Button::new("Save this setup"));
                marks.push(("sheet-template-save".into(), r.rect));
                if r.clicked() {
                    let name = self.sheet.template.trim().to_string();
                    keep = Some((Some(Template::of(name.clone(), &d)), name));
                }
            });
            ui.label("New sheets start as");
            let mut start = self.ui_cfg.new_sheets.clone();
            let r = egui::ComboBox::from_id_salt("sheet-start").width(200.0).selected_text(start.as_deref().unwrap_or("the usual sheet")).show_ui(ui, |ui| {
                ui.selectable_value(&mut start, None, "the usual sheet");
                for t in &all {
                    ui.selectable_value(&mut start, Some(t.name.clone()), &t.name);
                }
            });
            marks.push(("sheet-start".into(), r.response.rect));
            if start != self.ui_cfg.new_sheets {
                self.ui_cfg.new_sheets = start;
                self.save_ui();
            }
        });
        marks.push(("sheet-templates".into(), head.header_response.rect));
        match keep {
            Some((Some(t), name)) => match self.ui_cfg.keep_template(t) {
                Ok(()) => {
                    self.sheet.template.clear();
                    self.info(format!("Template {name} saved"));
                    self.save_ui();
                }
                Err(e) => self.error(e),
            },
            Some((None, name)) => {
                self.ui_cfg.templates.retain(|t| t.name != name);
                if self.ui_cfg.new_sheets.as_ref() == Some(&name) {
                    self.ui_cfg.new_sheets = None;
                }
                self.save_ui();
            }
            None => {}
        }
        // what is selected first, where it is seen without scrolling
        if let Some(Part::Mark(i)) = self.sheet.sel.filter(|p| matches!(p, Part::Mark(i) if *i < d.notes.len())) {
            ui.separator();
            ui.label(RichText::new("SELECTED SYMBOL").small().weak());
            let focus = std::mem::take(&mut self.sheet.focus);
            let first = |marks: &mut Vec<(String, egui::Rect)>, r: egui::Response| {
                marks.push(("sheet-symbol".into(), r.rect));
                if focus {
                    r.request_focus();
                }
            };
            match &mut d.notes[i].kind {
                AnnotationKind::Holes => {
                    ui.add(egui::Label::new(RichText::new("Lists the round holes that open toward this view, measured from the corner or centre it was placed on. It follows the model.").weak()).wrap());
                }
                AnnotationKind::Table { rows } => {
                    let cols = rows.first().map_or(1, Vec::len).max(1);
                    // as many cells abreast as the panel is wide, the rest is scrolled to
                    let wide = (230.0 / cols as f32 - 4.0).max(48.0);
                    egui::ScrollArea::both().id_salt("table").max_height(220.0).show(ui, |ui| {
                        egui::Grid::new("table-cells").spacing([3.0, 3.0]).show(ui, |ui| {
                            for (r, cells) in rows.iter_mut().enumerate() {
                                for (c, t) in cells.iter_mut().enumerate() {
                                    let e = ui.add(egui::TextEdit::singleline(t).desired_width(wide));
                                    marks.push((format!("table-{r}-{c}"), e.rect));
                                    if r == 0 && c == 0 && focus {
                                        e.request_focus();
                                    }
                                }
                                ui.end_row();
                            }
                        });
                    });
                    let (most, across) = construct_drawing::TABLE;
                    let many = rows.len();
                    ui.horizontal_wrapped(|ui| {
                        for (key, on, text) in [("row", many < most, "+ Row"), ("less", many > 1, "− Row"), ("column", cols < across, "+ Column"), ("narrower", cols > 1, "− Column")] {
                            let b = ui.add_enabled(on, egui::Button::new(text)).on_hover_text("at the end");
                            marks.push((format!("table-{key}"), b.rect));
                            if b.clicked() {
                                match key {
                                    "row" => rows.push(vec![String::new(); cols]),
                                    "less" => drop(rows.pop()),
                                    "column" => rows.iter_mut().for_each(|r| r.push(String::new())),
                                    _ => rows.iter_mut().for_each(|r| drop(r.pop())),
                                }
                            }
                        }
                    });
                }
                AnnotationKind::Revision { rev } => {
                    row(ui, "Revision", &mut |ui| {
                        let r = ui.add(egui::TextEdit::singleline(rev).desired_width(40.0));
                        first(&mut marks, r);
                        for x in d.spec.revisions.iter().filter(|x| !x.rev.is_empty()) {
                            let r = ui.selectable_label(*rev == x.rev, &x.rev);
                            marks.push((format!("mark-rev-{}", x.rev), r.rect));
                            if r.clicked() {
                                *rev = x.rev.clone();
                            }
                        }
                    });
                    if !d.spec.revisions.iter().any(|x| x.rev == *rev) {
                        ui.label(RichText::new("The revision table has no such row.").small().weak());
                    }
                }
                k => symbol_ui(ui, k, &mut marks, focus),
            }
            if ui.button("Delete symbol").clicked() {
                d.notes.remove(i);
                self.sheet.sel = None;
            }
        }

        if let Some(Part::Dim(i)) = self.sheet.sel.filter(|p| matches!(p, Part::Dim(i) if *i < d.dims.len())) {
            ui.separator();
            ui.label(RichText::new("SELECTED DIMENSION").small().weak());
            let x = &mut d.dims[i];
            match &mut x.kind {
                DimKind::Linear { dir, .. } => {
                    ui.horizontal(|ui| {
                        for (k, l) in [(DimDir::Horizontal, "Across"), (DimDir::Vertical, "Up"), (DimDir::Aligned, "Straight")] {
                            ui.selectable_value(dir, k, l);
                        }
                    });
                }
                DimKind::Round { edge, .. } | DimKind::Arc { edge } => {
                    let round = |diameter, jog| DimKind::Round { edge: edge.clone(), diameter, jog };
                    let arc = self.sheet.drawn.as_ref().is_some_and(|w| w.find(edge).is_some_and(|e| w.arc_ends(e).is_some()));
                    let mut kinds = vec![("Diameter", round(true, false)), ("Radius", round(false, false)), ("Jogged", round(false, true))];
                    if arc {
                        kinds.push(("Arc length", DimKind::Arc { edge: edge.clone() }));
                    }
                    let fit = matches!(x.tolerance, Some(construct_drawing::Tolerance::Fit { .. }));
                    ui.horizontal_wrapped(|ui| {
                        for (l, k) in kinds {
                            let r = ui.selectable_label(x.kind == k, l);
                            marks.push((format!("dim-{}", l.to_lowercase().replace(' ', "-")), r.rect));
                            if r.clicked() && x.kind != k {
                                // a fit is for diameters only
                                if fit && l != "Diameter" {
                                    x.tolerance = None;
                                }
                                x.kind = k;
                            }
                        }
                    });
                }
                _ => {}
            }
            if let DimKind::Linear { jog, .. } | DimKind::Between { jog, .. } = &mut x.kind {
                let r = ui.checkbox(jog, "Jogged line").on_hover_text("A zigzag in the line, for a length that is not drawn to scale. Needs room beside the text");
                marks.push(("dim-jog-line".into(), r.rect));
            }
            ui.horizontal(|ui| {
                ui.label("Before");
                marks.push(("sheet-before".into(), ui.add(egui::TextEdit::singleline(&mut x.prefix).desired_width(60.0).hint_text("2x ")).rect));
                ui.label("After");
                marks.push(("sheet-after".into(), ui.add(egui::TextEdit::singleline(&mut x.suffix).desired_width(70.0).hint_text(" THRU")).rect));
            });
            let angle = matches!(x.kind, DimKind::Angle { .. });
            let fits = matches!(x.kind, DimKind::Linear { .. } | DimKind::Between { .. } | DimKind::Round { diameter: true, .. });
            tolerance_ui(ui, &mut x.tolerance, angle, fits, &d.spec.unit, &mut marks);
            if ui.button("Delete dimension").clicked() {
                d.dims.remove(i);
                self.sheet.sel = None;
            }
        }
        if let Some(Part::Balloon(i)) = self.sheet.sel
            && let Some((b, bodies)) = self.sheet.drawn.as_ref().and_then(|w| Some(((w.balloons.get(i)?.item, w.balloons[i].view), w.ballooned.get(i)?.clone())))
        {
            ui.separator();
            ui.label(RichText::new("SELECTED BALLOON").small().weak());
            ui.horizontal(|ui| {
                ui.label(format!("Item {}", b.0)).on_hover_text(d.spec.title_of(b.1).to_lowercase());
                let r = ui.add_enabled(d.balloons.iter().any(|m| m.view == b.1 && bodies.contains(&m.body)), egui::Button::new("Put back")).on_hover_text("where it goes by itself, outward from the view");
                marks.push(("balloon-back".into(), r.rect));
                if r.clicked() {
                    self.sheet.put_back(&mut d, i);
                }
                let r = ui.button("Leave out").on_hover_text("no balloon for this item in this view; its row stays in the parts list");
                marks.push(("balloon-out".into(), r.rect));
                if r.clicked() {
                    self.sheet.put(&mut d, i, None);
                    self.sheet.sel = None;
                }
            });
        }
        let faults = match &self.sheet.page {
            Some((p, _, Ok((_, f)))) if *p == before => f.clone(),
            _ => vec![],
        };
        if !faults.is_empty() {
            ui.separator();
            ui.colored_label(Color32::from_rgb(240, 200, 90), "Left off the sheet:");
            for (what, why) in &faults {
                let (n, i) = match what {
                    Part::Dim(i) => ("Dimension", i),
                    Part::Mark(i) => ("Symbol", i),
                    Part::Balloon(i) => ("Balloon", i),
                };
                ui.label(format!("• {n} {}: {why}", i + 1));
            }
            let r = ui.button("Delete these");
            marks.push(("sheet-faults".into(), r.rect));
            if r.clicked() {
                let mut i = 0;
                d.dims.retain(|_| {
                    i += 1;
                    !faults.iter().any(|f| f.0 == Part::Dim(i - 1))
                });
                let mut i = 0;
                d.notes.retain(|_| {
                    i += 1;
                    !faults.iter().any(|f| f.0 == Part::Mark(i - 1))
                });
                self.sheet.sel = None;
            }
        }
        if !self.doc.callouts.is_empty() && d.list != ListOn::Alone {
            ui.separator();
            let ready = !self.sheet.busy() && matches!(&self.sheet.page, Some((_, _, Ok(_))));
            let r = ui.add_enabled(ready, egui::Button::new("Take from the model")).on_hover_text("the sizes, tolerances and notes on the model, each on a view that shows it true; those already on the sheet stay as they are");
            marks.push(("sheet-take".into(), r.rect));
            let mut take = r.clicked().then_some(None);
            for v in &self.doc.named_views {
                let Some(shows) = &v.shows else { continue };
                let r = ui.add_enabled(ready, egui::Button::new(format!("Take those of view \"{}\"", v.name))).on_hover_text("only the annotations that this named view shows");
                marks.push((format!("sheet-take-{}", v.name), r.rect));
                if r.clicked() {
                    take = Some(Some(shows.clone()));
                }
            }
            if let Some(only) = take
                && let (Some(x), Some((_, _, Ok((page, _))))) = (&self.sheet.drawn, &self.sheet.page)
            {
                let t = x.take_some(&mut d, page, only.as_deref());
                self.sheet.sel = None;
                let new = t.dims + t.notes;
                let there = if t.there > 0 { format!(", {} there already", t.there) } else { String::new() };
                self.info(format!("{new} annotation{} of the model put on the sheet{there}", if new == 1 { "" } else { "s" }));
                for (i, why) in t.left {
                    let name = self.callout_name(i);
                    self.error(format!("Annotation \"{name}\" is not on the sheet: {why}."));
                }
            }
        }
        ui.separator();
        let mut tool = None;
        ui.label(RichText::new("ADD TO THE SHEET").small().weak());
        ui.horizontal_wrapped(|ui| {
            for (k, t, l, tip) in [
                ("draw_note", SheetTool::Note, "Note", "words with a leader to an edge or corner, or standing on the sheet"),
                ("draw_table", SheetTool::Table, "Table", "a table of your own, its first row the heading"),
                ("draw_holes", SheetTool::Holes, "Hole Table", "the holes a view shows, with where they are and their sizes"),
                ("draw_frame", SheetTool::Frame, "Tolerance", "a feature control frame on an edge or corner"),
                ("draw_datum", SheetTool::Datum, "Datum", "name an edge as a datum"),
                ("draw_texture", SheetTool::Texture, "Finish", "a surface texture symbol"),
                ("draw_weld", SheetTool::Weld, "Weld", "a weld symbol"),
                ("draw_revision", SheetTool::Revision, "Revision", "the letter of a revision beside what it changed"),
                ("draw_dim", SheetTool::Dim, "Dimension (D)", "click an edge, two points, or two edges, then where it goes"),
                ("draw_chain", SheetTool::Chain, "Chain", "dimensions end to end in one line"),
                ("draw_baseline", SheetTool::Baseline, "Baseline", "dimensions stacked up, all from the same point"),
                ("draw_ordinate", SheetTool::Ordinate, "Ordinate", "distances from one point, written at each point without arrows"),
                ("draw_arc", SheetTool::Arc, "Arc length", "the length along an arc"),
                ("draw_chamfer", SheetTool::Chamfer, "Chamfer", "click the slanted edge, then the straight edge beside it: 2 × 45°"),
                ("draw_jog", SheetTool::Jogged, "Jogged", "a radius with a broken line, for a centre far off"),
                ("draw_section", SheetTool::Section, "Section", "draw a line across the front, top or right view to see the inside"),
                ("draw_aligned", SheetTool::Aligned, "Aligned section", "a section whose line has a bend, such as at the middle of a round part: the second leg is turned into the plane of the first"),
                ("draw_offset", SheetTool::Offset, "Offset section", "a section whose line steps aside, to go through holes that are not in line; Enter finishes it"),
                ("draw_aux", SheetTool::Auxiliary, "Auxiliary", "click the two ends of a slanted edge to see that side square on, at its true size"),
                ("draw_detail", SheetTool::Detail, "Detail", "circle a small part to draw it larger"),
                ("draw_break", SheetTool::Break, "Break", "leave out the middle of a long part: click where it stops and where it goes on"),
            ] {
                let r = ui.selectable_label(self.sheet.tool == Some(t), l).on_hover_text(tip);
                marks.push((k.into(), r.rect));
                if r.clicked() {
                    tool = Some(k);
                }
            }
        });
        ui.label(RichText::new("Drag a view, dimension or symbol to move it.").small().weak());

        if !(d.spec.sections.is_empty() && d.spec.details.is_empty() && d.spec.breaks.is_empty()) {
            ui.separator();
            let s = &mut d.spec;
            ui.label(RichText::new("SECTIONS, DETAILS AND BREAKS").small().weak());
            let mut drop = None;
            let mut mend = None;
            let mut flip = None;
            let per = construct_drawing::unit_mm(&s.unit).unwrap_or(1.0);
            for (i, b) in s.breaks.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(format!("Break along {:?}, {} to {}", b.along, (b.from / per * 100.0).round() / 100.0, (b.to / per * 100.0).round() / 100.0));
                    let r = ui.button("×").on_hover_text("delete: draw the part whole");
                    marks.push((format!("sheet-mend{i}"), r.rect));
                    if r.clicked() {
                        mend = Some(i);
                    }
                });
            }
            if let Some(i) = mend {
                s.breaks.remove(i);
            }
            for x in &mut s.sections {
                ui.horizontal(|ui| {
                    let of = x.of.label().to_lowercase();
                    ui.label(if x.uncut { format!("View {} of {of}", x.name) } else { format!("{0}-{0}, across {of}{1}", x.name, if x.bend.is_some() { ", with a bend" } else if x.steps.is_empty() { "" } else { ", stepped" }) });
                    let r = ui.button("Flip").on_hover_text("look from the other side");
                    marks.push((format!("sheet-flip{}", x.name), r.rect));
                    if r.clicked() {
                        flip = Some(x.name);
                    }
                    if !x.uncut && x.steps.is_empty() && x.bend.is_none() {
                        let r = ui.selectable_label(x.half, "Half").on_hover_text("Cut away only the side where the line starts, as far as its end, and show the rest from outside. Draw the line from that side to the middle of the part.");
                        marks.push((format!("sheet-half{}", x.name), r.rect));
                        if r.clicked() {
                            x.half = !x.half;
                        }
                    }
                    let r = ui.button("×").on_hover_text("delete");
                    marks.push((format!("sheet-drop{}", x.name), r.rect));
                    if r.clicked() {
                        drop = Some(x.name);
                    }
                });
            }
            if let Some(Err(e)) = flip.map(|n| sheet::flip(s, n)) {
                self.sheet.error = Some(e);
            }
            let names: Vec<String> = s.details.iter().map(|x| s.title_of(x.of).to_lowercase()).collect();
            for (x, of) in s.details.iter_mut().zip(names) {
                ui.horizontal(|ui| {
                    ui.label(format!("Detail {} of {of}", x.name));
                    ui.add(egui::DragValue::new(&mut x.factor).range(1.0..=20.0).speed(0.05).suffix("×"));
                    let r = ui.button("×").on_hover_text("delete");
                    marks.push((format!("sheet-drop{}", x.name), r.rect));
                    if r.clicked() {
                        drop = Some(x.name);
                    }
                });
            }
            if let Some(n) = drop {
                // with everything drawn on it, sections of this section and theirs too: each comes
                // after the one it is on
                let mut dead = vec![ViewKind::Section(n), ViewKind::Detail(n)];
                for x in &s.sections {
                    if dead.contains(&x.of) {
                        dead.push(ViewKind::Section(x.name));
                    }
                }
                drop_views(&mut d, dead);
                self.sheet.sel = None;
            }
        }
        ui.separator();

        let views = self.doc.named_views.clone();
        let mut off = None;
        let s = &mut d.spec;
        egui::Grid::new("sheet-settings").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            ui.label("Sheet");
            egui::ComboBox::from_id_salt("sheet-size").selected_text(format!("{:?}", s.sheet)).show_ui(ui, |ui| {
                for z in [SheetSize::A4, SheetSize::A3, SheetSize::A2, SheetSize::A1, SheetSize::Letter, SheetSize::Tabloid] {
                    ui.selectable_value(&mut s.sheet, z, format!("{z:?}"));
                }
            });
            ui.end_row();
            ui.label("Stands");
            ui.horizontal(|ui| {
                for (up, t) in [(false, "Landscape"), (true, "Portrait")] {
                    let r = ui.selectable_value(&mut s.portrait, up, t);
                    marks.push((format!("sheet-{t}"), r.rect));
                }
            });
            ui.end_row();
            ui.label("Scale");
            let now = match (&self.sheet.page, s.scale) {
                (_, Some(k)) => construct_drawing::scale_label(k),
                (Some((_, _, Ok((p, _)))), None) => format!("Automatic ({})", construct_drawing::scale_label(p.scale)),
                _ => "Automatic".into(),
            };
            egui::ComboBox::from_id_salt("sheet-scale").selected_text(now).show_ui(ui, |ui| {
                ui.selectable_value(&mut s.scale, None, "Automatic");
                for k in construct_drawing::SCALES {
                    ui.selectable_value(&mut s.scale, Some(k), construct_drawing::scale_label(k));
                }
            });
            ui.end_row();
            ui.label("Views");
            egui::ComboBox::from_id_salt("sheet-angle").selected_text(if s.projection == Projection::ThirdAngle { "Third angle (US)" } else { "First angle (ISO)" }).show_ui(ui, |ui| {
                ui.selectable_value(&mut s.projection, Projection::ThirdAngle, "Third angle (US)");
                ui.selectable_value(&mut s.projection, Projection::FirstAngle, "First angle (ISO)");
            });
            ui.end_row();
            ui.label("");
            ui.horizontal(|ui| {
                for (k, l) in [(ViewKind::Top, "Top"), (ViewKind::Right, "Right"), (ViewKind::Iso, "Isometric")] {
                    let mut on = !s.omit.contains(&k);
                    let r = ui.checkbox(&mut on, l);
                    marks.push((format!("sheet-{}", l.to_lowercase()), r.rect));
                    if r.changed() {
                        if on { s.omit.retain(|x| *x != k) } else { s.omit.push(k) }
                    }
                }
            });
            ui.end_row();
            if !(views.is_empty() && s.named.is_empty()) {
                ui.label("From named");
                ui.vertical(|ui| {
                    for n in &s.named {
                        ui.horizontal(|ui| {
                            ui.label(&n.title);
                            let r = ui.button("×").on_hover_text("take it off the sheet");
                            marks.push((format!("sheet-unnamed{}", n.id), r.rect));
                            if r.clicked() {
                                off = Some(ViewKind::Named(n.id));
                            }
                        });
                    }
                    let r = egui::ComboBox::from_id_salt("sheet-named").selected_text("Add…").show_ui(ui, |ui| {
                        for v in &views {
                            let r = ui.selectable_label(false, &v.name);
                            marks.push((format!("sheet-named-{}", v.name), r.rect));
                            if r.clicked()
                                && let Err(e) = s.add_named(&v.name, v.azimuth, v.elevation)
                            {
                                self.sheet.error = Some(e);
                            }
                        }
                    });
                    marks.push(("sheet-named".into(), r.response.on_hover_text("the design as one of its named views sees it, in the scale of the sheet and without perspective; it keeps this direction when the named view is changed").rect));
                });
                ui.end_row();
            }
            ui.label("Standard");
            ui.horizontal(|ui| {
                use construct_drawing::Standard;
                for (k, l, tip) in [
                    (Standard::Plain, "Plain", "3.5 mm text in broken dimension lines, lines of 0.25 and 0.5 mm"),
                    (Standard::Iso, "ISO", "Text of 2.5, 3.5 and 5 mm, sizes above their line and along it, lines of 0.25 and 0.5 mm"),
                    (Standard::Asme, "ASME", "Text of 3 mm or more, letters and names of views 6 mm, arrowheads three times as long as wide, lines of 0.3 and 0.6 mm"),
                ] {
                    let r = ui.selectable_value(&mut s.standard, k, l).on_hover_text(tip);
                    marks.push((format!("sheet-standard-{}", l.to_lowercase()), r.rect));
                }
            });
            ui.end_row();
            ui.label("Units");
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("sheet-unit").width(50.0).selected_text(&s.unit).show_ui(ui, |ui| {
                    for u in ["mm", "cm", "m", "in", "ft"] {
                        ui.selectable_value(&mut s.unit, u.into(), u);
                    }
                });
                ui.add(egui::DragValue::new(&mut s.decimals).range(0..=6).suffix(" places"));
                let r = ui.checkbox(&mut s.comma, "Comma").on_hover_text("0,5 in place of 0.5, in sizes, hole tables, masses and scales; what you type stays");
                marks.push(("sheet-comma".into(), r.rect));
            });
            ui.end_row();
            for (l, t, k) in [("Title", &mut s.title, "sheet-title"), ("Number", &mut s.number, "sheet-number"), ("Company", &mut s.company, "sheet-company"), ("Drawn by", &mut s.drawn_by, "sheet-by"), ("Date", &mut s.date, "sheet-date"), ("Tolerances", &mut s.general, "sheet-general")] {
                ui.label(l);
                let r = ui.add(egui::TextEdit::singleline(t).desired_width(150.0).hint_text(if k == "sheet-general" { "±0.1 UNLESS NOTED" } else { "" }));
                marks.push((k.into(), r.rect));
                ui.end_row();
            }
        });
        if let Some(k) = off {
            drop_views(&mut d, vec![k]);
            self.sheet.sel = None;
            self.sheet.view = None;
        }
        let s = &mut d.spec;
        let mut more = None;
        let mut logo_error = None;
        let scripted = self.shot.is_some();
        let head = egui::CollapsingHeader::new("Logo and more rows").id_salt("sheet-rows").show(ui, |ui| {
            ui.horizontal(|ui| {
                let r = ui.button(if s.logo.is_some() { "Change logo…" } else { "Logo…" }).on_hover_text("a PNG picture at the top of the title block; a DXF is written without it");
                marks.push(("sheet-logo".into(), r.rect));
                if r.clicked() {
                    // CONSTRUCT_LOGO stands in for the file window in scripted runs
                    let file = std::env::var_os("CONSTRUCT_LOGO").map(std::path::PathBuf::from);
                    // which never open one, as nobody is there to close it
                    let file = file.or_else(|| if scripted { None } else { rfd::FileDialog::new().set_title("Logo").add_filter("PNG picture", &["png"]).pick_file() });
                    if let Some(p) = file {
                        match std::fs::read(&p).map_err(|e| e.to_string()).and_then(|b| construct_drawing::Logo::from_png(&b)) {
                            Ok(l) => s.logo = Some(l),
                            Err(e) => logo_error = Some(format!("{}: {e}", p.display())),
                        }
                    }
                }
                if s.logo.is_some() {
                    let r = ui.button("No logo");
                    marks.push(("sheet-nologo".into(), r.rect));
                    if r.clicked() {
                        s.logo = None;
                    }
                }
            });
            let mut drop = None;
            for (i, (name, says)) in s.fields.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    marks.push((format!("sheet-row{i}"), ui.add(egui::TextEdit::singleline(name).desired_width(80.0).hint_text("MATERIAL")).rect));
                    marks.push((format!("sheet-says{i}"), ui.add(egui::TextEdit::singleline(says).desired_width(110.0)).rect));
                    let r = ui.button("×").on_hover_text("delete");
                    marks.push((format!("sheet-norow{i}"), r.rect));
                    if r.clicked() {
                        drop = Some(i);
                    }
                });
            }
            if let Some(i) = drop {
                s.fields.remove(i);
            }
            let r = ui.button("Add row").on_hover_text("such as material, finish or checked by; templates keep the names");
            marks.push(("sheet-addrow".into(), r.rect));
            if r.clicked() {
                s.fields.push(Default::default());
            }
        });
        marks.push(("sheet-rows".into(), head.header_response.rect));
        ui.checkbox(&mut s.show_hidden, "Hidden lines");
        let r = ui.checkbox(&mut s.centres, "Centre lines").on_hover_text("along the axes of holes and round parts, with a cross where they are seen end on");
        marks.push(("sheet-centres".into(), r.rect));
        let r = ui.add_enabled(s.centres, egui::Checkbox::new(&mut s.bolt_circles, "Bolt circles")).on_hover_text("a circle through three or more equal holes that stand evenly round one centre");
        marks.push(("sheet-boltcircles".into(), r.rect));
        ui.checkbox(&mut s.dimensions, "Overall sizes on each view");
        let r = ui.checkbox(&mut d.parts_list, "Parts list and balloons").on_hover_text("drag a balloon to move it; listed properties of the bodies are columns");
        marks.push(("sheet-parts".into(), r.rect));
        if d.parts_list
            && let Some(w) = &self.sheet.drawn
        {
            match d.list {
                ListOn::Here => {
                    let r = ui.button("List on a sheet of its own").on_hover_text("this sheet keeps the balloons; as many sheets are added as the list needs");
                    marks.push(("list-alone".into(), r.rect));
                    if r.clicked() {
                        d.list = ListOn::Elsewhere;
                        more = Some(0);
                    }
                }
                ListOn::Elsewhere => {
                    ui.horizontal(|ui| {
                        ui.label("The list is on another sheet.");
                        let r = ui.button("Put it here").on_hover_text("the sheet with the list stays until you delete it");
                        marks.push(("list-here".into(), r.rect));
                        if r.clicked() {
                            d.list = ListOn::Here;
                        }
                    });
                }
                ListOn::Alone => {
                    let all = &self.doc.drawings;
                    let at = self.sheet.active.min(all.len());
                    let rows = w.rows(s, &all[..at]);
                    ui.label(format!("Rows {} to {} of {}.", rows.start + 1, rows.end, w.parts.len()));
                    let last = !all.iter().skip(at + 1).any(|x| x.parts_list && x.list == ListOn::Alone);
                    if last && rows.end < w.parts.len() {
                        let r = ui.button(format!("Add sheets for the other {}", w.parts.len() - rows.end));
                        marks.push(("list-more".into(), r.rect));
                        if r.clicked() {
                            more = Some(rows.end);
                        }
                    }
                }
            }
            let n = construct_drawing::property_names(w.parts.iter().map(|p| &p.properties[..])).len();
            if s.columns.is_empty() && n > construct_drawing::PROPERTY_COLUMNS {
                ui.label(RichText::new(format!("Only the first {} of {n} properties are in the list; Columns has the others.", construct_drawing::PROPERTY_COLUMNS)).small().weak());
            }
            list_columns(ui, s, &w.parts, &mut marks);
            let mut on = d.balloon_views.clone();
            // a list alone has no views
            let alone = d.list == ListOn::Alone;
            if !alone { ui.horizontal_wrapped(|ui| {
                ui.label("Balloons on");
                let standard = [ViewKind::Front, ViewKind::Top, ViewKind::Right, ViewKind::Iso].into_iter().filter(|k| *k == ViewKind::Front || !s.omit.contains(k));
                for k in standard.chain(s.sections.iter().map(|x| ViewKind::Section(x.name))).chain(s.details.iter().map(|x| ViewKind::Detail(x.name))).chain(s.named.iter().map(|x| ViewKind::Named(x.id))) {
                    let mut has = on.contains(&k);
                    let r = ui.checkbox(&mut has, s.title_of(k).to_lowercase());
                    marks.push((format!("balloons-{k:?}"), r.rect));
                    if r.changed() {
                        on.retain(|v| *v != k);
                        on.extend(has.then_some(k));
                        self.sheet.sel = None;
                    }
                }
            }); }
            let out = d.balloons.iter().filter(|b| b.offset.is_none() && on.contains(&b.view)).count();
            if out > 0 {
                let r = ui.button(format!("Show the {out} left out again"));
                marks.push(("balloons-all".into(), r.rect));
                if r.clicked() {
                    d.balloons.retain(|b| b.offset.is_some());
                }
            }
            if !w.unseen.is_empty() && !on.is_empty() && !alone {
                let list: Vec<String> = w.unseen.iter().map(u32::to_string).collect();
                ui.label(RichText::new(format!("Hidden in these views, so without a balloon: item {}", list.join(", "))).small().weak());
            }
            d.balloon_views = on;
        }
        if !d.parts_list {
            d.list = ListOn::Here;
        }
        let mut apart = s.explode != 0.0;
        if ui.checkbox(&mut apart, "Pull the parts apart in the isometric view").changed() {
            s.explode = if apart { 1.0 } else { 0.0 };
        }
        if apart {
            ui.add(egui::Slider::new(&mut s.explode, 0.1..=4.0).text("apart"));
        }

        let mut released = None;
        let head = egui::CollapsingHeader::new(format!("Revisions ({})", d.spec.revisions.len())).id_salt("sheet-revisions").show(ui, |ui| {
            let mut drop = None;
            for (i, r) in d.spec.revisions.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut r.rev).desired_width(22.0));
                    marks.push((format!("sheet-rev{i}"), ui.add(egui::TextEdit::singleline(&mut r.what).desired_width(160.0).hint_text("what changed")).rect));
                    if ui.button("×").on_hover_text("delete").clicked() {
                        drop = Some(i);
                    }
                });
                ui.horizontal(|ui| {
                    ui.add_space(30.0);
                    ui.add(egui::TextEdit::singleline(&mut r.date).desired_width(95.0).hint_text("date"));
                    ui.add(egui::TextEdit::singleline(&mut r.by).desired_width(60.0).hint_text("by"));
                });
            }
            if let Some(i) = drop {
                d.spec.revisions.remove(i);
            }
            let r = ui.button("Add revision").on_hover_text("a row in the table at the top right of the sheet");
            marks.push(("sheet-revision".into(), r.rect));
            if r.clicked() {
                let rev = construct_drawing::next_rev(d.spec.revisions.last().map(|r| r.rev.as_str()));
                let date = chrono::Local::now().format("%Y-%m-%d").to_string();
                d.spec.revisions.push(Revision { rev, what: String::new(), date, by: d.spec.drawn_by.clone() });
            }
            let r = ui.button("Take from the releases").on_hover_text("a row for each revision released in File > Version history that is not here yet");
            marks.push(("sheet-releases".into(), r.rect));
            if r.clicked() {
                released = Some(self.add_releases(&mut d.spec.revisions));
            }
        });
        marks.push(("sheet-revisions".into(), head.header_response.rect));
        match released {
            Some(Ok(0)) => self.info("There is no release that is not here yet. File > Version history releases a version."),
            Some(Err(e)) => self.error(format!("Releases: {e}")),
            _ => {}
        }

        if let Some(e) = logo_error {
            self.error(e);
        }
        ui.separator();
        if ui.button("Export PDF, SVG or DXF…").clicked() {
            self.export_drawing(0.0);
        }
        self.mark_handles(marks);

        if let Some(from) = more
            && let Some(w) = self.sheet.drawn.clone()
        {
            self.add_lists(d.clone(), w.parts.len(), from);
        } else if d != before {
            self.sheet.draft = Some(d);
        }
        if let Some(k) = tool {
            if self.sheet.tool == Some(SheetTool::of(k)) {
                self.sheet.drop_tool();
            } else {
                self.sheet_tool(k);
            }
        }
        if gone {
            let mut all = self.doc.drawings.clone();
            let i = self.sheet.active.min(all.len() - 1);
            all.remove(i);
            self.sheet = SheetUi { worker: self.sheet.worker.take(), ..Default::default() };
            self.apply(Command::SetDrawings { drawings: all });
        }
        if let Some(i) = go {
            self.sheet.draft = None;
            self.sheet.drop_tool();
            self.sheet.sel = None;
            if i >= names.len() {
                let mut all = self.doc.drawings.clone();
                if all.is_empty() {
                    all.push(before);
                }
                let n = (1..).map(|n| format!("Sheet {n}")).find(|n| !all.iter().any(|d| d.name == *n)).unwrap();
                all.push(self.blank_drawing(&n));
                self.sheet.active = all.len() - 1;
                self.apply(Command::SetDrawings { drawings: all });
            } else {
                self.sheet.active = i;
            }
        }
    }

    /// Puts sheets behind the others for the rows of the parts list from `from` on, set up as `d`,
    /// the sheet on screen, which is saved with them as one step.
    fn add_lists(&mut self, d: Drawing, rows: usize, mut from: usize) {
        let mut all = self.doc.drawings.clone();
        let i = self.sheet.active.min(all.len());
        if i < all.len() { all[i] = d.clone() } else { all.push(d.clone()) }
        while from < rows {
            let name = (1..).map(|n| if n == 1 { "Parts list".to_string() } else { format!("Parts list {n}") }).find(|n| !all.iter().any(|d| d.name == *n)).expect("some number is free");
            let mut new = Drawing::new(name, d.spec.title.clone());
            Template::of("", &d).apply(&mut new);
            (new.parts_list, new.list) = (true, ListOn::Alone);
            (new.spec.number, new.spec.date) = (d.spec.number.clone(), d.spec.date.clone());
            new.spec.fields = d.spec.fields.clone();
            let n = construct_drawing::rows_alone(&new.spec, rows - from);
            if n == 0 {
                self.error("No row of the parts list fits on a sheet of this size: take a larger one.".to_string());
                return;
            }
            from += n;
            all.push(new);
        }
        self.sheet.draft = None;
        self.sheet.active = i;
        self.apply(Command::SetDrawings { drawings: all });
    }

    /// The drawing on screen as a file; `explode` pulls the isometric view apart by this.
    pub(super) fn export_drawing(&mut self, explode: f64) {
        let Some(p) = rfd::FileDialog::new().add_filter("PDF", &["pdf"]).add_filter("SVG", &["svg"]).add_filter("DXF", &["dxf"]).set_file_name(format!("{}.pdf", self.doc.meta.name)).save_file() else {
            return;
        };
        let mut d = self.current_drawing();
        if explode != 0.0 {
            d.spec.explode = explode;
        }
        // a private engine: the drawing needs kernel handles, so the document is recomputed in it
        let mut engine = construct_model::engine::Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
        construct_io::wire_engine(&mut engine);
        engine.tessellate = false;
        let scene = engine.recompute(&self.doc);
        let page = construct_io::drawing::draw(&mut engine, &scene, &self.doc, &d, &mut Cache::new()).and_then(|x| x.page_after(&d, &self.doc.drawings[..self.sheet.active.min(self.doc.drawings.len())]));
        match page.and_then(|(page, faults)| Ok((construct_io::drawing_bytes(&page, &p)?, faults.len()))) {
            Ok((bytes, lost)) => match std::fs::write(&p, bytes) {
                Ok(()) if lost > 0 => self.error(format!("Drawing written to {}, without {lost} dimension(s) or symbol(s) whose edges are gone", p.display())),
                Ok(()) => self.info(format!("Drawing written to {}", p.display())),
                Err(e) => self.error(format!("{}: {e}", p.display())),
            },
            Err(e) => self.error(e),
        }
    }

    /// What the sheet holds, for scripted checks.
    pub(super) fn sheet_report(&self) {
        let (dims, faults) = match &self.sheet.page {
            Some((_, _, Ok((p, f)))) => (p.views.iter().map(|v| format!("{} at {:.1} scale {}", v.kind.label(), v.centre(), v.scale)).collect::<Vec<_>>(), f.clone()),
            Some((_, _, Err(e))) => (vec![format!("error {e}")], vec![]),
            None => (vec![], vec![]),
        };
        println!("sheet: canvas {:.0} wide, {} drawings, views {dims:?} faults {faults:?} error {:?}", self.viewport_rect.width(), self.doc.drawings.len(), self.sheet.error);
        for d in &self.doc.drawings {
            println!("drawing: {}", serde_json::to_string(d).unwrap_or_default());
        }
    }
}
