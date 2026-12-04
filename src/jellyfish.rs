use std::{
    f32::consts::{FRAC_PI_2, TAU},
    sync::LazyLock,
};

const NEAR_COUNT: usize = 3;
const FAR_COUNT: usize = 9;
const TENTACLES: usize = 18;
const STRANDS: usize = TENTACLES + 4;
const SEGMENTS: usize = 32;
const KNOTS: usize = SEGMENTS + 1;
const FAR_TENTACLES: usize = 9;
const FAR_STRANDS: usize = FAR_TENTACLES + 3;
const FAR_SEGMENTS: usize = 14;
const FAR_KNOTS: usize = FAR_SEGMENTS + 1;
const NEAR_SLICES: usize = 48;
const NEAR_RINGS: usize = 16;
const FAR_SLICES: usize = 28;
const FAR_RINGS: usize = 10;
const CURVE_SUBDIVISIONS: usize = 2;
// The geometry layout and subdivision counts also appear in jellyfish.hlsl.
pub const JELLYFISH_VERTICES: u32 = ((FAR_COUNT
    * (1 + FAR_SLICES * FAR_RINGS + FAR_STRANDS * FAR_SEGMENTS * CURVE_SUBDIVISIONS)
    + NEAR_COUNT * (1 + NEAR_SLICES * NEAR_RINGS + STRANDS * SEGMENTS * CURVE_SUBDIVISIONS))
    * 6) as u32;
const FOCAL_LENGTH: f32 = 1.95;
const STEPS_PER_SECOND: i64 = 240;
const STEP: f32 = 1.0 / STEPS_PER_SECOND as f32;
const WARMUP_STEPS: i64 = STEPS_PER_SECOND;
// Apparent downward weight in the scene's water, in world units per second squared.
const GRAVITY: f32 = 0.94;
const CENTER_PULL: f32 = 0.25 * GRAVITY;
const DRAG_FACTOR: f32 = 0.992;

static DISTANT_BELL: LazyLock<BellMesh> = LazyLock::new(|| BellMesh::new(FAR_SLICES, FAR_RINGS));
static NEAR_BELL: LazyLock<BellMesh> = LazyLock::new(|| BellMesh::new(NEAR_SLICES, NEAR_RINGS));

struct BellMesh {
    slices: Vec<[f32; 4]>,
    rings: Vec<[f32; 4]>,
}

impl BellMesh {
    fn new(slices: usize, rings: usize) -> Self {
        Self {
            slices: (0..slices)
                .map(|index| {
                    let angle = TAU * index as f32 / slices as f32;
                    let (sin, cos) = angle.sin_cos();
                    [
                        cos,
                        sin,
                        0.031 * (angle + 0.42).cos(),
                        0.022 * (angle * 8.0).sin(),
                    ]
                })
                .collect(),
            rings: (1..=rings)
                .map(|index| {
                    let r = index as f32 / rings as f32;
                    let (sin, cos) = (r * FRAC_PI_2).sin_cos();
                    [r, sin, cos, r.powi(4)]
                })
                .collect(),
        }
    }
}

#[repr(C)]
pub struct JellyFrame {
    distant_strands: [[[[f32; 4]; FAR_KNOTS]; FAR_STRANDS]; FAR_COUNT],
    near_strands: [[[[f32; 4]; KNOTS]; STRANDS]; NEAR_COUNT],
    poses: [[[f32; 4]; 4]; FAR_COUNT + NEAR_COUNT],
}

const _: () = assert!(std::mem::size_of::<JellyFrame>() <= 64 * 1024);

pub struct JellyScene {
    aspect: f32,
    tick: i64,
    distant: [SwimmingFish<FAR_STRANDS, FAR_KNOTS>; FAR_COUNT],
    near: [SwimmingFish<STRANDS, KNOTS>; NEAR_COUNT],
}

impl JellyScene {
    pub fn new(time: f32, aspect: f32) -> Self {
        let tick = Self::target_tick(time) - WARMUP_STEPS;
        let initial = tick as f32 * STEP;
        Self {
            aspect,
            tick,
            distant: std::array::from_fn(|fish| {
                SwimmingFish::new(Swimmer::distant(fish), FAR_TENTACLES, initial, aspect)
            }),
            near: std::array::from_fn(|fish| {
                SwimmingFish::new(Swimmer::near(fish), TENTACLES, initial, aspect)
            }),
        }
    }

