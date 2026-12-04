use std::{
    collections::VecDeque,
    mem::{MaybeUninit, size_of},
    slice,
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Foundation::{FILETIME, HWND, LPARAM, WPARAM},
        System::{
            Performance::*,
            ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
            SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
            Threading::{
                ALL_PROCESSOR_GROUPS, GetActiveProcessorCount, GetCurrentProcess, GetProcessTimes,
            },
        },
        UI::WindowsAndMessaging::PostMessageW,
    },
    core::{PCWSTR, w},
};

const INTERVAL: Duration = Duration::from_secs(5);
const WINDOW: Duration = Duration::from_secs(600);

pub struct Monitor {
    pub readings: Receiver<Summary>,
    stop: Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl Monitor {
    pub fn start(window: HWND, message: u32) -> std::io::Result<Self> {
        let window = window.0 as usize;
        let (publish, readings) = mpsc::channel();
        let (stop, shutdown) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("wallpaper-stats".into())
            .spawn(move || {
                watch(shutdown, |summary| {
                    if publish.send(summary).is_ok() {
                        let _ = unsafe {
                            PostMessageW(
                                Some(HWND(window as *mut _)),
                                message,
                                WPARAM(0),
                                LPARAM(0),
                            )
                        };
                    }
                });
            })?;
        Ok(Self {
            readings,
            stop,
            thread: Some(thread),
        })
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[derive(Default, Clone, Copy)]
struct Reading {
    cpu: Option<f64>,
    gpu: Option<f64>,
    memory: Option<f64>,
}

struct Sample {
    start: Duration,
    end: Duration,
    reading: Reading,
}

#[derive(Default, Clone, Copy)]
pub struct Summary {
    duration: Duration,
    average: Reading,
    physical_ram: Option<u64>,
}

impl Summary {
    pub fn label(self) -> String {
        let seconds = self.duration.as_secs();
        let percent = |value: Option<f64>| match value {
            Some(value) if value > 0.0 && value < 0.01 => "<0.01%".to_owned(),
            Some(value) => format!("{value:.2}%"),
            None => "unavailable".to_owned(),
        };
        let ram = match self.average.memory {
            Some(bytes) => {
                let size = format!("{:.0} MiB", bytes / 1_048_576.0);
                match self.physical_ram {
                    Some(total) => {
                        format!("{size} ({})", percent(Some(bytes * 100.0 / total as f64)))
                    }
                    None => size,
                }
            }
            None => "unavailable".to_owned(),
        };
        format!(
            "App total · 10-minute average ({:02}:{:02} sampled)\r\nCPU {}   ·   GPU {}\r\nRAM {ram}",
            seconds / 60,
            seconds % 60,
            percent(self.average.cpu),
            percent(self.average.gpu)
        )
    }
}

fn watch(shutdown: Receiver<()>, publish: impl Fn(Summary)) {
    let logical_processors = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) }.max(1);
    let physical_ram = physical_ram();
    let mut gpu = GpuCounter::new();
    let started = Instant::now();
    let mut previous_time = Duration::ZERO;
    let mut previous_cpu = cpu_ticks();
    let mut samples = VecDeque::with_capacity(121);
    while let Err(RecvTimeoutError::Timeout) = shutdown.recv_timeout(INTERVAL) {
        let gpu = gpu.as_mut().and_then(GpuCounter::sample);
        let now = started.elapsed();
        let cpu = cpu_ticks();
        let elapsed = now - previous_time;
        if elapsed <= INTERVAL * 2 {
            let cpu_percent = cpu.zip(previous_cpu).map(|(now, before)| {
                (now.saturating_sub(before) as f64
                    / elapsed.as_secs_f64()
                    / (100_000.0 * f64::from(logical_processors)))
                .min(100.0)
            });
            samples.push_back(Sample {
                start: previous_time,
                end: now,
                reading: Reading {
                    cpu: cpu_percent,
                    gpu,
                    memory: resident_bytes(),
                },
            });
        }
        previous_cpu = cpu;
        previous_time = now;
        let cutoff = now.saturating_sub(WINDOW);
        while samples.front().is_some_and(|sample| sample.end <= cutoff) {
            samples.pop_front();
        }
        publish(summarize(&samples, cutoff, physical_ram));
    }
}

fn summarize(samples: &VecDeque<Sample>, cutoff: Duration, physical_ram: Option<u64>) -> Summary {
    let mut duration = Duration::ZERO;
    let mut sums = [0.0; 3];
    let mut weights = [0.0; 3];
    for sample in samples {
        let span = sample.end.saturating_sub(sample.start.max(cutoff));
        duration += span;
        let seconds = span.as_secs_f64();
        for (i, value) in [
            sample.reading.cpu,
            sample.reading.gpu,
            sample.reading.memory,
        ]
        .into_iter()
        .enumerate()
        {
            if let Some(value) = value {
                sums[i] += value * seconds;
                weights[i] += seconds;
            }
        }
    }
    let average = |i: usize| (weights[i] > 0.0).then(|| sums[i] / weights[i]);
    Summary {
        duration,
        physical_ram,
        average: Reading {
            cpu: average(0),
            gpu: average(1),
            memory: average(2),
        },
    }
}

fn cpu_ticks() -> Option<u64> {
    let mut creation = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut creation,
            &mut exit,
            &mut kernel,
            &mut user,
        )
    }
    .ok()?;
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    Some(ticks(kernel) + ticks(user))
}

