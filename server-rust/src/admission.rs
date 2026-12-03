use std::{
    collections::HashMap,
    net::{IpAddr, Ipv6Addr},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// 将 IPv4-mapped IPv6 归一为 IPv4，并按指定前缀聚合 IPv6 地址（默认 /64）。
pub fn normalize_source(ip: IpAddr, ipv6_prefix: u8) -> IpAddr {
    match ip {
        IpAddr::V4(v4) => IpAddr::V4(v4),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return IpAddr::V4(v4);
            }
            let bits = u128::from(v6);
            let masked = if ipv6_prefix == 0 {
                0
            } else if ipv6_prefix >= 128 {
                bits
            } else {
                bits & (!0u128 << (128 - u32::from(ipv6_prefix)))
            };
            IpAddr::V6(Ipv6Addr::from(masked))
        }
    }
}

pub(crate) struct AdmissionLimits {
    pub(crate) global: usize,
    pub(crate) per_source: usize,
    pub(crate) ipv6_prefix: u8,
}

pub(crate) struct AdmissionPermit {
    _global: OwnedSemaphorePermit,
    source: IpAddr,
    counts: Arc<Mutex<HashMap<IpAddr, usize>>>,
}

impl Drop for AdmissionPermit {
    fn drop(&mut self) {
        let mut counts = self
            .counts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(count) = counts.get_mut(&self.source) {
            *count -= 1;
            if *count == 0 {
                counts.remove(&self.source);
            }
        }
    }
}

pub(crate) struct AdmissionControl {
    global: Arc<Semaphore>,
    per_source: usize,
    ipv6_prefix: u8,
    counts: Arc<Mutex<HashMap<IpAddr, usize>>>,
}

