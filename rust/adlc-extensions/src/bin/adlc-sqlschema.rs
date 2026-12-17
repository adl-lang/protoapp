use adlc_ext::ast::*;
use adlc_ext::db_resources::*;
use adlc_ext::load::AdlSourceParams;
use adlc_ext::{run_tool, write_file};
use anyhow::{anyhow, Result};
use clap::{Parser, ValueEnum};
use serde_json::Value;
use std::collections::HashSet;

/// Generate sql create table and view scripts from ADL db schema declarations.
#[derive(Parser)]
#[command(name = "adlc sqlschema")]
struct Cli {
    /// adl search directory (repeatable)
    #[arg(long = "searchdir", value_name = "DIR")]
    searchdir: Vec<String>,
    /// adl extension to merge, eg adl-pg (repeatable)
    #[arg(long = "merge-adlext", value_name = "EXT")]
    merge_adlext: Vec<String>,
    /// sql file for the table definitions
    #[arg(long, required = true, value_name = "FILE")]
    create_file: String,
    /// sql file for the view definitions
    #[arg(long, required = true, value_name = "FILE")]
    views_file: String,
    /// optional metadata file to write
    #[arg(long, value_name = "FILE")]
    metadata_file: Option<String>,
    /// sql extension to create (repeatable)
    #[arg(long = "extension", value_name = "NAME")]
    extension: Vec<String>,
    /// postgresql, postgresql2 or mssql2
    #[arg(long, value_enum, value_name = "PROFILE")]
    db_profile: Option<ProfileName>,
    #[arg(long)]
    verbose: bool,
    /// adl modules
    #[arg(required = true)]
    modules: Vec<String>,
}

#[derive(Clone, Copy, ValueEnum)]
enum ProfileName {
    #[value(name = "postgresql")]
    Postgresql,
    #[value(name = "postgresql2")]
    Postgresql2,
    #[value(name = "mssql2")]
    Mssql2,
}

fn main() {
    run_tool(|| gen_sql_schema(Cli::parse()));
}

fn gen_sql_schema(cli: Cli) -> Result<()> {
    let (adl, db) = load_db_resources(&AdlSourceParams {
        search_path: cli.searchdir.clone(),
        merge_adl_exts: cli.merge_adlext.clone(),
        adl_modules: cli.modules.clone(),
    })?;
    generate_create_sql_schema(&cli, &adl, &db)?;
    generate_views(&cli, &db)?;
    if let Some(f) = &cli.metadata_file {
        generate_metadata(f, &cli, &adl, &db)?;
    }
    Ok(())
}

