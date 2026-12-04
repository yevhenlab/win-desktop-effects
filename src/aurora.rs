use std::f64::consts::TAU;

use crate::snake_motion::{SnakeMotion, flow_noise, random};

pub const CURTAIN_COUNT: usize = 5;
const LINKS: usize = 36;
const NODES: usize = LINKS + 1;
// Match the spline subdivisions and soft glow geometry in aurora.hlsl.
const SURFACE_SUBDIVISIONS: usize = 2;
const GLOW_SUBDIVISIONS: usize = 3;
const VERTICAL_ROWS: usize = 5;
pub const CURTAIN_VERTICES: u32 =
    ((LINKS * (SURFACE_SUBDIVISIONS + GLOW_SUBDIVISIONS) + 1) * VERTICAL_ROWS * 6) as u32;

struct CurtainLayer {
    phase: f64,
    center: [f64; 3],
    length: f64,
    brightness: f64,
}

const LAYERS: [CurtainLayer; CURTAIN_COUNT] = [
    CurtainLayer {
        phase: 0.19,
        center: [-0.70, 0.65, 3.78],
        length: 3.80,
        brightness: 0.93,
    },
    CurtainLayer {
        phase: 0.43,
        center: [0.65, 0.93, 4.24],
        length: 3.50,
        brightness: 0.86,
    },
    CurtainLayer {
        phase: 0.67,
        center: [-1.57, 1.08, 4.68],
        length: 2.90,
        brightness: 0.78,
    },
    CurtainLayer {
        phase: 0.91,
        center: [1.54, 0.71, 4.48],
        length: 2.95,
        brightness: 0.78,
    },
    CurtainLayer {
        phase: 0.28,
        center: [0.08, 1.16, 4.91],
        length: 2.65,
        brightness: 0.73,
    },
];

#[repr(C)]
pub struct AuroraFrame {
    nodes: [[[f32; 4]; NODES]; CURTAIN_COUNT],
    curtains: [[f32; 4]; CURTAIN_COUNT],
}

impl AuroraFrame {
    pub fn at(time: f32) -> Self {
        let time = f64::from(time);
        let mut frame = Self {
            nodes: [[[0.0; 4]; NODES]; CURTAIN_COUNT],
            curtains: [[0.0; 4]; CURTAIN_COUNT],
        };
        for (slot, layer) in LAYERS.iter().enumerate() {
            let guest = slot == CURTAIN_COUNT - 1;
            let period = if guest { 103.0 } else { 88.0 };
            let clock = time / period + layer.phase;
            let cycle = clock.floor();
            let phase = clock - cycle;
            let seed = (slot as i64) * 379 + (cycle as i64) * 127;
            let fade_at = if guest { 0.51 } else { 0.68 };
            let fade_at = fade_at + (random(seed + 31) - 0.5) * 0.12;
            let opacity = layer.brightness
                * smoothstep(0.01, 0.12, phase)
                * (1.0 - smoothstep(fade_at, fade_at + 0.18, phase));
            if opacity <= 0.0 {
                continue;
            }

            let age = phase * period;
            let birth = time - age;
            let length = layer.length + random(seed + 4) * 0.48;
            let motion = curtain_motion(seed, length);
            frame.nodes[slot] = linked_curtain(time, birth, slot, seed, length, &motion);
            frame.curtains[slot] = [
                opacity as f32,
                random(seed + 7) as f32,
                (motion.wave_distance(age) / length) as f32,
                random(seed + 13) as f32,
            ];
        }
        frame
    }
}

fn curtain_motion(seed: i64, length: f64) -> SnakeMotion {
    SnakeMotion::new(
        (1.96 + random(seed + 21) * 0.53) * (length / 4.1).sqrt(),
        8.7 + random(seed + 26) * 3.4,
        random(seed + 17) * TAU,
        0.044 + random(seed + 24) * 0.016,
    )
}

fn linked_curtain(
    time: f64,
    birth: f64,
    slot: usize,
    seed: i64,
    length: f64,
    motion: &SnakeMotion,
) -> [[f32; 4]; NODES] {
    // Place each curtain once, around the pose it will have early in its visible life.
    let reference = birth + 17.0;
    let mut center = [0.0; 3];
    for node in relative_nodes(reference, birth, seed, length, motion) {
        for axis in 0..3 {
            center[axis] += node[axis] / NODES as f64;
        }
    }
    let [anchor_x, anchor_y, anchor_z] = LAYERS[slot].center;
    let age = time - birth;
    let elevation = anchor_y
        + (random(seed + 12) - 0.5) * 0.22
        + 0.40 * (flow_noise(age / 16.0, seed + 43) - 0.5);
    let displacement = travel_between(reference, time, birth, seed, motion);
    let head = [
        anchor_x + (random(seed + 28) - 0.5) * 0.98 - center[0] + displacement[0],
        elevation - center[1],
        anchor_z + (random(seed + 29) - 0.5) * 0.62 - center[2] + displacement[1],
    ];
    let nodes = relative_nodes(time, birth, seed, length, motion);
    let wave_fraction = motion.wave_distance(age) / length;
    let seed_phase = random(seed + 17) * TAU;
    std::array::from_fn(|index| {
        let [x, y, z] = nodes[index];
        let fraction = index as f64 / LINKS as f64;
        let fold = (6.9 * (fraction - wave_fraction) + seed_phase).sin();
        let billow = flow_noise(fraction * 1.8 - wave_fraction + age * 0.074, seed + 91) - 0.5;
        let reach = 0.76 + 0.14 * fold + 0.22 * billow;
        [
            (x + head[0]) as f32,
            (y + head[1]) as f32,
            (z + head[2]) as f32,
            reach as f32,
        ]
    })
}

