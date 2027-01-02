//! When a file counts as unchanged.
use heya_files::Stat;

const SECOND: i64 = 1_000_000_000;
/// A share tells a time in steps of 100 ns and a database keeps microseconds.
/// Each may cut or round, so the same time can come back this much apart.
const ROUNDING_NS: u64 = 2_000;

/// Whether a time on the disk is the saved one, both in nanoseconds since 1970.
/// Some programs copy a time without the part below a second.
pub fn same_time(saved_ns: i64, disk_ns: i64) -> bool {
    saved_ns.abs_diff(disk_ns) <= ROUNDING_NS
        || disk_ns.rem_euclid(SECOND) == 0
            && saved_ns.div_euclid(SECOND) == disk_ns.div_euclid(SECOND)
}

/// What a scan saves of a file to know it again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Version {
    pub size: u64,
    pub modified_ns: i64,
}

impl Version {
    /// From a time in microseconds, as databases keep it.
    pub fn from_micros(size: u64, micros: i64) -> Self {
        Self {
            size,
            modified_ns: micros.saturating_mul(1_000),
        }
    }

    /// Whether the file on the disk is this saved one.
    pub fn is(self, disk: Self) -> bool {
        self.size == disk.size && same_time(self.modified_ns, disk.modified_ns)
    }
}

impl From<&Stat> for Version {
    fn from(stat: &Stat) -> Self {
        Self {
            size: stat.size,
            modified_ns: stat.modified_ns,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: i64 = 7 * SECOND + 123_456_789;

    #[test]
    fn a_share_and_its_disk_tell_the_same_time() {
        let cut = AT - AT % 100;
        let micros = AT.div_euclid(1_000) * 1_000;
        for (saved, disk) in [(cut, AT), (AT, cut), (micros, AT), (micros, cut)] {
            assert!(same_time(saved, disk), "{saved} {disk}");
        }
        // Rounded up across a microsecond, in one place or in both.
        assert!(same_time(8 * SECOND, 8 * SECOND - 50));
        assert!(same_time(8 * SECOND + 1_000, 8 * SECOND - 50));
        assert!(!same_time(AT, AT + 3_000) && !same_time(AT, AT - 3_000));
    }

    #[test]
    fn a_copy_may_lose_the_part_of_its_time_below_a_second() {
        assert!(same_time(AT, 7 * SECOND));
        assert!(!same_time(AT, 7 * SECOND + 200_000_000));
        assert!(!same_time(AT, 8 * SECOND) && !same_time(AT, 6 * SECOND));
        // The other way round, the file was written again.
        assert!(!same_time(7 * SECOND, AT));
        // Before 1970.
        assert!(same_time(-AT, -8 * SECOND) && !same_time(-AT, -7 * SECOND));
        assert!(!same_time(i64::MIN, i64::MAX));
    }

    #[test]
    fn another_size_is_another_file() {
        let saved = Version::from_micros(5, AT / 1_000);
        let disk = |size| Version {
            size,
            modified_ns: AT,
        };
        assert!(saved.is(disk(5)) && !saved.is(disk(6)));
    }
}
