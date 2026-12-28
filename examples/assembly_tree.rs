//! Print the component tree of a `.SLDASM` file.
//!
//! ```bash
//! cargo run --example assembly_tree -- path/to/assembly.SLDASM
//! cargo run --example assembly_tree -- path/to/assembly.SLDASM --configuration Other
//! ```

use std::process::ExitCode;
use sw_file_direct_acces::{assembly_from_path, assembly_with_options, AssemblyOptions, Component};

fn print_component(component: &Component, depth: usize) {
    let indent = "  ".repeat(depth);
    let mut flags = String::new();
    if component.suppressed {
        flags.push_str(" [suppressed]");
    }
    if component.hidden {
        flags.push_str(" [hidden]");
    }
    let file = component
        .file_name()
        .map(str::to_owned)
        .unwrap_or_else(|| "<unknown file>".to_string());
    let placement = if component.transform.is_some() {
        " [placed]"
    } else {
        " [no valid transform]"
    };
    println!(
        "{indent}{} ({}){}{}{}",
        component.path,
        file,
        flags,
        placement,
        if component.is_assembly { " [assembly]" } else { "" }
    );
    for (key, value) in &component.properties {
        println!(
            "{indent}  {key} = {}",
            value.as_deref().unwrap_or("<empty>")
        );
    }
    for child in &component.children {
        print_component(child, depth + 1);
    }
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let Some(path) = args.next() else {
        eprintln!("usage: assembly_tree <file.SLDASM> [--configuration NAME]");
        return ExitCode::from(2);
    };
    let mut configuration = None;
    while let Some(flag) = args.next() {
        if flag == "--configuration" {
            configuration = args.next();
        } else {
            eprintln!("unknown flag: {flag}");
            return ExitCode::from(2);
        }
    }

    let result = match configuration.as_deref() {
        Some(name) => {
            let data = match std::fs::read(&path) {
                Ok(data) => data,
                Err(error) => {
                    eprintln!("cannot read {path}: {error}");
                    return ExitCode::FAILURE;
                }
            };
            assembly_with_options(
                &data,
                AssemblyOptions {
                    configuration: Some(name),
                    ..AssemblyOptions::default()
                },
            )
        }
        None => assembly_from_path(&path),
    };

    match result {
        Ok(assembly) => {
            println!(
                "Assembly {} — configuration {:?} (saved: {})",
                assembly.name,
                assembly.configuration,
                assembly.configurations.join(", ")
            );
            for component in &assembly.components {
                print_component(component, 0);
            }
            if !assembly.properties.is_empty() {
                println!("Assembly properties:");
                for (key, value) in &assembly.properties {
                    println!("  {key} = {}", value.as_deref().unwrap_or("<empty>"));
                }
            }
            println!(
                "{} top-level instances, {} parts in total",
                assembly.components.len(),
                assembly.part_count()
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