fn resident_bytes() -> Option<f64> {
    let mut counters = PROCESS_MEMORY_COUNTERS {
        cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) }.ok()?;
    Some(counters.WorkingSetSize as f64)
}

fn physical_ram() -> Option<u64> {
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
    (status.ullTotalPhys > 0).then_some(status.ullTotalPhys)
}

struct GpuCounter {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
    process_prefix: Vec<u16>,
    buffer: Vec<MaybeUninit<PDH_FMT_COUNTERVALUE_ITEM_W>>,
}

impl GpuCounter {
    fn new() -> Option<Self> {
        let mut query = PDH_HQUERY::default();
        if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) } != 0 {
            return None;
        }
        let mut gpu = Self {
            query,
            counter: PDH_HCOUNTER::default(),
            process_prefix: format!("pid_{}_", std::process::id())
                .encode_utf16()
                .collect(),
            buffer: Vec::new(),
        };
        if unsafe {
            PdhAddEnglishCounterW(
                query,
                w!("\\GPU Engine(*)\\Utilization Percentage"),
                0,
                &mut gpu.counter,
            )
        } != 0
        {
            return None;
        }
        let _ = unsafe { PdhCollectQueryData(query) };
        Some(gpu)
    }

    fn sample(&mut self) -> Option<f64> {
        if unsafe { PdhCollectQueryData(self.query) } != 0 {
            return None;
        }
        let item_size = size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>();
        for _ in 0..3 {
            let mut bytes = (self.buffer.len() * item_size) as u32;
            let mut count = 0;
            let pointer = self
                .buffer
                .as_mut_ptr()
                .cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            let buffer = (!self.buffer.is_empty()).then_some(pointer);
            match unsafe {
                PdhGetFormattedCounterArrayW(
                    self.counter,
                    PDH_FMT_DOUBLE,
                    &mut bytes,
                    &mut count,
                    buffer,
                )
            } {
                0 if count as usize <= self.buffer.len() => {
                    // PDH wrote the item headers and their strings into this aligned buffer.
                    let items = unsafe { slice::from_raw_parts(pointer, count as usize) };
                    let mut any_valid = false;
                    let mut process_present = false;
                    let mut busiest: Option<f64> = None;
                    for item in items {
                        let valid = matches!(
                            item.FmtValue.CStatus,
                            PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA
                        );
                        any_valid |= valid;
                        if !item.szName.is_null()
                            && unsafe { item.szName.as_wide() }.starts_with(&self.process_prefix)
                        {
                            process_present = true;
                            if valid {
                                let value = unsafe { item.FmtValue.Anonymous.doubleValue };
                                if value.is_finite() {
                                    busiest =
                                        Some(busiest.unwrap_or(0.0).max(value.clamp(0.0, 100.0)));
                                }
                            }
                        }
                    }
                    return busiest.or_else(|| (any_valid && !process_present).then_some(0.0));
                }
                PDH_MORE_DATA => self
                    .buffer
                    .resize_with((bytes as usize).div_ceil(item_size), MaybeUninit::uninit),
                _ => return None,
            }
        }
        None
    }
}

impl Drop for GpuCounter {
    fn drop(&mut self) {
        let _ = unsafe { PdhCloseQuery(self.query) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rolling_average_clips_intervals_and_skips_missing_gpu_data() {
        let sample = |start, end, cpu, gpu| Sample {
            start: Duration::from_secs(start),
            end: Duration::from_secs(end),
            reading: Reading {
                cpu: Some(cpu),
                gpu,
                memory: Some(1_048_576.0),
            },
        };
        let samples = VecDeque::from([
            sample(0, 5, 100.0, Some(100.0)),
            sample(5, 10, 10.0, None),
            sample(10, 15, 20.0, Some(30.0)),
        ]);
        let summary = summarize(&samples, Duration::from_secs(7), Some(1_048_576_000));
        assert_eq!(summary.duration, Duration::from_secs(8));
        assert_eq!(summary.average.cpu, Some(16.25));
        assert_eq!(summary.average.gpu, Some(30.0));
        assert!(summary.label().contains("RAM 1 MiB (0.10%)"));
    }
}
