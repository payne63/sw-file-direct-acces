use sw_file_direct_acces::{benchmark_custom_properties, benchmark_png, custom_properties, png};
use std::error::Error;
use std::fs;

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let path = args
        .next()
        .ok_or("usage: cargo run --example benchmark -- <file.SLDPRT> [iterations]")?;
    let iterations = args
        .next()
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(100);
    if iterations == 0 {
        return Err("iterations must be greater than zero".into());
    }

    // Read once: the benchmark functions intentionally exclude file I/O.
    let data = fs::read(&path)?;
    let properties = custom_properties(&data)?;
    let image = png(&data)?;
    println!("file: {path}");
    println!("custom properties: {} entries", properties.len());
    println!("PNG: {} bytes", image.len());

    let properties_time = benchmark_custom_properties(&data, iterations)?;
    let png_time = benchmark_png(&data, iterations)?;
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
