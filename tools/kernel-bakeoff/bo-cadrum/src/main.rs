//! Kernel bake-off: cadrum (statically linked OpenCASCADE 8.0.2) as the OCCT reference.
use cadrum::{DVec3, Solid};
use std::f64::consts::PI;
use std::time::Instant;
fn report(name: &str, t0: Instant, got: f64, want: f64, rel: f64) {
    let ok = (got - want).abs() <= rel * want.abs();
    println!("{} {:<34} got {:>14.6} want {:>14.6} ({:>7.1} ms)", if ok {"PASS"} else {"FAIL"}, name, got, want, t0.elapsed().as_secs_f64()*1e3);
}
fn main() -> Result<(), cadrum::Error> {
    let t0 = Instant::now();
    let b = Solid::cube(DVec3::ZERO, DVec3::new(20.0, 20.0, 10.0));
    let c = Solid::cylinder(4.0, DVec3::Z * 10.0).translate(DVec3::new(10.0, 10.0, 0.0));
    let r: Solid = (&b - &c).build()?;
    report("cut box-cylinder (coplanar caps)", t0, r.volume(), 4000.0 - PI * 160.0, 1e-6);
    println!("     history pairs reported by cut: {}", r.iter_history().count());
    let t0 = Instant::now();
    let a = Solid::cube(DVec3::ZERO, DVec3::splat(10.0));
    let s = Solid::sphere(6.0).translate(DVec3::splat(10.0));
    let u: Solid = (&a + &s).build()?; let i: Solid = (&a * &s).build()?;
    report("identity union+common (sphere)", t0, u.volume() + i.volume(), 1000.0 + 4.0/3.0*PI*216.0, 1e-6);
    let t0 = Instant::now();
    let b3 = Solid::cube(DVec3::new(5.0,5.0,0.0), DVec3::new(15.0,15.0,10.0));
    let u: Solid = (&a + &b3).build()?;
    report("fuse overlapping coplanar boxes", t0, u.volume(), 1750.0, 1e-9);
    let t0 = Instant::now();
    let mut plate = Solid::cube(DVec3::ZERO, DVec3::new(100.0, 50.0, 5.0));
    for k in 0..20 { let x = 5.0 + (k % 10) as f64 * 10.0; let y = if k < 10 {15.0} else {35.0};
        let cy = Solid::cylinder(2.0, DVec3::Z*7.0).translate(DVec3::new(x, y, -1.0));
        plate = (&plate - &cy).build()?; }
    report("20 sequential drill cuts", t0, plate.volume(), 25000.0 - 20.0*PI*20.0, 1e-6);
    Ok(())
}
