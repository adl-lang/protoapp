//! Shared code for the adlc-* subcommands: loading the ADL AST, helpers over
//! it, and finding the db tables and views declared in adl.

pub mod ast;
pub mod db_resources;
pub mod load;

use anyhow::Result;

/// Run the body of an adlc-* tool, reporting errors in the style of adlc.
pub fn run_tool(body: impl FnOnce() -> Result<()>) {
    if let Err(e) = body() {
        eprintln!("{e:#}");
        std::process::exit(1);
    }
}

/// Write a generated file
pub fn write_file(path: &str, content: &str, verbose: bool) -> Result<()> {
    use anyhow::Context;
    if verbose {
        println!("Writing {path}...");
    }
    std::fs::write(path, content).with_context(|| format!("writing {path}"))
}
