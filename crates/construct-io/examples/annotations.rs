//! Writes the annotations of a design and what each stands on, by kind, size and middle, to
//! compare them with a drawing: `cargo run --example annotations design.construct [mm per unit]`.

use construct_geom::StepOn;
use construct_model::engine::Engine;
use construct_model::callout::Says;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let doc = construct_io::from_bytes(&std::fs::read(a.first().ok_or("which design?")?)?)?;
    let unit: f64 = a.get(1).map_or(Ok(1.0), |u| u.parse())?;
    let mut e = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
    e.recompute(&doc);
    for c in &doc.callouts {
        match &c.says {
            Says::Symbol(k) => println!("{}", serde_json::to_string(k)?),
            Says::Size { of, tolerance, .. } => println!("{of:?} {:.4} {}", e.callout_value(c).unwrap_or(f64::NAN) / unit, serde_json::to_string(tolerance)?),
        }
        for s in &c.on {
            match e.callout_shape(&s.on)? {
                StepOn::Face(h) => {
                    let i = e.kernel().face_info(h)?;
                    let size = i.axis.map_or(String::new(), |x| format!(" dia {:.4}", x.2 * 2.0 / unit));
                    println!("    {:?}{size} area {:.3} middle {:.3} normal {:.2}", i.kind, i.area / unit / unit, i.centroid / unit, i.normal);
                }
                StepOn::Edge(h) => println!("    edge, middle {:.3}", e.kernel().edge_info(h)?.mid / unit),
            }
        }
    }
    Ok(())
}
