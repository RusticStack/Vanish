//! Limit only work about to start. The only timers belong to requests that are waiting.
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{Mutex, OwnedMutexGuard, watch};
use tokio::time::{Instant, sleep_until};

use super::{Availability, HostResources, PRESSURE_INTERVAL};

const BETWEEN_STARTS: Duration = Duration::from_secs(10);

pub(super) struct Admission {
    pub(super) protected: watch::Sender<bool>,
    last_start: Mutex<Option<Instant>>,
    checkout: Arc<Mutex<()>>,
}

impl Default for Admission {
    fn default() -> Self {
        Self {
            protected: watch::Sender::new(false),
            last_start: Mutex::default(),
            checkout: Arc::default(),
        }
    }
}

impl Admission {
    pub(super) fn enabled(&self) -> bool {
        *self.protected.borrow()
    }

    async fn off(&self) {
        let mut changes = self.protected.subscribe();
        let _ = changes.wait_for(|enabled| !enabled).await;
    }
}

impl HostResources {
    /// Turning protection off also releases callers waiting for capacity.
    pub fn protect(&self, enabled: bool) {
        self.shared
            .admission
            .protected
            .send_if_modified(|was| std::mem::replace(was, enabled) != enabled);
    }

    /// Missing measurements cannot establish sustained pressure. A burst of requests
    /// shares both readings with the pressure gauge.
    pub async fn background_busy(&self) -> bool {
        self.busy_until().await.is_some()
    }

    async fn busy_until(&self) -> Option<Instant> {
        let admission = &self.shared.admission;
        if !admission.enabled() {
            return None;
        }
        let check = async {
            let mut observed = self.sample_pressure().await;
            if observed.availability == Availability::Confirm {
                sleep_until(observed.refresh).await;
                observed = self.sample_pressure().await;
            }
            (observed.availability == Availability::Busy).then_some(observed.refresh)
        };
        tokio::select! {
            biased;
            () = admission.off() => None,
            busy = check => busy,
        }
    }

    /// Space out agent-initiated starts across all accounts. Only the head of the
    /// queue needs a timer. No workspace lease is held while a start waits here.
    pub async fn wait_for_delegation(&self) {
        let admission = &self.shared.admission;
        if !admission.enabled() {
            return;
        }
        let wait = async {
            let mut last = admission.last_start.lock().await;
            while self.background_busy().await {
                let now = Instant::now();
                match admit(&mut last, now) {
                    None => break,
                    Some(at) => sleep_until(at.min(now + PRESSURE_INTERVAL)).await,
                }
            }
        };
        tokio::select! {
            biased;
            () = admission.off() => {}
            () = wait => {}
        }
    }

    /// Even under pressure one move or background checkout can make progress.
    /// A waiting request leaves immediately on recovery or when protection is disabled.
    pub async fn reserve_checkout(&self) -> Option<OwnedMutexGuard<()>> {
        let refresh = self.busy_until().await?;
        let admission = &self.shared.admission;
        let recovered = async {
            // A failed measurement can end a restriction without changing the visible warning.
            sleep_until(refresh).await;
            while let Some(next) = self.busy_until().await {
                sleep_until(next).await;
            }
        };
        tokio::select! {
            biased;
            () = admission.off() => None,
            guard = Arc::clone(&admission.checkout).lock_owned() => Some(guard),
            () = recovered => None,
        }
    }
}

fn admit(last: &mut Option<Instant>, now: Instant) -> Option<Instant> {
    if let Some(at) = *last
        && at + BETWEEN_STARTS > now
    {
        return Some(at + BETWEEN_STARTS);
    }
    *last = Some(now);
    None
}

#[cfg(test)]
mod tests {
    use super::super::Observation;
    use super::*;

    #[test]
    fn only_a_start_that_went_ahead_moves_the_deadline() {
        let mut last = None;
        let now = Instant::now();
        assert_eq!(admit(&mut last, now), None);
        let due = now + BETWEEN_STARTS;
        assert_eq!(admit(&mut last, now), Some(due));
        assert_eq!(admit(&mut last, now + PRESSURE_INTERVAL), Some(due));
        assert_eq!(admit(&mut last, due), None);
    }

    #[tokio::test(start_paused = true)]
    async fn an_unchanged_warning_cannot_hold_a_checkout_after_a_failed_read() {
        let host = HostResources::new([], || panic!("the shared sample is fresh"));
        host.protect(true);
        let refresh = Instant::now() + Duration::from_secs(1);
        {
            let mut pressure = host.shared.pressure.lock().await;
            let mut report = pressure.tracker.report(None, Vec::new());
            report.memory = vanish_contracts::HostPressureLevel::Elevated;
            pressure.last = Some(Observation {
                refresh,
                protected: true,
                availability: Availability::Busy,
                report,
            });
        }
        let first = host.reserve_checkout().await.unwrap();
        let mut waiting = std::pin::pin!(host.reserve_checkout());
        tokio::select! {
            biased;
            _ = &mut waiting => panic!("a second checkout started"),
            () = std::future::ready(()) => {}
        }
        assert!(!host.shared.live.is_watched());
        {
            let mut pressure = host.shared.pressure.lock().await;
            let sample = pressure.last.as_mut().unwrap();
            sample.availability = Availability::Unknown;
            sample.refresh = refresh + PRESSURE_INTERVAL;
        }
        tokio::time::advance(Duration::from_secs(1)).await;
        assert!(waiting.await.is_none());
        assert!(Instant::now() < refresh + PRESSURE_INTERVAL);
        assert!(host.shared.admission.checkout.try_lock().is_err());
        drop(first);
    }

    #[tokio::test(start_paused = true)]
    async fn switching_off_releases_waiters_without_disturbing_a_checkout() {
        let host = HostResources::new([], || panic!("no system reads"));
        assert!(!host.background_busy().await);
        host.protect(true);
        {
            let mut pressure = host.shared.pressure.lock().await;
            pressure.last = Some(Observation {
                refresh: Instant::now() + PRESSURE_INTERVAL,
                protected: true,
                availability: Availability::Busy,
                report: pressure.tracker.report(None, Vec::new()),
            });
        }
        let first = host.reserve_checkout().await;
        assert!(first.is_some());
        host.wait_for_delegation().await;
        let mut checkout = std::pin::pin!(host.reserve_checkout());
        let mut start = std::pin::pin!(host.wait_for_delegation());
        tokio::select! {
            biased;
            _ = &mut checkout => panic!("a second checkout started"),
            () = &mut start => panic!("two starts went through at once"),
            () = std::future::ready(()) => {}
        }
        host.protect(false);
        assert!(checkout.await.is_none());
        start.await;
        assert!(host.shared.admission.checkout.try_lock().is_err());
        drop(first);
        assert!(host.shared.admission.checkout.try_lock().is_ok());
    }
}
