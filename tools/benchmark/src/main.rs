//! Ito benchmark reliability and regression detection.

mod baseline;
mod metrics;
mod runner;
mod statistics;

use std::path::PathBuf;
use std::process::ExitCode;

use baseline::{Baseline, Comparison};

const DEFAULT_RUNS: usize = 10;
const DEFAULT_WARMUPS: usize = 1;
const DEFAULT_THRESHOLD: f64 = 5.0;
const HIGH_VARIANCE: f64 = 5.0;

struct Options {
    runs: usize,
    warmups: usize,
    threshold: f64,
    save: Option<String>,
    baseline: Option<String>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            runs: DEFAULT_RUNS,
            warmups: DEFAULT_WARMUPS,
            threshold: DEFAULT_THRESHOLD,
            save: None,
            baseline: None,
        }
    }
}

fn options() -> Result<Options, String> {
    let mut options = Options::default();
    let mut args = std::env::args().skip(1);

    while let Some(argument) = args.next() {
        let value = args
            .next()
            .ok_or_else(|| format!("missing value for {argument}"))?;

        match argument.as_str() {
            "--runs" => {
                options.runs = value.parse().map_err(|_| "invalid runs")?;
            }
            "--warmups" => {
                options.warmups = value.parse().map_err(|_| "invalid warmups")?;
            }
            "--threshold" => {
                options.threshold = value.parse().map_err(|_| "invalid threshold")?;
            }
            "--save" => options.save = Some(value),
            "--baseline" => options.baseline = Some(value),
            _ => return Err(format!("unknown argument: {argument}")),
        }
    }

    if options.runs < 2 {
        return Err("at least two measured runs are required".into());
    }

    if !options.threshold.is_finite() || options.threshold < 0.0 {
        return Err("threshold must be finite and non-negative".into());
    }

    Ok(options)
}

fn result_path(name: &str) -> Result<PathBuf, String> {
    if name.is_empty()
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
        || matches!(name, "." | "..")
    {
        return Err(format!("invalid result name: {name}"));
    }

    Ok(PathBuf::from("benches/results").join(format!("{name}.tsv")))
}

fn print_results(results: &runner::Results) {
    println!();
    println!(
        "{:<50} {:>12} {:>12} {:>12} {:>12} {:>8}",
        "Metric", "Median", "Min", "Max", "Stddev", "CV %",
    );

    println!("{}", "-".repeat(113));

    for (key, stats) in results {
        println!(
            "{:<50} {:>12.2} {:>12.2} {:>12.2} {:>12.2} {:>8.2}",
            key,
            stats.median,
            stats.min,
            stats.max,
            stats.stddev,
            stats.cv(),
        );

        if stats.cv() > HIGH_VARIANCE {
            eprintln!("warning: high variance for {key}");
        }
    }
}

fn compare_results(
    baseline: &Baseline,
    current: &Baseline,
    threshold: f64,
) -> Result<bool, String> {
    for key in ["cpu", "os", "rust"] {
        if baseline.metadata.get(key) != current.metadata.get(key) {
            return Err(format!("baseline environment differs: {key}"));
        }
    }

    if !baseline.results.keys().eq(current.results.keys()) {
        return Err("baseline measurement set differs".into());
    }

    println!();
    println!(
        "{:<50} {:>10} {:>12} {:>12}",
        "Metric", "Change %", "Threshold %", "Result",
    );

    println!("{}", "-".repeat(88));

    let mut regressed = false;

    for (key, stats) in &current.results {
        let previous = &baseline.results[key];

        let change = baseline::compare(key, previous, stats, threshold);

        println!(
            "{:<50} {:>+10.2} {:>12.2} {:>12?}",
            key, change.percent, change.threshold, change.comparison,
        );

        regressed |= change.comparison == Comparison::Regressed;
    }

    Ok(regressed)
}

fn run() -> Result<bool, String> {
    let options = options()?;

    let previous = options
        .baseline
        .as_deref()
        .map(|name| Baseline::load(&result_path(name)?))
        .transpose()?;

    let mut metadata = runner::metadata();

    metadata.insert("runs".into(), options.runs.to_string());
    metadata.insert("warmups".into(), options.warmups.to_string());

    println!("Ito: Benchmark reliability");

    for (key, value) in &metadata {
        println!("{key}: {value}");
    }

    let current = Baseline {
        metadata,
        results: runner::run(options.runs, options.warmups)?,
    };

    print_results(&current.results);

    let regressed = if let Some(previous) = previous {
        compare_results(&previous, &current, options.threshold)?
    } else {
        false
    };

    if let Some(name) = options.save {
        let path = result_path(&name)?;

        current.save(&path)?;

        println!();
        println!("Saved results: {}", path.display());
    }

    Ok(regressed)
}

fn main() -> ExitCode {
    match run() {
        Ok(false) => ExitCode::SUCCESS,
        Ok(true) => {
            eprintln!("Performance regressions detected.");
            ExitCode::from(1)
        }
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::from(2)
        }
    }
}
