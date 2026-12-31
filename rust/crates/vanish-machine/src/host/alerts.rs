//! A foreground config listener needs warnings even when no gauge is showing.

use std::future::pending;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::{Instant, sleep_until};
use vanish_contracts::{HostPressure, HostPressureLevel};

use super::{HostResources, PRESSURE_INTERVAL};
use crate::live::{Publisher, Watch};

/// Shorter than the gap that starts a new warning episode.
const CHECK_RECOVERY: Duration = Duration::from_secs(20);

struct Demand {
    working: watch::Receiver<bool>,
    protected: watch::Receiver<bool>,
    gauge_until: watch::Receiver<Option<Instant>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Need {
    Alerts,
    Gauge(Instant),
    Active,
}

impl Demand {
    fn now(&mut self) -> Need {
        let working = *self.working.borrow_and_update();
        let gauge = *self.gauge_until.borrow_and_update();
        if working {
            Need::Active
        } else if let Some(until) = gauge.filter(|at| *at > Instant::now()) {
            Need::Gauge(until)
        } else {
            Need::Alerts
        }
    }

    /// Changing protection invalidates the last observation.
    async fn changed(&mut self) -> bool {
        tokio::select! {
            Ok(()) = self.working.changed() => false,
            Ok(()) = self.protected.changed() => true,
            Ok(()) = self.gauge_until.changed() => false,
            else => pending().await,
        }
    }
}

impl HostResources {
    /// One listener per server. The first client checks for existing shortages. After that
    /// an idle host only wakes for an OS signal or to check a warning that is still showing.
    #[must_use]
    pub fn watch_alerts(
        &self,
        working: watch::Receiver<bool>,
        gauge_until: watch::Receiver<Option<Instant>>,
    ) -> Watch<HostPressure> {
        let host = self.clone();
        self.shared.alerts.watch(move |publish| {
            let protected = host.shared.admission.protected.subscribe();
            host.alerts(
                Demand {
                    working,
                    protected,
                    gauge_until,
                },
                publish,
            )
        })
    }

