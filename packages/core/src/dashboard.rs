use crate::{AppError, Result};
use serde::{Deserialize, Serialize};
use sysinfo::{Networks, Pid, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System};
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SystemSummary {
    pub hostname: String,
    pub operating_system: String,
    pub version: String,
    pub runtime_seconds: u32,
    pub daemon_memory: f64,
    pub total_memory: f64,
    pub available_memory: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SystemProcess {
    pub pid: u32,
    pub name: String,
    pub memory: f64,
    pub runtime_seconds: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SystemActivity {
    pub cpu_percent: f32,
    pub received_per_second: f64,
    pub sent_per_second: f64,
}

pub(crate) fn activity() -> Result<SystemActivity> {
    let mut system = System::new().map_err(unavailable)?;
    let mut networks = Networks::new_with_refreshed_list().map_err(unavailable)?;
    system.refresh_cpu_usage();
    let started = std::time::Instant::now();
    std::thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);
    networks.refresh(true);
    let elapsed = started.elapsed().as_secs_f64().max(0.001);
    system.refresh_cpu_usage();
    let (received, sent) = networks
        .values()
        .fold((0.0, 0.0), |(received, sent), network| {
            (
                received + network.received() as f64,
                sent + network.transmitted() as f64,
            )
        });
    Ok(SystemActivity {
        cpu_percent: system.global_cpu_usage(),
        received_per_second: received / elapsed,
        sent_per_second: sent / elapsed,
    })
}

pub(crate) fn summary() -> Result<SystemSummary> {
    let mut system = System::new().map_err(unavailable)?;
    system.refresh_memory();
    let pid = Pid::from_u32(std::process::id());
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::nothing().with_memory(),
    );
    let daemon = system.process(pid);
    Ok(SystemSummary {
        hostname: System::host_name().unwrap_or_default(),
        operating_system: System::long_os_version().unwrap_or_else(|_| std::env::consts::OS.into()),
        version: env!("CARGO_PKG_VERSION").into(),
        runtime_seconds: daemon.map_or(0, |process| seconds(process.run_time())),
        daemon_memory: daemon.map_or(0.0, |process| process.memory() as f64),
        total_memory: system.total_memory() as f64,
        available_memory: system.available_memory() as f64,
    })
}

pub(crate) fn processes() -> Result<Vec<SystemProcess>> {
    let mut system = System::new().map_err(unavailable)?;
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_memory(),
    );
    let mut processes: Vec<_> = system
        .processes()
        .values()
        .filter(|process| process.status() != ProcessStatus::Zombie)
        .map(|process| SystemProcess {
            pid: process.pid().as_u32(),
            name: process.name().to_string_lossy().into_owned(),
            memory: process.memory() as f64,
            runtime_seconds: seconds(process.run_time()),
        })
        .collect();
    processes.sort_by(|left, right| {
        right
            .memory
            .total_cmp(&left.memory)
            .then_with(|| left.pid.cmp(&right.pid))
    });
    Ok(processes)
}

fn unavailable(_: sysinfo::Error) -> AppError {
    AppError::new("system_information", "System information is unavailable.")
}

fn seconds(value: u64) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}