    pub fn frame_at(&mut self, time: f32) -> JellyFrame {
        let tick = Self::target_tick(time);
        if tick < self.tick || tick - self.tick > 2 * STEPS_PER_SECOND {
            *self = Self::new(time, self.aspect);
        }
        while self.tick < tick {
            self.tick += 1;
            let instant = self.tick as f32 * STEP;
            for fish in &mut self.distant {
                fish.advance(instant, self.aspect, &DISTANT_BELL);
            }
            for fish in &mut self.near {
                fish.advance(instant, self.aspect, &NEAR_BELL);
            }
        }
        let fractional_tick = f64::from(time) * STEPS_PER_SECOND as f64;
        let progress = (fractional_tick - (self.tick - 1) as f64).clamp(0.0, 1.0) as f32;
        let mut frame = JellyFrame {
            distant_strands: [[[[0.0; 4]; FAR_KNOTS]; FAR_STRANDS]; FAR_COUNT],
            near_strands: [[[[0.0; 4]; KNOTS]; STRANDS]; NEAR_COUNT],
            poses: [[[0.0; 4]; 4]; FAR_COUNT + NEAR_COUNT],
        };
        for (index, fish) in self.distant.iter().enumerate() {
            frame.poses[index] = fish.write_geometry(
                time,
                self.aspect,
                progress,
                &mut frame.distant_strands[index],
            );
        }
        for (index, fish) in self.near.iter().enumerate() {
            frame.poses[FAR_COUNT + index] =
                fish.write_geometry(time, self.aspect, progress, &mut frame.near_strands[index]);
        }
        frame
    }

    fn target_tick(time: f32) -> i64 {
        (f64::from(time) * STEPS_PER_SECOND as f64).ceil() as i64
    }
}

struct SwimmingFish<const S: usize, const N: usize> {
    swimmer: Swimmer,
    profile: [f32; 4],
    strands: [Strand<N>; S],
}

impl<const S: usize, const N: usize> SwimmingFish<S, N> {
    fn new(swimmer: Swimmer, tentacles: usize, time: f32, aspect: f32) -> Self {
        let profile = swimmer.form.profile();
        let pose = swimmer.at(time, aspect);
        let strands = std::array::from_fn(|index| {
            let (length, angle, oral_arm) = swimmer.strand(index, tentacles, S);
            let (sin, cos) = angle.sin_cos();
            let radial = [cos, sin];
            let root = pose.attachment(angle, radial, oral_arm, profile);
            Strand {
                angle,
                radial,
                oral_arm,
                chain: Chain::new(root, length * pose.size / (N - 1) as f32),
            }
        });
        Self {
            swimmer,
            profile,
            strands,
        }
    }

    fn advance(&mut self, time: f32, aspect: f32, mesh: &BellMesh) {
        let pose = self.swimmer.at(time, aspect);
        let center = pose.bell_center(self.profile, mesh);
        for strand in &mut self.strands {
            if self.swimmer.form != BellForm::Spotted || strand.oral_arm {
                let root =
                    pose.attachment(strand.angle, strand.radial, strand.oral_arm, self.profile);
                strand.chain.advance(root, Some(center));
            }
        }
    }

    fn write_geometry(
        &self,
        time: f32,
        aspect: f32,
        progress: f32,
        strands: &mut [[[f32; 4]; N]; S],
    ) -> [[f32; 4]; 4] {
        let pose = self.swimmer.at(time, aspect);
        for (strand, output) in self.strands.iter().zip(strands.iter_mut()) {
            *output = strand.chain.points(progress);
            let [x, y, z] =
                pose.attachment(strand.angle, strand.radial, strand.oral_arm, self.profile);
            output[0] = [x, y, z, 0.0];
        }
        let [x, y, z] = pose.center;
        [
            [x, y, z, pose.size],
            [pose.cycle, pose.squeeze, pose.pitch, pose.roll],
            self.profile,
            [self.swimmer.form as u8 as f32, 0.0, 0.0, 0.0],
        ]
    }
}

