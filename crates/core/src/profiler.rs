use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StageMeasurement {
    pub duration_ms: f64,
    pub bytes: u64,
    pub threads: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProfileReport {
    pub stages: BTreeMap<String, StageMeasurement>,
    pub total_ms: f64,
    pub peak_memory_bytes: u64,
    pub cpu_count: usize,
    pub notes: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Profiler {
    started: Option<Instant>,
    stages: BTreeMap<String, StageMeasurement>,
}

impl Profiler {
    pub fn start(&mut self) {
        self.started = Some(Instant::now());
    }

    pub fn measure<F, T>(&mut self, stage: &str, threads: usize, action: F) -> T
    where
        F: FnOnce() -> T,
    {
        let started = Instant::now();
        let result = action();
        let duration = started.elapsed();
        self.stages.insert(
            stage.into(),
            StageMeasurement {
                duration_ms: duration.as_secs_f64() * 1000.0,
                bytes: 0,
                threads,
            },
        );
        result
    }

    pub fn measure_bytes<F, T>(&mut self, stage: &str, threads: usize, bytes: u64, action: F) -> T
    where
        F: FnOnce() -> T,
    {
        let started = Instant::now();
        let result = action();
        self.stages.insert(
            stage.into(),
            StageMeasurement {
                duration_ms: started.elapsed().as_secs_f64() * 1000.0,
                bytes,
                threads,
            },
        );
        result
    }

    pub fn finish(self, peak_memory_bytes: u64) -> ProfileReport {
        ProfileReport {
            stages: self.stages,
            total_ms: self
                .started
                .map(|start| start.elapsed().as_secs_f64() * 1000.0)
                .unwrap_or(0.0),
            peak_memory_bytes,
            cpu_count: std::thread::available_parallelism()
                .map(usize::from)
                .unwrap_or(1),
            notes: vec!["Measurements are local and contain no user content.".into()],
        }
    }
}

pub fn format_duration(duration: Duration) -> String {
    if duration.as_secs() < 1 {
        format!("{} ms", duration.as_millis())
    } else {
        format!("{:.2} s", duration.as_secs_f64())
    }
}
