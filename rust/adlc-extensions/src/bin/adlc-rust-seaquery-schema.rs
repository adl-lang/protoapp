use adlc_ext::ast::*;
use adlc_ext::db_resources::{db_primary_key, load_db_resources};
use adlc_ext::load::AdlSourceParams;
use adlc_ext::{run_tool, write_file};
use anyhow::Result;
use clap::Parser;
use heck::{ToPascalCase, ToSnakeCase};
use std::collections::BTreeMap;

/// Generate rust sea-query table definitions from ADL db schema declarations.
#[derive(Parser)]
#[command(name = "adlc rust-seaquery-schema")]
struct Cli {
    /// adl search directory (repeatable)
    #[arg(long = "searchdir", value_name = "DIR")]
    searchdir: Vec<String>,
    /// rust file to write
    #[arg(long, required = true, value_name = "FILE")]
    output_file: String,
    /// adl modules
    #[arg(required = true)]
    modules: Vec<String>,
}

fn main() {
    run_tool(|| gen_rust_sea_query_schema(Cli::parse()));
}

struct DeclToDerive {
    sn: ScopedName,
    is_enum: bool,
    n_type_params: usize,
}

fn gen_rust_sea_query_schema(cli: Cli) -> Result<()> {
    let (adl, db) = load_db_resources(&AdlSourceParams {
        search_path: cli.searchdir,
        merge_adl_exts: vec!["adl-rs".into()],
        adl_modules: cli.modules,
    })?;

    let mut w = String::new();
    w.push_str("// This file is generated from the schema definition\n");
    w.push_str("#![allow(unused)]\n\n");
    w.push_str("use super::types::ColumnSpec;\n");
    w.push_str("use sea_query::{Alias, DynIden, IntoIden};\n\n");
    w.push_str("use crate::custom::common::db::DbKey;\n");
    w.push_str("use crate::gen as adlgen;\n");
    w.push_str("use adl_rt as adlrt;\n\n");

    let mut decls_to_derive: BTreeMap<String, DeclToDerive> = BTreeMap::new();
    for dbt in &db.tables {
        let tname = dbt.name.to_pascal_case();
        w.push_str(&format!("pub struct {tname} {{}}\n\n"));
        w.push_str(&format!("impl {tname} {{\n"));
        w.push_str("    pub fn table_str() -> &'static str {\n");
        w.push_str(&format!("        \"{}\"\n", dbt.name));
        w.push_str("    }\n\n");
        if !dbt.id_prefix.is_empty() {
            w.push_str("    pub fn id_prefix() -> &'static str {\n");
            w.push_str(&format!("        \"{}\"\n", dbt.id_prefix));
            w.push_str("    }\n\n");
        }
        w.push_str("    pub fn table() -> DynIden {\n");
        w.push_str("        Alias::new(Self::table_str()).into_iden()\n");
        w.push_str("    }\n");
        for f in &dbt.fields {
            let dte = decode_type_expr(&f.type_expr)?;
            if let Some(dtd) = decl_to_derive(&adl, &dte)? {
                decls_to_derive.insert(rust_scoped_name(&dtd.sn), dtd);
            }
            let mut type_str = gen_type_expr(&adl, &dte)?;
            if has_annotation(&f.annotations, &db_primary_key()) {
                type_str = format!("DbKey<{}>", rust_scoped_name(&dbt.scoped_name));
            }
            w.push('\n');
            w.push_str(&format!(
                "    pub fn {}() -> ColumnSpec<{}> {{\n",
                f.name, type_str
            ));
            w.push_str(&format!(
                "        ColumnSpec::new(Self::table_str(), \"{}\")\n",
                f.name.to_snake_case()
            ));
            w.push_str("    }\n");
        }
        w.push_str("}\n\n");
    }

    if !decls_to_derive.is_empty() {
        w.push('\n');
        for dtd in decls_to_derive.values() {
            let rn = rust_scoped_name(&dtd.sn);
            if dtd.is_enum {
                w.push_str(&format!("derive_db_conversions_adl_enum!({rn});\n"));
            } else {
                let suffix = if dtd.n_type_params > 0 {
                    format!("_{}", dtd.n_type_params)
                } else {
                    String::new()
                };
                w.push_str(&format!("derive_db_conversions_adl{suffix}!({rn});\n"));
            }
        }
    }

    write_file(&cli.output_file, &w, false)
}

