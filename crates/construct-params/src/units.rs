//! Dimensions and units.
//!
//! Construct keeps one internal unit system everywhere (see ARCHITECTURE.md §Units):
//! length in **millimetres**, angle in **radians**, mass in **kilograms**, time in
//! **seconds**. Millimetres were chosen over metres because the geometry kernel's
//! tolerance model is calibrated for millimetre-scale parts; every other quantity is SI.

use serde::{Deserialize, Serialize};
use std::fmt;

/// The physical dimension of a quantity as integer exponents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Dim {
    pub length: i8,
    pub angle: i8,
    pub mass: i8,
    pub time: i8,
}

impl Dim {
    pub const NONE: Dim = Dim {
        length: 0,
        angle: 0,
        mass: 0,
        time: 0,
    };
    pub const LENGTH: Dim = Dim {
        length: 1,
        angle: 0,
        mass: 0,
        time: 0,
    };
    pub const AREA: Dim = Dim {
        length: 2,
        angle: 0,
        mass: 0,
        time: 0,
    };
    pub const VOLUME: Dim = Dim {
        length: 3,
        angle: 0,
        mass: 0,
        time: 0,
    };
    pub const ANGLE: Dim = Dim {
        length: 0,
        angle: 1,
        mass: 0,
        time: 0,
    };
    pub const MASS: Dim = Dim {
        length: 0,
        angle: 0,
        mass: 1,
        time: 0,
    };
    pub const TIME: Dim = Dim {
        length: 0,
        angle: 0,
        mass: 0,
        time: 1,
    };

    pub fn mul(self, o: Dim) -> Dim {
        Dim {
            length: self.length + o.length,
            angle: self.angle + o.angle,
            mass: self.mass + o.mass,
            time: self.time + o.time,
        }
    }
    pub fn div(self, o: Dim) -> Dim {
        Dim {
            length: self.length - o.length,
            angle: self.angle - o.angle,
            mass: self.mass - o.mass,
            time: self.time - o.time,
        }
    }
    pub fn powi(self, n: i8) -> Dim {
        Dim {
            length: self.length * n,
            angle: self.angle * n,
            mass: self.mass * n,
            time: self.time * n,
        }
    }
    pub fn is_none(self) -> bool {
        self == Dim::NONE
    }
}

impl fmt::Display for Dim {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_none() {
            return write!(f, "dimensionless");
        }
        let mut parts = Vec::new();
        for (name, e) in [
            ("length", self.length),
            ("angle", self.angle),
            ("mass", self.mass),
            ("time", self.time),
        ] {
            match e {
                0 => {}
                1 => parts.push(name.to_string()),
                e => parts.push(format!("{name}^{e}")),
            }
        }
        write!(f, "{}", parts.join("·"))
    }
}

/// A unit symbol known to the expression language: its dimension and its factor to the
/// internal unit (mm, rad, kg, s).
#[derive(Debug, Clone, Copy)]
pub struct UnitDef {
    pub symbol: &'static str,
    pub dim: Dim,
    pub to_internal: f64,
}

const DEG: f64 = std::f64::consts::PI / 180.0;

/// Every unit symbol accepted in expressions.
pub const UNITS: &[UnitDef] = &[
    UnitDef {
        symbol: "mm",
        dim: Dim::LENGTH,
        to_internal: 1.0,
    },
    UnitDef {
        symbol: "cm",
        dim: Dim::LENGTH,
        to_internal: 10.0,
    },
    UnitDef {
        symbol: "m",
        dim: Dim::LENGTH,
        to_internal: 1000.0,
    },
    UnitDef {
        symbol: "um",
        dim: Dim::LENGTH,
        to_internal: 0.001,
    },
    UnitDef {
        symbol: "in",
        dim: Dim::LENGTH,
        to_internal: 25.4,
    },
    UnitDef {
        symbol: "ft",
        dim: Dim::LENGTH,
        to_internal: 304.8,
    },
    UnitDef {
        symbol: "mil",
        dim: Dim::LENGTH,
        to_internal: 0.0254,
    },
    UnitDef {
        symbol: "rad",
        dim: Dim::ANGLE,
        to_internal: 1.0,
    },
    UnitDef {
        symbol: "deg",
        dim: Dim::ANGLE,
        to_internal: DEG,
    },
    UnitDef {
        symbol: "kg",
        dim: Dim::MASS,
        to_internal: 1.0,
    },
    UnitDef {
        symbol: "g",
        dim: Dim::MASS,
        to_internal: 0.001,
    },
    UnitDef {
        symbol: "lb",
        dim: Dim::MASS,
        to_internal: 0.453_592_37,
    },
    UnitDef {
        symbol: "s",
        dim: Dim::TIME,
        to_internal: 1.0,
    },
    UnitDef {
        symbol: "min",
        dim: Dim::TIME,
        to_internal: 60.0,
    },
];

