use flate2::write::DeflateEncoder;
use flate2::Compression;
use std::io::Write;
use sw_file_direct_acces::{
    assembly, assembly_from_path, assembly_with_options, AssemblyOptions, Error,
};

fn swapped(name: &str) -> Vec<u8> {
    name.bytes().map(|byte| byte.rotate_left(4)).collect()
}

/// One named, raw-DEFLATE-compressed container block.
fn block(name: &str, payload: &[u8]) -> Vec<u8> {
    let encoded = swapped(name);
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(payload).unwrap();
    let compressed = encoder.finish().unwrap();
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

fn container(blocks: &[Vec<u8>]) -> Vec<u8> {
    let mut result = vec![0; 8];
    for block in blocks {
        result.extend_from_slice(block);
    }
    result
}

const INSTANCE_TREE: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<swDocument xmlns="sw2003/schema">
  <swHeader>
    <swFile id="f0" swPath="C:\asm\root.SLDASM" swDocType="ASSEMBLY"/>
    <swFile id="f1" swPath="C:\asm\plate.SLDPRT" swDocType="PART"/>
    <swFile id="f2" swPath="C:\asm\sub.SLDASM" swDocType="ASSEMBLY"/>
    <swFile id="f3" swPath="C:\asm\bolt.SLDPRT" swDocType="PART"/>
  </swHeader>
  <swModelList>
    <swModel id="m0" swName="Root" swFileRef="f0">
      <swReference swName="plate" swReferenceNumber="1" swModelRef="m1" swTransform="1 0 0 0 0 1 0 0 0 0 1 0 0.1 0.2 0.3 1"/>
      <swReference swName="sub" swReferenceNumber="2" swModelRef="m2" swTransform="1 0 0 0 0 1 0 0 0 0 1 0 0 0 0 1"/>
      <swReference swName="old" swReferenceNumber="3" swModelRef="m1" swSuppressed="YES"/>
      <swReference swName="ghost" swReferenceNumber="4" swModelRef="missing"/>
    </swModel>
    <swModel id="m1" swName="Plate" swFileRef="f1"/>
    <swModel id="m2" swName="Sub" swFileRef="f2">
      <swReference swName="bolt" swReferenceNumber="1" swModelRef="m3" swHidden="YES" swTransform="not a transform"/>
    </swModel>
    <swModel id="m3" swName="Bolt" swFileRef="f3"/>
  </swModelList>
  <swConfigurationList>
    <swConfiguration swName="Default" swModelRef="m0"/>
    <swConfiguration swName="Recent" swModelRef="m0" swMostRecentConfiguration="YES"/>
  </swConfigurationList>
</swDocument>"#;

fn fixture() -> Vec<u8> {
    container(&[block("swXmlContents/COMPINSTANCETREE", INSTANCE_TREE.as_bytes())])
}

const PART_PROPERTIES_XML: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<Properties><propertySection>
  <property name="Matiere"><vt:lpstr>Acier</vt:lpstr></property>
  <property name="Peso"><vt:lpstr>1.5</vt:lpstr></property>
</propertySection></Properties>"#;

const ASSEMBLY_PROPERTIES_XML: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<Properties><propertySection>
  <property name="Titre"><vt:lpstr>Mon assemblage</vt:lpstr></property>
</propertySection></Properties>"#;

fn part_file() -> Vec<u8> {
    container(&[block(
        "docProps/Config-0-Properties.xml",
        PART_PROPERTIES_XML.as_bytes(),
    )])
}

const SUBASSEMBLY_PROPERTIES_XML: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<Properties><propertySection>
  <property name="Nature"><vt:lpstr>Sous-ensemble</vt:lpstr></property>
</propertySection></Properties>"#;

/// A subassembly document carries custom properties exactly like a part:
/// only its own docProps block is needed here.
fn subassembly_file() -> Vec<u8> {
    container(&[block(
        "docProps/Config-0-Properties.xml",
        SUBASSEMBLY_PROPERTIES_XML.as_bytes(),
    )])
}

fn assembly_file() -> Vec<u8> {
    container(&[
        block("swXmlContents/COMPINSTANCETREE", INSTANCE_TREE.as_bytes()),
        block(
            "docProps/Config-0-Properties.xml",
            ASSEMBLY_PROPERTIES_XML.as_bytes(),
        ),
    ])
}

#[test]
fn tree_rebuilt_with_nested_subassembly() {
    let assembly = assembly(&fixture()).unwrap();
    assert_eq!(assembly.name, "Root");
    // The most recently saved configuration is chosen by default.
    assert_eq!(assembly.configuration, "Recent");
    assert_eq!(assembly.configurations, vec!["Default", "Recent"]);
    assert_eq!(assembly.components.len(), 4);

    let plate = &assembly.components[0];
    assert_eq!(plate.path, "plate-1@Root");
    assert_eq!(plate.file_name(), Some("plate.SLDPRT"));
    assert!(!plate.is_assembly);
    assert!(!plate.suppressed);
    assert!(plate.transform.is_some());

    let sub = &assembly.components[1];
    assert!(sub.is_assembly);
    assert_eq!(sub.children.len(), 1);
    let bolt = &sub.children[0];
    assert_eq!(bolt.path, "sub-2@Root/bolt-1@Sub");
    assert_eq!(bolt.file_name(), Some("bolt.SLDPRT"));
    assert!(bolt.hidden);
    // An invalid stored transform stays in the tree without a placement.
    assert!(bolt.transform.is_none());

    let old = &assembly.components[2];
    assert!(old.suppressed);

    // Unresolvable references stay visible with an empty model name.
    let ghost = &assembly.components[3];
    assert_eq!(ghost.model, "");
    assert!(ghost.file_path.is_none());

    assert_eq!(assembly.flatten().len(), 5);
    // plate, old, ghost (unresolved references count as parts) and bolt.
    assert_eq!(assembly.part_count(), 4);
}

#[test]
fn configuration_can_be_selected() {
    let data = fixture();
    let options = AssemblyOptions {
        configuration: Some("Default"),
        ..AssemblyOptions::default()
    };
    let assembly = assembly_with_options(&data, options).unwrap();
    assert_eq!(assembly.configuration, "Default");

    let options = AssemblyOptions {
        configuration: Some("Nope"),
        ..AssemblyOptions::default()
    };
    assert!(matches!(
        assembly_with_options(&data, options),
        Err(Error::Assembly(_))
    ));
}

#[test]
fn max_depth_zero_disables_descent() {
    let data = fixture();
    let options = AssemblyOptions {
        max_depth: 0,
        ..AssemblyOptions::default()
    };
    let assembly = assembly_with_options(&data, options).unwrap();
    let sub = &assembly.components[1];
    assert!(sub.is_assembly);
    assert!(sub.children.is_empty());
}

#[test]
fn missing_instance_tree_block_is_an_error() {
    let data = container(&[block("PreviewPNG", b"\x89PNG\r\n\x1a\nsynthetic")]);
    assert!(matches!(assembly(&data), Err(Error::NotFound(_))));
}

#[test]
fn corrupt_xml_is_an_error_not_a_panic() {
    let data = container(&[block("swXmlContents/COMPINSTANCETREE", b"<swDocument><swModelList")]);
    assert!(assembly(&data).is_err());
}

#[test]
fn cyclic_references_are_not_expanded() {
    let xml = r#"<swDocument>
  <swHeader>
    <swFile id="f0" swDocType="ASSEMBLY"/>
  </swHeader>
  <swModelList>
    <swModel id="m0" swName="A" swFileRef="f0">
      <swReference swName="b" swReferenceNumber="1" swModelRef="m1"/>
    </swModel>
    <swModel id="m1" swName="B" swFileRef="f0">
      <swReference swName="a" swReferenceNumber="1" swModelRef="m0"/>
    </swModel>
  </swModelList>
  <swConfigurationList>
    <swConfiguration swName="Default" swModelRef="m0" swMostRecentConfiguration="YES"/>
  </swConfigurationList>
</swDocument>"#;
    let data = container(&[block("swXmlContents/COMPINSTANCETREE", xml.as_bytes())]);
    let assembly = assembly(&data).unwrap();
    let b = &assembly.components[0];
    assert!(b.is_assembly);
    assert_eq!(b.children.len(), 1);
    // A -> B -> A: the cycle is visible but not expanded further.
    assert!(b.children[0].children.is_empty());
}

#[test]
fn properties_loaded_from_assembly_and_part_files() {
    let directory = std::env::temp_dir().join(format!(
        "sw-file-direct-acces-test-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("plate.SLDPRT"), part_file()).unwrap();
    std::fs::write(directory.join("bolt.SLDPRT"), part_file()).unwrap();
    std::fs::write(directory.join("sub.SLDASM"), subassembly_file()).unwrap();
    let assembly_path = directory.join("root.SLDASM");
    std::fs::write(&assembly_path, assembly_file()).unwrap();

    let assembly = assembly_from_path(&assembly_path).unwrap();
    // Assembly-level properties come from the assembly file itself.
    assert_eq!(
        assembly.properties["Titre"].as_deref(),
        Some("Mon assemblage")
    );
    // Component properties are resolved next to the assembly file.
    let plate = &assembly.components[0];
    assert_eq!(plate.properties["Matiere"].as_deref(), Some("Acier"));
    assert_eq!(plate.properties["Peso"].as_deref(), Some("1.5"));
    // The suppressed instance of the same part shares the cached properties.
    let old = &assembly.components[2];
    assert_eq!(old.properties["Matiere"].as_deref(), Some("Acier"));
    // Nested part properties are loaded too.
    let bolt = &assembly.components[1].children[0];
    assert_eq!(bolt.properties["Matiere"].as_deref(), Some("Acier"));
    // Unresolvable references keep empty properties.
    assert!(assembly.components[3].properties.is_empty());
    // Subassemblies get exactly the same treatment as parts: the properties
    // of their own document are loaded while walking the tree.
    let sub = &assembly.components[1];
    assert_eq!(
        sub.properties["Nature"].as_deref(),
        Some("Sous-ensemble")
    );

    std::fs::remove_dir_all(&directory).ok();
}

#[test]
fn properties_not_loaded_without_search_directory() {
    let assembly = assembly(&assembly_file()).unwrap();
    // The assembly's own properties always come from its data.
    assert_eq!(
        assembly.properties["Titre"].as_deref(),
        Some("Mon assemblage")
    );
    // Without a search directory, component files cannot be resolved.
    assert!(assembly.components[0].properties.is_empty());
}

/// Real file check, skipped when the sample is not checked out next to the
/// other Rust projects.#[test]
fn real_assembly_file_if_present() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf();
    for candidate in [
        root.join("SWCom/exampleFiles/Assemblage1.SLDASM"),
        root.join("SWCom/exampleFiles/Assemblage1.sldasm"),
    ] {
        if candidate.exists() {
            let assembly = assembly_from_path(&candidate).unwrap();
            assert!(!assembly.name.is_empty());
            assert!(!assembly.configurations.is_empty());
            eprintln!(
                "{}: configuration {:?}, {} top-level components, {} parts",
                candidate.display(),
                assembly.configuration,
                assembly.components.len(),
                assembly.part_count()
            );
            return;
        }
    }
    eprintln!("sample assembly not present; skipping");
}
