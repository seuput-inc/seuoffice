//! One turn of circle vertices, in the same arithmetic as JavaScript.
//! The unrounded points of rings, stars and gears are observable. Even
//! otherwise equivalent system math libraries can move a point by one ULP.
//! The host reports whether its trig functions fuse multiply-add operations.
//! For native renderers use the convention of the matching Node target.
use serde_json::Value;
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, TAU};

#[derive(Clone, Copy)]
pub(crate) struct Circle {
    fused: bool,
}
impl Circle {
    pub fn new(probe: &Value) -> Self {
        Self {
            fused: probe.as_bool().unwrap_or(cfg!(target_arch = "aarch64")),
        }
    }
    fn madd(self, a: f64, b: f64, c: f64) -> f64 {
        if self.fused {
            a.mul_add(b, c)
        } else {
            a * b + c
        }
    }

    pub fn point(self, angle: f64) -> [f64; 2] {
        if !angle.is_finite() || angle.abs() > TAU {
            return [libm::cos(angle), libm::sin(angle)];
        }
        // Use an integral quarter-turn and retain the low part of the
        // remainder. No large-angle range reduction is needed for a unit ring.
        let a = angle.abs();
        let quarter = if a <= FRAC_PI_4 {
            0.
        } else {
            (a / FRAC_PI_2).round()
        };
        let coarse = a - quarter * FRAC_PI_2;
        let fine = quarter * (-6.123233995736766e-17);
        let x = coarse + fine;
        let residual = (coarse - x) + fine;
        let z = x * x;
        // Odd/even minimax polynomials on [-pi/4, pi/4]. Coefficients are
        // the conventional fdlibm sine and cosine series, in ascending powers.
        let eval = |coeff: [f64; 6]| coeff.into_iter().rev().fold(0., |v, c| self.madd(v, z, c));
        let sin_terms = [
            -0.16666666666666632,
            0.00833333333332249,
            -0.0001984126982985795,
            2.7557313707070068e-6,
            -2.5050760253406863e-8,
            1.58969099521155e-10,
        ];
        let cos_terms = [
            0.0416666666666666,
            -0.001388888888887411,
            2.480158728947673e-5,
            -2.7557314351390663e-7,
            2.087572321298175e-9,
            -1.1359647557788195e-11,
        ];
        let cube = x * z;
        let s = if quarter == 0. {
            self.madd(cube, eval(sin_terms), x)
        } else {
            let [linear, a, b, c, d, e] = sin_terms;
            let high = eval([a, b, c, d, e, 0.]);
            let correction = self.madd(-cube, high, 0.5 * residual);
            x - self.madd(-cube, linear, self.madd(z, correction, -residual))
        };
        // Split the leading cosine terms to keep subtraction exact.
        let anchor = if x.abs() <= 0.3 {
            0.
        } else if x.abs() > 0.78125 {
            0.28125
        } else {
            f64::from_bits((x.abs() * 0.25).to_bits() & 0xffff_ffff_0000_0000)
        };
        let correction = self.madd(z, z * eval(cos_terms), -x * residual);
        let c = (1. - anchor) - ((0.5 * z - anchor) - correction);
        let [cx, sy] = match quarter as u8 {
            1 => [-s, c],
            2 => [-c, -s],
            3 => [s, -c],
            _ => [c, s],
        };
        [cx, if angle.is_sign_negative() { -sy } else { sy }]
    }
}