fn relative_nodes(
    time: f64,
    birth: f64,
    seed: i64,
    length: f64,
    motion: &SnakeMotion,
) -> [[f64; 3]; NODES] {
    let (heading_z, heading_x) = route_heading(time, birth, seed).sin_cos();
    let age = time - birth;
    let tilt = 0.48 + 0.30 * flow_noise(age * 0.082, seed + 47);
    let (lift, depth) = tilt.sin_cos();
    motion
        .varied_body(age, length / LINKS as f64, seed)
        .map(|[x, side]| {
            [
                x * heading_x - side * depth * heading_z,
                -side * lift,
                x * heading_z + side * depth * heading_x,
            ]
        })
}

fn axis_angle(time: f64) -> f64 {
    // Rotate the horizontal local X axis. The vertical axis stays upright, as in the gizmo.
    let position = time / 110.0;
    let cell = position.floor();
    let fraction = position - cell;
    let weight = fraction * fraction * (3.0 - 2.0 * fraction);
    let a = random(cell as i64 + 101);
    let b = random(cell as i64 + 102);
    let variation = a + (b - a) * weight;
    let heading =
        -0.90 + time * 0.0175 + 0.22 * (time * 0.029 + 0.15).sin() + 0.31 * (variation - 0.5);
    // Spend more of the turn near the depth axis, easing through the side-on directions.
    heading + 0.42 * (2.0 * heading).sin()
}

fn route_heading(time: f64, birth: f64, seed: i64) -> f64 {
    let age = time - birth;
    let period = 15.0 + 8.0 * random(seed + 132);
    let offset = random(seed + 134);
    // Keep the slow overall heading, with independent turns and glides for each curtain.
    let drift = flow_noise(age / period + offset, seed + 135) - 0.5;
    let arc = (TAU * (age / (period * 1.7) + offset)).sin();
    axis_angle(time) + 0.92 * drift + 0.20 * arc
}

fn forward(time: f64, birth: f64, seed: i64, motion: &SnakeMotion) -> [f64; 2] {
    let (depth, x) = route_heading(time, birth, seed).sin_cos();
    let speed = motion.forward_speed(time - birth);
    [x * speed, depth * speed]
}

fn travel_between(start: f64, end: f64, birth: f64, seed: i64, motion: &SnakeMotion) -> [f64; 2] {
    if start > end {
        return travel_between(end, start, birth, seed, motion).map(|component| -component);
    }
    // Integrate the positive local X velocity on fixed, one-second knots. Linear velocity
    // interpolation keeps travel continuous across knots and avoids a loop or a snap back.
    let mut displacement = [0.0; 2];
    let mut cell = start.floor();
    let mut before = forward(cell, birth, seed, motion);
    while cell < end {
        let after = forward(cell + 1.0, birth, seed, motion);
        let left = (start - cell).max(0.0);
        let right = (end - cell).min(1.0);
        let width = right - left;
        let middle = (left + right) * 0.5;
        for axis in 0..2 {
            displacement[axis] += (before[axis] + (after[axis] - before[axis]) * middle) * width;
        }
        cell += 1.0;
        before = after;
    }
    displacement
}