fn decl_to_derive(adl: &LoadedAdl, dte: &DecodedTypeExpr) -> Result<Option<DeclToDerive>> {
    match dte {
        DecodedTypeExpr::Nullable(e) => decl_to_derive(adl, e),
        DecodedTypeExpr::Reference { name, parameters } => {
            let sd = adl.resolve(name)?;
            match &sd.decl.type_ {
                DeclType::Type(t) => return decl_to_derive(adl, &decode_type_expr(&t.type_expr)?),
                DeclType::NewType(t) => {
                    return decl_to_derive(adl, &decode_type_expr(&t.type_expr)?)
                }
                _ => {}
            }
            if get_rust_custom_type(adl, name).is_none() {
                let is_enum_decl = matches!(&sd.decl.type_, DeclType::Union(u) if is_enum(u));
                return Ok(Some(DeclToDerive {
                    sn: name.clone(),
                    is_enum: is_enum_decl,
                    n_type_params: parameters.len(),
                }));
            }
            Ok(None)
        }
        _ => Ok(None),
    }
}

fn gen_type_expr(adl: &LoadedAdl, dte: &DecodedTypeExpr) -> Result<String> {
    if let Some(c) = gen_type_expr_for_custom_type(adl, dte)? {
        return Ok(c);
    }
    use DecodedTypeExpr::*;
    Ok(match dte {
        Void => "()".into(),
        String => "String".into(),
        Bool => "bool".into(),
        Json => "serde_json::Value".into(),
        Int8 => "i8".into(),
        Int16 => "i16".into(),
        Int32 => "i32".into(),
        Int64 => "i64".into(),
        Word8 => "u8".into(),
        Word16 => "u16".into(),
        Word32 => "u32".into(),
        Word64 => "u64".into(),
        Float => "f32".into(),
        Double => "f64".into(),
        Vector(e) => format!("std::vec::Vec<{}>", gen_type_expr(adl, e)?),
        StringMap(e) => format!("StringMap<{}>", gen_type_expr(adl, e)?),
        Nullable(e) => format!("std::option::Option<{}>", gen_type_expr(adl, e)?),
        Reference { name, parameters } => {
            format!(
                "{}{}",
                rust_scoped_name(name),
                gen_type_params(adl, parameters)?
            )
        }
        Bytes | TypeParam(_) => "unknown".into(),
    })
}

fn gen_type_expr_for_custom_type(adl: &LoadedAdl, dte: &DecodedTypeExpr) -> Result<Option<String>> {
    let DecodedTypeExpr::Reference { name, parameters } = dte else {
        return Ok(None);
    };
    let Some(rustname) = get_rust_custom_type(adl, name) else {
        return Ok(None);
    };
    let r = rustname.replace("{{STDLIBMODULE}}", "adlrt");
    Ok(Some(format!("{}{}", r, gen_type_params(adl, parameters)?)))
}

fn rust_scoped_name(sn: &ScopedName) -> String {
    format!(
        "adlgen::{}::{}",
        sn.module_name.replacen('.', "::", 1),
        sn.name
    )
}

fn gen_type_params(adl: &LoadedAdl, dtes: &[DecodedTypeExpr]) -> Result<String> {
    if dtes.is_empty() {
        return Ok(String::new());
    }
    let ps = dtes
        .iter()
        .map(|t| gen_type_expr(adl, t))
        .collect::<Result<Vec<_>>>()?;
    Ok(format!("<{}>", ps.join(", ")))
}

/// The `rustname` of the decl's RustCustomType annotation, if it has one
fn get_rust_custom_type(adl: &LoadedAdl, sn: &ScopedName) -> Option<String> {
    let module = adl.module(&sn.module_name)?;
    let decl = module.decls.get(&sn.name)?;
    let ann = get_annotation(
        &decl.annotations,
        &ScopedName::new("adlc.config.rust", "RustCustomType"),
    )?;
    ann.get("rustname")?.as_str().map(String::from)
}