struct Strand<const N: usize> {
    angle: f32,
    radial: [f32; 2],
    oral_arm: bool,
    chain: Chain<N>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum BellForm {
    Veil,
    Saucer,
    Nettle,
    Spotted,
}

impl BellForm {
    fn profile(self) -> [f32; 4] {
        // Open radius, crown height, radial contraction, and rim curl.
        match self {
            Self::Veil => [1.0, 0.58, 0.34, 0.24],
            Self::Saucer => [1.14, 0.32, 0.23, 0.13],
            Self::Nettle => [0.85, 0.82, 0.33, 0.19],
            Self::Spotted => [0.90, 0.69, 0.24, 0.13],
        }
    }
}

struct Swimmer {
    screen_x: f32,
    screen_y: f32,
    depth: f32,
    size: f32,
    phase: f32,
    frequency: f32,
    drift: f32,
    form: BellForm,
}

impl Swimmer {
    fn near(fish: usize) -> Self {
        let parameters = [
            [-0.58, 0.35, 8.25, 1.14, 0.62],
            [0.55, 0.27, 7.15, 1.11, 0.67],
            [0.035, 0.40, 5.85, 1.19, 0.56],
        ][fish];
        let form = [BellForm::Saucer, BellForm::Nettle, BellForm::Veil][fish];
        Self::new(parameters, fish as f32 * 2.33 + 0.5, 1.0, form)
    }

    fn distant(fish: usize) -> Self {
        let (parameters, form) = [
            ([-0.80, 0.10, 24.5, 1.17, 0.48], BellForm::Saucer),
            ([0.37, 0.67, 22.5, 1.17, 0.55], BellForm::Spotted),
            ([0.26, -0.28, 20.2, 1.24, 0.58], BellForm::Veil),
            ([0.78, 0.61, 18.3, 1.16, 0.67], BellForm::Nettle),
            ([-0.30, 0.66, 16.6, 1.22, 0.52], BellForm::Spotted),
            ([0.78, -0.44, 14.8, 1.11, 0.63], BellForm::Saucer),
            ([-0.77, -0.45, 13.3, 1.04, 0.71], BellForm::Nettle),
            ([-0.33, -0.48, 11.9, 0.98, 0.62], BellForm::Spotted),
            ([0.34, 0.06, 10.5, 0.95, 0.62], BellForm::Spotted),
        ][fish];
        Self::new(parameters, fish as f32 * 2.61 + 1.31, 0.52, form)
    }

    fn new(
        [screen_x, screen_y, depth, size, frequency]: [f32; 5],
        phase: f32,
        drift: f32,
        form: BellForm,
    ) -> Self {
        Self {
            screen_x,
            screen_y,
            depth,
            size,
            phase,
            frequency,
            drift,
            form,
        }
    }

    fn at(&self, time: f32, aspect: f32) -> Pose {
        let phase = self.phase;
        let sweep = time * 0.23 + phase;
        let eddy = time * 0.38 + phase * 0.74;
        let rise = time * 0.19 + phase * 1.13;
        let cycle = (time * self.frequency + phase * 0.13 + 0.12 * (time * 0.42 + phase).sin())
            .rem_euclid(1.0);
        let squeeze = bell_squeeze(cycle);
        let roll = -0.42 * sweep.cos() - 0.13 * eddy.cos();
        let pitch = 0.23 + 0.31 * (sweep * 0.82 + 0.9).sin() + 0.12 * (TAU * cycle - 0.8).sin();
        let depth = self.depth + 0.50 * (sweep * 0.78 + 0.7).sin() + 0.18 * eddy.sin();
        let size = self.size * (aspect / 1.20).min(1.0);
        // The main stroke surges, then the refill makes a smaller advance during the glide.
        let surge = size
            * (0.63 * smoothstep(0.015, 0.38, cycle) + 0.18 * smoothstep(0.43, 0.77, cycle)
                - 0.81 * cycle);
        let lane_x =
            (self.screen_x + self.drift * (0.14 * sweep.sin() + 0.058 * eddy.sin())) * aspect;
        let lane_y = self.screen_y + self.drift * (0.13 * rise.sin() + 0.049 * (eddy + 1.0).sin());
        let coast = [
            lane_x * self.depth / FOCAL_LENGTH,
            lane_y * self.depth / FOCAL_LENGTH,
            depth,
        ];
        Pose::new(coast, size, cycle, squeeze, pitch, roll, surge)
    }

