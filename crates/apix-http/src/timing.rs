use std::time::Duration;

use apix_core::Timing;

/// Connection-establishment phases of one hop; each is `None` when the phase did not happen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ConnectionPhases {
    pub dns: Option<Duration>,
    pub connect: Option<Duration>,
    pub tls: Option<Duration>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct HopTiming {
    pub connection: ConnectionPhases,
    pub ttfb: Duration,
    pub download: Duration,
}

/// Sums hops of a redirect chain so every phase the user waited on is represented, while
/// keeping the invariant that the parts never exceed the total.
#[derive(Debug, Default)]
pub(crate) struct TimingAccumulator {
    dns: Option<Duration>,
    connect: Option<Duration>,
    tls: Option<Duration>,
    ttfb: Duration,
    download: Duration,
}

impl TimingAccumulator {
    pub fn add(&mut self, hop: HopTiming) {
        self.dns = add_optional(self.dns, hop.connection.dns);
        self.connect = add_optional(self.connect, hop.connection.connect);
        self.tls = add_optional(self.tls, hop.connection.tls);
        self.ttfb += hop.ttfb;
        self.download += hop.download;
    }

    pub fn finish(self, total: Duration) -> Timing {
        Timing {
            dns: self.dns,
            connect: self.connect,
            tls: self.tls,
            ttfb: self.ttfb,
            download: self.download,
            total,
        }
    }
}

fn add_optional(left: Option<Duration>, right: Option<Duration>) -> Option<Duration> {
    match (left, right) {
        (None, None) => None,
        (left, right) => Some(left.unwrap_or_default() + right.unwrap_or_default()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(value: u64) -> Duration {
        Duration::from_millis(value)
    }

    #[test]
    fn absent_phases_stay_none() {
        let mut accumulator = TimingAccumulator::default();
        accumulator.add(HopTiming {
            ttfb: ms(5),
            download: ms(2),
            ..HopTiming::default()
        });
        let timing = accumulator.finish(ms(10));
        assert_eq!((timing.dns, timing.connect, timing.tls), (None, None, None));
        assert_eq!(timing.total, ms(10));
    }

    #[test]
    fn hops_are_summed_and_a_phase_present_in_any_hop_is_some() {
        let mut accumulator = TimingAccumulator::default();
        accumulator.add(HopTiming {
            connection: ConnectionPhases {
                dns: Some(ms(1)),
                connect: Some(ms(2)),
                tls: None,
            },
            ttfb: ms(3),
            download: ms(4),
        });
        accumulator.add(HopTiming {
            connection: ConnectionPhases {
                dns: None,
                connect: Some(ms(5)),
                tls: Some(ms(6)),
            },
            ttfb: ms(7),
            download: ms(8),
        });
        let timing = accumulator.finish(ms(100));
        assert_eq!(timing.dns, Some(ms(1)));
        assert_eq!(timing.connect, Some(ms(7)));
        assert_eq!(timing.tls, Some(ms(6)));
        assert_eq!(timing.ttfb, ms(10));
        assert_eq!(timing.download, ms(12));
    }
}
