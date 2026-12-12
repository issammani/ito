//! Persistent benchmark baselines and regression detection.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use crate::metrics::{Direction, direction};
use crate::runner::Results;
use crate::statistics::Statistics;

const FORMAT_VERSION: &str = "ito-benchmark-v1";
const NOISE_MULTIPLIER: f64 = 3.0;

pub struct Baseline {
    pub metadata: BTreeMap<String, String>,
    pub results: Results,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Comparison {
    Stable,
    Improved,
    Regressed,
}

#[derive(Debug, Clone, Copy)]
pub struct Change {
    pub percent: f64,
    pub threshold: f64,
    pub comparison: Comparison,
}

pub fn compare(
    metric: &str,
    baseline: &Statistics,
    current: &Statistics,
    minimum_threshold: f64,
) -> Change {
    let threshold = minimum_threshold.max(NOISE_MULTIPLIER * baseline.cv().hypot(current.cv()));

    let percent = if baseline.median == 0.0 {
        if current.median == 0.0 {
            0.0
        } else {
            f64::INFINITY
        }
    } else {
        (current.median - baseline.median) / baseline.median * 100.0
    };

    let improvement = match direction(metric) {
        Direction::Higher => percent,
        Direction::Lower => -percent,
    };

    let comparison = if improvement < -threshold {
        Comparison::Regressed
    } else if improvement > threshold {
        Comparison::Improved
    } else {
        Comparison::Stable
    };

    Change {
        percent,
        threshold,
        comparison,
    }
}

impl Baseline {
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let mut output = String::new();

        writeln!(output, "{FORMAT_VERSION}").unwrap();

        for (key, value) in &self.metadata {
            let value = value.replace(['\t', '\n', '\r'], " ");

            writeln!(output, "meta\t{key}\t{value}").unwrap();
        }

        for (key, stats) in &self.results {
            writeln!(
                output,
                "metric\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                key, stats.count, stats.median, stats.min, stats.max, stats.mean, stats.stddev,
            )
            .unwrap();
        }

        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }

        fs::write(path, output).map_err(|error| error.to_string())
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        let input = fs::read_to_string(path).map_err(|error| error.to_string())?;

        Self::parse(&input)
    }

    fn parse(input: &str) -> Result<Self, String> {
        let mut lines = input.lines();

        if lines.next() != Some(FORMAT_VERSION) {
            return Err("unsupported benchmark result format".into());
        }

        let mut metadata = BTreeMap::new();
        let mut results = Results::new();

        for line in lines {
            let fields: Vec<_> = line.split('\t').collect();

            match fields.as_slice() {
                ["meta", key, value] => {
                    if metadata.insert((*key).into(), (*value).into()).is_some() {
                        return Err(format!("duplicate metadata: {key}"));
                    }
                }
                ["metric", key, count, median, min, max, mean, stddev] => {
                    let stats = Statistics {
                        count: count.parse().map_err(|_| "invalid sample count")?,
                        median: number(median)?,
                        min: number(min)?,
                        max: number(max)?,
                        mean: number(mean)?,
                        stddev: number(stddev)?,
                    };

                    if stats.count < 2
                        || stats.min > stats.median
                        || stats.median > stats.max
                        || stats.mean < stats.min
                        || stats.mean > stats.max
                    {
                        return Err(format!("invalid statistics: {key}"));
                    }

                    if results.insert((*key).into(), stats).is_some() {
                        return Err(format!("duplicate metric: {key}"));
                    }
                }
                _ => return Err(format!("invalid baseline row: {line}")),
            }
        }

        if results.is_empty() {
            return Err("baseline contains no measurements".into());
        }

        Ok(Self { metadata, results })
    }
}

fn number(value: &str) -> Result<f64, String> {
    let parsed = value
        .parse::<f64>()
        .map_err(|_| format!("invalid number: {value}"))?;

    if !parsed.is_finite() || parsed < 0.0 {
        return Err(format!("invalid number: {value}"));
    }

    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats(value: f64) -> Statistics {
        Statistics::new(&[value; 10]).unwrap()
    }

    #[test]
    fn detects_throughput_regression() {
        let change = compare("read/mib_per_second", &stats(100.0), &stats(90.0), 5.0);

        assert_eq!(change.comparison, Comparison::Regressed);
        assert_eq!(change.percent, -10.0);
    }

    #[test]
    fn detects_latency_regression() {
        let change = compare("duration/ms", &stats(100.0), &stats(110.0), 5.0);

        assert_eq!(change.comparison, Comparison::Regressed);
    }

    #[test]
    fn detects_throughput_improvement() {
        let change = compare("read/mib_per_second", &stats(100.0), &stats(120.0), 5.0);

        assert_eq!(change.comparison, Comparison::Improved);
    }

    #[test]
    fn tolerates_small_changes() {
        let change = compare("read/mib_per_second", &stats(100.0), &stats(98.0), 5.0);

        assert_eq!(change.comparison, Comparison::Stable);
    }

    #[test]
    fn adjusts_threshold_for_noise() {
        let baseline = Statistics::new(&[90.0, 100.0, 110.0]).unwrap();
        let current = Statistics::new(&[85.0, 95.0, 105.0]).unwrap();

        let change = compare("read/mib_per_second", &baseline, &current, 5.0);

        assert!(change.threshold > 5.0);
        assert_eq!(change.comparison, Comparison::Stable);
    }

    #[test]
    fn parses_saved_statistics() {
        let baseline = Baseline::parse(
            "ito-benchmark-v1\n\
             meta\tcpu\tApple M4 Pro\n\
             metric\tread/mib_per_second\t10\t100\t90\t110\t100\t5\n",
        )
        .unwrap();

        assert_eq!(baseline.metadata["cpu"], "Apple M4 Pro");
        assert_eq!(baseline.results["read/mib_per_second"].median, 100.0);
    }

    #[test]
    fn rejects_unknown_format() {
        assert!(Baseline::parse("unknown\n").is_err());
    }
}
