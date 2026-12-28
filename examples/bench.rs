//! Benchmark the extraction functions on a `.SLDPRT` file.
//!
//! This is a standalone measurement tool, not part of the library: it times
//! repeated in-memory extractions with `Instant` and `black_box`, excluding
//! file I/O from the measurement.
//!
//! ```bash
//! cargo run --example bench -- path/to/part.SLDPRT [iterations]
//! ```

use std::error::Error;
use std::hint::black_box;
use std::time::{Duration, Instant};
use sw_file_direct_acces::{custom_properties, png, Error as SwError};

struct BenchmarkResult {
    total: Duration,
    average: Duration,
    operations_per_second: f64,
}

impl BenchmarkResult {
    fn new(iterations: u32, total: Duration) -> Self {
        let seconds = total.as_secs_f64();
        Self {
            total,
            average: total / iterations,
            operations_per_second: if seconds > 0.0 {
                iterations as f64 / seconds
            } else {
                f64::INFINITY
            },
        }
    }
}

fn measure<T, F>(iterations: u32, mut operation: F) -> Result<BenchmarkResult, SwError>
where
    F: FnMut() -> Result<T, SwError>,
{
    let start = Instant::now();
    for _ in 0..iterations {
        // Prevent the optimizer from removing the extraction under test.
        black_box(operation()?);
    }
    Ok(BenchmarkResult::new(iterations, start.elapsed()))
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let path = args
        .next()
        .ok_or("usage: cargo run --example bench -- <file.SLDPRT> [iterations]")?;
    let iterations = args
        .next()
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(100);
    if iterations == 0 {
        return Err("iterations must be greater than zero".into());
    }

    // Read once: the measurements intentionally exclude file I/O.
    let data = std::fs::read(&path)?;
    let properties = custom_properties(&data)?;
    let image = png(&data)?;
    println!("file: {path}");
    println!("custom properties: {} entries", properties.len());
    println!("PNG: {} bytes", image.len());

    let properties_time: BenchmarkResult = measure(iterations, || custom_properties(&data))?;
    let png_time = measure(iterations, || png(&data))?;
    println!(
        "custom_properties: avg {:.3} ms | {:.0} ops/s | total {:.3} ms",
        properties_time.average.as_secs_f64() * 1000.0,
        properties_time.operations_per_second,
        properties_time.total.as_secs_f64() * 1000.0
    );
    println!(
        "png:               avg {:.3} ms | {:.0} ops/s | total {:.3} ms",
        png_time.average.as_secs_f64() * 1000.0,
        png_time.operations_per_second,
        png_time.total.as_secs_f64() * 1000.0
    );
    Ok(())
}
