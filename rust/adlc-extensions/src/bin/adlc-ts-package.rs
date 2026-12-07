use adlc_ext::load::{parse_adl_modules, AdlSourceParams};
use adlc_ext::{run_tool, write_file};
use anyhow::Result;
use clap::Parser;

/// Generate the package.json for a typescript package containing generated ADL code.
#[derive(Parser)]
#[command(name = "adlc ts-package")]
struct Cli {
    /// adl search directory (repeatable)
    #[arg(long = "searchdir", value_name = "DIR")]
    searchdir: Vec<String>,
    /// npm package name
    #[arg(long, required = true)]
    package_name: String,
    /// directory to write package.json into
    #[arg(long, required = true)]
    package_root: String,
    /// build output dir, relative to the package root
    #[arg(long, required = true, value_name = "/DIR")]
    build_output_dir: String,
    /// version of the adl runtime to depend on
    #[arg(long, required = true, value_name = "VER")]
    adl_runtime_version: String,
    #[arg(long)]
    verbose: bool,
    /// adl modules
    #[arg(required = true)]
    modules: Vec<String>,
}

fn main() {
    run_tool(|| gen_adl_ts_package(Cli::parse()));
}

fn gen_adl_ts_package(cli: Cli) -> Result<()> {
    let loaded = parse_adl_modules(&AdlSourceParams {
        search_path: cli.searchdir.clone(),
        merge_adl_exts: vec![],
        adl_modules: cli.modules.clone(),
    })?;
    let modules: Vec<&str> = loaded.modules.iter().map(|(n, _)| n.as_str()).collect();

    let mut w = String::new();
    w.push_str("{\n");
    w.push_str(&format!("  \"name\": \"{}\",\n", cli.package_name));
    w.push_str("  \"description\": \"Auto-generated TypeScript package containing ADL code\",\n");
    w.push_str("  \"private\": true,\n");
    w.push_str("  \"version\": \"1.0.0\",\n");
    w.push_str("  \"type\": \"module\",\n");
    w.push_str("  \"scripts\": {\n");
    w.push_str("    \"build\": \"tsc\",\n");
    w.push_str("    \"check\": \"tsc --noEmit\",\n");
    w.push_str("    \"postinstall\": \"tsc\"\n");
    w.push_str("  },\n");
    w.push_str("  \"dependencies\": {\n");
    w.push_str(&format!(
        "    \"@adllang/adl-runtime\": \"npm:@jsr/adllang__adl-runtime@{}\"\n",
        cli.adl_runtime_version
    ));
    w.push_str("  },\n");
    w.push_str("  \"devDependencies\": {\n");
    w.push_str("    \"typescript\": \"catalog:\"\n");
    w.push_str("  },\n");
    w.push_str("  \"exports\": {\n");
    w.push_str("    \".\": \"./dist/index.js\",\n");
    w.push_str("    \"./resolver\": \"./dist/resolver.js\",\n");
    // generate a package export for each adl module
    for (i, m) in modules.iter().enumerate() {
        let path = m.replace('.', "/");
        let comma = if i + 1 < modules.len() { "," } else { "" };
        w.push_str(&format!("    \"./{path}\": \"./dist/{path}.js\"{comma}\n"));
    }
    w.push_str("  }\n");
    w.push_str("}\n");
    write_file(
        &format!("{}/package.json", cli.package_root),
        &w,
        cli.verbose,
    )
}
