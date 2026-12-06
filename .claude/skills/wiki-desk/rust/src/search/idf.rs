// The fdlibm logarithm used by V8 retains the last bit of the TypeScript BM25 score.
// Copyright (C) 1993 by Sun Microsystems, Inc. All rights reserved.
// Developed at SunPro, a Sun Microsystems, Inc. business.
// Permission to use, copy, modify, and distribute this software is freely
// granted, provided that this notice is preserved.

const LN2_HIGH: f64 = f64::from_bits(0x3fe6_2e42_fee0_0000);
const LN2_LOW: f64 = f64::from_bits(0x3dea_39ef_3579_3c76);
const SERIES: [f64; 7] = [
    f64::from_bits(0x3fe5_5555_5555_5593),
    f64::from_bits(0x3fd9_9999_9997_fa04),
    f64::from_bits(0x3fd2_4924_9422_9359),
    f64::from_bits(0x3fcc_71c5_1d8e_78af),
    f64::from_bits(0x3fc7_4664_96cb_03de),
    f64::from_bits(0x3fc3_9a09_d078_c69f),
    f64::from_bits(0x3fc2_f112_df3e_5244),
];

// Node's AArch64 V8 build contracts these operations to fused instructions.
#[inline]
fn multiply_add(a: f64, b: f64, c: f64) -> f64 {
    if cfg!(target_arch = "aarch64") {
        a.mul_add(b, c)
    } else {
        a * b + c
    }
}

/// Logarithm for BM25's finite argument at or above one.
fn log(x: f64) -> f64 {
    debug_assert!(x >= 1.0 && x.is_finite());
    let bits = x.to_bits();
    let high = (bits >> 32) as u32;
    let fraction = (high & 0x000f_ffff) as i32;
    // Reduce x by a power of two to a mantissa near one.
    let shift = (fraction + 0x0009_5f64) & 0x0010_0000;
    let exponent = (high >> 20) as i32 - 1023 + (shift >> 20);
    let mantissa =
        f64::from_bits(bits & 0x000f_ffff_ffff_ffff | (((0x3ff0_0000 ^ shift) as u64) << 32));
    let f = mantissa - 1.0;
    let k = f64::from(exponent);
    if (fraction + 2) & 0x000f_ffff < 3 {
        if f == 0.0 {
            return multiply_add(k, LN2_HIGH, k * LN2_LOW);
        }
        let remainder = f * f * multiply_add(-f, 1.0 / 3.0, 0.5);
        return restore_exponent(f, remainder, k);
    }
    let s = f / (2.0 + f);
    let z = s * s;
    let w = z * z;
    let [a, b, c, d, e, g, h] = SERIES;
    let odd = multiply_add(w, multiply_add(w, multiply_add(w, h, e), c), a);
    let even = multiply_add(w, multiply_add(w, g, d), b);
    let remainder = multiply_add(w, even, z * odd);
    if (fraction - 0x6147a) | (0x6b851 - fraction) > 0 {
        let half_square = 0.5 * f * f;
        let correction = s * (half_square + remainder);
        if exponent == 0 {
            f - (half_square - correction)
        } else {
            let correction = multiply_add(k, LN2_LOW, correction);
            multiply_add(k, LN2_HIGH, -((half_square - correction) - f))
        }
    } else {
        restore_exponent(f, s * (f - remainder), k)
    }
}

fn restore_exponent(f: f64, correction: f64, exponent: f64) -> f64 {
    if exponent == 0.0 {
        f - correction
    } else {
        let correction = multiply_add(-exponent, LN2_LOW, correction);
        multiply_add(exponent, LN2_HIGH, -(correction - f))
    }
}

pub(super) fn weight(documents: usize, frequency: usize) -> f64 {
    const SMOOTHING: f64 = 0.5;
    log(1.0 + ((documents - frequency) as f64 + SMOOTHING) / (frequency as f64 + SMOOTHING))
}