impl AdmissionControl {
    pub(crate) fn new(limits: AdmissionLimits) -> Self {
        Self {
            global: Arc::new(Semaphore::new(limits.global)),
            per_source: limits.per_source,
            ipv6_prefix: limits.ipv6_prefix,
            counts: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub(crate) fn try_acquire(&self, ip: IpAddr) -> Option<AdmissionPermit> {
        let source = normalize_source(ip, self.ipv6_prefix);
        let global = self.global.clone().try_acquire_owned().ok()?;
        let mut counts = self
            .counts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let count = counts.get(&source).copied().unwrap_or(0);
        if count >= self.per_source {
            return None;
        }
        counts.insert(source, count + 1);
        drop(counts);
        Some(AdmissionPermit {
            _global: global,
            source,
            counts: self.counts.clone(),
        })
    }
}

pub(crate) struct FailureLimits {
    /// Consecutive failures from one source that trigger a lock.
    pub(crate) fail_limit: u32,
    pub(crate) lock: Duration,
    pub(crate) ipv6_prefix: u8,
    /// Upper bound on tracked sources; the oldest unlocked source is dropped first.
    pub(crate) max_sources: usize,
}

struct Failure {
    count: u32,
    last: Instant,
    locked_until: Option<Instant>,
}

impl Failure {
    fn lock_active(&self, now: Instant) -> bool {
        self.locked_until.is_some_and(|until| now < until)
    }
}

/// Counts consecutive failures per source and locks a source that reaches the limit.
/// A success clears the count; an expired lock starts a fresh count.
pub(crate) struct FailureLimiter {
    limits: FailureLimits,
    sources: Mutex<HashMap<IpAddr, Failure>>,
}

impl FailureLimiter {
    pub(crate) fn new(limits: FailureLimits) -> Self {
        Self {
            limits,
            sources: Mutex::new(HashMap::new()),
        }
    }

    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<IpAddr, Failure>> {
        self.sources
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    #[cfg(test)]
    pub(crate) fn locked(&self, ip: IpAddr, now: Instant) -> bool {
        self.lock_left(ip, now).is_some()
    }

    /// Time until the lock on this source ends, or `None` when it is not locked.
    pub(crate) fn lock_left(&self, ip: IpAddr, now: Instant) -> Option<Duration> {
        let source = normalize_source(ip, self.limits.ipv6_prefix);
        self.map()
            .get(&source)
            .and_then(|failure| failure.locked_until)
            .and_then(|until| until.checked_duration_since(now))
            .filter(|left| !left.is_zero())
    }

    /// Failures this source may still make before it is locked.
    pub(crate) fn remaining(&self, ip: IpAddr, now: Instant) -> u32 {
        let source = normalize_source(ip, self.limits.ipv6_prefix);
        match self.map().get(&source) {
            Some(failure) if failure.lock_active(now) => 0,
            Some(failure) if failure.locked_until.is_some() => self.limits.fail_limit,
            Some(failure) => self.limits.fail_limit.saturating_sub(failure.count),
            None => self.limits.fail_limit,
        }
    }

    /// Records one failure and returns whether the source is now locked.
    pub(crate) fn record_failure(&self, ip: IpAddr, now: Instant) -> bool {
        let source = normalize_source(ip, self.limits.ipv6_prefix);
        let mut map = self.map();
        if !map.contains_key(&source) && map.len() >= self.limits.max_sources {
            map.retain(|_, failure| failure.lock_active(now) || failure.locked_until.is_none());
            if map.len() >= self.limits.max_sources {
                let oldest = map
                    .iter()
                    .filter(|(_, failure)| !failure.lock_active(now))
                    .min_by_key(|(_, failure)| failure.last)
                    .map(|(source, _)| *source);
                match oldest {
                    Some(oldest) => {
                        map.remove(&oldest);
                    }
                    // Every tracked source is locked; one more cannot be stored.
                    None => return false,
                }
            }
        }
        let failure = map.entry(source).or_insert(Failure {
            count: 0,
            last: now,
            locked_until: None,
        });
        if failure.lock_active(now) {
            return true;
        }
        if failure.locked_until.take().is_some() {
            failure.count = 0;
        }
        failure.count = failure.count.saturating_add(1);
        failure.last = now;
        if failure.count >= self.limits.fail_limit {
            failure.locked_until = Some(now + self.limits.lock);
            return true;
        }
        false
    }

    pub(crate) fn record_success(&self, ip: IpAddr) {
        let source = normalize_source(ip, self.limits.ipv6_prefix);
        self.map().remove(&source);
    }

    #[cfg(test)]
    fn tracked(&self) -> usize {
        self.map().len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn limiter() -> FailureLimiter {
        FailureLimiter::new(FailureLimits {
            fail_limit: 5,
            lock: Duration::from_secs(60),
            ipv6_prefix: 64,
            max_sources: 16,
        })
    }

    #[test]
    fn five_failures_lock_the_source_for_sixty_seconds() {
        let limiter = limiter();
        let ip: IpAddr = "192.168.1.20".parse().unwrap();
        let start = Instant::now();
        for attempt in 0..4 {
            assert_eq!(limiter.remaining(ip, start), 5 - attempt);
            assert!(!limiter.record_failure(ip, start));
        }
        assert!(limiter.record_failure(ip, start), "fifth failure locks");
        assert!(limiter.locked(ip, start + Duration::from_secs(59)));
        assert_eq!(limiter.remaining(ip, start + Duration::from_secs(59)), 0);
        assert!(!limiter.locked(ip, start + Duration::from_secs(60)));
        assert_eq!(limiter.remaining(ip, start + Duration::from_secs(60)), 5);
    }

    #[test]
    fn ipv4_counts_per_address_and_ipv6_per_64() {
        let limiter = limiter();
        let now = Instant::now();
        for _ in 0..5 {
            limiter.record_failure("192.168.1.20".parse().unwrap(), now);
            limiter.record_failure("2001:db8:1:2::1".parse().unwrap(), now);
        }
        assert!(!limiter.locked("192.168.1.21".parse().unwrap(), now));
        assert!(limiter.locked("2001:db8:1:2:ffff::9".parse().unwrap(), now));
        assert!(!limiter.locked("2001:db8:1:3::1".parse().unwrap(), now));
        assert!(limiter.locked("::ffff:192.168.1.20".parse().unwrap(), now));
    }

    #[test]
    fn success_clears_the_failure_count() {
        let limiter = limiter();
        let ip: IpAddr = "10.0.0.5".parse().unwrap();
        let now = Instant::now();
        for _ in 0..4 {
            limiter.record_failure(ip, now);
        }
        limiter.record_success(ip);
        assert_eq!(limiter.remaining(ip, now), 5);
    }

    #[test]
    fn tracked_sources_are_bounded() {
        let limiter = limiter();
        let now = Instant::now();
        for host in 0..64u8 {
            limiter.record_failure(IpAddr::from([10, 0, 1, host]), now);
        }
        assert!(limiter.tracked() <= 16);
    }

    #[test]
    fn permits_are_bounded_and_released() {
        let control = AdmissionControl::new(AdmissionLimits {
            global: 2,
            per_source: 1,
            ipv6_prefix: 64,
        });
        let ip = "198.51.100.10".parse().unwrap();
        let first = control.try_acquire(ip).unwrap();
        assert!(control.try_acquire(ip).is_none());
        let other = control
            .try_acquire("198.51.100.11".parse().unwrap())
            .unwrap();
        assert!(
            control
                .try_acquire("198.51.100.12".parse().unwrap())
                .is_none()
        );
        drop(first);
        assert!(control.try_acquire(ip).is_some());
        drop(other);
    }
}
