//! Exact-ratio resampling between CD audio (44.1 kHz) and Opus (48 kHz).
//!
//! A windowed-sinc filter with one set of coefficients per output phase. Whole
//! seconds line up in both rates, so every second can be computed on its own
//! from its neighbours' samples with no drift and no seam.

pub(crate) const TAPS: usize = 64;
/// Input samples needed before and after the span being converted.
pub(crate) const BEFORE: usize = TAPS / 2 - 1;
pub(crate) const AFTER: usize = TAPS / 2;

pub(crate) struct Resampler {
    up: usize,
    down: usize,
    table: Vec<[f32; TAPS]>,
}

fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term, quarter) = (1.0, 1.0, x * x / 4.0);
    for k in 1..60 {
        term *= quarter / (k * k) as f64;
        sum += term;
        if term < sum * 1e-17 {
            break;
        }
    }
    sum
}

impl Resampler {
    pub(crate) fn new(from: usize, to: usize) -> Self {
        let gcd = {
            let (mut a, mut b) = (from, to);
            while b != 0 {
                (a, b) = (b, a % b);
            }
            a
        };
        let (up, down) = (to / gcd, from / gcd);
        // Centre the transition on the lower Nyquist frequency: flat to 20 kHz,
        // and anything folded back lands above 20 kHz.
        let cutoff = 0.5 * (to.min(from) as f64) / from as f64;
        let beta = 8.96; // about 90 dB of stop-band attenuation
        let half = TAPS as f64 / 2.0;
        let table = (0..up)
            .map(|phase| {
                let mut taps = [0f64; TAPS];
                for (k, tap) in taps.iter_mut().enumerate() {
                    let t = k as f64 - BEFORE as f64 - phase as f64 / up as f64;
                    let x = std::f64::consts::TAU * cutoff * t;
                    let sinc = if x.abs() < 1e-12 { 1.0 } else { x.sin() / x };
                    let edge = (1.0 - (t / half).powi(2)).max(0.0);
                    *tap = 2.0 * cutoff * sinc * bessel_i0(beta * edge.sqrt()) / bessel_i0(beta);
                }
                let gain: f64 = taps.iter().sum();
                taps.map(|tap| (tap / gain) as f32)
            })
            .collect();
        Self { up, down, table }
    }

    /// `input[BEFORE]` is the sample that coincides with `output[0]`.
    pub(crate) fn run(&self, input: &[f32], output: &mut [f32]) {
        for (n, sample) in output.iter_mut().enumerate() {
            let position = n * self.down;
            let start = position / self.up;
            let taps = &self.table[position % self.up];
            // Independent lanes let the compiler vectorise the sum.
            let mut lanes = [0f32; 8];
            for (x, h) in input[start..start + TAPS].chunks_exact(8).zip(taps.chunks_exact(8)) {
                for lane in 0..8 {
                    lanes[lane] += x[lane] * h[lane];
                }
            }
            *sample = lanes.iter().sum();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: f64, frequency: f64, first: i64, count: usize) -> Vec<f32> {
        (0..count)
            .map(|n| {
                let t = (first + n as i64) as f64 / rate;
                (0.5 * (std::f64::consts::TAU * frequency * t).sin()) as f32
            })
            .collect()
    }

    #[test]
    fn preserves_tones_across_the_audible_band_in_both_directions() {
        for (from, to) in [(44_100, 48_000), (48_000, 44_100)] {
            let resampler = Resampler::new(from, to);
            for frequency in [50.0, 440.0, 5_000.0, 15_000.0, 19_000.0] {
                let input = tone(from as f64, frequency, -(BEFORE as i64), from + BEFORE + AFTER);
                let mut output = vec![0.0; to];
                resampler.run(&input, &mut output);
                let expected = tone(to as f64, frequency, 0, to);
                let error: f64 = output.iter().zip(&expected).map(|(a, b)| f64::from(a - b).powi(2)).sum();
                let energy: f64 = expected.iter().map(|v| f64::from(*v).powi(2)).sum();
                assert!(error / energy < 1e-5, "{from}->{to} at {frequency} Hz: {}", error / energy);
            }
        }
    }

    #[test]
    fn whole_seconds_join_without_a_seam() {
        let resampler = Resampler::new(44_100, 48_000);
        let all = tone(44_100.0, 997.0, -(BEFORE as i64), 88_200 + BEFORE + AFTER);
        let mut whole = vec![0.0; 96_000];
        resampler.run(&all, &mut whole);
        let mut second = vec![0.0; 48_000];
        resampler.run(&all[44_100..], &mut second);
        assert_eq!(&whole[48_000..], &second[..]);
    }
}
