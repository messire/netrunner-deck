//! A plugin's `[[startup]]` commands while the plugin is on. Switched on
//! (or linked) they start at once, switched off (or unlinked) they end with
//! everything they started, and one that fails is started again after a
//! pause: no restart of the server is needed for any of it.

use std::collections::HashMap;
use std::process::{Child, Command};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::manifest::{effective_platforms, ensure_platform_supported};
use super::plugin_manifest_available;
use crate::api::schema::InstalledPluginInfo;
use crate::app::App;
use crate::events::AppEvent;
use crate::platform::StatusCommandGuard;

/// The pause before a failed command is started again; it doubles.
const RETRY_FIRST: Duration = Duration::from_secs(2);
const RETRY_MAX: Duration = Duration::from_secs(5 * 60);
/// How soon a switch turned in another server of this machine holds here.
const WATCH_EVERY: Duration = Duration::from_secs(2);
/// One that ran this long was well: its next failure counts as the first.
const RAN_WELL: Duration = Duration::from_secs(60);

#[derive(Default)]
enum Process {
    #[default]
    NotYet,
    /// Dropped, the guard ends the command and all it started.
    Runs(StatusCommandGuard),
    Failed,
    /// The plugin was switched off.
    Stopped,
}

/// One startup command of one switched-on plugin.
pub(super) struct Service {
    plugin_id: String,
    /// Its place among the manifest's startup commands.
    index: usize,
    /// Which start of the plugin it belongs to.
    run: u64,
    /// Failures in a row before this start.
    failures: u32,
    started: Instant,
    process: Mutex<Process>,
}

impl Service {
    fn process(&self) -> std::sync::MutexGuard<'_, Process> {
        self.process.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn spawn(&self, command: &mut Command) -> std::io::Result<Child> {
        // Held while it starts, so that a stop cannot fall in between.
        let mut process = self.process();
        if matches!(*process, Process::Stopped) {
            return Err(std::io::Error::other("the plugin was switched off"));
        }
        crate::platform::configure_status_command(command);
        let mut child = command.spawn()?;
        match StatusCommandGuard::for_child(&child) {
            Ok(guard) => {
                *process = Process::Runs(guard);
                Ok(child)
            }
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                Err(err)
            }
        }
    }

    fn stop(&self) {
        *self.process() = Process::Stopped;
    }

    /// The command itself exited; what it started may still run, and hold its
    /// output open. After a failure that ends too, at once. After a good end
    /// it goes on until the plugin is switched off.
    pub(super) fn exited(&self, success: bool) {
        let mut process = self.process();
        match &mut *process {
            Process::Runs(guard) if success => guard.release_if_empty(),
            Process::Runs(_) => *process = Process::Failed,
            Process::NotYet | Process::Failed | Process::Stopped => {}
        }
    }

    /// The command ended: after which pause to try again, if at all.
    pub(super) fn ended(&self, finished: &AppEvent) -> Option<(Duration, AppEvent)> {
        let AppEvent::PluginCommandFinished { exit_code, .. } = finished else {
            return None;
        };
        if *exit_code == Some(0) {
            return None;
        }
        // It may have failed to start, or to be waited for.
        self.exited(false);
        self.retry()
    }

    fn retry(&self) -> Option<(Duration, AppEvent)> {
        if matches!(*self.process(), Process::Stopped) {
            return None;
        }
        let failures = if self.started.elapsed() >= RAN_WELL {
            0
        } else {
            self.failures
        };
        Some((
            pause(failures),
            AppEvent::PluginStartupRetry {
                plugin_id: self.plugin_id.clone(),
                index: self.index,
                run: self.run,
                failures: failures + 1,
            },
        ))
    }
}

fn pause(failures: u32) -> Duration {
    RETRY_FIRST
        .saturating_mul(2u32.saturating_pow(failures))
        .min(RETRY_MAX)
}

struct Running {
    run: u64,
    /// The plugin as it was when its commands started.
    plugin: InstalledPluginInfo,
    services: Vec<Arc<Service>>,
}

impl Running {
    /// Whether the plugin is still on and what runs is still what it starts.
    fn current(&self, plugin: &InstalledPluginInfo) -> bool {
        let old = &self.plugin;
        plugin.enabled
            && plugin.plugin_root == old.plugin_root
            && plugin.version == old.version
            && plugin.platforms == old.platforms
            && plugin.startup == old.startup
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        for service in &self.services {
            service.stop();
        }
    }
}

/// The startup commands of the plugins that are on; dropped with the
/// server, they end.
#[derive(Default)]
pub(crate) struct PluginServices {
    runs: u64,
    running: HashMap<String, Running>,
}

impl PluginServices {
    pub(super) fn has(&self, plugin_id: &str) -> bool {
        self.running.contains_key(plugin_id)
    }
}

