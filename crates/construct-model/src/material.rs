//! Physical materials: density (mass), stiffness and strength (stress analysis). Values are
//! typical handbook figures (always check a supplier's sheet for real parts; printed plastics
//! vary widely with settings).

use construct_geom::MassProps;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Material {
    pub name: &'static str,
    /// g/cm³
    pub density: f64,
    /// Young's modulus (MPa), typical.
    pub youngs: f64,
    pub poisson: f64,
    /// Yield (or for brittle materials, tensile) strength (MPa), typical.
    pub yield_strength: f64,
    /// Thermal conductivity (W/(m·K)), typical.
    pub conductivity: f64,
    /// Linear thermal expansion (1/K), typical.
    pub expansion: f64,
}

pub const LIBRARY: &[Material] = &[
    Material { name: "Steel", density: 7.85, youngs: 200000.0, poisson: 0.29, yield_strength: 250.0, conductivity: 50.0, expansion: 12.0e-6 },
    Material { name: "Stainless steel 304", density: 8.00, youngs: 193000.0, poisson: 0.29, yield_strength: 215.0, conductivity: 16.2, expansion: 17.3e-6 },
    Material { name: "Aluminium 6061", density: 2.70, youngs: 68900.0, poisson: 0.33, yield_strength: 276.0, conductivity: 167.0, expansion: 23.6e-6 },
    Material { name: "Aluminium 7075", density: 2.81, youngs: 71700.0, poisson: 0.33, yield_strength: 503.0, conductivity: 130.0, expansion: 23.6e-6 },
    Material { name: "Titanium Ti-6Al-4V", density: 4.43, youngs: 113800.0, poisson: 0.34, yield_strength: 880.0, conductivity: 6.7, expansion: 8.6e-6 },
    Material { name: "Brass", density: 8.50, youngs: 100000.0, poisson: 0.34, yield_strength: 200.0, conductivity: 120.0, expansion: 19.0e-6 },
    Material { name: "Copper", density: 8.96, youngs: 117000.0, poisson: 0.34, yield_strength: 70.0, conductivity: 398.0, expansion: 16.5e-6 },
    Material { name: "Cast iron", density: 7.20, youngs: 110000.0, poisson: 0.26, yield_strength: 130.0, conductivity: 52.0, expansion: 10.8e-6 },
    Material { name: "PLA", density: 1.24, youngs: 3500.0, poisson: 0.36, yield_strength: 50.0, conductivity: 0.13, expansion: 68.0e-6 },
    Material { name: "PETG", density: 1.27, youngs: 2100.0, poisson: 0.38, yield_strength: 50.0, conductivity: 0.2, expansion: 60.0e-6 },
    Material { name: "ABS", density: 1.04, youngs: 2300.0, poisson: 0.35, yield_strength: 40.0, conductivity: 0.17, expansion: 90.0e-6 },
    Material { name: "Nylon PA12", density: 1.01, youngs: 1700.0, poisson: 0.39, yield_strength: 48.0, conductivity: 0.24, expansion: 100.0e-6 },
    Material { name: "Polycarbonate", density: 1.20, youngs: 2400.0, poisson: 0.37, yield_strength: 62.0, conductivity: 0.2, expansion: 68.0e-6 },
    Material { name: "Acetal (POM)", density: 1.41, youngs: 2800.0, poisson: 0.35, yield_strength: 65.0, conductivity: 0.31, expansion: 110.0e-6 },
    Material { name: "HDPE", density: 0.95, youngs: 1000.0, poisson: 0.42, yield_strength: 25.0, conductivity: 0.48, expansion: 150.0e-6 },
    Material { name: "Acrylic (PMMA)", density: 1.18, youngs: 3200.0, poisson: 0.37, yield_strength: 70.0, conductivity: 0.19, expansion: 70.0e-6 },
    Material { name: "TPU", density: 1.21, youngs: 30.0, poisson: 0.45, yield_strength: 8.0, conductivity: 0.2, expansion: 150.0e-6 },
    Material { name: "Resin (standard SLA)", density: 1.18, youngs: 2500.0, poisson: 0.38, yield_strength: 55.0, conductivity: 0.2, expansion: 80.0e-6 },
    Material { name: "Oak", density: 0.75, youngs: 11000.0, poisson: 0.35, yield_strength: 50.0, conductivity: 0.17, expansion: 5.0e-6 },
    Material { name: "Plywood", density: 0.60, youngs: 8000.0, poisson: 0.3, yield_strength: 30.0, conductivity: 0.13, expansion: 6.0e-6 },
    Material { name: "Glass", density: 2.50, youngs: 70000.0, poisson: 0.22, yield_strength: 40.0, conductivity: 1.0, expansion: 9.0e-6 },
    Material { name: "Concrete", density: 2.40, youngs: 30000.0, poisson: 0.2, yield_strength: 3.0, conductivity: 1.7, expansion: 12.0e-6 },
    Material { name: "Carbon fibre (CFRP)", density: 1.60, youngs: 50000.0, poisson: 0.30, yield_strength: 500.0, conductivity: 5.0, expansion: 2.0e-6 },
    Material { name: "Rubber", density: 1.10, youngs: 5.0, poisson: 0.49, yield_strength: 15.0, conductivity: 0.16, expansion: 220.0e-6 },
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
