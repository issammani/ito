//! Logical block access statistics.

/// Type of access performed on a logical block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessKind {
    Read,
    Write,
}

/// Monotonically increasing logical access clock.
///
/// Independent of wall-clock time and platform-specific APIs.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct AccessClock {
    tick: u64,
}

impl AccessClock {
    /// Creates a clock starting at zero.
    pub const fn new() -> Self {
        Self { tick: 0 }
    }

    /// Returns the current logical time.
    pub const fn now(&self) -> u64 {
        self.tick
    }

    /// Advances the clock and returns the new logical time.
    pub fn advance(&mut self) -> u64 {
        self.tick = self.tick.saturating_add(1);
        self.tick
    }
}

/// Access history associated with a logical block.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct AccessStats {
    reads: u64,
    writes: u64,
    last_read: u64,
    last_write: u64,
}

impl AccessStats {
    /// Creates empty access statistics.
    pub const fn new() -> Self {
        Self {
            reads: 0,
            writes: 0,
            last_read: 0,
            last_write: 0,
        }
    }

    /// Returns the number of read accesses.
    pub const fn reads(&self) -> u64 {
        self.reads
    }

    /// Returns the number of write accesses.
    pub const fn writes(&self) -> u64 {
        self.writes
    }

    /// Returns the total number of accesses.
    pub const fn accesses(&self) -> u64 {
        self.reads.saturating_add(self.writes)
    }

    /// Returns the logical time of the most recent read.
    pub const fn last_read(&self) -> Option<u64> {
        if self.reads == 0 {
            None
        } else {
            Some(self.last_read)
        }
    }

    /// Returns the logical time of the most recent write.
    pub const fn last_write(&self) -> Option<u64> {
        if self.writes == 0 {
            None
        } else {
            Some(self.last_write)
        }
    }

    /// Returns the logical time of the most recent access.
    pub const fn last_access(&self) -> Option<u64> {
        if !self.is_accessed() {
            return None;
        }

        if self.last_read > self.last_write {
            Some(self.last_read)
        } else {
            Some(self.last_write)
        }
    }

    /// Returns the elapsed logical time since the most recent access.
    pub fn age(&self, clock: &AccessClock) -> Option<u64> {
        self.last_access()
            .map(|last| clock.now().saturating_sub(last))
    }

    /// Returns whether the block has been accessed.
    pub const fn is_accessed(&self) -> bool {
        self.reads != 0 || self.writes != 0
    }

    /// Records an access and advances the logical clock.
    pub fn record(&mut self, kind: AccessKind, clock: &mut AccessClock) {
        let tick = clock.advance();

        match kind {
            AccessKind::Read => {
                self.reads = self.reads.saturating_add(1);
                self.last_read = tick;
            }
            AccessKind::Write => {
                self.writes = self.writes.saturating_add(1);
                self.last_write = tick;
            }
        }
    }

