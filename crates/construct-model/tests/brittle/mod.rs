//! The real kernel, but that it panics on some shapes, as a fault in it would.

use construct_geom::*;
use construct_kernel_ogeom::OgeomSession;
use construct_model::engine::Engine;
use glam::{DMat4, DVec3};

pub fn engine() -> Engine {
    let mut e = Engine::new(Box::new(|| Box::new(Brittle(OgeomSession::new(), None))));
    e.tessellate = false;
    e
}

/// The session, and a body that cannot be looked at.
struct Brittle(OgeomSession, Option<BodyH>);

impl KernelSession for Brittle {
    fn name(&self) -> &'static str {
        "brittle"
    }
    /// A ball of radius 13 breaks it while it is made, a cylinder of radius 13 when it is checked.
    fn primitive(&mut self, p: &Primitive, at: &Frame3) -> KResult<OpOut> {
        if matches!(p, Primitive::Sphere { r } if *r == 13.0) {
            panic!("a sphere of {}", 13);
        }
        let out = self.0.primitive(p, at)?;
        if matches!(p, Primitive::Cylinder { r, .. } if *r == 13.0) {
            self.1 = Some(out.body);
        }
        Ok(out)
    }
    fn check(&self, body: BodyH) -> KResult<Vec<String>> {
        assert!(self.1 != Some(body), "a cylinder of 13");
        self.0.check(body)
    }
    fn extrude(&mut self, plane: &Frame3, regions: &[PRegion], start: f64, end: f64) -> KResult<OpOut> {
        self.0.extrude(plane, regions, start, end)
    }
    fn revolve(&mut self, plane: &Frame3, regions: &[PRegion], o: DVec3, d: DVec3, angle: f64) -> KResult<OpOut> {
        self.0.revolve(plane, regions, o, d, angle)
    }
    fn boolean(&mut self, a: BodyH, b: BodyH, op: BoolOp) -> KResult<OpOut> {
        self.0.boolean(a, b, op)
    }
    fn fillet(&mut self, body: BodyH, edges: &[EdgeH], radius: f64) -> KResult<OpOut> {
        self.0.fillet(body, edges, radius)
    }
    fn chamfer(&mut self, body: BodyH, edges: &[EdgeH], distance: f64) -> KResult<OpOut> {
        self.0.chamfer(body, edges, distance)
    }
    fn shell(&mut self, body: BodyH, open: &[FaceH], thickness: f64) -> KResult<OpOut> {
        self.0.shell(body, open, thickness)
    }
    fn transform(&mut self, body: BodyH, m: &DMat4) -> KResult<OpOut> {
        self.0.transform(body, m)
    }
    fn faces(&self, body: BodyH) -> KResult<Vec<FaceH>> {
        self.0.faces(body)
    }
    fn edges(&self, body: BodyH) -> KResult<Vec<EdgeH>> {
        self.0.edges(body)
    }
    fn edge_faces(&self, body: BodyH, edge: EdgeH) -> KResult<Vec<FaceH>> {
        self.0.edge_faces(body, edge)
    }
    fn face_info(&self, face: FaceH) -> KResult<FaceInfo> {
        self.0.face_info(face)
    }
    fn edge_info(&self, edge: EdgeH) -> KResult<EdgeInfo> {
        self.0.edge_info(edge)
    }
    fn mass(&self, body: BodyH) -> KResult<MassProps> {
        self.0.mass(body)
    }
    fn tessellate(&mut self, body: BodyH, q: Quality) -> KResult<BodyMesh> {
        self.0.tessellate(body, q)
    }
    fn export_step(&mut self, bodies: &[(String, BodyH)]) -> KResult<String> {
        self.0.export_step(bodies)
    }
    fn import_step(&mut self, text: &str) -> KResult<Vec<(String, BodyH)>> {
        self.0.import_step(text)
    }
}