fn smoothstep(low: f64, high: f64, value: f64) -> f64 {
    let x = ((value - low) / (high - low)).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advances_along_positive_local_x_as_the_axis_turns() {
        let mut depth_directions = [false; 2];
        let mut depth_major = 0;
        let motion = curtain_motion(3, 4.1);
        for tick in 0..4800 {
            let time = f64::from(tick) * 0.20;
            let birth = (time / 45.0).floor() * 45.0 - 10.0;
            let velocity = forward(time, birth, 3, &motion);
            let speed = motion.forward_speed(time - birth);
            let before = linked_curtain(time, birth, 0, 3, 4.1, &motion)[0];
            let after = linked_curtain(time + 0.02, birth, 0, 3, 4.1, &motion)[0];
            let dx = f64::from(after[0] - before[0]);
            let dz = f64::from(after[2] - before[2]);
            assert!(dx * velocity[0] + dz * velocity[1] > 0.0);
            assert!((axis_angle(time + 1.0) - axis_angle(time)).abs() < 3.0_f64.to_radians());
            depth_directions[0] |= velocity[1] < -speed * 0.85;
            depth_directions[1] |= velocity[1] > speed * 0.85;
            depth_major += usize::from(velocity[1].abs() > velocity[0].abs());
        }
        assert_eq!(depth_directions, [true, true]);
        assert!(depth_major > 3200);
    }

    #[test]
    fn traveling_bends_preserve_length_between_links() {
        for (length, seed) in [(3.85, 1), (4.12, 127), (4.40, 379)] {
            let motion = curtain_motion(seed, length);
            for tick in 0..160 {
                let nodes = linked_curtain(f64::from(tick) * 0.39, -18.0, 0, seed, length, &motion);
                for pair in nodes.windows(2) {
                    let squared: f64 = (0..3)
                        .map(|axis| f64::from(pair[1][axis] - pair[0][axis]).powi(2))
                        .sum();
                    assert!((squared.sqrt() - length / LINKS as f64).abs() < 0.000_01);
                }
            }
        }
    }

    #[test]
    fn the_near_end_projects_larger_on_approach_and_retreat() {
        for (time, slot, approach) in [(0.0, 0, true), (105.0, 1, false)] {
            let frame = AuroraFrame::at(time);
            assert!(frame.curtains[slot][0] > 0.0);
            let mut ends = [frame.nodes[slot][0], frame.nodes[slot][LINKS]];
            if !approach {
                ends.swap(0, 1);
            }
            let [near, far] = ends;
            assert!(near[2] < far[2]);
            assert!(near[3] / near[2] > 1.4 * far[3] / far[2]);
        }
    }

    #[test]
    fn the_crest_moves_toward_negative_local_x_as_the_head_advances() {
        let length = 4.1;
        let wavelength = 2.17;
        let period = 10.2;
        let motion = SnakeMotion::new(wavelength, period, std::f64::consts::FRAC_PI_2, 0.065);
        let delay = length / LINKS as f64 * period / wavelength;
        for birth in [0.0, 50.0, 155.0, 305.0] {
            let sample = |index: usize| {
                let time = birth + index as f64 * delay;
                let nodes = linked_curtain(time, birth, 0, 3, length, &motion);
                let first = index - 4;
                let last = index + 4;
                let crest = nodes[first..=last]
                    .iter()
                    .min_by(|a, b| a[1].total_cmp(&b[1]))
                    .unwrap();
                assert!(crest[1] < nodes[first][1] && crest[1] < nodes[last][1]);
                (nodes[0], *crest)
            };
            let (mut head, mut crest) = sample(5);
            for index in [10, 15, 20, 25, 30] {
                let (next, next_crest) = sample(index);
                let (z_axis, x_axis) =
                    route_heading(birth + (index as f64 - 2.5) * delay, birth, 3).sin_cos();
                let step = |from: [f32; 4], to: [f32; 4]| {
                    x_axis * f64::from(to[0] - from[0]) + z_axis * f64::from(to[2] - from[2])
                };
                assert!(step(head, next) > 0.0);
                assert!(step(crest, next_crest) < 0.0);
                head = next;
                crest = next_crest;
            }
        }
    }

    #[test]
    fn the_same_curtain_widens_and_draws_in_smoothly() {
        let motion = curtain_motion(3, 4.1);
        let (mut narrowest, mut widest) = (f64::INFINITY, 0.0_f64);
        let (mut shortest, mut longest) = (f64::INFINITY, 0.0_f64);
        let mut previous = motion.varied_body::<NODES>(0.0, 4.1 / LINKS as f64, 3);
        for tick in 1..2700 {
            let body = motion.varied_body::<NODES>(f64::from(tick) / 60.0, 4.1 / LINKS as f64, 3);
            let (low, high) = body
                .iter()
                .fold((0.0_f64, 0.0_f64), |(low, high), &[_, side]| {
                    (low.min(side), high.max(side))
                });
            narrowest = narrowest.min(high - low);
            widest = widest.max(high - low);
            shortest = shortest.min(-body[LINKS][0]);
            longest = longest.max(-body[LINKS][0]);
            for ([x, side], [last_x, last_side]) in body.into_iter().zip(previous) {
                assert!((x - last_x).hypot(side - last_side) < 0.012);
            }
            previous = body;
        }
        assert!(widest > narrowest * 1.70);
        assert!(longest > shortest + 0.12);
    }

    #[test]
    fn overlapping_curtains_have_separate_curving_routes() {
        let mut most = 0;
        for time in 0..520 {
            let frame = AuroraFrame::at(time as f32);
            let visible = frame
                .curtains
                .iter()
                .filter(|curtain| curtain[0] > 0.20)
                .count();
            assert!(visible >= 2);
            most = most.max(visible);
        }
        assert_eq!(most, CURTAIN_COUNT);

        let mut min_gap = f64::INFINITY;
        let mut max_gap = f64::NEG_INFINITY;
        for age in 0..48 {
            let time = f64::from(age);
            let gap = route_heading(time, 0.0, 0) - route_heading(time, 0.0, 379);
            min_gap = min_gap.min(gap);
            max_gap = max_gap.max(gap);
        }
        assert!(max_gap - min_gap > 25.0_f64.to_radians());
    }
}
