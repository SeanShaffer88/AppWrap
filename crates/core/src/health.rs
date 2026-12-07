use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthLevel {
    Good,
    Warning,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthEvent {
    pub timestamp: u64,
    pub level: HealthLevel,
    pub stage: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthSnapshot {
    pub level: HealthLevel,
    pub completed_bytes: u64,
    pub total_bytes: u64,
    pub files_completed: usize,
    pub files_total: usize,
    pub elapsed_ms: u64,
    pub throughput_mib_s: f64,
    pub events: Vec<HealthEvent>,
}

#[derive(Debug, Default)]
pub struct HealthMonitor {
    events: VecDeque<HealthEvent>,
    started: Option<std::time::Instant>,
}

impl HealthMonitor {
    pub fn start(&mut self) {
        self.started = Some(std::time::Instant::now());
    }

    pub fn record(
        &mut self,
        level: HealthLevel,
        stage: impl Into<String>,
        message: impl Into<String>,
    ) {
        self.events.push_back(HealthEvent {
            timestamp: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64,
            level,
            stage: stage.into(),
            message: message.into(),
        });
        while self.events.len() > 100 {
            self.events.pop_front();
        }
    }

    pub fn snapshot(
        &self,
        completed: u64,
        total: u64,
        files_completed: usize,
        files_total: usize,
    ) -> HealthSnapshot {
        let elapsed_ms = self
            .started
            .map(|start| start.elapsed().as_millis() as u64)
            .unwrap_or(0);
        let seconds = (elapsed_ms as f64 / 1000.0).max(0.001);
        let level = if self
            .events
            .iter()
            .any(|event| event.level == HealthLevel::Error)
        {
            HealthLevel::Error
        } else if self
            .events
            .iter()
            .any(|event| event.level == HealthLevel::Warning)
        {
            HealthLevel::Warning
        } else {
            HealthLevel::Good
        };
        HealthSnapshot {
            level,
            completed_bytes: completed,
            total_bytes: total,
            files_completed,
            files_total,
            elapsed_ms,
            throughput_mib_s: completed as f64 / 1024.0 / 1024.0 / seconds,
            events: self.events.iter().cloned().collect(),
        }
    }
}
