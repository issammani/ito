//! Extraction of measurements from Ito benchmark output.

use std::collections::BTreeMap;

pub type Measurements = BTreeMap<String, f64>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Higher,
    Lower,
}

pub fn direction(metric: &str) -> Direction {
    if metric.ends_with("/mib_per_second") {
        Direction::Higher
    } else {
        Direction::Lower
    }
}

pub fn parse(benchmark: &str, output: &str) -> Result<Measurements, String> {
    let mut measurements = Measurements::new();

    for line in output.lines() {
        let fields: Vec<_> = line.split_whitespace().collect();

        if fields.is_empty() {
            continue;
        }

        match benchmark {
            "storage" => parse_storage(&fields, &mut measurements)?,
            "optimization" => parse_optimization(&fields, &mut measurements)?,
            _ => return Err(format!("unknown benchmark: {benchmark}")),
        }
    }

    if measurements.is_empty() {
        return Err(format!("no measurements found for {benchmark}"));
    }

    Ok(measurements)
}

fn insert(measurements: &mut Measurements, key: String, value: &str) -> Result<(), String> {
    let value = value
        .parse::<f64>()
        .map_err(|_| format!("invalid measurement for {key}: {value}"))?;

    if !value.is_finite() || value < 0.0 {
        return Err(format!("invalid measurement for {key}: {value}"));
    }

    if measurements.insert(key.clone(), value).is_some() {
        return Err(format!("duplicate measurement: {key}"));
    }

    Ok(())
}

fn parse_storage(fields: &[&str], measurements: &mut Measurements) -> Result<(), String> {
    let workload = fields[0];

    if !matches!(workload, "zero" | "repeated" | "runs" | "mixed" | "random") {
        return Ok(());
    }

    if fields.len() < 3 {
        return Err(format!("incomplete storage row: {workload}"));
    }

    let count = fields.len();

    insert(
        measurements,
        format!("storage/{workload}/write/mib_per_second"),
        fields[count - 2],
    )?;

    insert(
        measurements,
        format!("storage/{workload}/read/mib_per_second"),
        fields[count - 1],
    )
}

fn parse_optimization(fields: &[&str], measurements: &mut Measurements) -> Result<(), String> {
    let mode = fields[0];

    if !matches!(mode, "raw" | "adaptive" | "optimized") {
        return Ok(());
    }

    if fields.len() != 8 {
        return Err(format!("invalid optimization row: {mode}"));
    }

    insert(
        measurements,
        format!("optimization/{mode}/read/mib_per_second"),
        fields[5],
    )?;

    insert(
        measurements,
        format!("optimization/{mode}/storage/kib"),
        fields[3],
    )?;

    if mode == "optimized" {
        insert(
            measurements,
            "optimization/optimized/duration/ms".into(),
            fields[6],
        )?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_storage_throughput() {
        let output = "repeated 0 256 5 98.05% 296.13 5384.80";

        let metrics = parse("storage", output).unwrap();

        assert_eq!(metrics["storage/repeated/write/mib_per_second"], 296.13,);

        assert_eq!(metrics["storage/repeated/read/mib_per_second"], 5384.80,);
    }

    #[test]
    fn parses_optimization_metrics() {
        let output = "optimized 32 96 140 72.66% 59.38 2.72 32";

        let metrics = parse("optimization", output).unwrap();

        assert_eq!(metrics["optimization/optimized/read/mib_per_second"], 59.38,);

        assert_eq!(metrics["optimization/optimized/storage/kib"], 140.0,);

        assert_eq!(metrics["optimization/optimized/duration/ms"], 2.72,);
    }

    #[test]
    fn excludes_unmeasured_optimization_duration() {
        let output = "raw 128 0 512 0.00% 104.60 0.00 0";

        let metrics = parse("optimization", output).unwrap();

        assert_eq!(metrics.len(), 2);
    }

    #[test]
    fn rejects_missing_measurements() {
        assert!(parse("storage", "no benchmark results").is_err());
    }

    #[test]
    fn rejects_duplicate_measurements() {
        let output = "\
raw 128 0 512 0.00% 104.60 0.00 0
raw 128 0 512 0.00% 104.60 0.00 0";

        assert!(parse("optimization", output).is_err());
    }

    #[test]
    fn identifies_metric_direction() {
        assert_eq!(
            direction("storage/random/read/mib_per_second"),
            Direction::Higher,
        );

        assert_eq!(
            direction("optimization/optimized/duration/ms"),
            Direction::Lower,
        );
    }
}
