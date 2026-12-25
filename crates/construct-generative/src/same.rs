//! Powers, logarithms and angles that come out the same, to the last bit, on every computer.
//!
//! Those of the standard library are the system's own: Windows and Linux round them differently, and so does one system on
//! another processor. A search takes hundreds of steps, each from the last, and a last bit is enough to end at another design:
//! as good, but not the one a colleague gets from the same file. So all that a search is worked out with uses these.

pub(crate) trait Same: Sized {
    fn same_ln(self) -> Self;
    fn same_log2(self) -> Self;
    fn same_sin(self) -> Self;
    fn same_cos(self) -> Self;
    fn same_tan(self) -> Self;
    fn same_acos(self) -> Self;
    fn same_cbrt(self) -> Self;
    fn same_tanh(self) -> Self;
    fn same_powf(self, by: Self) -> Self;
    fn same_atan2(self, by: Self) -> Self;
    fn same_hypot(self, by: Self) -> Self;
}

impl Same for f64 {
    fn same_ln(self) -> Self {
        libm::log(self)
    }
    fn same_log2(self) -> Self {
        libm::log2(self)
    }
    fn same_sin(self) -> Self {
        libm::sin(self)
    }
    fn same_cos(self) -> Self {
        libm::cos(self)
    }
    fn same_tan(self) -> Self {
        libm::tan(self)
    }
    fn same_acos(self) -> Self {
        libm::acos(self)
    }
    fn same_cbrt(self) -> Self {
        libm::cbrt(self)
    }
    fn same_tanh(self) -> Self {
        libm::tanh(self)
    }
    fn same_powf(self, by: Self) -> Self {
        libm::pow(self, by)
    }
    fn same_atan2(self, by: Self) -> Self {
        libm::atan2(self, by)
    }
    fn same_hypot(self, by: Self) -> Self {
        libm::hypot(self, by)
    }
}

impl Same for f32 {
    fn same_ln(self) -> Self {
        libm::logf(self)
    }
    fn same_log2(self) -> Self {
        libm::log2f(self)
    }
    fn same_sin(self) -> Self {
        libm::sinf(self)
    }
    fn same_cos(self) -> Self {
        libm::cosf(self)
    }
    fn same_tan(self) -> Self {
        libm::tanf(self)
    }
    fn same_acos(self) -> Self {
        libm::acosf(self)
    }
    fn same_cbrt(self) -> Self {
        libm::cbrtf(self)
    }
    fn same_tanh(self) -> Self {
        libm::tanhf(self)
    }
    fn same_powf(self, by: Self) -> Self {
        libm::powf(self, by)
    }
    fn same_atan2(self, by: Self) -> Self {
        libm::atan2f(self, by)
    }
    fn same_hypot(self, by: Self) -> Self {
        libm::hypotf(self, by)
    }
}

#[cfg(test)]
mod tests {
    use super::Same;

    /// The bits of many values, put together in one number that was written down once: any computer has to find it again.
    #[test]
    fn they_are_the_same_on_every_computer() {
        let mut sum = 0u64;
        let mut add = |v: f64| sum = (sum.rotate_left(7) ^ v.to_bits()).wrapping_mul(0x100000001b3);
        for i in 1..2000 {
            let x = f64::from(i) * 0.00137;
            [x.same_ln(), x.same_log2(), x.same_sin(), x.same_cos(), x.same_tan(), (x / 3.0).same_acos(), x.same_cbrt(), x.same_tanh(), x.same_powf(7.3), x.same_powf(0.125), x.same_atan2(0.7), x.same_hypot(0.7)].into_iter().for_each(&mut add);
            let x = x as f32;
            [x.same_sin(), x.same_cos(), x.same_tan(), x.same_powf(3.3), x.same_hypot(0.7)].into_iter().for_each(|v| add(f64::from(v)));
            // and they are what they are called
            let x = f64::from(x);
            assert!((x.same_powf(7.3) / x.powf(7.3) - 1.0).abs() < 1e-13 && (x.same_tanh() - x.tanh()).abs() < 1e-15 && (x.same_ln() - x.ln()).abs() < 1e-14);
        }
        assert_eq!(sum, 1531250260905752109);
    }
}
