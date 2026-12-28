use crate::{custom_properties, png, Result};
use std::hint::black_box;
use std::time::{Duration, Instant};

/// Timing result for a repeated in-memory extraction.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BenchmarkResult {
    pub iterations: u32,
    pub total: Duration,
    pub average: Duration,
    pub operations_per_second: f64,
}

impl BenchmarkResult {
    fn new(iterations: u32, total: Duration) -> Self {
        let seconds = total.as_secs_f64();
        Self {
            iterations,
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

fn measure<T, F>(iterations: u32, mut operation: F) -> Result<BenchmarkResult>
where
    F: FnMut() -> Result<T>,
{
    if iterations == 0 {
        return Err(crate::Error::InvalidIterations);
    }
    let start = Instant::now();
    for _ in 0..iterations {
        // Prevent the optimizer from removing the extraction under test.
        black_box(operation()?);
    }
    Ok(BenchmarkResult::new(iterations, start.elapsed()))
}

/// Time repeated custom-property extraction on an already loaded file.
/// File I/O is deliberately excluded from the measurement.
pub fn benchmark_custom_properties(data: &[u8], iterations: u32) -> Result<BenchmarkResult> {
    measure(iterations, || custom_properties(data))
}

/// Time repeated PNG extraction on an already loaded file.
/// File I/O is deliberately excluded from the measurement.
pub fn benchmark_png(data: &[u8], iterations: u32) -> Result<BenchmarkResult> {
    measure(iterations, || png(data))
}