fn generate_create_sql_schema(cli: &Cli, adl: &LoadedAdl, db: &DbResources) -> Result<()> {
    let mut module_names: Vec<&str> = Vec::new();
    for t in &db.tables {
        let m = t.scoped_decl.module_name.as_str();
        if !module_names.contains(&m) {
            module_names.push(m);
        }
    }
    let mut w = String::new();
    w.push_str(&format!(
        "-- Schema auto-generated from adl modules: {}\n",
        module_names.join(", ")
    ));
    w.push_str("--\n");
    w.push_str("-- column comments show original ADL types\n");

    if !cli.extension.is_empty() {
        w.push('\n');
        for e in &cli.extension {
            w.push_str(&format!("create extension {e};\n"));
        }
    }

    let mut constraints: Vec<String> = Vec::new();
    let mut all_extra_sql: Vec<String> = Vec::new();
    let profile = db_profile(cli.db_profile);

    for t in &db.tables {
        let indexes = string_lists(t.ann.get("indexes"));
        let uniqueness = string_lists(t.ann.get("uniqueness_constraints"));
        let extra_sql = string_list(t.ann.get("extra_sql"));

        let mut lines: Vec<(String, Option<String>)> = Vec::new();
        for f in &t.fields {
            let column_name = get_column_name(f);
            let ct = get_column_type(adl, &db.tables, f, &profile)?;
            let not_null = if ct.not_nullable { " not null" } else { "" };
            lines.push((
                format!("{} {}{}", column_name, ct.sqltype, not_null),
                Some(type_expr_to_string_unscoped(&f.type_expr)),
            ));
            if let Some((ftable, fcol)) = ct.fkey {
                constraints.push(format!(
                    "alter table {} add constraint {}_{}_fk foreign key ({}) references {}({});",
                    quote_reserved_name(&t.name),
                    t.name,
                    column_name,
                    column_name,
                    quote_reserved_name(&ftable),
                    fcol
                ));
            }
        }

        let find_col_name = |s: &String| -> String {
            t.fields
                .iter()
                .find(|f| &f.name == s)
                .map(get_column_name)
                .unwrap_or_else(|| s.clone())
        };

        for (i, idx) in indexes.iter().enumerate() {
            let cols: Vec<String> = idx.iter().map(find_col_name).collect();
            constraints.push(format!(
                "create index {}_{}_idx on {}({});",
                t.name,
                i + 1,
                quote_reserved_name(&t.name),
                cols.join(", ")
            ));
        }
        for (i, uc) in uniqueness.iter().enumerate() {
            let cols: Vec<String> = uc.iter().map(find_col_name).collect();
            constraints.push(format!(
                "alter table {} add constraint {}_{}_con unique ({});",
                quote_reserved_name(&t.name),
                t.name,
                i + 1,
                cols.join(", ")
            ));
        }
        if !t.primary_key.is_empty() {
            let cols: Vec<String> = t.primary_key.iter().map(find_col_name).collect();
            lines.push((format!("primary key({})", cols.join(",")), None));
        }

        w.push('\n');
        w.push_str(&format!("create table {}(\n", quote_reserved_name(&t.name)));
        let n = lines.len();
        for (i, (code, comment)) in lines.into_iter().enumerate() {
            let mut line = code;
            if i < n - 1 {
                line.push(',');
            }
            if let Some(c) = comment {
                // padEnd(36) counts UTF-16 units; the content is ascii
                while line.chars().count() < 36 {
                    line.push(' ');
                }
                line.push_str(" -- ");
                line.push_str(&c);
            }
            w.push_str(&format!("  {line}\n"));
        }
        w.push_str(");\n");
        all_extra_sql.extend(extra_sql);
    }

    if !constraints.is_empty() {
        w.push('\n');
    }
    for c in &constraints {
        w.push_str(c);
        w.push('\n');
    }
    if !all_extra_sql.is_empty() {
        w.push('\n');
    }
    for s in &all_extra_sql {
        w.push_str(s);
        w.push('\n');
    }
    write_file(&cli.create_file, &w, cli.verbose)
}

fn string_list(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|s| s.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

fn string_lists(v: Option<&Value>) -> Vec<Vec<String>> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().map(|l| string_list(Some(l))).collect())
        .unwrap_or_default()
}

const RESERVED_NAMES: &[&str] = &[
    // TODO: Add other names here
    "user",
];

fn quote_reserved_name(s: &str) -> String {
    if RESERVED_NAMES.contains(&s) {
        format!("\"{s}\"")
    } else {
        s.to_string()
    }
}

struct ColumnType {
    sqltype: String,
    /// (table, column)
    fkey: Option<(String, String)>,
    not_nullable: bool,
}

fn sn_maybe() -> ScopedName {
    sn("sys.types", "Maybe")
}
fn sn_db_key() -> ScopedName {
    sn("common.db", "DbKey")
}
fn sn_db_column_type() -> ScopedName {
    sn("common.db", "DbColumnType")
}

fn get_column_type(
    adl: &LoadedAdl,
    tables: &[DbTable],
    field: &Field,
    profile: &DbProfile,
) -> Result<ColumnType> {
    let annctype = match get_annotation(&field.annotations, &sn_db_column_type()) {
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    };
    let te = &field.type_expr;

    // For Maybe<T> and Nullable<T> the sql column will allow nulls
    let dtype = decode_type_expr(te)?;
    let nullable = match &dtype {
        DecodedTypeExpr::Nullable(_) => true,
        DecodedTypeExpr::Reference { name, .. } => *name == sn_maybe(),
        _ => false,
    };
    if nullable {
        let inner = &te.parameters[0];
        let sqltype = match annctype {
            Some(a) => a,
            None => get_column_type1(adl, inner, profile)?,
        };
        return Ok(ColumnType {
            sqltype,
            fkey: get_foreign_key_ref(adl, tables, inner)?,
            not_nullable: false,
        });
    }

    // For all other types, the column will not allow nulls
    let sqltype = match annctype {
        Some(a) => a,
        None => get_column_type1(adl, te, profile)?,
    };
    Ok(ColumnType {
        sqltype,
        fkey: get_foreign_key_ref(adl, tables, te)?,
        not_nullable: true,
    })
}

