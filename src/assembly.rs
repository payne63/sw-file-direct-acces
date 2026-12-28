//! Assembly component trees from the `swXmlContents/COMPINSTANCETREE` block.
//!
//! An assembly stores its instance tree as namespaced XML inside a single
//! container block. This module streams that XML once and collects only the
//! direct children of the header, model-list and configuration-list records
//! (nested per-model configuration records are ignored), then walks the model
//! references to rebuild the component tree, nested subassemblies included.
//!
//! Mesh decoding is deliberately out of scope: only the tree — instance
//! names, paths, document paths, placements and flags — is extracted. Every
//! step is fallible and bounded: no panics, no unbounded recursion.

use crate::xml::{local_name, xml_text};
use crate::{
    component_instance_tree_name, custom_properties, find_block, inflate_block, CustomProperties,
    Error, Result, COMPONENT_INSTANCE_TREE_BLOCK,
};
use quick_xml::events::attributes::{Attributes, Attribute};
use quick_xml::events::Event;
use quick_xml::Reader;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Default cap on subassembly nesting when rebuilding the tree.
pub const DEFAULT_MAX_DEPTH: usize = 16;

/// A component reference inside an assembly.
#[derive(Debug, Clone)]
pub struct Component {
    /// Instance name, e.g. `plate`.
    pub name: String,
    /// Full instance path, e.g. `sub-2@Root/bolt-1@Sub`.
    pub path: String,
    /// Name of the referenced model, empty when the reference cannot be
    /// resolved.
    pub model: String,
    /// Document path stored in the file, when known.
    pub file_path: Option<String>,
    /// Whether the referenced document is itself an assembly.
    pub is_assembly: bool,
    /// The component was suppressed in this configuration.
    pub suppressed: bool,
    /// The component is hidden.
    pub hidden: bool,
    /// Custom properties of the referenced document — part or subassembly,
    /// with no distinction of treatment — loaded from its file when
    /// resolved through the search directory. Empty otherwise.
    pub properties: CustomProperties,
    /// The 4x4 placement, row-major as SolidWorks stores it, translation in
    /// metres. `None` when the stored transform is missing or invalid.
    pub transform: Option<[f64; 16]>,
    /// Child instances when `is_assembly`, empty for plain parts.
    pub children: Vec<Component>,
}

impl Component {
    /// File name extracted from `file_path`
    /// (`C:\asm\plate.SLDPRT` becomes `plate.SLDPRT`).
    pub fn file_name(&self) -> Option<&str> {
        self.file_path.as_deref().and_then(file_name_of)
    }

    /// This component and all its descendants, depth-first.
    pub fn flatten(&self) -> Vec<&Component> {
        let mut out = Vec::new();
        self.collect(&mut out);
        out
    }

    fn collect<'a>(&'a self, out: &mut Vec<&'a Component>) {
        out.push(self);
        for child in &self.children {
            child.collect(out);
        }
    }
}

/// A rebuilt assembly component tree.
#[derive(Debug, Clone)]
pub struct Assembly {
    /// Name of the root model.
    pub name: String,
    /// Chosen configuration name.
    pub configuration: String,
    /// All saved configuration names.
    pub configurations: Vec<String>,
    /// Custom properties of the assembly file itself (best-effort, empty
    /// when the block is missing or unreadable).
    pub properties: CustomProperties,
    /// Top-level component instances.
    pub components: Vec<Component>,
}

impl Assembly {
    /// Every instance in the tree, depth-first, subassemblies included.
    pub fn flatten(&self) -> Vec<&Component> {
        let mut out = Vec::new();
        for component in &self.components {
            component.collect(&mut out);
        }
        out
    }

    /// Number of plain part instances (tree leaves), suppressed included.
    pub fn part_count(&self) -> usize {
        fn count(components: &[Component]) -> usize {
            components
                .iter()
                .map(|component| {
                    if component.is_assembly {
                        count(&component.children)
                    } else {
                        1
                    }
                })
                .sum()
        }
        count(&self.components)
    }
}

