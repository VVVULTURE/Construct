//! The kernel contract.
//!
//! Construct's model layer talks to geometry only through [`KernelSession`]. A backend
//! (today `construct-kernel-ogeom`) owns the B-rep data and hands out opaque handles. Every
//! operation reports **lineage**: for each face of its result, where that face came from.
//! Lineage is what persistent naming is built on (ARCHITECTURE.md §Persistent naming), so a
//! backend that cannot report it cannot be used for parametric modelling.
//!
//! All lengths are millimetres, all angles radians.

use glam::{DMat4, DVec2, DVec3};
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub type BodyH = u32;
pub type FaceH = u32;
pub type EdgeH = u32;

#[derive(Debug, Clone, PartialEq, Error, Serialize, Deserialize)]
pub enum KernelError {
    #[error("invalid input: {0}")]
    Invalid(String),
    #[error("the kernel could not perform the operation: {0}")]
    Failed(String),
    #[error("unknown handle {0}")]
    Handle(u32),
    #[error("not supported by this kernel: {0}")]
    Unsupported(String),
}

pub type KResult<T> = Result<T, KernelError>;

/// A right-handed placement: origin and orthonormal x, y axes (z = x × y).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Frame3 {
    pub origin: DVec3,
    pub x: DVec3,
    pub y: DVec3,
}

impl Frame3 {
    pub const WORLD: Frame3 = Frame3 {
        origin: DVec3::ZERO,
        x: DVec3::X,
        y: DVec3::Y,
    };
    pub fn z(&self) -> DVec3 {
        self.x.cross(self.y)
    }
    pub fn to_world(&self, p: DVec2) -> DVec3 {
        self.origin + self.x * p.x + self.y * p.y
    }
    pub fn to_local(&self, p: DVec3) -> DVec2 {
        let d = p - self.origin;
        DVec2::new(d.dot(self.x), d.dot(self.y))
    }
    pub fn translated(&self, d: DVec3) -> Frame3 {
        Frame3 {
            origin: self.origin + d,
            ..*self
        }
    }
    pub fn matrix(&self) -> DMat4 {
        DMat4::from_cols(
            self.x.extend(0.0),
            self.y.extend(0.0),
            self.z().extend(0.0),
            self.origin.extend(1.0),
        )
    }
    /// Orthonormalises x and y (keeping x's direction).
    pub fn normalized(&self) -> Frame3 {
        let x = self.x.normalize();
        let z = x.cross(self.y).normalize();
        Frame3 {
            origin: self.origin,
            x,
            y: z.cross(x),
        }
    }
}

/// A planar profile segment in the frame's 2D coordinates, tagged with its sketch curve id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum PSeg {
    Line {
        a: DVec2,
        b: DVec2,
        tag: u32,
    },
    /// Counter-clockwise when `a1 > a0`.
    Arc {
        c: DVec2,
        r: f64,
        a0: f64,
        a1: f64,
        tag: u32,
    },
    Circle {
        c: DVec2,
        r: f64,
        tag: u32,
    },
    /// A clamped NURBS (spline or ellipse), start to end; closed when its first and last
    /// control points coincide.
    Spline {
        degree: usize,
        knots: Vec<f64>,
        ctrl: Vec<DVec2>,
        weights: Vec<f64>,
        tag: u32,
    },
}

impl PSeg {
    pub fn tag(&self) -> u32 {
        match self {
            PSeg::Line { tag, .. }
            | PSeg::Arc { tag, .. }
            | PSeg::Circle { tag, .. }
            | PSeg::Spline { tag, .. } => *tag,
        }
    }
}

/// How a patch meets the face an edge of its opening belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Meeting {
    /// Only touching it (G0).
    #[default]
    Touch,
    /// Running on from it without a crease (G1).
    Tangent,
    /// Running on from it, bent there as it is (G2).
    Curvature,
}

/// Which way a ruled surface leaves the edges it stands on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RuledAlong {
    /// On from the edge's face, outwards.
    Tangent,
    /// Square to the edge's face.
    Normal,
    /// One way all along.
    Along(DVec3),
}

/// One edge of the opening a patch fills.
#[derive(Debug, Clone, Copy)]
pub struct FillSide {
    pub body: BodyH,
    pub edge: EdgeH,
    pub how: Meeting,
    /// Meet the other of the edge's two faces.
    pub other: bool,
}

/// One side of a skin between two runs of edges: how it meets the faces there, and how strongly
/// it holds to their way (1 is usual).
#[derive(Debug, Clone)]
pub struct BlendSide {
    pub edges: Vec<FillSide>,
    pub meet: Meeting,
    pub weight: f64,
}

/// The second size of an unequal chamfer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ChamferSecond {
    /// A distance along the edge's other face.
    Distance(f64),
    /// The bevel's angle from the first face, in radians.
    Angle(f64),
}

/// How an edge is rounded.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EdgeRound {
    /// By a ball of this radius.
    Ball(f64),
    /// By a ball that touches the two faces this far from each other.
    Chord(f64),
    /// So far back on the one face and on the other: an ellipse, or a conic whose middle stands
    /// this share of the way from the chord to the edge.
    Sides { near: f64, far: f64, rho: Option<f64> },
}