    fn strand(&self, strand: usize, tentacles: usize, strand_count: usize) -> (f32, f32, bool) {
        let index = strand as f32;
        if strand < tentacles {
            let angle = index * TAU / tentacles as f32 + 0.115 * (index * 2.37).sin();
            let length = 2.11 + 1.06 * (0.5 + 0.5 * (index * 2.39 + self.phase).sin());
            let length = length
                * match self.form {
                    BellForm::Veil => 0.92,
                    BellForm::Saucer => 0.78,
                    BellForm::Nettle => 1.02,
                    BellForm::Spotted => 0.16,
                };
            (length, angle, false)
        } else {
            let angle =
                (strand - tentacles) as f32 * TAU / (strand_count - tentacles) as f32 + self.phase;
            let length = 1.68 + 0.56 * (0.5 + 0.5 * (index * 3.1 + self.phase).sin());
            let length = length
                * match self.form {
                    BellForm::Veil => 1.0,
                    BellForm::Saucer => 0.81,
                    BellForm::Nettle => 0.98,
                    BellForm::Spotted => 0.35,
                };
            (length, angle, true)
        }
    }
}

#[derive(Clone, Copy)]
struct Pose {
    center: [f32; 3],
    size: f32,
    cycle: f32,
    squeeze: f32,
    pitch: f32,
    roll: f32,
    sin_cos: [f32; 4],
}

impl Pose {
    fn new(
        coast: [f32; 3],
        size: f32,
        cycle: f32,
        squeeze: f32,
        pitch: f32,
        roll: f32,
        surge: f32,
    ) -> Self {
        let (sp, cp) = pitch.sin_cos();
        let (sr, cr) = roll.sin_cos();
        Self {
            center: [
                coast[0] - roll * surge,
                coast[1] + surge,
                coast[2] + pitch * surge,
            ],
            size,
            cycle,
            squeeze,
            pitch,
            roll,
            sin_cos: [sp, cp, sr, cr],
        }
    }

    fn attachment(
        self,
        angle: f32,
        radial: [f32; 2],
        oral_arm: bool,
        profile: [f32; 4],
    ) -> [f32; 3] {
        let [cos, sin] = radial;
        let (radius, y) = if oral_arm {
            (0.17, -0.11)
        } else {
            // The attachment uses the same flexing rim as bell_point in the vertex shader.
            let squeeze =
                bell_squeeze((self.cycle - 0.062 + 0.031 * (angle + 0.42).cos()).rem_euclid(1.0));
            let radius =
                profile[0] * (1.0 - profile[2] * squeeze) * (1.0 + 0.022 * (angle * 8.0).sin());
            (radius, -0.035 - profile[3] * squeeze)
        };
        self.world_point([cos * radius, y, sin * radius])
    }

    fn bell_center(self, profile: [f32; 4], mesh: &BellMesh) -> [f32; 3] {
        let [radius, height, radial_close, rim_curl] = profile;
        let crown = height + (0.15 + 0.18 * radial_close / 0.34) * self.squeeze;
        // Average each vertex once, including the crown pole and excluding the seam duplicate.
        let mut sum = [0.0, crown, 0.0];
        for &[r, sin_latitude, cos_latitude, rim] in &mesh.rings {
            for &[cos, sin, phase, ridge] in &mesh.slices {
                let cycle = self.cycle - 0.062 * rim + phase;
                let cycle = if cycle < 0.0 {
                    cycle + 1.0
                } else if cycle >= 1.0 {
                    cycle - 1.0
                } else {
                    cycle
                };
                let squeeze = bell_squeeze(cycle);
                let radial = radius
                    * sin_latitude
                    * (1.0 - radial_close * squeeze * r)
                    * (1.0 + rim * ridge);
                sum[0] += cos * radial;
                sum[1] += crown * cos_latitude - rim * (0.035 + rim_curl * squeeze);
                sum[2] += sin * radial;
            }
        }
        let count = (1 + mesh.rings.len() * mesh.slices.len()) as f32;
        self.world_point(sum.map(|value| value / count))
    }