    /// Clears the access history.
    pub fn reset(&mut self) {
        *self = Self::new();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_starts_at_zero() {
        let clock = AccessClock::new();

        assert_eq!(clock.now(), 0);
    }

    #[test]
    fn clock_advances_monotonically() {
        let mut clock = AccessClock::new();

        assert_eq!(clock.advance(), 1);
        assert_eq!(clock.advance(), 2);
        assert_eq!(clock.advance(), 3);
        assert_eq!(clock.now(), 3);
    }

    #[test]
    fn clock_saturates() {
        let mut clock = AccessClock { tick: u64::MAX - 1 };

        assert_eq!(clock.advance(), u64::MAX);
        assert_eq!(clock.advance(), u64::MAX);
    }

    #[test]
    fn statistics_start_empty() {
        let stats = AccessStats::new();
        let clock = AccessClock::new();

        assert_eq!(stats.reads(), 0);
        assert_eq!(stats.writes(), 0);
        assert_eq!(stats.accesses(), 0);
        assert_eq!(stats.last_read(), None);
        assert_eq!(stats.last_write(), None);
        assert_eq!(stats.last_access(), None);
        assert_eq!(stats.age(&clock), None);
        assert!(!stats.is_accessed());
    }

    #[test]
    fn records_read_access() {
        let mut stats = AccessStats::new();
        let mut clock = AccessClock::new();

        stats.record(AccessKind::Read, &mut clock);

        assert_eq!(stats.reads(), 1);
        assert_eq!(stats.writes(), 0);
        assert_eq!(stats.accesses(), 1);
        assert_eq!(stats.last_read(), Some(1));
        assert_eq!(stats.last_write(), None);
        assert_eq!(stats.last_access(), Some(1));
        assert!(stats.is_accessed());
    }

    #[test]
    fn records_write_access() {
        let mut stats = AccessStats::new();
        let mut clock = AccessClock::new();

        stats.record(AccessKind::Write, &mut clock);

        assert_eq!(stats.reads(), 0);
        assert_eq!(stats.writes(), 1);
        assert_eq!(stats.accesses(), 1);
        assert_eq!(stats.last_read(), None);
        assert_eq!(stats.last_write(), Some(1));
        assert_eq!(stats.last_access(), Some(1));
        assert!(stats.is_accessed());
    }

    #[test]
    fn accumulates_accesses() {
        let mut stats = AccessStats::new();
        let mut clock = AccessClock::new();

        for _ in 0..10 {
            stats.record(AccessKind::Read, &mut clock);
        }

        for _ in 0..5 {
            stats.record(AccessKind::Write, &mut clock);
        }

        assert_eq!(stats.reads(), 10);
        assert_eq!(stats.writes(), 5);
        assert_eq!(stats.accesses(), 15);
        assert_eq!(stats.last_read(), Some(10));
        assert_eq!(stats.last_write(), Some(15));
        assert_eq!(stats.last_access(), Some(15));
    }

    #[test]
    fn reads_preserve_last_write() {
        let mut stats = AccessStats::new();
        let mut clock = AccessClock::new();

        stats.record(AccessKind::Write, &mut clock);
        stats.record(AccessKind::Read, &mut clock);
        stats.record(AccessKind::Read, &mut clock);

        assert_eq!(stats.last_read(), Some(3));
        assert_eq!(stats.last_write(), Some(1));
        assert_eq!(stats.last_access(), Some(3));
    }

    #[test]
    fn writes_preserve_last_read() {
        let mut stats = AccessStats::new();
        let mut clock = AccessClock::new();

        stats.record(AccessKind::Read, &mut clock);
        stats.record(AccessKind::Write, &mut clock);
        stats.record(AccessKind::Write, &mut clock);

        assert_eq!(stats.last_read(), Some(1));
        assert_eq!(stats.last_write(), Some(3));
        assert_eq!(stats.last_access(), Some(3));
    }

    #[test]
    fn tracks_independent_access_times() {
        let mut stats = AccessStats::new();
        let mut clock = AccessClock::new();

        stats.record(AccessKind::Read, &mut clock);
        stats.record(AccessKind::Write, &mut clock);

        assert_eq!(stats.last_read(), Some(1));
        assert_eq!(stats.last_write(), Some(2));
        assert_eq!(stats.last_access(), Some(2));

        stats.record(AccessKind::Read, &mut clock);

        assert_eq!(stats.last_read(), Some(3));
        assert_eq!(stats.last_write(), Some(2));
        assert_eq!(stats.last_access(), Some(3));

        stats.record(AccessKind::Write, &mut clock);

        assert_eq!(stats.last_read(), Some(3));
        assert_eq!(stats.last_write(), Some(4));
        assert_eq!(stats.last_access(), Some(4));
    }

    #[test]
    fn tracks_age_across_blocks() {
        let mut first = AccessStats::new();
        let mut second = AccessStats::new();
        let mut clock = AccessClock::new();

        first.record(AccessKind::Read, &mut clock);

        assert_eq!(first.age(&clock), Some(0));

        second.record(AccessKind::Read, &mut clock);
        second.record(AccessKind::Write, &mut clock);

        assert_eq!(first.age(&clock), Some(2));
        assert_eq!(second.age(&clock), Some(0));
    }

    #[test]
    fn accessing_block_resets_age() {
        let mut stats = AccessStats::new();
        let mut clock = AccessClock::new();

        stats.record(AccessKind::Read, &mut clock);

        clock.advance();
        clock.advance();

        assert_eq!(stats.age(&clock), Some(2));

        stats.record(AccessKind::Read, &mut clock);

        assert_eq!(stats.age(&clock), Some(0));
    }

    #[test]
    fn read_counter_saturates() {
        let mut stats = AccessStats {
            reads: u64::MAX,
            ..AccessStats::new()
        };

        let mut clock = AccessClock::new();

        stats.record(AccessKind::Read, &mut clock);

        assert_eq!(stats.reads(), u64::MAX);
        assert_eq!(stats.last_read(), Some(1));
    }

    #[test]
    fn write_counter_saturates() {
        let mut stats = AccessStats {
            writes: u64::MAX,
            ..AccessStats::new()
        };

        let mut clock = AccessClock::new();

        stats.record(AccessKind::Write, &mut clock);

        assert_eq!(stats.writes(), u64::MAX);
        assert_eq!(stats.last_write(), Some(1));
    }

    #[test]
    fn total_access_count_saturates() {
        let stats = AccessStats {
            reads: u64::MAX,
            writes: 1,
            ..AccessStats::new()
        };

        assert_eq!(stats.accesses(), u64::MAX);
    }

    #[test]
    fn records_accesses_when_clock_saturates() {
        let mut stats = AccessStats::new();
        let mut clock = AccessClock { tick: u64::MAX - 1 };

        stats.record(AccessKind::Read, &mut clock);
        stats.record(AccessKind::Write, &mut clock);

        assert_eq!(stats.reads(), 1);
        assert_eq!(stats.writes(), 1);
        assert_eq!(stats.last_read(), Some(u64::MAX));
        assert_eq!(stats.last_write(), Some(u64::MAX));
        assert_eq!(stats.last_access(), Some(u64::MAX));
        assert_eq!(stats.age(&clock), Some(0));
    }

    #[test]
    fn resets_statistics_without_resetting_clock() {
        let mut stats = AccessStats::new();
        let mut clock = AccessClock::new();

        stats.record(AccessKind::Read, &mut clock);
        stats.record(AccessKind::Write, &mut clock);

        stats.reset();

        assert_eq!(stats, AccessStats::new());
        assert_eq!(stats.last_read(), None);
        assert_eq!(stats.last_write(), None);
        assert_eq!(stats.last_access(), None);
        assert_eq!(clock.now(), 2);

        stats.record(AccessKind::Read, &mut clock);

        assert_eq!(stats.last_read(), Some(3));
        assert_eq!(stats.last_access(), Some(3));
    }

    #[test]
    fn default_matches_new() {
        assert_eq!(AccessClock::default(), AccessClock::new());
        assert_eq!(AccessStats::default(), AccessStats::new());
    }

    #[test]
    fn statistics_have_compact_representation() {
        assert_eq!(size_of::<AccessStats>(), 32);
        assert_eq!(size_of::<AccessClock>(), 8);
    }
}