/// Edges rounded alike; `flip` swaps the faces of [`EdgeRound::Sides`].
#[derive(Debug, Clone, PartialEq)]
pub struct RoundSet {
    pub edges: Vec<EdgeH>,
    pub how: EdgeRound,
    pub flip: bool,
}

/// One face-to-be: an outer loop (counter-clockwise) and holes (clockwise).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PRegion {
    pub outer: Vec<PSeg>,
    pub holes: Vec<Vec<PSeg>>,
}

/// How the skin of a loft runs between its sections.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LoftHow {
    /// Straight from each section to the next.
    pub ruled: bool,
    /// From the last section back to the first, without ends.
    pub closed: bool,
    /// At the first and at the last section: square to its plane, this strongly (1: as long as
    /// the loft); free without.
    pub ends: [Option<f64>; 2],
    /// The section there is the outline of this flat face of a body: the skin goes on from the
    /// faces beside it without a crease, instead of square to its plane.
    pub on: [Option<(BodyH, FaceH)>; 2],
    /// Curves the skin follows, each crossing every section, from the first to the last.
    pub rails: Vec<(Frame3, Vec<PSeg>)>,
    /// A path the sections are carried along.
    pub centre: Option<(Frame3, Vec<PSeg>)>,
}

/// How a swept profile is carried along its path.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SweepHow {
    /// Radians turned about the path from its start to its end, counter-clockwise as it goes.
    pub twist: f64,
    /// How large it is, of what it is at the start, at shares of the path's length up to 1; one
    /// value alone is reached evenly.
    pub scales: Vec<(f64, f64)>,
    /// Kept as it stands instead of square to the path.
    pub parallel: bool,
    /// A curve beside the path that the profile keeps turned to.
    pub guide: Option<(Frame3, Vec<PSeg>)>,
}

/// Part of a section, from one x of its plane to another (or endless): how far in front of the
/// plane it is cut, or not cut there at all.
pub type CutBand = (f64, f64, Option<f64>);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BoolOp {
    Union,
    Subtract,
    Intersect,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Primitive {
    Box { dx: f64, dy: f64, dz: f64 },
    Cylinder { r: f64, h: f64 },
    Sphere { r: f64 },
    Cone { r1: f64, r2: f64, h: f64 },
    Torus { major: f64, minor: f64 },
}

/// Where a face of an operation's result came from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Parent {
    /// The same face (or a piece of it) of an input body.
    Face(FaceH),
    /// A new face made from an input face (an offset or thickened copy).
    FromFace(FaceH),
    /// A face generated by sweeping or blending an input edge.
    Edge(EdgeH),
    /// A side face swept from the profile segment with this tag.
    ProfileSeg(u32),
    /// The face at the start (`false`) or end (`true`) of a sweep.
    Cap(bool),
    /// The primitive's face with this role name ("+x", "side", "top" …).
    Role(String),
}

/// Lineage of every face of a result body.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Lineage {
    pub faces: Vec<(FaceH, Vec<Parent>)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OpOut {
    pub body: BodyH,
    pub lineage: Lineage,
    pub warnings: Vec<String>,
}

/// What mending a body did, and what is still wrong with it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mended {
    pub did: Vec<String>,
    pub left: Vec<String>,
    /// Openings still in its skin, and whether it is a solid now.
    pub openings: usize,
    pub solid: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SurfaceKind {
    Plane,
    Cylinder,
    Cone,
    Sphere,
    Torus,
    Freeform,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FaceInfo {
    pub kind: SurfaceKind,
    /// A point on the face near its middle.
    pub point: DVec3,
    /// Outward normal at `point`.
    pub normal: DVec3,
    pub area: f64,
    /// Axis origin, direction and radius for cylinders/cones/spheres/tori.
    pub axis: Option<(DVec3, DVec3, f64)>,
    /// Area centroid.
    #[serde(default)]
    pub centroid: DVec3,
    /// Whether area and centroid are not exact: measured on a fine mesh.
    #[serde(default)]
    pub about: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CurveKind {
    Line,
    Circle,
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EdgeInfo {
    pub kind: CurveKind,
    pub start: DVec3,
    pub end: DVec3,
    pub mid: DVec3,
    pub length: f64,
    /// Centre, unit axis and radius of a circular edge.
    #[serde(default)]
    pub circle: Option<(DVec3, DVec3, f64)>,
}

/// A bend of a flat pattern: its angle, inner radius, and the two tangent lines where the bend
/// allowance starts and ends.
#[derive(Debug, Clone, PartialEq)]
pub struct FlatBend {
    pub angle: f64,
    pub inner_radius: f64,
    pub lines: [(DVec3, DVec3); 2],
}

/// An edge projected onto a plane, in the plane's x/y.
#[derive(Debug, Clone, PartialEq)]
pub enum Projected2 {
    Line(DVec2, DVec2),
    /// Counter-clockwise from a0 to a1.
    Arc { c: DVec2, r: f64, a0: f64, a1: f64 },
    Circle { c: DVec2, r: f64 },
    /// Ellipses, splines and other curves, as points within 0.01 mm.
    Chain(Vec<DVec2>),
}

/// One polyline of a drawing view.
#[derive(Debug, Clone, PartialEq)]
pub struct ViewCurve {
    pub points: Vec<DVec2>,
    pub hidden: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MassProps {
    pub volume: f64,
    pub area: f64,
    pub centroid: DVec3,
    pub bbox_min: DVec3,
    pub bbox_max: DVec3,
    /// Inertia tensor about the centroid at unit density (mm⁵); rows of a symmetric matrix.
    #[serde(default)]
    pub inertia: [[f64; 3]; 3],
    /// Whether some face had no exact sum and was measured on a fine mesh: then these are not exact.
    #[serde(default)]
    pub about: bool,
}

/// The word before a figure that is not exact.
pub fn about(it_is: bool) -> &'static str {
    if it_is { "about " } else { "" }
}

/// A display/export tessellation of one body.
#[derive(Debug, Clone, Default)]
pub struct BodyMesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
    /// The face each triangle belongs to, as an index into `faces`.
    pub tri_face: Vec<u32>,
    pub faces: Vec<FaceH>,
    /// Edge polylines.
    pub edges: Vec<(EdgeH, Vec<[f32; 3]>)>,
    /// The way each edge runs at its start and at its end, one long; empty where nobody asked
    /// the kernel.
    pub ends: Vec<[[f32; 3]; 2]>,
    /// Faces that meet along an edge without a crease, as indices into `faces`; empty where nobody asked the kernel.
    pub smooth: Vec<[u32; 2]>,
}

impl BodyMesh {
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }
}

/// Display tessellation quality.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Quality {
    /// Maximum chord deviation, mm.
    pub chord: f64,
    /// Maximum angular deviation per segment, radians.
    pub angle: f64,
}

