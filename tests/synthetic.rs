use flate2::write::DeflateEncoder;
use flate2::Compression;
use sw_file_direct_acces::{custom_properties, png, Error};
use std::borrow::Cow;
use std::io::Write;

fn swapped(name: &str) -> Vec<u8> {
    name.bytes().map(|byte| byte.rotate_left(4)).collect()
}

fn block(name: &str, payload: &[u8], compress: bool) -> Vec<u8> {
    let encoded = swapped(name);
    let compressed = if compress {
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(payload).unwrap();
        encoder.finish().unwrap()
    } else {
        payload.to_vec()
    };
    let mut result = Vec::new();
    result.extend_from_slice(&[0x14, 0, 6, 0, 8, 0]);
    result.extend_from_slice(&1u32.to_le_bytes());
    result.extend_from_slice(&0u32.to_le_bytes());
    result.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
    result.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    result.extend_from_slice(&(encoded.len() as u32).to_le_bytes());
    result.extend_from_slice(&encoded);
    result.extend_from_slice(&compressed);
    result
}

fn cache_cell(name: &str) -> Vec<u8> {
    let encoded = swapped(name);
    let mut result = Vec::new();
    result.extend_from_slice(&[0x14, 0, 6, 0, 8, 0]);
    result.extend_from_slice(&0u32.to_le_bytes());
    result.extend_from_slice(&16u32.to_le_bytes());
    result.extend_from_slice(&4u32.to_le_bytes());
    result.extend_from_slice(&8u32.to_le_bytes());
    result.extend_from_slice(&(encoded.len() as u32).to_le_bytes());
    result.extend_from_slice(&encoded);
    result.extend_from_slice(&[0; 4]);
    result
}

fn file(blocks: &[Vec<u8>]) -> Vec<u8> {
    let mut result = vec![0; 8];
    for block in blocks {
        result.extend_from_slice(block);
    }
    result
}

#[test]
fn xml_values_and_empty_properties_are_preserved() {
    let xml = br#"<?xml version="1.0"?>
        <Properties><propertySection>
          <property name="A"><vt:lpstr>one &amp; two</vt:lpstr>
            <FPVals><vt:lpstr>ignore me</vt:lpstr></FPVals>
          </property>
          <property name="Empty"><vt:lpstr/></property>
          <property name="Missing"/>
          <property name=""><vt:lpstr>ignore</vt:lpstr></property>
        </propertySection></Properties>"#;
    let data = file(&[block("docProps/Config-0-Properties.xml", xml, true)]);
    let properties = custom_properties(&data).unwrap();
    assert_eq!(properties["A"].as_deref(), Some("one & two"));
    assert_eq!(properties["Empty"].as_deref(), Some(""));
    assert_eq!(properties["Missing"], None);
    assert!(!properties.contains_key(""));
}

#[test]
fn png_can_borrow_stored_data_and_skip_cache_cells() {
    let image = b"\x89PNG\r\n\x1a\nsynthetic";
    let data = file(&[cache_cell("PreviewPNG"), block("PreviewPNG", image, false)]);
    let extracted = png(&data).unwrap();
    assert!(matches!(extracted, Cow::Borrowed(_)));
    assert_eq!(extracted.as_ref(), image);
}

#[test]
fn png_can_be_inflated() {
    let image = b"\x89PNG\r\n\x1a\ncompressed synthetic image";
    let data = file(&[block("PreviewPNG", image, true)]);
    let extracted = png(&data).unwrap();
    assert!(matches!(extracted, Cow::Owned(_)));
    assert_eq!(extracted.as_ref(), image);
}

#[test]
fn zero_benchmark_iterations_are_rejected() {
    let error = sw_file_direct_acces::benchmark_png(&[], 0).unwrap_err();
    assert!(matches!(error, Error::InvalidIterations));
}