fn get_column_type1(adl: &LoadedAdl, te: &TypeExpr, profile: &DbProfile) -> Result<String> {
    let dtype = decode_type_expr(te)?;
    if let DecodedTypeExpr::Reference { name, .. } = &dtype {
        let sd = adl.resolve(name)?;
        if let Some(Value::String(s)) = get_annotation(&sd.decl.annotations, &sn_db_column_type()) {
            return Ok(s.clone());
        }
        if matches!(&sd.decl.r#type, DeclType::Union(u) if is_enum(u)) {
            return Ok(profile.enum_column_type.to_string());
        }
        // If we have a reference to a newtype or type alias, resolve
        // to the underlying type
        let te2 = match expand_type_alias(adl, te)? {
            Some(t) => Some(t),
            None => expand_new_type(adl, te)?,
        };
        if let Some(t2) = te2 {
            return get_column_type1(adl, &t2, profile);
        }
    }
    Ok((profile.prim_column_type)(dtype.kind()).to_string())
}

fn get_foreign_key_ref(
    adl: &LoadedAdl,
    tables: &[DbTable],
    te0: &TypeExpr,
) -> Result<Option<(String, String)>> {
    let te = expand_type_aliases(adl, te0)?;
    let DecodedTypeExpr::Reference { name, parameters } = decode_type_expr(&te)? else {
        return Ok(None);
    };
    if name != sn_db_key() {
        return Ok(None);
    }
    if let Some(DecodedTypeExpr::Reference { name: p0, .. }) = parameters.first() {
        let table = tables
            .iter()
            .find(|t| &t.scoped_name == p0)
            .ok_or_else(|| anyhow!("No table declaration for {}.{}", p0.module_name, p0.name))?;
        if table.primary_key.len() != 1 {
            return Err(anyhow!(
                "No singular primary key for {}.{}",
                p0.module_name,
                p0.name
            ));
        }
        let decl = adl.resolve(p0)?;
        return Ok(Some((
            get_db_table_name(decl),
            table.primary_key[0].clone(),
        )));
    }
    Ok(None)
}

/// Customizations for the db mapping
struct DbProfile {
    enum_column_type: &'static str,
    prim_column_type: fn(&str) -> &'static str,
}

fn postgres_prim(p: &str) -> &'static str {
    match p {
        "String" => "text",
        "Bool" => "boolean",
        "Json" => "json",
        "Int8" | "Int16" | "Word8" | "Word16" => "smallint",
        "Int32" | "Word32" => "integer",
        "Int64" | "Word64" => "bigint",
        "Float" => "real",
        "Double" => "double precision",
        _ => "json",
    }
}

fn postgres2_prim(p: &str) -> &'static str {
    match p {
        "Json" => "jsonb",
        "String" | "Bool" | "Int8" | "Int16" | "Int32" | "Int64" | "Word8" | "Word16"
        | "Word32" | "Word64" | "Float" | "Double" => postgres_prim(p),
        _ => "jsonb",
    }
}

fn mssql2_prim(p: &str) -> &'static str {
    match p {
        "String" => "nvarchar(max)",
        "Int8" | "Int16" | "Word8" | "Word16" => "smallint",
        "Int32" | "Word32" => "int",
        "Int64" | "Word64" => "bigint",
        "Float" => "float(24)",
        "Double" => "float(53)",
        "Bool" => "bit",
        _ => "nvarchar(max)",
    }
}

fn db_profile(p: Option<ProfileName>) -> DbProfile {
    match p {
        None | Some(ProfileName::Postgresql2) => DbProfile {
            enum_column_type: "text",
            prim_column_type: postgres2_prim,
        },
        Some(ProfileName::Postgresql) => DbProfile {
            enum_column_type: "text",
            prim_column_type: postgres_prim,
        },
        Some(ProfileName::Mssql2) => DbProfile {
            enum_column_type: "nvarchar(64)",
            prim_column_type: mssql2_prim,
        },
    }
}

