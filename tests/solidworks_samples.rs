use serde_json::Value;
use sw_file_direct_acces::{benchmark_custom_properties, benchmark_png, custom_properties, png};
use std::fs;
use std::path::{Path, PathBuf};

fn project_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crate must be inside the project")
        .to_path_buf()
}

fn sample(name: &str) -> Option<PathBuf> {
    let path = project_root().join(name);
    path.exists().then_some(path)
}

#[test]
fn custom_properties_match_rapport_json() {
    let Some(report_path) = sample("solidworks_extraction/rapport.json") else {
        eprintln!("sample report not present; skipping");
        return;
    };
    let report: Value = serde_json::from_slice(&fs::read(report_path).unwrap()).unwrap();
    for file_name in [
        "sxcadmodel-Avitech-00000772.SLDPRT",
        "xcadmodel-Avitech-00000792.SLDPRT",
    ] {
        let Some(path) = sample(file_name) else {
            eprintln!("{file_name} not present; skipping");
            continue;
        };
        let expected = report
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["source"]["file_name"] == file_name)
            .unwrap()["document"]["custom_properties"]
            .clone();
        let actual =
            serde_json::to_value(custom_properties(&fs::read(path).unwrap()).unwrap()).unwrap();
        assert_eq!(actual, expected, "properties differ for {file_name}");
    }
}

#[test]
fn png_matches_embedded_preview() {
    for file_name in [
        "sxcadmodel-Avitech-00000772.SLDPRT",
        "xcadmodel-Avitech-00000792.SLDPRT",
    ] {
        let Some(path) = sample(file_name) else {
            continue;
        };
        let stem = Path::new(file_name).file_stem().unwrap().to_string_lossy();
        let data = fs::read(path).unwrap();
        let actual = png(&data).unwrap();
        assert!(actual.starts_with(b"\x89PNG\r\n\x1a\n"));
        let expected_path = project_root().join(format!("solidworks_extraction/{stem}/{stem}.png"));
        if expected_path.exists() {
            assert_eq!(actual.as_ref(), fs::read(expected_path).unwrap().as_slice());
        }
    }
}

#[test]
fn benchmark_functions_estimate_processing_time() {
    let Some(path) = sample("xcadmodel-Avitech-00000792.SLDPRT") else {
        eprintln!("sample part not present; skipping");
        return;
    };
    let data = fs::read(path).unwrap();
    let properties = benchmark_custom_properties(&data, 5).unwrap();
    let image = benchmark_png(&data, 5).unwrap();
    assert_eq!(properties.iterations, 5);
    assert_eq!(image.iterations, 5);
    assert!(properties.operations_per_second >= 0.0);
    assert!(image.operations_per_second >= 0.0);
    println!(
        "custom_properties avg: {:?}; png avg: {:?}",
        properties.average, image.average
    );
}
