use crate::{CustomProperties, Error, Result};
use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

struct PropertyBuilder {
    name: String,
    value: Option<String>,
}

pub(crate) fn local_name(name: &[u8]) -> &[u8] {
    match name.iter().rposition(|byte| *byte == b':') {
        Some(position) => position
            .checked_add(1)
            .and_then(|start| name.get(start..))
            .unwrap_or(name),
        None => name,
    }
}

fn property_builder(start: &BytesStart<'_>) -> Result<PropertyBuilder> {
    let mut name = String::new();
    for attribute in start.attributes() {
        let attribute = attribute.map_err(|error| Error::Xml(error.to_string()))?;
        if attribute.key.as_ref() == b"name" {
            name = attribute
                .unescape_value()
                .map_err(|error| Error::Xml(error.to_string()))?
                .into_owned();
        }
    }
    Ok(PropertyBuilder { name, value: None })
}

fn finish_property(builder: PropertyBuilder, properties: &mut CustomProperties) {
    if !builder.name.is_empty() {
        properties.insert(builder.name, builder.value);
    }
}

pub(crate) fn xml_text(data: &[u8]) -> Result<&str> {
    let data = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data);
    let data = match memchr::memmem::find(data, b"<?xml") {
        Some(position) => data.get(position..).unwrap_or(data),
        None => data,
    };
    std::str::from_utf8(data).map_err(|error| Error::Xml(error.to_string()))
}

/// Streaming extraction of the named `<property>` elements. `FPVals` and
/// dictionary elements are deliberately ignored, matching rapport.json.
pub(crate) fn parse_custom_properties(data: &[u8]) -> Result<CustomProperties> {
    let text = xml_text(data)?;
    let mut reader = Reader::from_str(text);
    let mut buffer = Vec::new();
    let mut properties = CustomProperties::new();
    let mut current: Option<PropertyBuilder> = None;
    let mut depth = 0usize;
    let mut value_depth: Option<usize> = None;
    let mut fp_depth = 0usize;

    loop {
        match reader.read_event_into(&mut buffer) {
            Ok(Event::Start(start)) => {
                depth += 1;
                let qname = start.name();
                let tag = local_name(qname.as_ref());
                if tag == b"property" {
                    if let Some(previous) = current.take() {
                        finish_property(previous, &mut properties);
                    }
                    current = Some(property_builder(&start)?);
                    value_depth = None;
                    fp_depth = 0;
                } else if current.is_some() {
                    if tag == b"FPVals" {
                        fp_depth += 1;
                    } else if value_depth.is_none()
                        && fp_depth == 0
                        && tag != b"propertyNameDictionaryElement"
                    {
                        value_depth = Some(depth);
                        if let Some(property) = current.as_mut() {
                            if property.value.is_none() {
                                property.value = Some(String::new());
                            }
                        }
                    }
                }
            }
            Ok(Event::Empty(empty)) => {
                let qname = empty.name();
                let tag = local_name(qname.as_ref());
                if tag == b"property" {
                    let builder = property_builder(&empty)?;
                    finish_property(builder, &mut properties);
                } else if current.is_some()
                    && value_depth.is_none()
                    && fp_depth == 0
                    && tag != b"propertyNameDictionaryElement"
                {
                    if let Some(property) = current.as_mut() {
                        property.value = Some(String::new());
                    }
                }
            }
            Ok(Event::Text(text)) => {
                if value_depth.is_some() {
                    let text = text
                        .unescape()
                        .map_err(|error| Error::Xml(error.to_string()))?;
                    if let Some(property) = current.as_mut() {
                        property
                            .value
                            .get_or_insert_with(String::new)
                            .push_str(&text);
                    }
                }
            }
            Ok(Event::CData(text)) => {
                if value_depth.is_some() {
                    if let Some(property) = current.as_mut() {
                        property
                            .value
                            .get_or_insert_with(String::new)
                            .push_str(&String::from_utf8_lossy(text.as_ref()));
                    }
                }
            }
            Ok(Event::End(end)) => {
                let qname = end.name();
                let tag = local_name(qname.as_ref());
                if value_depth == Some(depth) {
                    value_depth = None;
                }
                if tag == b"FPVals" {
                    fp_depth = fp_depth.saturating_sub(1);
                }
                if tag == b"property" {
                    if let Some(builder) = current.take() {
                        finish_property(builder, &mut properties);
                    }
                    value_depth = None;
                    fp_depth = 0;
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(error) => return Err(Error::Xml(error.to_string())),
        }
        buffer.clear();
    }

    if current.is_some() {
        return Err(Error::Xml("unterminated property element".to_string()));
    }
    Ok(properties)
}