impl Default for Quality {
    fn default() -> Self {
        Quality {
            chord: 0.05,
            angle: 0.25,
        }
    }
}

/// What faces are cut by: a plane without end, or faces as they are.
#[derive(Debug, Clone)]
pub enum FaceCut {
    Plane(Frame3),
    Faces(Vec<FaceH>),
}

/// A geometry kernel session. Handles stay valid for the life of the session.
/// Bicubic spline patches that share corners and curves. Knots are one apart, fourfold at the
/// ends, so that so many spans have three control points more.
#[derive(Debug, Clone, Default)]
pub struct Patchwork {
    pub points: Vec<DVec3>,
    /// From corner to corner, with their control points.
    pub curves: Vec<([usize; 2], Vec<DVec3>)>,
    pub faces: Vec<PatchFace>,
}

#[derive(Debug, Clone)]
pub struct PatchFace {
    /// Along u and along v.
    pub spans: [usize; 2],
    /// Three control points more than spans each way, v running fastest; the face looks the way u × v does.
    pub net: Vec<DVec3>,
    /// The curves along v = 0, u = 1, v = 1 and u = 0, going round, and whether each runs that way.
    pub sides: [(usize, bool); 4],
}

/// What an annotation in a STEP file stands on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepOn {
    Face(FaceH),
    Edge(EdgeH),
}

/// A size in mm or radians, with how far over and under it may be. Of one thing, or between two.
#[derive(Debug, Clone, PartialEq)]
pub struct StepSize {
    /// As STEP calls it: diameter, linear distance.
    pub what: String,
    pub value: f64,
    pub angle: bool,
    pub bounds: Option<(f64, f64)>,
    /// A tolerance class such as H7, only when read.
    pub class: Option<String>,
    /// Only for reference, as in brackets, when read.
    pub aside: bool,
    /// How exactly the file gives it, when read.
    pub about: f64,
    /// The faces or edges of the one thing, or of each of two.
    pub on: Vec<Vec<StepOn>>,
}

/// A geometric tolerance, in mm.
#[derive(Debug, Clone, PartialEq)]
pub struct StepTolerance {
    /// Its own among all of them.
    pub name: String,
    /// As STEP calls it: flatness, position.
    pub kind: String,
    pub size: f64,
    /// Its zone is a circle or a cylinder.
    pub round: bool,
    pub condition: Option<String>,
    /// The letters of its datums, the first first.
    pub datums: Vec<String>,
    pub on: StepOn,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StepDatum {
    pub letter: String,
    pub on: StepOn,
}

/// The annotations of a model for a STEP file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StepNotes {
    pub sizes: Vec<StepSize>,
    pub tolerances: Vec<StepTolerance>,
    pub datums: Vec<StepDatum>,
}

impl StepNotes {
    pub fn is_empty(&self) -> bool {
        self.sizes.is_empty() && self.tolerances.is_empty() && self.datums.is_empty()
    }
}

pub trait KernelSession: Send {
    fn name(&self) -> &'static str;