pub fn lookup_unit(symbol: &str) -> Option<&'static UnitDef> {
    UNITS.iter().find(|u| u.symbol == symbol)
}

/// The length unit a document shows values in, and in which bare numbers typed into a
/// length field are interpreted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum LengthUnit {
    #[default]
    Millimetre,
    Centimetre,
    Metre,
    Inch,
    Foot,
}

impl LengthUnit {
    pub fn symbol(self) -> &'static str {
        match self {
            LengthUnit::Millimetre => "mm",
            LengthUnit::Centimetre => "cm",
            LengthUnit::Metre => "m",
            LengthUnit::Inch => "in",
            LengthUnit::Foot => "ft",
        }
    }
    /// Millimetres per one of this unit.
    pub fn factor(self) -> f64 {
        lookup_unit(self.symbol())
            .map(|u| u.to_internal)
            .unwrap_or(1.0)
    }
    pub const ALL: [LengthUnit; 5] = [
        LengthUnit::Millimetre,
        LengthUnit::Centimetre,
        LengthUnit::Metre,
        LengthUnit::Inch,
        LengthUnit::Foot,
    ];
}

/// A value with its dimension, held in internal units.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Quantity {
    pub value: f64,
    pub dim: Dim,
}

impl Quantity {
    pub fn new(value: f64, dim: Dim) -> Self {
        Self { value, dim }
    }
    pub fn scalar(value: f64) -> Self {
        Self {
            value,
            dim: Dim::NONE,
        }
    }
    pub fn length_mm(value: f64) -> Self {
        Self {
            value,
            dim: Dim::LENGTH,
        }
    }
    pub fn angle_rad(value: f64) -> Self {
        Self {
            value,
            dim: Dim::ANGLE,
        }
    }

    /// Formats the value for display in the document's units.
    pub fn display(&self, length: LengthUnit) -> String {
        if self.dim == Dim::LENGTH {
            format!("{} {}", trim(self.value / length.factor()), length.symbol())
        } else if self.dim == Dim::ANGLE {
            format!("{} deg", trim(self.value / DEG))
        } else if self.dim == Dim::AREA {
            format!(
                "{} {}²",
                trim(self.value / length.factor().powi(2)),
                length.symbol()
            )
        } else if self.dim == Dim::VOLUME {
            format!(
                "{} {}³",
                trim(self.value / length.factor().powi(3)),
                length.symbol()
            )
        } else if self.dim == Dim::MASS {
            format!("{} kg", trim(self.value))
        } else if self.dim.is_none() {
            trim(self.value)
        } else {
            format!("{} [{}]", trim(self.value), self.dim)
        }
    }
}

/// Up to six significant decimals, without trailing zeros.
pub fn trim(v: f64) -> String {
    if !v.is_finite() {
        return format!("{v}");
    }
    let s = format!("{v:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" {
        "0".to_string()
    } else {
        s.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dims_compose() {
        assert_eq!(Dim::LENGTH.mul(Dim::LENGTH), Dim::AREA);
        assert_eq!(Dim::VOLUME.div(Dim::LENGTH), Dim::AREA);
        assert_eq!(Dim::LENGTH.powi(3), Dim::VOLUME);
    }

    #[test]
    fn display_in_document_units() {
        assert_eq!(Quantity::length_mm(25.4).display(LengthUnit::Inch), "1 in");
        assert_eq!(
            Quantity::angle_rad(std::f64::consts::FRAC_PI_2).display(LengthUnit::Millimetre),
            "90 deg"
        );
        assert_eq!(
            Quantity::length_mm(12.5).display(LengthUnit::Millimetre),
            "12.5 mm"
        );
    }
}
