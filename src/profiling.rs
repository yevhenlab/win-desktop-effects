use std::{
    collections::BTreeMap,
    mem::size_of,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use windows::{
    Win32::Graphics::Direct3D11::*,
    core::{HRESULT, Interface},
};

#[derive(Debug)]
pub struct PassSample {
    pub display: String,
    pub asset: PathBuf,
    pub cpu_ms: f64,
    pub gpu_ms: Option<f64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RenderShare {
    pub cpu: Option<u8>,
    pub gpu: Option<u8>,
}

#[derive(Default)]
pub struct RenderShares {
    screens: BTreeMap<String, DisplayShares>,
    pass_count: usize,
}

#[derive(Default)]
struct DisplayShares {
    total: RenderShare,
    passes: BTreeMap<PathBuf, RenderShare>,
}

impl RenderShares {
    pub fn from_samples(samples: Vec<PassSample>) -> Self {
        let cpu = rounded_shares(samples.iter().map(|sample| Some(sample.cpu_ms)));
        let gpu = rounded_shares(samples.iter().map(|sample| sample.gpu_ms));
        let mut shares = Self {
            pass_count: samples.len(),
            ..Self::default()
        };
        // Count the displayed pass percentages in the display total so the numbers agree.
        for (index, sample) in samples.into_iter().enumerate() {
            let share = RenderShare {
                cpu: cpu.as_ref().map(|values| values[index]),
                gpu: gpu.as_ref().map(|values| values[index]),
            };
            let screen = shares.screens.entry(sample.display).or_default();
            screen.total.cpu = share.cpu.map(|value| screen.total.cpu.unwrap_or(0) + value);
            screen.total.gpu = share.gpu.map(|value| screen.total.gpu.unwrap_or(0) + value);
            screen.passes.insert(sample.asset, share);
        }
        shares
    }

    pub fn matches<'a>(&self, passes: impl Iterator<Item = (&'a str, &'a Path)>) -> bool {
        let mut count = 0;
        for (display, asset) in passes {
            if !self
                .screens
                .get(display)
                .is_some_and(|screen| screen.passes.contains_key(asset))
            {
                return false;
            }
            count += 1;
        }
        count != 0 && count == self.pass_count
    }

    pub fn display(&self, device: &str) -> RenderShare {
        self.screens
            .get(device)
            .map_or_else(RenderShare::default, |screen| screen.total)
    }

    pub fn pass(&self, device: &str, folder: &Path) -> RenderShare {
        self.screens
            .get(device)
            .and_then(|screen| screen.passes.get(folder))
            .copied()
            .unwrap_or_default()
    }
}

fn rounded_shares(times: impl Iterator<Item = Option<f64>>) -> Option<Vec<u8>> {
    // A partial sample cannot describe shares of the full workload.
    let mut times = times.collect::<Option<Vec<_>>>()?;
    let total: f64 = times.iter().sum();
    if total <= 0.0 || !total.is_finite() {
        return None;
    }
    for time in &mut times {
        *time = (*time / total) * 100.0;
    }
    let mut whole: Vec<_> = times.iter().map(|value| *value as u8).collect();
    let remaining = 100_u16.saturating_sub(whole.iter().map(|&value| u16::from(value)).sum());
    let mut order: Vec<_> = (0..times.len()).collect();
    order.sort_by(|&a, &b| times[b].fract().total_cmp(&times[a].fract()));
    for index in order.into_iter().take(usize::from(remaining)) {
        whole[index] += 1;
    }
    Some(whole)
}

pub struct PassMarker {
    start: Instant,
    gpu: Option<[ID3D11Query; 2]>,
}

struct PendingPass {
    sample: PassSample,
    gpu: Option<[ID3D11Query; 2]>,
}

#[derive(Default)]
pub struct Profiler {
    recording: bool,
    sample_start: Option<Instant>,
    disjoint: Option<ID3D11Query>,
    pending: Vec<PendingPass>,
    reusable: Vec<[ID3D11Query; 2]>,
}

impl Profiler {
    pub fn begin_frame(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
    ) -> Option<Vec<PassSample>> {
        let now = Instant::now();
        let previous = self.collect(context, now);
        if self.pending.is_empty()
            && self
                .sample_start
                .is_none_or(|start| now.duration_since(start) >= Duration::from_secs(2))
        {
            self.sample_start = Some(now);
            self.recording = true;
            if self.disjoint.is_none() {
                self.disjoint = query(device, D3D11_QUERY_TIMESTAMP_DISJOINT);
            }
            if let Some(disjoint) = &self.disjoint {
                unsafe {
                    context.Begin(disjoint);
                }
            }
        }
        previous
    }

    pub fn end_frame(&mut self, context: &ID3D11DeviceContext) {
        if self.recording {
            if let Some(disjoint) = &self.disjoint {
                unsafe {
                    context.End(disjoint);
                }
            }
            self.recording = false;
        }
    }

    pub fn begin_pass(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
    ) -> Option<PassMarker> {
        if !self.recording {
            return None;
        }
        let gpu = self.disjoint.as_ref().and_then(|_| {
            self.reusable.pop().or_else(|| {
                Some([
                    query(device, D3D11_QUERY_TIMESTAMP)?,
                    query(device, D3D11_QUERY_TIMESTAMP)?,
                ])
            })
        });
        if let Some([begin, _]) = &gpu {
            unsafe {
                context.End(begin);
            }
        }
        Some(PassMarker {
            start: Instant::now(),
            gpu,
        })
    }

    pub fn end_pass(
        &mut self,
        context: &ID3D11DeviceContext,
        marker: PassMarker,
        display: &str,
        asset: &Path,
    ) {
        let cpu_ms = marker.start.elapsed().as_secs_f64() * 1000.0;
        if let Some([_, end]) = &marker.gpu {
            unsafe {
                context.End(end);
            }
        }
        self.pending.push(PendingPass {
            sample: PassSample {
                display: display.into(),
                asset: asset.into(),
                cpu_ms,
                gpu_ms: None,
            },
            gpu: marker.gpu,
        });
    }

    fn collect(&mut self, context: &ID3D11DeviceContext, now: Instant) -> Option<Vec<PassSample>> {
        if self.pending.is_empty() {
            return None;
        }
        let mut clock = D3D11_QUERY_DATA_TIMESTAMP_DISJOINT::default();
        let mut reuse = true;
        if let Some(disjoint) = &self.disjoint
            && !read_query(context, disjoint, &mut clock)
        {
            if self
                .sample_start
                .is_some_and(|start| now.duration_since(start) < Duration::from_secs(4))
            {
                return None;
            }
            self.disjoint = None;
            reuse = false;
        }
        let frequency =
            (!clock.Disjoint.as_bool() && clock.Frequency > 0).then_some(clock.Frequency);
        Some(
            self.pending
                .drain(..)
                .map(|PendingPass { mut sample, gpu }| {
                    if let Some(pair) = gpu {
                        if let Some(frequency) = frequency {
                            let (mut begin, mut end) = (0u64, 0u64);
                            if read_query(context, &pair[0], &mut begin)
                                && read_query(context, &pair[1], &mut end)
                            {
                                sample.gpu_ms = end
                                    .checked_sub(begin)
                                    .map(|elapsed| elapsed as f64 * 1000.0 / frequency as f64);
                            }
                        }
                        if reuse {
                            self.reusable.push(pair);
                        }
                    }
                    sample
                })
                .collect(),
        )
    }
}

fn query(device: &ID3D11Device, kind: D3D11_QUERY) -> Option<ID3D11Query> {
    let mut output = None;
    unsafe {
        device
            .CreateQuery(
                &D3D11_QUERY_DESC {
                    Query: kind,
                    MiscFlags: 0,
                },
                Some(&mut output),
            )
            .ok()?;
    }
    output
}

fn read_query<T>(context: &ID3D11DeviceContext, query: &ID3D11Query, data: &mut T) -> bool {
    // This API uses S_FALSE for a pending result. The generated Result<()> wrapper discards it.
    let status = unsafe {
        (context.vtable().GetData)(
            context.as_raw(),
            query.as_raw(),
            (data as *mut T).cast(),
            size_of::<T>() as u32,
            D3D11_ASYNC_GETDATA_DONOTFLUSH.0 as u32,
        )
    };
    status == HRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(display: &str, asset: &str, cpu_ms: f64, gpu_ms: Option<f64>) -> PassSample {
        PassSample {
            display: display.into(),
            asset: asset.into(),
            cpu_ms,
            gpu_ms,
        }
    }

    #[test]
    fn screen_shares_include_their_effect_and_widgets_and_sum_to_one_hundred() {
        let shares = RenderShares::from_samples(vec![
            sample("1", "Matrix", 6.0, Some(7.4)),
            sample("1", "Clock", 0.4, Some(0.2)),
            sample("2", "Aurora", 3.0, Some(2.0)),
            sample("2", "Clock", 0.6, Some(0.4)),
        ]);
        assert_eq!(
            shares.display("1"),
            RenderShare {
                cpu: Some(64),
                gpu: Some(76)
            }
        );
        assert_eq!(
            shares.display("2"),
            RenderShare {
                cpu: Some(36),
                gpu: Some(24)
            }
        );
        assert_eq!(
            shares.pass("1", Path::new("Clock")),
            RenderShare {
                cpu: Some(4),
                gpu: Some(2)
            }
        );
        assert_eq!(
            shares.pass("2", Path::new("Clock")),
            RenderShare {
                cpu: Some(6),
                gpu: Some(4)
            }
        );
        assert!(
            shares.matches(
                [
                    ("1", "Matrix"),
                    ("1", "Clock"),
                    ("2", "Aurora"),
                    ("2", "Clock")
                ]
                .into_iter()
                .map(|(device, asset)| (device, Path::new(asset)))
            )
        );
        assert!(
            !shares.matches(
                [("1", "Matrix"), ("2", "Aurora")]
                    .into_iter()
                    .map(|(device, asset)| (device, Path::new(asset)))
            )
        );
        assert!(
            !shares.matches(
                [
                    ("1", "Ripples"),
                    ("1", "Clock"),
                    ("2", "Aurora"),
                    ("2", "Clock")
                ]
                .into_iter()
                .map(|(device, asset)| (device, Path::new(asset)))
            )
        );
    }

    #[test]
    fn percentages_round_as_a_group_and_partial_metrics_are_unavailable() {
        let shares = RenderShares::from_samples(vec![
            sample("1", "Aurora", 1.0, Some(5.0)),
            sample("1", "Clock", 1.0, None),
            sample("2", "Matrix", 1.0, Some(4.0)),
        ]);
        assert_eq!(
            shares.display("1"),
            RenderShare {
                cpu: Some(67),
                gpu: None
            }
        );
        assert_eq!(
            shares.display("2"),
            RenderShare {
                cpu: Some(33),
                gpu: None
            }
        );
        assert_eq!(
            shares.pass("1", Path::new("Clock")),
            RenderShare {
                cpu: Some(33),
                gpu: None
            }
        );
        assert_eq!(rounded_shares([Some(0.0), Some(0.0)].into_iter()), None);
    }
}
