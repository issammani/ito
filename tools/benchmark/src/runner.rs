//! Execution and collection of independent benchmark runs.

use std::collections::BTreeMap;
use std::process::Command;

use crate::metrics;
use crate::statistics::Statistics;

pub type Results = BTreeMap<String, Statistics>;

const BENCHMARKS: &[&str] = &["storage", "optimization"];

fn execute(benchmark: &str) -> Result<String, String> {
    let output = Command::new("cargo")
        .args([
            "bench",
            "--quiet",
            "--features",
            "std",
            "--bench",
            benchmark,
        ])
        .output()
        .map_err(|error| error.to_string())?;

    if !output.status.success() {
        return Err(format!(
            "benchmark {benchmark} failed:\n{}",
            String::from_utf8_lossy(&output.stderr),
        ));
    }

    String::from_utf8(output.stdout).map_err(|error| error.to_string())
}

fn compile(benchmark: &str) -> Result<(), String> {
    let status = Command::new("cargo")
        .args([
            "bench",
            "--features",
            "std",
            "--bench",
            benchmark,
            "--no-run",
        ])
        .status()
        .map_err(|error| error.to_string())?;

    if !status.success() {
        return Err(format!("failed to compile {benchmark}"));
    }

    Ok(())
}

pub fn run(runs: usize, warmups: usize) -> Result<Results, String> {
    if runs < 2 {
        return Err("at least two measured runs are required".into());
    }

    let mut results = Results::new();

    for &benchmark in BENCHMARKS {
        compile(benchmark)?;

        for index in 0..warmups {
            eprintln!("{benchmark}: warm-up {}/{}", index + 1, warmups,);

            execute(benchmark)?;
        }

        let mut samples: BTreeMap<String, Vec<f64>> = BTreeMap::new();

        for index in 0..runs {
            eprintln!("{benchmark}: run {}/{}", index + 1, runs);

            let output = execute(benchmark)?;
            let measurements = metrics::parse(benchmark, &output)?;

            if index > 0 && !samples.keys().eq(measurements.keys()) {
                return Err(format!("measurement set changed during {benchmark}"));
            }

            for (key, value) in measurements {
                samples.entry(key).or_default().push(value);
            }
        }

        for (key, values) in samples {
            let stats =
                Statistics::new(&values).ok_or_else(|| format!("invalid samples for {key}"))?;

            results.insert(key, stats);
        }
    }

    Ok(results)
}

pub fn metadata() -> BTreeMap<String, String> {
    let mut values = BTreeMap::new();

    values.insert("commit".into(), command("git", &["rev-parse", "HEAD"]));
    values.insert("rust".into(), command("rustc", &["--version"]));
    values.insert("os".into(), command("uname", &["-srm"]));
    values.insert("date".into(), command("date", &["-u", "+%FT%TZ"]));

    let dirty = command("git", &["status", "--porcelain"]);

    values.insert("dirty".into(), (!dirty.is_empty()).to_string());

    let cpu = if cfg!(target_os = "macos") {
        command("sysctl", &["-n", "machdep.cpu.brand_string"])
    } else if cfg!(target_os = "linux") {
        std::fs::read_to_string("/proc/cpuinfo")
            .ok()
            .and_then(|contents| {
                contents.lines().find_map(|line| {
                    let (key, value) = line.split_once(':')?;

                    if key.trim() == "model name" {
                        Some(value.trim().to_owned())
                    } else {
                        None
                    }
                })
            })
            .unwrap_or_else(|| std::env::consts::ARCH.into())
    } else {
        std::env::consts::ARCH.into()
    };

    values.insert("cpu".into(), cpu);

    values
}

fn command(program: &str, args: &[&str]) -> String {
    Command::new(program)
        .args(args)
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .unwrap_or_else(|| "unknown".into())
}