    fn primitive(&mut self, p: &Primitive, at: &Frame3) -> KResult<OpOut>;
    /// Extrudes regions on `plane` from `start` to `end` along the plane normal.
    fn extrude(
        &mut self,
        plane: &Frame3,
        regions: &[PRegion],
        start: f64,
        end: f64,
    ) -> KResult<OpOut>;
    /// Revolves regions on `plane` about the line through `axis_origin` along `axis_dir`.
    fn revolve(
        &mut self,
        plane: &Frame3,
        regions: &[PRegion],
        axis_origin: DVec3,
        axis_dir: DVec3,
        angle: f64,
    ) -> KResult<OpOut>;
    fn boolean(&mut self, a: BodyH, b: BodyH, op: BoolOp) -> KResult<OpOut>;
    /// How far from its curve an edge may lie, where the kernel knows of such a thing.
    fn edge_tolerance(&self, edge: EdgeH) -> f64 {
        let _ = edge;
        0.0
    }
    fn fillet(&mut self, body: BodyH, edges: &[EdgeH], radius: f64) -> KResult<OpOut>;
    fn chamfer(&mut self, body: BodyH, edges: &[EdgeH], distance: f64) -> KResult<OpOut>;
    /// An unequal chamfer: `d1` along one face of each edge and, on the other, a second
    /// distance or the bevel's angle from the first face. The first face is the first of the
    /// edge's two faces, or the second when `flip`.
    fn chamfer_asym(&mut self, body: BodyH, edges: &[EdgeH], d1: f64, second: ChamferSecond, flip: bool) -> KResult<OpOut> {
        let _ = (body, edges, d1, second, flip);
        Err(KernelError::Unsupported("unequal chamfers".into()))
    }
    /// Several sets of edges, each rounded in its own way, in one step. `rolling`: where rounds
    /// meet, the ball rolls through the corner instead of being set back from it.
    fn round_edges(&mut self, body: BodyH, sets: &[RoundSet], rolling: bool) -> KResult<OpOut> {
        let _ = (body, sets, rolling);
        Err(KernelError::Unsupported("rounds of several kinds".into()))
    }
    /// Each of these faces replaced by a round that touches it and the faces on two opposite sides
    /// of it; the longest two that have a constant distance, or with `other` the next.
    fn full_rounds(&mut self, body: BodyH, faces: &[FaceH], other: bool) -> KResult<OpOut> {
        let _ = (body, faces, other);
        Err(KernelError::Unsupported("full rounds".into()))
    }
    /// A round whose radius runs linearly from `start` to `end` along the chain of edges.
    fn fillet_variable(&mut self, body: BodyH, edges: &[EdgeH], start: f64, end: f64) -> KResult<OpOut> {
        let _ = (body, edges, start, end);
        Err(KernelError::Unsupported("variable-radius fillets".into()))
    }
    /// Hollows `body` with walls `thickness` thick (positive: inward), removing `open` faces.
    fn shell(&mut self, body: BodyH, open: &[FaceH], thickness: f64) -> KResult<OpOut>;
    /// How thick `shell` leaves a wall that leans beside an opening that is only a part of a flat face, which it opens
    /// straight on: the one furthest from `thickness`. None where every wall there is as thick as asked.
    fn shell_beside_opening(&mut self, body: BodyH, open: &[FaceH], thickness: f64) -> KResult<Option<f64>> {
        let _ = (body, open, thickness);
        Ok(None)
    }
    /// As `shell`, with such openings following the walls.
    fn shell_following(&mut self, body: BodyH, open: &[FaceH], thickness: f64) -> KResult<OpOut> {
        self.shell(body, open, thickness)
    }
    /// A transformed copy of `body` (rigid or mirror). Lineage maps each face to its source.
    fn transform(&mut self, body: BodyH, m: &DMat4) -> KResult<OpOut>;

    fn faces(&self, body: BodyH) -> KResult<Vec<FaceH>>;
    fn edges(&self, body: BodyH) -> KResult<Vec<EdgeH>>;
    fn edge_faces(&self, body: BodyH, edge: EdgeH) -> KResult<Vec<FaceH>>;
    /// Every edge of the body with the faces it bounds, in one pass.
    fn edge_face_map(&self, body: BodyH) -> KResult<Vec<(EdgeH, Vec<FaceH>)>> {
        self.edges(body)?
            .into_iter()
            .map(|e| Ok((e, self.edge_faces(body, e)?)))
            .collect()
    }
    /// Axis-aligned bounds (min, max), cheaper than [`KernelSession::mass`].
    fn bounds(&self, body: BodyH) -> KResult<(DVec3, DVec3)> {
        self.mass(body).map(|m| (m.bbox_min, m.bbox_max))
    }
    fn face_info(&self, face: FaceH) -> KResult<FaceInfo>;
    /// A point on the face and the outward normal there; cheaper than [`KernelSession::face_info`].
    fn face_sample(&self, face: FaceH) -> KResult<(DVec3, DVec3)> {
        self.face_info(face).map(|i| (i.point, i.normal))
    }
    fn edge_info(&self, edge: EdgeH) -> KResult<EdgeInfo>;
    /// Whether a point lies on a face, inside its edges, at most `off` away from its surface.
    fn covers(&self, _face: FaceH, _p: DVec3, _off: f64) -> KResult<bool> {
        Err(KernelError::Unsupported("a point on a face".into()))
    }
    /// How far a point is from an edge.
    fn edge_distance(&self, _edge: EdgeH, _p: DVec3) -> KResult<f64> {
        Err(KernelError::Unsupported("the distance to an edge".into()))
    }
    fn mass(&self, body: BodyH) -> KResult<MassProps>;
    /// Validity problems; empty when the body is a valid solid.
    fn check(&self, body: BodyH) -> KResult<Vec<String>>;
    /// Principal curvatures sampled on a `density`² grid over a face: (point, min, max),
    /// signed so a convex face reads negative.
    fn face_curvature(&self, _face: FaceH, _density: usize) -> KResult<Vec<(DVec3, f64, f64)>> {
        Err(KernelError::Unsupported("curvature analysis".into()))
    }
    /// The principal curvatures (min, max) where each point lies on a face, signed as in
    /// [`KernelSession::face_curvature`]; not a number at the tip of a cone.
    fn curvature_at(&self, _face: FaceH, _points: &[DVec3]) -> KResult<Vec<(f64, f64)>> {
        Err(KernelError::Unsupported("curvature analysis".into()))
    }
    /// The way a face looks where each point lies on it; zero at the tip of a cone.
    fn normals_at(&self, _face: FaceH, _points: &[DVec3]) -> KResult<Vec<DVec3>> {
        Err(KernelError::Unsupported("normals at points".into()))
    }
    /// `teeth` even steps along an edge: the point, and the way the edge bends there with the
    /// curvature (1/mm) as its length.
    fn edge_comb(&self, _edge: EdgeH, _teeth: usize) -> KResult<Vec<(DVec3, DVec3)>> {
        Err(KernelError::Unsupported("curvature combs".into()))
    }
    /// Lines of even parameter over a face, `u` one way and `v` the other, cut off where the
    /// face ends; each read as [`KernelSession::edge_comb`] reads an edge.
    fn isolines(&self, _face: FaceH, _u: usize, _v: usize, _teeth: usize) -> KResult<Vec<Vec<(DVec3, DVec3)>>> {
        Err(KernelError::Unsupported("isocurves".into()))
    }
    /// How far the two faces at an edge turn from each other, in radians: 0 where one runs on
    /// into the other, positive at an inside corner, negative at an outside one. None at an
    /// edge of one face.
    fn edge_fold(&mut self, _body: BodyH, _edge: EdgeH) -> KResult<Option<f64>> {
        Err(KernelError::Unsupported("edge folds".into()))
    }
    fn tessellate(&mut self, body: BodyH, q: Quality) -> KResult<BodyMesh>;