fn doc_description(sd: &ScopedDecl) -> String {
    match get_annotation(&sd.decl.annotations, &sn("sys.annotations", "Doc")) {
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    }
}

fn generate_metadata(path: &str, cli: &Cli, adl: &LoadedAdl, db: &DbResources) -> Result<()> {
    let mut w = String::new();
    // Exclude metadata for the metadata tables
    let tables: Vec<&DbTable> = db
        .tables
        .iter()
        .filter(|t| t.name != "meta_table" && t.name != "meta_adl_decl")
        .collect();

    w.push_str("delete from meta_table;\n");
    let mut meta_row = |name: &str, sd: &ScopedDecl| {
        w.push_str(&format!(
            "insert into meta_table(name,description,decl_module_name, decl_name) values ({},{},{},{});\n",
            dbstr(name),
            dbstr(&doc_description(sd)),
            dbstr(&sd.module_name),
            dbstr(&sd.decl.name)
        ));
    };
    for t in &tables {
        meta_row(&t.name, &t.scoped_decl);
    }
    for v in &db.views {
        meta_row(&v.name, &v.scoped_decl);
    }

    w.push('\n');
    w.push_str("delete from meta_adl_decl;\n");
    let mut sdecls: Vec<&ScopedDecl> = tables.iter().map(|t| &t.scoped_decl).collect();
    sdecls.extend(db.views.iter().map(|v| &v.scoped_decl));
    insert_decls(adl, &mut w, &sdecls)?;
    write_file(path, &w, cli.verbose)
}

fn generate_views(cli: &Cli, db: &DbResources) -> Result<()> {
    let mut w = String::new();
    w.push('\n');
    for v in &db.views {
        let view_sql = string_list(v.ann.get("viewSql"));
        if !view_sql.is_empty() {
            w.push_str(&format!(
                "drop view if exists {};\n",
                get_view_name(&v.scoped_decl)
            ));
            w.push('\n');
            for sql in &view_sql {
                w.push_str(sql);
                w.push('\n');
            }
            w.push('\n');
        }
    }
    write_file(&cli.views_file, &w, cli.verbose)
}

fn insert_decls(adl: &LoadedAdl, w: &mut String, sdecls: &[&ScopedDecl]) -> Result<()> {
    let mut done: HashSet<String> = HashSet::new();

    fn insert_decl(
        adl: &LoadedAdl,
        w: &mut String,
        done: &mut HashSet<String>,
        sd: &ScopedDecl,
    ) -> Result<()> {
        let key = sd.scoped_name().key();
        if !done.insert(key) {
            return Ok(());
        }
        let jsdecl = serde_json::to_string(&decl_to_json(&sd.decl))?;
        w.push_str(&format!(
            "insert into meta_adl_decl(module_name,name,decl) values ({},{}, {});\n",
            dbstr(&sd.module_name),
            dbstr(&sd.decl.name),
            dbstr(&jsdecl)
        ));
        match &sd.decl.r#type {
            DeclType::Struct(s) => {
                for f in &s.fields {
                    insert_type_expr(adl, w, done, &f.type_expr)?;
                }
            }
            DeclType::Union(u) => {
                for f in &u.fields {
                    insert_type_expr(adl, w, done, &f.type_expr)?;
                }
            }
            DeclType::Type(t) => insert_type_expr(adl, w, done, &t.type_expr)?,
            DeclType::Newtype(t) => insert_type_expr(adl, w, done, &t.type_expr)?,
        }
        Ok(())
    }

    fn insert_type_expr(
        adl: &LoadedAdl,
        w: &mut String,
        done: &mut HashSet<String>,
        te: &TypeExpr,
    ) -> Result<()> {
        if let TypeRef::Reference(sn) = &te.type_ref {
            let decl = adl.resolve(sn)?.clone();
            insert_decl(adl, w, done, &decl)?;
        }
        for p in &te.parameters {
            insert_type_expr(adl, w, done, p)?;
        }
        Ok(())
    }

    for sd in sdecls {
        insert_decl(adl, w, &mut done, sd)?;
    }
    Ok(())
}

fn dbstr(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}
