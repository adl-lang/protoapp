//! Loading adl modules, by running `adlc ast`

use crate::ast::{LoadedAdl, Module};
use anyhow::{bail, Context, Result};
use std::collections::HashMap;
use std::process::Command;

/// Where to find the adl, as given on the command line
pub struct AdlSourceParams {
    pub search_path: Vec<String>,
    pub merge_adl_exts: Vec<String>,
    pub adl_modules: Vec<String>,
}

pub fn parse_adl_modules(params: &AdlSourceParams) -> Result<LoadedAdl> {
    let dir = std::env::temp_dir().join(format!("adlc-ext-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let out = dir.join("ast.json");
    let result = run_adlc_ast(params, out.to_str().unwrap());
    let loaded = result.and_then(|_| {
        let text = std::fs::read_to_string(&out).context("reading adlc ast output")?;
        let modules: HashMap<String, Module> =
            serde_json::from_str(&text).context("parsing adlc ast output")?;
        Ok(LoadedAdl::new(modules.into_iter().collect()))
    });
    let _ = std::fs::remove_dir_all(&dir);
    loaded
}

fn run_adlc_ast(params: &AdlSourceParams, out: &str) -> Result<()> {
    let mut cmd = Command::new("adlc");
    cmd.arg("ast");
    for d in &params.search_path {
        cmd.arg("--searchdir").arg(d);
    }
    for e in &params.merge_adl_exts {
        cmd.arg(format!("--merge-adlext={e}"));
    }
    cmd.arg("--combined-output").arg(out);
    cmd.args(&params.adl_modules);
    let status = cmd
        .status()
        .context("running `adlc ast` (is adlc on the PATH?)")?;
    if !status.success() {
        bail!("adlc ast failed");
    }
    Ok(())
}