/// Options for [`assembly_with_options`].
#[derive(Debug, Clone)]
pub struct AssemblyOptions<'a> {
    /// Configuration to read; defaults to the most recently saved one.
    pub configuration: Option<&'a str>,
    /// Maximum subassembly nesting depth (default [`DEFAULT_MAX_DEPTH`]).
    /// `0` disables descending into subassemblies.
    pub max_depth: usize,
    /// Directory used to resolve component files and load their custom
    /// properties. Defaults to the assembly file's parent directory when
    /// using [`assembly_from_path`].
    pub search_dir: Option<PathBuf>,
}

impl Default for AssemblyOptions<'_> {
    fn default() -> Self {
        Self {
            configuration: None,
            max_depth: DEFAULT_MAX_DEPTH,
            search_dir: None,
        }
    }
}

#[derive(Debug, Default)]
struct FileRecord {
    path: Option<String>,
    doc_type: Option<String>,
}

#[derive(Debug, Default)]
struct ReferenceRecord {
    name: String,
    reference_number: String,
    model_ref: String,
    transform: Option<String>,
    suppressed: bool,
    hidden: bool,
}

#[derive(Debug, Default)]
struct ModelRecord {
    id: String,
    name: String,
    file_ref: String,
    references: Vec<ReferenceRecord>,
}

#[derive(Debug, Default)]
struct ConfigurationRecord {
    name: String,
    model_ref: String,
    most_recent: bool,
}

#[derive(Debug, Default)]
struct InstanceTree {
    files: HashMap<String, FileRecord>,
    models: HashMap<String, ModelRecord>,
    configurations: Vec<ConfigurationRecord>,
}

fn attr_value(attribute: &Attribute<'_>) -> Result<String> {
    attribute
        .unescape_value()
        .map(|value| value.into_owned())
        .map_err(|error| Error::Xml(error.to_string()))
}

fn file_record(attributes: Attributes<'_>) -> Result<(String, FileRecord)> {
    let mut id = String::new();
    let mut record = FileRecord::default();
    for attribute in attributes {
        let attribute = attribute.map_err(|error| Error::Xml(error.to_string()))?;
        match attribute.key.as_ref() {
            b"id" => id = attr_value(&attribute)?,
            b"swPath" => record.path = Some(attr_value(&attribute)?),
            b"swDocType" => record.doc_type = Some(attr_value(&attribute)?),
            _ => {}
        }
    }
    Ok((id, record))
}

fn model_record(attributes: Attributes<'_>) -> Result<(String, ModelRecord)> {
    let mut id = String::new();
    let mut record = ModelRecord::default();
    for attribute in attributes {
        let attribute = attribute.map_err(|error| Error::Xml(error.to_string()))?;
        match attribute.key.as_ref() {
            b"id" => id = attr_value(&attribute)?,
            b"swName" => record.name = attr_value(&attribute)?,
            b"swFileRef" => record.file_ref = attr_value(&attribute)?,
            _ => {}
        }
    }
    Ok((id, record))
}

fn reference_record(attributes: Attributes<'_>) -> Result<ReferenceRecord> {
    let mut record = ReferenceRecord::default();
    for attribute in attributes {
        let attribute = attribute.map_err(|error| Error::Xml(error.to_string()))?;
        match attribute.key.as_ref() {
            b"swName" => record.name = attr_value(&attribute)?,
            b"swReferenceNumber" => record.reference_number = attr_value(&attribute)?,
            b"swModelRef" => record.model_ref = attr_value(&attribute)?,
            b"swTransform" => record.transform = Some(attr_value(&attribute)?),
            b"swSuppressed" => record.suppressed = attr_value(&attribute)? == "YES",
            b"swHidden" => record.hidden = attr_value(&attribute)? == "YES",
            _ => {}
        }
    }
    Ok(record)
}

fn configuration_record(attributes: Attributes<'_>) -> Result<ConfigurationRecord> {
    let mut record = ConfigurationRecord::default();
    for attribute in attributes {
        let attribute = attribute.map_err(|error| Error::Xml(error.to_string()))?;
        match attribute.key.as_ref() {
            b"swName" => record.name = attr_value(&attribute)?,
            b"swModelRef" => record.model_ref = attr_value(&attribute)?,
            b"swMostRecentConfiguration" => {
                record.most_recent = attr_value(&attribute)? == "YES"
            }
            _ => {}
        }
    }
    Ok(record)
}

