use std::f64::consts::TAU;

const SWEEP_PER_WAVELENGTH: f64 = 0.082 / (8.5 * 0.085);
const SPEED_VARIATION: f64 = 0.038 / 0.148;
const CRUISE_PHASE_PER_WAVE: f64 = 0.93 * 2.45;

pub struct SnakeMotion {
    wavelength: f64,
    period: f64,
    phase: f64,
    mean_speed: f64,
}

impl SnakeMotion {
    pub const fn new(wavelength: f64, period: f64, phase: f64, mean_speed: f64) -> Self {
        Self {
            wavelength,
            period,
            phase,
            mean_speed,
        }
    }

    pub fn wave_distance(&self, age: f64) -> f64 {
        age * self.wavelength / self.period
    }

    pub fn forward_speed(&self, age: f64) -> f64 {
        self.mean_speed
            * (1.0 + SPEED_VARIATION * (age * CRUISE_PHASE_PER_WAVE / self.period).cos())
    }

    fn sweep_at(&self, age: f64, distance: f64) -> f64 {
        let phase = self.phase + TAU * (distance / self.wavelength - age / self.period);
        self.wavelength * SWEEP_PER_WAVELENGTH * phase.sin()
    }

    pub fn varied_body<const N: usize>(
        &self,
        age: f64,
        link_length: f64,
        seed: i64,
    ) -> [[f64; 2]; N] {
        let clock = age / self.period;
        let breeze = flow_noise(clock * 0.91, seed + 51);
        let swell_period = 0.98 + 0.73 * random(seed + 52);
        let swell_phase =
            clock / swell_period + random(seed + 53) + 0.31 * flow_noise(clock * 0.44, seed + 55);
        let swell = 0.5 + 0.5 * (TAU * swell_phase).sin();
        let gust = breeze * 0.22 + swell * 0.78;
        let ripple_length = 0.61 + 0.24 * random(seed + 65);
        let ripple_period = 0.60 + 0.29 * random(seed + 68);
        let ripple_offset = random(seed + 71);
        linked_body(link_length, |distance| {
            let location = distance / self.wavelength;
            let traveling = location - clock;
            // Each part of the body swells separately as the bends move toward the tail.
            let fold = flow_noise(traveling * 0.69 + clock * 0.33, seed + 54);
            let width = 0.28 + 0.79 * gust + 0.28 * fold;
            let phase_shift = 0.23 * (flow_noise(traveling * 0.46 + clock * 0.63, seed + 57) - 0.5);
            let ripple =
                (TAU * (location / ripple_length - clock / ripple_period + ripple_offset)).sin();
            width * self.sweep_at(age, distance + self.wavelength * phase_shift)
                + self.wavelength * (0.004 + 0.006 * gust) * ripple
        })
    }
}

fn linked_body<const N: usize>(link_length: f64, sweep: impl Fn(f64) -> f64) -> [[f64; 2]; N] {
    let mut x = 0.0;
    let mut previous_side = sweep(0.0);
    let mut side = previous_side;
    std::array::from_fn(|index| {
        let requested = sweep(index as f64 * link_length);
        // A passing bend changes the longitudinal span while preserving each link's length.
        if index != 0 {
            let slope = (requested - previous_side) / link_length;
            let magnitude = slope.abs();
            // Ease steep folds toward a finite slope. The limiter joins with a continuous first derivative.
            let excess = magnitude - 0.82;
            let limited = if excess > 0.0 {
                0.82 + 0.15 * excess / (0.15 + excess)
            } else {
                magnitude
            };
            side += link_length * limited.copysign(slope);
            x -= link_length * (1.0 - limited * limited).sqrt();
        }
        previous_side = requested;
        [x, side]
    })
}

pub fn flow_noise(position: f64, seed: i64) -> f64 {
    let cell = position.floor();
    let t = position - cell;
    let blend = t.powi(3) * (t * (t * 6.0 - 15.0) + 10.0);
    let seed = seed.wrapping_add((cell as i64).wrapping_mul(977));
    let a = random(seed);
    let b = random(seed.wrapping_add(977));
    a + (b - a) * blend
}

pub fn random(seed: i64) -> f64 {
    let mut bits = (seed as u32)
        .wrapping_mul(0x9e37_79b9)
        .wrapping_add(0x68bc_21eb);
    bits ^= bits >> 16;
    bits = bits.wrapping_mul(0x7feb_352d);
    bits ^= bits >> 15;
    f64::from(bits) / 4_294_967_296.0
}