impl App {
    /// Starts the plugin's startup commands, those of an earlier start ended
    /// first. Nothing for a plugin that is off.
    pub(super) fn start_plugin_services(&mut self, plugin: &InstalledPluginInfo) {
        self.plugin_services.running.remove(&plugin.plugin_id);
        if !plugin.enabled || !plugin_manifest_available(plugin) || plugin.startup.is_empty() {
            return;
        }
        self.plugin_services.runs += 1;
        let run = self.plugin_services.runs;
        self.plugin_services.running.insert(
            plugin.plugin_id.clone(),
            Running {
                run,
                plugin: plugin.clone(),
                services: Vec::new(),
            },
        );
        for index in 0..plugin.startup.len() {
            self.start_plugin_service(plugin, index, run, 0);
        }
    }

    fn start_plugin_service(
        &mut self,
        plugin: &InstalledPluginInfo,
        index: usize,
        run: u64,
        failures: u32,
    ) {
        let Some(startup) = plugin.startup.get(index).cloned() else {
            return;
        };
        if ensure_platform_supported(
            &effective_platforms(&startup.platforms, &plugin.platforms).clone(),
            "startup",
        )
        .is_err()
        {
            return;
        }
        let service = Arc::new(Service {
            plugin_id: plugin.plugin_id.clone(),
            index,
            run,
            failures,
            started: Instant::now(),
            process: Mutex::default(),
        });
        let mut context = self.current_plugin_context("plugin.startup");
        context.invocation_source = Some("startup".to_string());
        let started = self.start_plugin_process(
            plugin,
            None,
            Some("startup".to_string()),
            startup.command,
            &context,
            None,
            Some(service.clone()),
        );
        match started {
            Ok(_) => {
                if let Some(running) = self.plugin_services.running.get_mut(&plugin.plugin_id) {
                    running.services.retain(|s| s.index != index);
                    running.services.push(service);
                }
            }
            // Too many commands run now: later, like after a failure.
            Err(("plugin_command_limit_reached", _)) => {
                let Some((pause, retry)) = service.retry() else {
                    return;
                };
                let event_tx = self.event_tx.clone();
                if let Err(err) =
                    crate::thread_spawn::spawn_named("herdr-plugin-retry", move || {
                        std::thread::sleep(pause);
                        let _ = event_tx.blocking_send(retry);
                    })
                {
                    tracing::warn!(%err, "failed to schedule a plugin startup command");
                }
            }
            Err((_, err)) => tracing::warn!(%err, "plugin startup command not started"),
        }
    }

    /// The servers of a machine share the plugins and their switches: each
    /// one follows what the others change.
    pub(super) fn watch_plugin_registry(&self) {
        let event_tx = self.event_tx.clone();
        let mut last = crate::persist::plugin_registry::stamp();
        let watch = move || loop {
            std::thread::sleep(WATCH_EVERY);
            if event_tx.is_closed() {
                return;
            }
            let now = crate::persist::plugin_registry::stamp();
            if now != last {
                last = now;
                let _ = event_tx.blocking_send(AppEvent::PluginRegistryChanged);
            }
        };
        if let Err(err) = crate::thread_spawn::spawn_named("herdr-plugin-watch", watch) {
            tracing::warn!(%err, "plugin switches of other servers are not followed");
        }
    }

    pub(crate) fn reconcile_plugin_services(&mut self) {
        if let Err(err) = self.refresh_installed_plugins() {
            tracing::warn!(%err, "failed to read the plugin registry");
            return;
        }
        let plugins = &self.state.installed_plugins;
        self.plugin_services.running.retain(|id, running| {
            plugins
                .get(id)
                .is_some_and(|plugin| running.current(plugin))
        });
        let missing = plugins
            .values()
            .filter(|plugin| plugin.enabled && !self.plugin_services.has(&plugin.plugin_id))
            .cloned()
            .collect::<Vec<_>>();
        for plugin in missing {
            self.start_plugin_services(&plugin);
        }
    }

    pub(super) fn stop_plugin_services(&mut self, plugin_id: &str) {
        self.plugin_services.running.remove(plugin_id);
    }

    /// The pause after a failure is over: the same command again, unless the
    /// plugin was switched off or started anew meanwhile.
    pub(crate) fn retry_plugin_service(
        &mut self,
        plugin_id: &str,
        index: usize,
        run: u64,
        failures: u32,
    ) {
        if self.plugin_services.running.get(plugin_id).map(|r| r.run) != Some(run) {
            return;
        }
        let Some(plugin) = self.state.installed_plugins.get(plugin_id).cloned() else {
            return;
        };
        if plugin.enabled && plugin_manifest_available(&plugin) {
            self.start_plugin_service(&plugin, index, run, failures);
        }
    }
}