    fn world_point(self, [x, y, z]: [f32; 3]) -> [f32; 3] {
        let [sp, cp, sr, cr] = self.sin_cos;
        let pitched_y = y * cp - z * sp;
        [
            self.center[0] + self.size * (x * cr - pitched_y * sr),
            self.center[1] + self.size * (x * sr + pitched_y * cr),
            self.center[2] + self.size * (y * sp + z * cp),
        ]
    }
}

struct Chain<const N: usize> {
    length: f32,
    position: [[f32; 3]; N],
    previous: [[f32; 3]; N],
    velocity: [[f32; 3]; N],
}

impl<const N: usize> Chain<N> {
    fn new(root: [f32; 3], length: f32) -> Self {
        let position =
            std::array::from_fn(|index| [root[0], root[1] - index as f32 * length, root[2]]);
        Self {
            length,
            position,
            previous: position,
            velocity: [[0.0; 3]; N],
        }
    }

    fn advance(&mut self, root: [f32; 3], center: Option<[f32; 3]>) {
        self.previous = self.position;
        self.velocity[0] = std::array::from_fn(|axis| (root[axis] - self.position[0][axis]) / STEP);
        self.position[0] = root;

        // Scale the springs by the number of links so near and distant LODs transmit a
        // pull through the full strand in about the same amount of time.
        let stiffness = ((N - 1) as f32 * 2.18).powi(2);
        let damping = 0.20 * stiffness.sqrt();
        let mut acceleration = std::array::from_fn::<_, N, _>(|index| {
            let mut force = [0.0, -GRAVITY, 0.0];
            if let Some(center) = center {
                let delta: [f32; 3] =
                    std::array::from_fn(|axis| center[axis] - self.position[index][axis]);
                let scale = CENTER_PULL / dot(delta, delta).sqrt().max(0.56);
                for (component, offset) in force.iter_mut().zip(delta) {
                    *component += scale * offset;
                }
            }
            force
        });
        // Compute every force from this same position snapshot. A section can pull
        // its adjacent section when stretched, and slack sections cannot push.
        for link in 1..N {
            let delta: [f32; 3] = std::array::from_fn(|axis| {
                self.position[link][axis] - self.position[link - 1][axis]
            });
            let distance = dot(delta, delta).sqrt();
            if distance <= self.length {
                continue;
            }
            let direction = delta.map(|component| component / distance);
            let relative_speed: f32 = (0..3)
                .map(|axis| {
                    direction[axis] * (self.velocity[link][axis] - self.velocity[link - 1][axis])
                })
                .sum();
            let tension =
                (stiffness * (distance - self.length) + damping * relative_speed).max(0.0);
            for (axis, force) in direction
                .map(|component| component * tension)
                .into_iter()
                .enumerate()
            {
                acceleration[link - 1][axis] += force;
                acceleration[link][axis] -= force;
            }
        }
        for (index, force) in acceleration.into_iter().enumerate().skip(1) {
            for (axis, component) in force.into_iter().enumerate() {
                self.velocity[index][axis] =
                    self.velocity[index][axis] * DRAG_FACTOR + component * STEP;
                self.position[index][axis] += self.velocity[index][axis] * STEP;
            }
        }
    }