    /// Extrude with draft on the side walls: `taper` > 0 leans the walls inward as they move
    /// away from the sketch plane (radians).
    fn extrude_tapered(
        &mut self,
        plane: &Frame3,
        regions: &[PRegion],
        start: f64,
        end: f64,
        taper: f64,
    ) -> KResult<OpOut> {
        if taper == 0.0 {
            return self.extrude(plane, regions, start, end);
        }
        Err(KernelError::Unsupported("tapered extrude".into()))
    }
    /// Tilts `faces` by `angle` about their intersection with the neutral plane, so they open
    /// along `pull`.
    fn draft(&mut self, _body: BodyH, _faces: &[FaceH], _neutral: &Frame3, _pull: DVec3, _angle: f64) -> KResult<OpOut> {
        Err(KernelError::Unsupported("draft".into()))
    }
    /// Moves `faces` along their normals by `distance` (positive: outward), rebuilding the
    /// neighbours: press-pull / offset face.
    fn offset_faces(&mut self, _body: BodyH, _faces: &[FaceH], _distance: f64) -> KResult<OpOut> {
        Err(KernelError::Unsupported("offset faces".into()))
    }
    /// Removes `faces` and heals the gap by extending the neighbours (delete face / defeature).
    /// Moves faces of a solid as one rigid piece, the faces around them following on their own
    /// surfaces.
    fn move_faces(&mut self, _body: BodyH, _faces: &[FaceH], _m: &DMat4) -> KResult<OpOut> {
        Err(KernelError::Unsupported("moving faces".into()))
    }
    fn remove_faces(&mut self, _body: BodyH, _faces: &[FaceH]) -> KResult<OpOut> {
        Err(KernelError::Unsupported("delete face".into()))
    }
    /// The sections are closed curves, in order, started and run alike.
    fn loft(&mut self, _sections: &[(Frame3, Vec<PSeg>)], _how: &LoftHow) -> KResult<OpOut> {
        Err(KernelError::Unsupported("loft".into()))
    }
    /// Sweeps the regions on `plane` along `path` (segments in `path_plane`, starting at the
    /// profile).
    fn sweep(&mut self, _plane: &Frame3, _regions: &[PRegion], _path: &(Frame3, Vec<PSeg>), _how: &SweepHow) -> KResult<OpOut> {
        Err(KernelError::Unsupported("sweep".into()))
    }
    /// Sweeps the regions along a helix about the axis: a coil or spring, further out by
    /// `outwards` with every turn.
    #[allow(clippy::too_many_arguments)]
    fn coil(
        &mut self,
        _plane: &Frame3,
        _regions: &[PRegion],
        _axis_origin: DVec3,
        _axis_dir: DVec3,
        _pitch: f64,
        _turns: f64,
        _left_handed: bool,
        _outwards: f64,
    ) -> KResult<OpOut> {
        Err(KernelError::Unsupported("coil".into()))
    }
    /// Cuts a modelled thread into a cylindrical face (ISO metric form of `pitch`).
    fn thread(&mut self, _body: BodyH, _face: FaceH, _pitch: f64, _left_handed: bool) -> KResult<OpOut> {
        Err(KernelError::Unsupported("thread".into()))
    }