/// Tag identities needed to recognise direct children of the instance-tree
/// sections without allocating strings while streaming.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tag {
    Header,
    ModelList,
    Model,
    Reference,
    ConfigurationList,
    Configuration,
    File,
    Other,
}

fn tag_of(name: &[u8]) -> Tag {
    match local_name(name) {
        b"swHeader" => Tag::Header,
        b"swModelList" => Tag::ModelList,
        b"swModel" => Tag::Model,
        b"swReference" => Tag::Reference,
        b"swConfigurationList" => Tag::ConfigurationList,
        b"swConfiguration" => Tag::Configuration,
        b"swFile" => Tag::File,
        _ => Tag::Other,
    }
}

/// Stream the instance-tree XML once, keeping only direct children of the
/// `swHeader`, `swModelList` and `swConfigurationList` sections.
fn parse_instance_tree(data: &[u8]) -> Result<InstanceTree> {
    let text = xml_text(data)?;
    let mut reader = Reader::from_str(text);
    let mut buffer = Vec::new();
    let mut tree = InstanceTree::default();
    let mut stack: Vec<Tag> = Vec::new();
    let mut current_model: Option<ModelRecord> = None;

    loop {
        match reader.read_event_into(&mut buffer) {
            Ok(Event::Start(start)) => {
                let tag = tag_of(start.name().as_ref());
                let parent = stack.last().copied();
                // Section records sit at depth two: direct children of the
                // document root.
                let in_section = stack.len() == 2;
                match tag {
                    Tag::File if parent == Some(Tag::Header) && in_section => {
                        let (id, record) = file_record(start.attributes())?;
                        tree.files.insert(id, record);
                    }
                    Tag::Model if parent == Some(Tag::ModelList) && in_section => {
                        let (id, record) = model_record(start.attributes())?;
                        current_model = Some(ModelRecord { id, ..record });
                    }
                    Tag::Reference if parent == Some(Tag::Model) => {
                        if let Some(model) = current_model.as_mut() {
                            model.references.push(reference_record(start.attributes())?);
                        }
                    }
                    Tag::Configuration
                        if parent == Some(Tag::ConfigurationList) && in_section =>
                    {
                        tree.configurations
                            .push(configuration_record(start.attributes())?);
                    }
                    _ => {}
                }
                stack.push(tag);
            }
            Ok(Event::Empty(empty)) => {
                let tag = tag_of(empty.name().as_ref());
                let parent = stack.last().copied();
                let in_section = stack.len() == 2;
                match tag {
                    Tag::File if parent == Some(Tag::Header) && in_section => {
                        let (id, record) = file_record(empty.attributes())?;
                        tree.files.insert(id, record);
                    }
                    Tag::Model if parent == Some(Tag::ModelList) && in_section => {
                        let (id, record) = model_record(empty.attributes())?;
                        tree.models.insert(id, record);
                    }
                    Tag::Reference if parent == Some(Tag::Model) => {
                        if let Some(model) = current_model.as_mut() {
                            model.references.push(reference_record(empty.attributes())?);
                        }
                    }
                    Tag::Configuration
                        if parent == Some(Tag::ConfigurationList) && in_section =>
                    {
                        tree.configurations
                            .push(configuration_record(empty.attributes())?);
                    }
                    _ => {}
                }
            }
            Ok(Event::End(end)) => {
                let tag = tag_of(end.name().as_ref());
                if tag == Tag::Model && stack.last() == Some(&Tag::Model) {
                    if let Some(model) = current_model.take() {
                        tree.models.insert(model.id.clone(), model);
                    }
                }
                stack.pop();
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(error) => return Err(Error::Xml(error.to_string())),
        }
        buffer.clear();
    }

    Ok(tree)
}

/// Parse a stored 4x4 transform. Anything that is not sixteen finite
/// numbers yields `None` rather than an error: the component stays in the
/// tree, just without a placement.
fn parse_transform(text: &str) -> Option<[f64; 16]> {
    let mut values = [0.0f64; 16];
    let mut count = 0usize;
    for token in text.split_whitespace() {
        if count == 16 {
            return None;
        }
        let value: f64 = token.parse().ok()?;
        if !value.is_finite() {
            return None;
        }
        values[count] = value;
        count += 1;
    }
    (count == 16).then_some(values)
}

fn configuration_name(index: usize, record: &ConfigurationRecord) -> String {
    if record.name.is_empty() {
        format!("#{index}")
    } else {
        record.name.clone()
    }
}

/// File name extracted from a stored document path, accepting both
/// separators.
fn file_name_of(path: &str) -> Option<&str> {
    let name = path.rsplit(|c| c == '\\' || c == '/').next()?;
    (!name.is_empty()).then_some(name)
}

/// State threaded through the tree walk: the parsed instance tree, the
/// directory used to resolve component files, and a per-file cache so
/// repeated components are only read once.
struct WalkContext<'a> {
    tree: &'a InstanceTree,
    search_dir: Option<&'a Path>,
    properties_cache: HashMap<String, CustomProperties>,
}