    fn points(&self, progress: f32) -> [[f32; 4]; N] {
        let points: [[f32; 3]; N] = std::array::from_fn(|index| {
            let [x, y, z] = std::array::from_fn(|axis| {
                let before = self.previous[index][axis];
                before + (self.position[index][axis] - before) * progress
            });
            [x, y, z]
        });
        // Filter interior render points while keeping the attachment and tip in place.
        std::array::from_fn(|index| {
            let [x, y, z] = if index == 0 || index + 1 == N {
                points[index]
            } else {
                std::array::from_fn(|axis| {
                    points[index][axis] * 0.64
                        + (points[index - 1][axis] + points[index + 1][axis]) * 0.18
                })
            };
            [x, y, z, 0.0]
        })
    }
}

fn dot([ax, ay, az]: [f32; 3], [bx, by, bz]: [f32; 3]) -> f32 {
    ax * bx + ay * by + az * bz
}

fn bell_squeeze(cycle: f32) -> f32 {
    smoothstep(0.01, 0.27, cycle) * (1.0 - smoothstep(0.29, 0.83, cycle))
}

fn smoothstep(low: f32, high: f32, value: f32) -> f32 {
    let t = ((value - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distant_swimmers_stay_behind_the_foreground_and_project_smaller() {
        let mut scene = JellyScene::new(0.0, 16.0 / 9.0);
        for time in [0.0, 0.7, 1.4, 2.1, 10.0] {
            let frame = scene.frame_at(time);
            let smallest_near = frame.poses[FAR_COUNT..]
                .iter()
                .map(|pose| pose[2][0] * pose[0][3] / pose[0][2])
                .fold(f32::INFINITY, f32::min);
            for (fish, pose) in frame.poses[..FAR_COUNT].iter().enumerate() {
                assert!(pose[0][2] > frame.poses[FAR_COUNT][0][2]);
                assert!(pose[2][0] * pose[0][3] / pose[0][2] < smallest_near * 0.80);
                let arm = &frame.distant_strands[fish][FAR_TENTACLES];
                assert!(
                    arm[FAR_SEGMENTS][1] < arm[0][1] + 0.08,
                    "{fish} at {time}: root {}, tip {}",
                    arm[0][1],
                    arm[FAR_SEGMENTS][1]
                );
                assert!(arm.iter().flatten().all(|value| value.is_finite()));
            }
        }
    }

    #[test]
    fn a_pull_reaches_the_first_link_before_the_lower_links() {
        let mut chain = Chain::<25>::new([0.0; 3], 0.10);
        let root = [-0.24, 0.0, 0.0];
        chain.advance(root, None);
        assert!(chain.position[1][0] < 0.0);
        assert!(chain.position[2..].iter().all(|point| point[0] == 0.0));
        for _ in 0..80 {
            chain.advance(root, None);
        }
        assert!(chain.position[7][0] < -0.04);
        assert!(chain.position[24][0].abs() < 0.005);
        for _ in 0..1440 {
            chain.advance(root, None);
        }
        assert!((chain.position[24][0] - root[0]).abs() < 0.12);
    }

    #[test]
    fn opening_the_bell_does_not_push_the_middle_or_tip_outward() {
        let form = BellForm::Veil.profile();
        let closed = Pose::new([0.0; 3], 1.0, 0.30, 1.0, 0.0, 0.0, 0.0);
        let open = Pose::new([0.0; 3], 1.0, 0.92, 0.0, 0.0, 0.0, 0.0);
        let a = closed.attachment(0.0, [1.0, 0.0], false, form);
        let b = open.attachment(0.0, [1.0, 0.0], false, form);
        assert!(b[0] > a[0]);
        let mut rope = Chain::<33>::new(a, 0.08);
        rope.advance(b, None);
        assert!(rope.position[1][0] > a[0]);
        assert!(rope.position[2..].iter().all(|point| point[0] == a[0]));
    }

    #[test]
    fn a_stationary_or_lowered_bell_only_leaves_gravity_on_slack_links() {
        let mut still = Chain::<12>::new([0.0; 3], 0.10);
        let mut slackened = Chain::<12>::new([0.0; 3], 0.10);
        still.advance([0.0; 3], None);
        slackened.advance([0.0, -0.04, 0.0], None);
        for (a, b) in still.position[1..].iter().zip(&slackened.position[1..]) {
            assert_eq!(a, b);
            assert_eq!(a[0], 0.0);
            assert_eq!(a[2], 0.0);
        }
        assert!(still.position[1][1] < -0.1);
    }

    #[test]
    fn the_bell_center_attracts_every_free_section_with_a_bounded_force() {
        let open = Pose::new([0.0; 3], 1.0, 0.95, 0.0, 0.0, 0.0, 0.0);
        let center = open.bell_center(BellForm::Veil.profile(), &NEAR_BELL);
        assert!(center[1] > 0.30 && center[1] < 0.42);
        assert!(center[0].abs() < 0.001 && center[2].abs() < 0.001);

        let root = [0.90, 0.0, 0.0];
        let mut gravity_only = Chain::<12>::new(root, 0.12);
        let mut attracted = Chain::<12>::new(root, 0.12);
        gravity_only.advance(root, None);
        attracted.advance(root, Some(center));
        assert_eq!(attracted.position[0], root);
        for index in 1..12 {
            let force: [f32; 3] = std::array::from_fn(|axis| {
                (attracted.velocity[index][axis] - gravity_only.velocity[index][axis]) / STEP
            });
            assert!(force[0] < 0.0 && force[1] > 0.0);
            assert!((dot(force, force).sqrt() - CENTER_PULL).abs() < 0.000_01);
        }
    }
}
