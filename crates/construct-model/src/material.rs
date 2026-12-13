//! Physical materials: the density that turns a body's volume into mass. Densities are
//! typical handbook values in g/cm³ (always check a supplier's sheet for real parts).

use construct_geom::MassProps;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Material {
    pub name: &'static str,
    /// g/cm³
    pub density: f64,
}

pub const LIBRARY: &[Material] = &[
    Material { name: "Steel", density: 7.85 },
    Material { name: "Stainless steel 304", density: 8.00 },
    Material { name: "Aluminium 6061", density: 2.70 },
    Material { name: "Aluminium 7075", density: 2.81 },
    Material { name: "Titanium Ti-6Al-4V", density: 4.43 },
    Material { name: "Brass", density: 8.50 },
    Material { name: "Copper", density: 8.96 },
    Material { name: "Cast iron", density: 7.20 },
    Material { name: "PLA", density: 1.24 },
    Material { name: "PETG", density: 1.27 },
    Material { name: "ABS", density: 1.04 },
    Material { name: "Nylon PA12", density: 1.01 },
    Material { name: "Polycarbonate", density: 1.20 },
    Material { name: "Acetal (POM)", density: 1.41 },
    Material { name: "HDPE", density: 0.95 },
    Material { name: "Acrylic (PMMA)", density: 1.18 },
    Material { name: "TPU", density: 1.21 },
    Material { name: "Resin (standard SLA)", density: 1.18 },
    Material { name: "Oak", density: 0.75 },
    Material { name: "Plywood", density: 0.60 },
    Material { name: "Glass", density: 2.50 },
    Material { name: "Concrete", density: 2.40 },
    Material { name: "Rubber", density: 1.10 },
];

pub fn by_name(name: &str) -> Option<Material> {
    LIBRARY.iter().copied().find(|m| m.name.eq_ignore_ascii_case(name))
}

/// Mass in grams of a body of `volume` mm³.
pub fn mass_g(volume_mm3: f64, density: f64) -> f64 {
    volume_mm3 * density / 1000.0
}

/// Inertia tensor about the centroid in g·mm², from the unit-density tensor (mm⁵).
pub fn inertia_g_mm2(m: &MassProps, density: f64) -> [[f64; 3]; 3] {
    let k = density / 1000.0;
    m.inertia.map(|r| r.map(|v| v * k))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn steel_cube() {
        // a 10 mm steel cube weighs 7.85 g
        assert!((mass_g(1000.0, by_name("steel").unwrap().density) - 7.85).abs() < 1e-12);
    }
}