impl WalkContext<'_> {
    /// Best-effort custom properties of one component document. Components
    /// whose file cannot be resolved keep an empty map.
    fn load_properties(&mut self, file_path: Option<&str>) -> CustomProperties {
        let (Some(directory), Some(name)) = (
            self.search_dir,
            file_path.and_then(file_name_of),
        ) else {
            return CustomProperties::new();
        };
        if let Some(properties) = self.properties_cache.get(name) {
            return properties.clone();
        }
        let properties = fs::read(directory.join(name))
            .ok()
            .and_then(|data| custom_properties(&data).ok())
            .unwrap_or_default();
        self.properties_cache
            .insert(name.to_string(), properties.clone());
        properties
    }
}

fn walk(
    model: &ModelRecord,
    path: &str,
    depth: usize,
    max_depth: usize,
    ancestors: &mut Vec<String>,
    context: &mut WalkContext<'_>,
    out: &mut Vec<Component>,
) {
    let tree = context.tree;
    for reference in &model.references {
        let step = format!(
            "{}-{}@{}",
            reference.name, reference.reference_number, model.name
        );
        let full = if path.is_empty() {
            step
        } else {
            format!("{path}/{step}")
        };
        let child = tree.models.get(&reference.model_ref);
        let (model_name, file_path, is_assembly) = match child {
            Some(child_model) => {
                let file = tree.files.get(&child_model.file_ref);
                (
                    child_model.name.clone(),
                    file.and_then(|record| record.path.clone()),
                    file.and_then(|record| record.doc_type.as_deref()) == Some("ASSEMBLY"),
                )
            }
            None => (String::new(), None, false),
        };
        let properties = context.load_properties(file_path.as_deref());
        let mut component = Component {
            name: reference.name.clone(),
            path: full.clone(),
            model: model_name,
            file_path,
            is_assembly,
            suppressed: reference.suppressed,
            hidden: reference.hidden,
            properties,
            transform: reference.transform.as_deref().and_then(parse_transform),
            children: Vec::new(),
        };
        if is_assembly && depth + 1 < max_depth {
            if let Some(child_model) = child {
                // Do not descend into a model already on the path: cyclic
                // references stay visible but are not expanded.
                if !ancestors.iter().any(|id| id == &child_model.id) {
                    ancestors.push(child_model.id.clone());
                    walk(
                        child_model,
                        &full,
                        depth + 1,
                        max_depth,
                        ancestors,
                        context,
                        &mut component.children,
                    );
                    ancestors.pop();
                }
            }
        }
        out.push(component);
    }
}