    /// STEP AP214 text for the named bodies.
    fn export_step(&mut self, bodies: &[(String, BodyH)]) -> KResult<String>;
    /// The same with sizes, tolerances and datums on faces and edges of the bodies.
    fn export_step_noted(&mut self, bodies: &[(String, BodyH)], notes: &StepNotes) -> KResult<String> {
        if notes.is_empty() { self.export_step(bodies) } else { Err(KernelError::Unsupported("annotations in STEP".into())) }
    }
    /// Bodies written so that the same kernel reads them back exactly, faces and edges in the same
    /// order.
    fn write_bodies(&self, _bodies: &[BodyH]) -> KResult<String> {
        Err(KernelError::Failed("this kernel cannot keep bodies".into()))
    }
    fn read_bodies(&mut self, _text: &str) -> KResult<Vec<BodyH>> {
        Err(KernelError::Failed("this kernel cannot read bodies that were kept".into()))
    }
    /// Bodies read from STEP text, with their product names when present.
    fn import_step(&mut self, text: &str) -> KResult<Vec<(String, BodyH)>>;
    /// The annotations that were in the last STEP file read, on its faces and edges, and why some
    /// are not among them. They are given once.
    fn take_notes(&mut self) -> (StepNotes, Vec<String>) {
        Default::default()
    }
    /// What the last import from STEP or IGES could not bring in, or not exactly, one line each.
    fn left_out(&self) -> &[String] {
        &[]
    }
    /// What of the steps since it was asked last comes out otherwise than it did before a mistake in the kernel was
    /// mended, one sentence each, with the number of that mend: a step saved by a version that had it was right already.
    fn mended(&mut self) -> Vec<(u32, String)> {
        vec![]
    }
    /// A rib: a wall of `thickness` grown from an open chain in `plane` until it meets `body`;
    /// in the plane, or along the plane's normal when `along_normal`.
    fn rib(&mut self, _body: BodyH, _plane: &Frame3, _chain: &[PSeg], _thickness: f64, _along_normal: bool) -> KResult<OpOut> {
        Err(KernelError::Unsupported("rib".into()))
    }
    /// Hidden-line projection of bodies for a drawing view looking along `-toward_eye`, `up`
    /// steadying the sheet. Polylines in sheet coordinates (mm), each flagged hidden or not.
    fn project_view(&mut self, _bodies: &[BodyH], _toward_eye: DVec3, _up: DVec3) -> KResult<Vec<ViewCurve>> {
        Err(KernelError::Unsupported("drawing projection".into()))
    }
    /// What is left of the bodies on the far side of the plane (its z points to the eye), seen
    /// square on, in the plane's x/y as if its origin were the model's: the closed loops where
    /// each body is cut (none for a body the plane misses), and the drawing. The bands lie side
    /// by side from the left to the right of the plane, each cut at its own depth.
    fn section_bodies(&mut self, _bodies: &[BodyH], _plane: &Frame3, _bands: &[CutBand]) -> KResult<(Vec<Vec<Vec<DVec2>>>, Vec<ViewCurve>)> {
        Err(KernelError::Unsupported("section views".into()))
    }
    /// Extrude along the sketch normal (or against it, `reverse`) until each profile line meets
    /// one of the limit faces.
    fn extrude_to_faces(&mut self, _plane: &Frame3, _regions: &[PRegion], _limits: &[FaceH], _reverse: bool, _taper: f64) -> KResult<OpOut> {
        Err(KernelError::Unsupported("extrude to object".into()))
    }
    /// The edges bounding a face (outer loop and holes).
    fn face_edges(&mut self, _face: FaceH) -> KResult<Vec<EdgeH>> {
        Err(KernelError::Unsupported("face edges".into()))
    }
    /// Edges projected square onto a plane. Edges along the plane's normal (which project to a
    /// point) are left out.
    fn project_edges(&mut self, _edges: &[EdgeH], _plane: &Frame3) -> KResult<Vec<Projected2>> {
        Err(KernelError::Unsupported("project edges".into()))
    }
    /// A handle for a point, to measure from.
    fn point(&mut self, _p: DVec3) -> KResult<u32> {
        Err(KernelError::Unsupported("points".into()))
    }
    /// The smallest distance between two bodies, faces, edges or points (0 when they touch or
    /// overlap) and a nearest pair of points.
    fn distance(&self, _a: BodyH, _b: BodyH) -> KResult<(f64, DVec3, DVec3)> {
        Err(KernelError::Unsupported("distance".into()))
    }
    /// A solid made by thickening faces (sewn into one sheet) by `thickness` along their normals
    /// (negative goes inward), or half each way when `both_sides`.
    fn thicken(&mut self, _faces: &[FaceH], _thickness: f64, _both_sides: bool) -> KResult<OpOut> {
        Err(KernelError::Unsupported("thicken".into()))
    }
    /// A profile laid round a cylinder in its true size, as a thick piece of its skin: `reach` towards the axis
    /// and away from it. `way` leads from the sketch, which lies along the axis, to the face.
    fn wrap(&mut self, _face: FaceH, _plane: &Frame3, _region: &PRegion, _way: DVec3, _reach: [f64; 2]) -> KResult<OpOut> {
        Err(KernelError::Unsupported("wrap".into()))
    }
    /// A sheet standing off faces by `distance` along their normals; faces that meet at an edge
    /// are run on or cut back to where their offsets meet.
    fn offset_sheet(&mut self, _faces: &[FaceH], _distance: f64) -> KResult<OpOut> {
        Err(KernelError::Unsupported("offset surface".into()))
    }
    /// The body grown (positive) or shrunk (negative) by `distance` all round; `rounded` rounds
    /// the edges and corners that open up (the true parallel body), else faces run on to meet.
    fn offset_body(&mut self, _body: BodyH, _distance: f64, _rounded: bool) -> KResult<OpOut> {
        Err(KernelError::Unsupported("offset body".into()))
    }
    /// Text in the plane's xy (single-stroke font drawn with a round pen `stroke` wide,
    /// capitals `height` tall, starting at the plane origin) extruded `depth` along the normal.
    fn text_solid(&mut self, _plane: &Frame3, _text: &str, _height: f64, _stroke: f64, _depth: f64) -> KResult<OpOut> {
        Err(KernelError::Unsupported("text".into()))
    }
    /// Lays a bent sheet flat about one of its planar faces, bends straightened at the neutral
    /// radius r + k·t. Returns the flat body and each bend's two tangent lines (world points).
    /// A sheet (surface body) swept from a chain of curves along the plane normal, from
    /// `start` to `end`.
    fn sheet_extrude(&mut self, _plane: &Frame3, _chain: &[PSeg], _start: f64, _end: f64) -> KResult<OpOut> {
        Err(KernelError::Unsupported("surface extrude".into()))
    }
    /// A sheet lofted through chains of curves (open or closed), straight between them when
    /// `ruled`.
    fn sheet_loft(&mut self, _sections: &[(Frame3, Vec<PSeg>)], _how: &LoftHow) -> KResult<OpOut> {
        Err(KernelError::Unsupported("surface loft".into()))
    }
    /// A sheet swept from a chain of curves along a path.
    fn sheet_sweep(&mut self, _plane: &Frame3, _chain: &[PSeg], _path_plane: &Frame3, _path: &[PSeg]) -> KResult<OpOut> {
        Err(KernelError::Unsupported("surface sweep".into()))
    }
    /// A sheet swept from a chain of curves about an axis.
    fn sheet_revolve(&mut self, _plane: &Frame3, _chain: &[PSeg], _axis_origin: DVec3, _axis_dir: DVec3, _angle: f64) -> KResult<OpOut> {
        Err(KernelError::Unsupported("surface revolve".into()))
    }
    /// Flat sheet faces filling closed profiles.
    fn patch(&mut self, _plane: &Frame3, _regions: &[PRegion]) -> KResult<OpOut> {
        Err(KernelError::Unsupported("patch".into()))
    }
    /// Sews the faces of several bodies along edges that meet within `gap`; a closed result
    /// becomes a solid (the flag says which).
    fn stitch(&mut self, _bodies: &[BodyH], _gap: f64) -> KResult<(OpOut, bool)> {
        Err(KernelError::Unsupported("stitch".into()))
    }
    /// Mends what is wrong with a body, or with several surfaces taken as the skin of one:
    /// faces are put right, sewn where their edges meet within `gap`, and with `close` flat
    /// openings get a face. A closed skin becomes a solid. The bodies given are not changed.
    fn repair(&mut self, _bodies: &[BodyH], _gap: f64, _close: bool) -> KResult<(OpOut, Mended)> {
        Err(KernelError::Unsupported("repair".into()))
    }
    /// A surface filling a closed loop of edges, meeting each as asked and passing through
    /// the curves and points given.
    fn fill(&mut self, _sides: &[FillSide], _curves: &[(Frame3, Vec<PSeg>)], _points: &[DVec3]) -> KResult<OpOut> {
        Err(KernelError::Unsupported("boundary patch".into()))
    }
    /// A skin from one run of edges to another, going on from the faces beside them.
    fn blend(&mut self, _from: &BlendSide, _to: &BlendSide) -> KResult<OpOut> {
        Err(KernelError::Unsupported("a blend between edges".into()))
    }
    /// Strips `distance` wide standing on edges, leaned by `angle` about them, sewn where they
    /// meet; gaps at open corners are filled round, or the strips run on to a mitre. One body
    /// for each run of edges.
    fn ruled(&mut self, _sides: &[FillSide], _way: RuledAlong, _distance: f64, _angle: f64, _mitred: bool) -> KResult<Vec<OpOut>> {
        Err(KernelError::Unsupported("ruled surfaces".into()))
    }
    /// Faces of a surface body made whole again: their holes filled, their outer edge taken
    /// back to the rectangle round it and `grow` past that, or both. With `only`, just the
    /// openings those edges go round.
    fn untrim(&mut self, _body: BodyH, _faces: &[FaceH], _only: &[EdgeH], _holes: bool, _outside: bool, _grow: f64) -> KResult<OpOut> {
        Err(KernelError::Unsupported("untrim".into()))
    }
    /// The faces cut along sketch curves carried onto them along a direction, or each point to
    /// the nearest on the face when there is none
    /// (each chain of curves meeting end to end is one cut). Returns the body with the
    /// pieces in place; a face no curve crosses is left whole.
    fn split_faces(&mut self, _body: BodyH, _faces: &[FaceH], _plane: &Frame3, _chains: &[Vec<PSeg>], _along: Option<DVec3>) -> KResult<OpOut> {
        Err(KernelError::Unsupported("split face".into()))
    }
    /// As `split_faces`; and a curve that goes past the side of a bent face, where that turns away from the direction, is always
    /// followed round to the back.
    fn split_faces_round(&mut self, body: BodyH, faces: &[FaceH], plane: &Frame3, chains: &[Vec<PSeg>], along: Option<DVec3>) -> KResult<OpOut> {
        self.split_faces(body, faces, plane, chains, along)
    }
    /// The faces cut where a whole plane, or faces, cross them.
    fn split_faces_by(&mut self, _body: BodyH, _faces: &[FaceH], _by: &FaceCut) -> KResult<OpOut> {
        Err(KernelError::Unsupported("split face".into()))
    }
    /// A solid or a sheet cut in two by surfaces: the part on the side their normals point to, then the
    /// rest. The surfaces (faces of one body, all of a sheet's or one face of a solid) must
    /// cross the whole solid; a round face closed on itself goes on past its ends.
    /// Points along the lines where the round faces of a body turn away from a direction.
    fn silhouette_points(&self, _body: BodyH, _dir: DVec3) -> KResult<Vec<DVec3>> {
        Err(KernelError::Unsupported("silhouettes".into()))
    }
    /// Cuts the faces of a body along those lines.
    fn split_silhouette(&mut self, _body: BodyH, _dir: DVec3) -> KResult<OpOut> {
        Err(KernelError::Unsupported("silhouettes".into()))
    }
    fn split_by_faces(&mut self, _body: BodyH, _faces: &[FaceH]) -> KResult<[OpOut; 2]> {
        Err(KernelError::Unsupported("splitting by a surface".into()))
    }
    /// A sheet's faces grown past the given free (boundary) edges by `length`, along the
    /// surface: `natural` continues each surface as itself (a cylinder stays a cylinder);
    /// otherwise it runs on straight along its tangent (G1 at the old edge).
    fn extend(&mut self, _body: BodyH, _edges: &[EdgeH], _length: f64, _natural: bool) -> KResult<OpOut> {
        Err(KernelError::Unsupported("extend".into()))
    }
    /// The body's separate solids, each as a body of its own (the body itself when it is one).
    fn solids(&mut self, body: BodyH) -> KResult<Vec<OpOut>> {
        let faces = self.faces(body)?;
        Ok(vec![OpOut { body, lineage: Lineage { faces: faces.into_iter().map(|f| (f, vec![Parent::Face(f)])).collect() }, warnings: vec![] }])
    }
    /// Each face of the body as a body of its own.
    fn unstitch(&mut self, _body: BodyH) -> KResult<Vec<OpOut>> {
        Err(KernelError::Unsupported("unstitch".into()))
    }
    /// The body with every face's normal turned round.
    fn reverse(&mut self, _body: BodyH) -> KResult<OpOut> {
        Err(KernelError::Unsupported("reverse normal".into()))
    }
    /// True when the body is a sheet (surface) rather than a closed solid.
    fn is_sheet(&self, _body: BodyH) -> bool {
        false
    }
    /// A solid with a flat face per triangle of a closed, consistently outward mesh (points
    /// shared by index); with `merge`, faces on the same plane become one.
    fn mesh_to_brep(&mut self, _positions: &[DVec3], _triangles: &[[usize; 3]], _merge: bool) -> KResult<OpOut> {
        Err(KernelError::Unsupported("mesh to B-rep".into()))
    }
    /// The body of bicubic patches sewn along the curves they share: a solid when they close a
    /// space, a surface otherwise. Faces in the order of the patches.
    fn patchwork(&mut self, _of: &Patchwork) -> KResult<OpOut> {
        Err(KernelError::Unsupported("patches".into()))
    }
    /// What a boolean made, without the outlines of what only touched a face: they part a face that is one into pieces.
    fn without_marks(&mut self, out: OpOut) -> KResult<OpOut> {
        Ok(out)
    }
    /// Merges faces that lie on the same surface (coplanar pieces left by booleans).
    fn unify(&mut self, body: BodyH) -> KResult<OpOut> {
        Ok(OpOut { body, lineage: Lineage::default(), warnings: vec![] })
    }
    fn unfold(&mut self, _body: BodyH, _fixed_face: FaceH, _k_factor: f64) -> KResult<(OpOut, Vec<FlatBend>)> {
        Err(KernelError::Unsupported("sheet metal unfold".into()))
    }
    /// IGES 5.3 text of the bodies (manifold solids, entity 186).
    fn export_iges(&mut self, _bodies: &[(String, BodyH)]) -> KResult<String> {
        Err(KernelError::Unsupported("IGES export".into()))
    }
    /// Solids read from IGES text (closed surface groups are sewn into solids).
    fn import_iges(&mut self, _text: &str) -> KResult<Vec<(String, BodyH)>> {
        Err(KernelError::Unsupported("IGES import".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn frame_round_trip() {
        let f = Frame3 {
            origin: DVec3::new(1.0, 2.0, 3.0),
            x: DVec3::Y,
            y: DVec3::Z,
        };
        assert_eq!(f.z(), DVec3::X);
        let p = f.to_world(DVec2::new(4.0, 5.0));
        assert_eq!(p, DVec3::new(1.0, 6.0, 8.0));
        assert!((f.to_local(p) - DVec2::new(4.0, 5.0)).length() < 1e-12);
    }
}
