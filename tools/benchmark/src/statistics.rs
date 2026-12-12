//! Descriptive statistics for repeated benchmark measurements.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Statistics {
    pub count: usize,
    pub median: f64,
    pub min: f64,
    pub max: f64,
    pub mean: f64,
    pub stddev: f64,
}

impl Statistics {
    pub fn new(samples: &[f64]) -> Option<Self> {
        if samples.is_empty() || samples.iter().any(|v| !v.is_finite()) {
            return None;
        }

        let mut sorted = samples.to_vec();
        sorted.sort_unstable_by(f64::total_cmp);

        let count = sorted.len();
        let middle = count / 2;

        let median = if count.is_multiple_of(2) {
            (sorted[middle - 1] + sorted[middle]) / 2.0
        } else {
            sorted[middle]
        };

        let mean = sorted.iter().sum::<f64>() / count as f64;

        let variance = if count > 1 {
            sorted
                .iter()
                .map(|value| (value - mean).powi(2))
                .sum::<f64>()
                / (count - 1) as f64
        } else {
            0.0
        };

        Some(Self {
            count,
            median,
            min: sorted[0],
            max: sorted[count - 1],
            mean,
            stddev: variance.sqrt(),
        })
    }

    /// Coefficient of variation as a percentage.
    pub fn cv(&self) -> f64 {
        if self.mean == 0.0 {
            0.0
        } else {
            self.stddev / self.mean.abs() * 100.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_empty_samples() {
        assert!(Statistics::new(&[]).is_none());
    }

    #[test]
    fn rejects_non_finite_samples() {
        assert!(Statistics::new(&[1.0, f64::NAN]).is_none());
        assert!(Statistics::new(&[f64::INFINITY]).is_none());
    }

    #[test]
    fn calculates_odd_median() {
        let stats = Statistics::new(&[5.0, 1.0, 3.0]).unwrap();

        assert_eq!(stats.median, 3.0);
        assert_eq!(stats.min, 1.0);
        assert_eq!(stats.max, 5.0);
        assert_eq!(stats.mean, 3.0);
    }

    #[test]
    fn calculates_even_median() {
        let stats = Statistics::new(&[4.0, 1.0, 3.0, 2.0]).unwrap();

        assert_eq!(stats.median, 2.5);
    }

    #[test]
    fn calculates_sample_standard_deviation() {
        let stats = Statistics::new(&[1.0, 2.0, 3.0]).unwrap();

        assert_eq!(stats.stddev, 1.0);
        assert_eq!(stats.cv(), 50.0);
    }

    #[test]
    fn identical_samples_have_no_variance() {
        let stats = Statistics::new(&[42.0; 10]).unwrap();

        assert_eq!(stats.stddev, 0.0);
        assert_eq!(stats.cv(), 0.0);
    }

    #[test]
    fn handles_single_sample() {
        let stats = Statistics::new(&[42.0]).unwrap();

        assert_eq!(stats.count, 1);
        assert_eq!(stats.median, 42.0);
        assert_eq!(stats.stddev, 0.0);
    }

    #[test]
    fn handles_zero_mean() {
        let stats = Statistics::new(&[0.0; 4]).unwrap();

        assert_eq!(stats.cv(), 0.0);
    }
}