fn build_assembly(
    data: &[u8],
    tree: InstanceTree,
    options: &AssemblyOptions<'_>,
) -> Result<Assembly> {
    if tree.configurations.is_empty() {
        return Err(Error::Assembly(
            "the assembly has no saved configuration".to_string(),
        ));
    }
    let configurations: Vec<String> = tree
        .configurations
        .iter()
        .enumerate()
        .map(|(index, record)| configuration_name(index, record))
        .collect();

    let chosen_index = match options.configuration {
        Some(requested) => {
            let mut found = None;
            for (index, record) in tree.configurations.iter().enumerate() {
                if configuration_name(index, record) == requested {
                    found = Some(index);
                    break;
                }
            }
            found.ok_or_else(|| {
                Error::Assembly(format!(
                    "no configuration named {requested:?}; available: {}",
                    configurations.join(", ")
                ))
            })?
        }
        None => tree
            .configurations
            .iter()
            .position(|record| record.most_recent)
            .unwrap_or(0),
    };

    let configuration = &tree.configurations[chosen_index];
    let root_model = tree.models.get(&configuration.model_ref).ok_or_else(|| {
        Error::Assembly("the assembly configuration could not be resolved".to_string())
    })?;
    if let Some(doc_type) = tree
        .files
        .get(&root_model.file_ref)
        .and_then(|record| record.doc_type.as_deref())
    {
        if doc_type != "ASSEMBLY" {
            return Err(Error::Assembly("the root model is not an assembly".to_string()));
        }
    }

    let mut context = WalkContext {
        tree: &tree,
        search_dir: options.search_dir.as_deref(),
        properties_cache: HashMap::new(),
    };
    let mut ancestors = vec![root_model.id.clone()];
    let mut components = Vec::new();
    walk(
        root_model,
        "",
        0,
        options.max_depth,
        &mut ancestors,
        &mut context,
        &mut components,
    );

    Ok(Assembly {
        name: root_model.name.clone(),
        configuration: configuration_name(chosen_index, configuration),
        configurations,
        properties: custom_properties(data).unwrap_or_default(),
        components,
    })
}

/// Rebuild the component tree of an assembly from its most recently saved
/// configuration.
///
/// The input is the raw content of a `.SLDASM` file. Only the instance-tree
/// block is inflated; no mesh data is decoded.
pub fn assembly(data: &[u8]) -> Result<Assembly> {
    assembly_with_options(data, AssemblyOptions::default())
}

/// Rebuild the component tree with explicit options (configuration choice,
/// nesting depth).
pub fn assembly_with_options(data: &[u8], options: AssemblyOptions<'_>) -> Result<Assembly> {
    let block = find_block(data, component_instance_tree_name())
        .ok_or(Error::NotFound(COMPONENT_INSTANCE_TREE_BLOCK))?;
    let xml = inflate_block(block)?;
    let tree = parse_instance_tree(&xml)?;
    build_assembly(data, tree, &options)
}

/// Read a file and rebuild its assembly component tree.
///
/// Component custom properties are loaded from the assembly file's parent
/// directory when the referenced documents sit next to it.
pub fn assembly_from_path<P: AsRef<Path>>(path: P) -> Result<Assembly> {
    assembly_from_path_with_options(path, AssemblyOptions::default())
}

/// Read a file and rebuild its assembly component tree with explicit
/// options. When `options.search_dir` is `None`, the assembly file's parent
/// directory is used to resolve component files and load their properties.
pub fn assembly_from_path_with_options<P: AsRef<Path>>(
    path: P,
    mut options: AssemblyOptions<'_>,
) -> Result<Assembly> {
    let path = path.as_ref();
    if options.search_dir.is_none() {
        options.search_dir = path.parent().map(Path::to_path_buf);
    }
    let data = fs::read(path)?;
    assembly_with_options(&data, options)
}

#[cfg(test)]
mod tests {
    use super::parse_transform;

    #[test]
    fn transform_requires_sixteen_finite_values() {
        let identity = "1 0 0 0 0 1 0 0 0 0 1 0 0 0 0 1";
        assert!(parse_transform(identity).is_some());
        assert!(parse_transform("1 0 0").is_none());
        assert!(parse_transform("1 0 0 0 0 1 0 0 0 0 1 0 0 0 0 1 2").is_none());
        assert!(parse_transform("1 0 0 0 0 1 0 0 0 0 1 0 0 0 0 nan").is_none());
        assert!(parse_transform("").is_none());
    }
}
