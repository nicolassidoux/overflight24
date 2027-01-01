//! What the program tells while it works: its steps, how far each is, and what it took.

use std::sync::Mutex;
use std::time::{Duration, Instant};

const REPORT: Duration = Duration::from_secs(30);

/// A step of the program, told when it begins and when it ends.
pub struct Progress {
    start: Instant,
    processor: Option<f64>,
    told: Mutex<Instant>,
}

/// A duration in the unit that suits it.
pub fn duration(seconds: f64) -> String {
    match seconds {
        ..90.0 => format!("{seconds:.0} s"),
        90.0..5400.0 => format!("{:.0} min", seconds / 60.0),
        _ => format!("{:.1} h", seconds / 3600.0),
    }
}

impl Progress {
    pub fn begin(title: &str) -> Self {
        println!("{title}");
        let start = Instant::now();
        Self {
            start,
            processor: usage().map(|(processor, _)| processor),
            told: Mutex::new(start),
        }
    }

    /// Tells, from time to time, the share done and the time left.
    pub fn tell(&self, share: f64) {
        let Ok(mut told) = self.told.try_lock() else {
            return;
        };
        if told.elapsed() < REPORT || share <= 0.0 {
            return;
        }
        *told = Instant::now();
        let left = self.start.elapsed().as_secs_f64() * (1.0 - share) / share;
        println!("  {:.0} %, some {} left", share * 100.0, duration(left));
    }

    /// Tells what the step took: its duration, the processors busy on average, and the peak of memory of the program.
    pub fn end(self) {
        let seconds = self.start.elapsed().as_secs_f64();
        let mut text = format!("  done in {}", duration(seconds));
        if let Some((before, (after, peak))) = self.processor.zip(usage()) {
            let busy = (after - before) / seconds.max(0.01);
            text += &format!(
                ", {busy:.1} processors busy, {:.1} GB at most",
                peak as f64 / 1e9
            );
        }
        println!("{text}");
    }
}

/// The processor time taken, in seconds, and the peak of memory, in bytes, where the system tells them.
#[cfg(not(windows))]
fn usage() -> Option<(f64, u64)> {
    /// Linux counts them in hundredths of a second for every program.
    const TICKS: f64 = 100.0;
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    // The name of the program, between brackets, may hold spaces.
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace().skip(11);
    let mut ticks = || fields.next()?.parse::<f64>().ok();
    let processor = (ticks()? + ticks()?) / TICKS;
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let peak = status
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:"))?;
    let kilobytes: u64 = peak.trim().strip_suffix(" kB")?.parse().ok()?;
    Some((processor, kilobytes * 1024))
}

#[cfg(windows)]
fn usage() -> Option<(f64, u64)> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let mut times = [FILETIME::default(); 4];
    let mut memory = PROCESS_MEMORY_COUNTERS::default();
    let [created, exited, kernel, user] = &mut times;
    // SAFETY: the pointers are to local values that outlive the calls, and the size given is that of the counters.
    let done = unsafe {
        let this = GetCurrentProcess();
        GetProcessTimes(this, created, exited, kernel, user) != 0
            && K32GetProcessMemoryInfo(this, &mut memory, size_of_val(&memory) as u32) != 0
    };
    let seconds = |time: &FILETIME| {
        ((u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)) as f64 * 1e-7
    };
    done.then(|| {
        (
            seconds(&times[2]) + seconds(&times[3]),
            memory.PeakWorkingSetSize as u64,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_processor_time_and_the_memory_are_known() {
        let (processor, peak) = usage().unwrap();
        assert!((0.0..1e5).contains(&processor));
        assert!((1_000_000..1_000_000_000_000).contains(&peak));
    }

    #[test]
    fn a_duration_is_told_in_the_unit_that_suits_it() {
        let told = [0.0, 89.0, 90.0, 5_399.0, 5_400.0, 36_000.0].map(duration);
        assert_eq!(told, ["0 s", "89 s", "2 min", "90 min", "1.5 h", "10.0 h"]);
    }
}
