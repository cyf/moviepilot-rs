use crate::{launch, logging};
use moviepilot_core::{
    control::{self, RuntimeLease},
    models::Job,
    AppError, Engine, Result,
};
use std::{path::Path, time::Duration};

async fn signal() -> Result<()> {
    #[cfg(unix)]
    {
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
        tokio::select! { result=tokio::signal::ctrl_c()=>result?, _=terminate.recv()=>{} }
    }
    #[cfg(not(unix))]
    {
        if tokio::signal::ctrl_c().await.is_err() {
            // A detached Windows daemon has no console. Explicit local control
            // stop remains available when a console signal cannot be installed.
            std::future::pending::<()>().await;
        }
    }
    Ok(())
}

async fn run<F>(lease: &RuntimeLease, shutdown: F, service: bool) -> Result<()>
where
    F: std::future::Future<Output = ()>,
{
    let engine = if service || crate::docker_profile().is_some() {
        Engine::open_managed(lease.profile())?
    } else {
        Engine::open(lease.profile())?
    };
    let server = control::start_daemon(engine.clone(), lease).await?;
    let signal = signal();
    tokio::pin!(shutdown, signal);
    tokio::select! {
        _ = server.initialized() => {}
        _ = server.stop_requested() => {
            server.shutdown().await;
            return Ok(());
        }
        result = &mut signal => {
            server.shutdown().await;
            return result;
        }
        _ = &mut shutdown => {
            server.shutdown().await;
            return Ok(());
        }
    }
    let mut workers = tokio::task::JoinSet::new();
    workers.spawn(engine.clone().run_scheduler());
    workers.spawn(engine.clone().run_notification_worker());
    workers.spawn(engine.clone().run_notification_sockets());
    workers.spawn(engine.clone().run_telegram_worker());
    workers.spawn(engine.clone().run_plugin_event_worker());
    workers.spawn(engine.clone().run_plugin_service_worker());
    workers.spawn(engine.clone().run_media_server_callback_worker());
    workers.spawn(engine.clone().run_intake_monitor());
    workers.spawn(engine.clone().run_library_watcher());
    workers.spawn(engine.clone().run_remote_library_watcher());
    workers.spawn(engine.clone().run_music_library_watcher());
    if let Err(error) = engine.start_mcp_server().await {
        tracing::warn!(code=%error.code, "MCP startup deferred");
    }
    if let Err(error) = engine.start_media_server_callbacks().await {
        tracing::warn!(code=%error.code, "Media-server callback startup deferred");
    }
    server.mark_ready();
    tracing::info!(pid = std::process::id(), "MoviePilot daemon ready");
    let outcome = tokio::select! {
        _=server.stop_requested()=>Ok(()),
        result=&mut signal=>result,
        _=&mut shutdown=>Ok(()),
        _=workers.join_next()=>Err(AppError::new("daemon_worker", "A daemon background worker stopped unexpectedly. Review the daily daemon log before restarting.")),
    };
    // Stop admission and the scheduling loops before requesting cancellation.
    // Existing durable operation journals remain authoritative on next startup.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    workers.abort_all();
    cancel_jobs(&engine);
    // Close both admission paths in the same poll. An OS signal must not leave
    // control commands enabled while the MCP listener drains, or vice versa.
    let (mcp, callbacks, ()) = tokio::join!(
        engine.stop_mcp_server(),
        engine.stop_media_server_callbacks(),
        server.shutdown()
    );
    if let Err(error) = callbacks {
        tracing::warn!(code=%error.code, "Media-server callback listener shutdown deferred");
    }
    if let Err(error) = mcp {
        tracing::warn!(code=%error.code, "MCP listener shutdown deferred");
    }
    if tokio::time::timeout_at(deadline, async {
        while workers.join_next().await.is_some() {}
    })
    .await
    .is_err()
    {
        tracing::warn!("Background worker shutdown exceeded the grace period");
    }
    while tokio::time::Instant::now() < deadline {
        if cancel_jobs(&engine) == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tracing::info!("MoviePilot daemon stopped");
    outcome
}

fn cancel_jobs(engine: &Engine) -> usize {
    let Ok(jobs) = engine.db.list::<Job>("jobs") else {
        return 0;
    };
    let mut running = 0;
    for job in jobs.iter().filter(|job| job.state == "running") {
        running += 1;
        let _ = engine.cancel_job(&job.id);
    }
    running
}

/// Host one profile until an explicit daemon stop or operating-system signal.
/// This entry point is silent: clients discover readiness through local control.
/// Call it from a dedicated daemon process, before initializing any GUI host.
pub async fn serve(profile: &Path) -> Result<()> {
    serve_until(profile, std::future::pending::<()>(), false).await
}

pub async fn serve_service(profile: &Path) -> Result<()> {
    #[cfg(unix)]
    service_identity()?;
    serve_until(profile, std::future::pending::<()>(), true).await
}

#[cfg(unix)]
fn service_identity() -> Result<()> {
    use crate::service;
    let (user, group) = if cfg!(target_os = "macos") {
        (service::MACOS_USER, service::MACOS_GROUP)
    } else {
        (service::LINUX_USER, service::LINUX_GROUP)
    };
    let required_uid = service::unix_user(user)?;
    let required_gid = service::unix_group(group)?;
    // SAFETY: geteuid and getegid take no arguments.
    if unsafe { libc::geteuid() } == required_uid && unsafe { libc::getegid() } == required_gid {
        Ok(())
    } else {
        Err(AppError::new(
            "service_account",
            "The MoviePilot service must run under its dedicated system user and group.",
        ))
    }
}

/// Host one profile until an explicit daemon stop, an operating-system signal,
/// or the caller-provided shutdown future completes. The service dispatcher uses
/// the last form to bridge a service-manager stop request into the same drain.
pub(crate) async fn serve_until<F>(profile: &Path, shutdown: F, service: bool) -> Result<()>
where
    F: std::future::Future<Output = ()>,
{
    let lease = if service {
        RuntimeLease::acquire_service(profile)?
    } else {
        RuntimeLease::acquire(profile)?
    };
    #[cfg(unix)]
    if service {
        crate::private::directory(&lease.profile().join("moviepilot.db"))?;
    }
    launch::clear_failure(lease.profile());
    let _logging = match logging::initialize(lease.profile()) {
        Ok(logging) => logging,
        Err(error) => {
            launch::publish_failure(lease.profile(), &error);
            return Err(error);
        }
    };
    let result = run(&lease, shutdown, service).await;
    if let Err(error) = &result {
        tracing::error!(code=%error.code, "MoviePilot daemon failed");
        launch::publish_failure(lease.profile(), error);
    }
    result
}