    async fn alerts(self, mut demand: Demand, publish: Publisher<HostPressure>) {
        let mut readings = None;
        let mut sampled = self.shared.sampled.subscribe();
        let mut alarm = Alarm::default();
        let mut check = Some(Instant::now());
        loop {
            let need = demand.now();
            let deadline = match need {
                Need::Alerts => {
                    readings = None;
                    check
                }
                Need::Gauge(until) => Some(until),
                Need::Active => None,
            };
            if need != Need::Alerts {
                readings.get_or_insert_with(|| self.watch_pressure());
            }
            let next = tokio::select! {
                biased;
                policy = demand.changed() => {
                    if policy {
                        check = Some(Instant::now());
                    }
                    continue;
                }
                () = due(deadline) => {
                    if need != Need::Alerts {
                        continue;
                    }
                    Arc::new(self.sample_pressure().await.report)
                }
                // An admission can be the first to see a shortage while nobody is working.
                Ok(()) = sampled.changed(), if need == Need::Alerts => {
                    let state = self.shared.pressure.lock().await;
                    let Some(last) = &state.last else { continue };
                    Arc::new(last.report.clone())
                }
                Some(next) = async { readings.as_mut()?.next().await } => next,
                () = alarm.wait(), if need == Need::Alerts => {
                    // A reading made before this signal could miss it entirely.
                    let state = self.shared.pressure.lock().await;
                    let at = state.last.as_ref().map_or_else(Instant::now, |last| last.refresh);
                    check = Some(check.map_or(at, |due| due.min(at)));
                    continue;
                }
            };
            let recover = next.memory != HostPressureLevel::None
                || [next.disk, next.cpu, next.io].contains(&HostPressureLevel::Severe);
            check = recover.then(|| Instant::now() + CHECK_RECOVERY);
            publish.send_if_modified(|previous| {
                if previous.as_deref() == Some(&*next) {
                    return false;
                }
                *previous = Some(next);
                true
            });
        }
    }
}

async fn due(deadline: Option<Instant>) {
    let Some(at) = deadline else {
        return pending().await;
    };
    if at > Instant::now() {
        sleep_until(at).await;
    }
}

#[derive(Default)]
struct Alarm {
    #[cfg(windows)]
    low: bool,
    quiet_until: Option<Instant>,
}

impl Alarm {
    async fn wait(&mut self) {
        if let Some(until) = self.quiet_until {
            sleep_until(until).await;
        }
        #[cfg(windows)]
        {
            // The object stays signalled while memory is low. Wait for recovery before rearming.
            if crate::sys::memory_notification(!self.low).await.is_err() {
                pending::<()>().await;
            }
            self.low = !self.low;
        }
        #[cfg(target_os = "linux")]
        tokio::select! {
            () = stalls("/proc/pressure/memory", b"full 200000 2000000\0") => {}
            () = stalls("/proc/pressure/cpu", b"some 1200000 2000000\0") => {}
            () = stalls("/proc/pressure/io", b"full 600000 2000000\0") => {}
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        pending::<()>().await;
        self.quiet_until = Some(Instant::now() + PRESSURE_INTERVAL);
    }
}

/// A PSI trigger belongs to the descriptor. Closing it removes the trigger. Kernels that
/// lack it or deny permission still get normal readings while the host is active.
#[cfg(target_os = "linux")]
#[expect(
    unsafe_code,
    reason = "Tokio requires stable ownership of the descriptor"
)]
async fn stalls(path: &'static str, trigger: &'static [u8]) {
    use rustix::fs::{Mode, OFlags, open};
    use std::fs::File;
    use std::io::Write as _;
    use tokio::io::{Interest, unix::AsyncFd};

    let register = move || -> std::io::Result<File> {
        let flags = OFlags::RDWR | OFlags::NONBLOCK | OFlags::CLOEXEC;
        let mut file = File::from(open(path, flags, Mode::empty())?);
        file.write_all(trigger)?;
        Ok(file)
    };
    if let Ok(Ok(file)) = tokio::task::spawn_blocking(register).await
        // SAFETY: File owns the open descriptor exclusively. We never replace it or expose it.
        && let Ok(fd) = unsafe { AsyncFd::register_with_interest(file, Interest::PRIORITY) }
        && let Ok(event) = fd.ready(Interest::PRIORITY).await
        && event.ready().is_priority()
    {
        return;
    }
    pending().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{Availability, Observation, Tracker};

    #[tokio::test(start_paused = true)]
    async fn listeners_share_the_first_check_and_work_starts_periodic_sampling() {
        let host = HostResources::new([], || panic!("the recent reading should be reused"));
        let mut sample = Observation {
            refresh: Instant::now() + Duration::from_secs(3600),
            protected: false,
            availability: Availability::Room,
            report: Tracker::default().report(None, Vec::new()),
        };
        host.shared.pressure.lock().await.last = Some(sample.clone());
        let (work, working) = watch::channel(false);
        let (_gauges, gauge_until) = watch::channel(None);
        let mut first = host.watch_alerts(working.clone(), gauge_until.clone());
        let mut second = host.watch_alerts(working, gauge_until);
        let initial = first.next().await.unwrap();
        assert!(Arc::ptr_eq(&initial, &second.next().await.unwrap()));
        assert!(!host.shared.live.is_watched());
        sample.report.memory = HostPressureLevel::Severe;
        host.shared.pressure.lock().await.last = Some(sample);
        work.send(true).unwrap();
        let warning = first.next().await.unwrap();
        assert_eq!(warning.memory, HostPressureLevel::Severe);
        assert!(Arc::ptr_eq(&warning, &second.next().await.unwrap()));
        assert!(host.shared.live.is_watched());
        drop(first);
        assert!(host.shared.alerts.is_watched());
        drop(second);
        assert!(!host.shared.alerts.is_watched());
    }

    #[tokio::test(start_paused = true)]
    async fn an_admission_updates_idle_listeners_and_both_memory_warnings_recover() {
        for level in [HostPressureLevel::Elevated, HostPressureLevel::Severe] {
            let host = HostResources::new([], || panic!("the shared sample is fresh"));
            host.protect(true);
            let mut sample = Observation {
                refresh: Instant::now() + Duration::from_secs(3600),
                protected: true,
                availability: Availability::Room,
                report: Tracker::default().report(None, Vec::new()),
            };
            host.shared.pressure.lock().await.last = Some(sample.clone());
            let (_work, working) = watch::channel(false);
            let (_gauges, gauge_until) = watch::channel(None);
            let mut viewer = host.watch_alerts(working, gauge_until);
            assert_eq!(viewer.next().await.unwrap().memory, HostPressureLevel::None);
            assert!(!host.shared.live.is_watched());

            sample.report.memory = level;
            sample.availability = Availability::Busy;
            host.shared.pressure.lock().await.last = Some(sample.clone());
            host.shared.sampled.send(()).unwrap();
            assert_eq!(viewer.next().await.unwrap().memory, level);
            assert!(host.background_busy().await);

            let warned = Instant::now();
            sample.report.memory = HostPressureLevel::None;
            sample.availability = Availability::Room;
            host.shared.pressure.lock().await.last = Some(sample);
            let recovered = tokio::time::timeout(CHECK_RECOVERY * 2, viewer.next()).await;
            assert_eq!(recovered.unwrap().unwrap().memory, HostPressureLevel::None);
            assert_eq!(warned.elapsed(), CHECK_RECOVERY);
            assert!(!host.background_busy().await);
            assert!(!host.shared.live.is_watched());
        }
    }

    #[tokio::test(start_paused = true)]
    async fn protection_alone_never_keeps_the_gauge_running() {
        let (workers, working) = watch::channel(false);
        let (protect, protected) = watch::channel(false);
        let (gauges, gauge_until) = watch::channel(None);
        let mut demand = Demand {
            working,
            protected,
            gauge_until,
        };
        assert_eq!(demand.now(), Need::Alerts);
        let until = Instant::now() + Duration::from_secs(120);
        gauges.send(Some(until)).unwrap();
        demand.changed().await;
        assert_eq!(demand.now(), Need::Gauge(until));
        tokio::time::advance(Duration::from_secs(120)).await;
        assert_eq!(demand.now(), Need::Alerts);
        workers.send(true).unwrap();
        demand.changed().await;
        assert_eq!(demand.now(), Need::Active);
        protect.send(true).unwrap();
        assert!(demand.changed().await);
        workers.send(false).unwrap();
        assert_eq!(demand.now(), Need::Alerts);
        protect.send(false).unwrap();
        assert!(demand.changed().await);
        assert_eq!(demand.now(), Need::Alerts);
    }
}
