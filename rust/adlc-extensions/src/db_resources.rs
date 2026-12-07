//! Code shared by adlc-sqlschema and adlc-rust-seaquery-schema: finding the
//! db tables and views declared in adl.

use crate::ast::*;
use crate::load::{parse_adl_modules, AdlSourceParams};
use anyhow::{bail, Result};
use heck::ToSnakeCase;
use serde_json::Value;

pub struct DbTable {
    pub scoped_name: ScopedName,
    pub scoped_decl: ScopedDecl,
    pub fields: Vec<Field>,
    pub ann: Value,
    pub name: String,
    pub primary_key: Vec<String>,
    pub id_prefix: String,
}

pub struct DbView {
    pub scoped_decl: ScopedDecl,
    pub fields: Vec<Field>,
    pub ann: Value,
    pub name: String,
}

pub struct DbResources {
    pub tables: Vec<DbTable>,
    pub views: Vec<DbView>,
}

pub fn db_table() -> ScopedName {
    ScopedName::new("common.db", "DbTable")
}
pub fn db_view() -> ScopedName {
    ScopedName::new("common.db", "DbView")
}
pub fn db_spread() -> ScopedName {
    ScopedName::new("common.db", "DbSpread")
}
pub fn db_primary_key() -> ScopedName {
    ScopedName::new("common.db", "DbPrimaryKey")
}
pub fn db_column_name() -> ScopedName {
    ScopedName::new("common.db", "DbColumnName")
}

pub fn load_db_resources(params: &AdlSourceParams) -> Result<(LoadedAdl, DbResources)> {
    let loaded = parse_adl_modules(params)?;
    let mut tables = Vec::new();
    let mut views = Vec::new();
    let mut err: Option<anyhow::Error> = None;

    loaded.for_each_decl(|sd| {
        if err.is_some() {
            return;
        }
        let r: Result<()> = (|| {
            if let Some(ann) = get_annotation(&sd.decl.annotations, &db_table()) {
                let name = get_db_table_name(sd);
                let fields = get_db_fields(&loaded, sd)?;
                let primary_key = get_primary_key(&fields);
                let id_prefix = ann
                    .get("id_prefix")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                tables.push(DbTable {
                    scoped_name: sd.scoped_name(),
                    scoped_decl: sd.clone(),
                    fields,
                    ann: ann.clone(),
                    name,
                    primary_key,
                    id_prefix,
                });
            }
            if let Some(ann) = get_annotation(&sd.decl.annotations, &db_view()) {
                let name = get_db_table_name(sd);
                let fields = get_db_fields(&loaded, sd)?;
                views.push(DbView {
                    scoped_decl: sd.clone(),
                    fields,
                    ann: ann.clone(),
                    name,
                });
            }
            Ok(())
        })();
        if let Err(e) = r {
            err = Some(e);
        }
    });
    if let Some(e) = err {
        return Err(e);
    }
    tables.sort_by(|a, b| a.name.cmp(&b.name));
    views.sort_by(|a, b| a.name.cmp(&b.name));
    Ok((loaded, DbResources { tables, views }))
}

fn string_field(ann: Option<&Value>, key: &str) -> Option<String> {
    ann?.get(key)?.as_str().map(String::from)
}

/// The SQL name for the table
pub fn get_db_table_name(sd: &ScopedDecl) -> String {
    let ann = get_annotation(&sd.decl.annotations, &db_table());
    if let Some(n) = string_field(ann, "table_name").filter(|n| !n.is_empty()) {
        return n;
    }
    let mut name = sd.decl.name.to_snake_case();
    if let Some(stripped) = name.strip_suffix("_table") {
        name = stripped.to_string();
    }
    name
}

/// The SQL name for the view
pub fn get_view_name(sd: &ScopedDecl) -> String {
    let ann = get_annotation(&sd.decl.annotations, &db_view());
    string_field(ann, "view_name")
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| sd.decl.name.to_snake_case())
}

/// The SQL name for a column corresponding to a field
pub fn get_column_name(f: &Field) -> String {
    match get_annotation(&f.annotations, &db_column_name()) {
        Some(Value::String(s)) => s.clone(),
        _ => f.name.to_snake_case(),
    }
}

fn get_primary_key(fields: &[Field]) -> Vec<String> {
    fields
        .iter()
        .filter(|f| has_annotation(&f.annotations, &db_primary_key()))
        .map(get_column_name)
        .collect()
}

/// The adl fields that will become table columns
fn get_db_fields(adl: &LoadedAdl, sd: &ScopedDecl) -> Result<Vec<Field>> {
    from_decl(adl, sd, &[], &[])
}

fn from_decl(
    adl: &LoadedAdl,
    sd: &ScopedDecl,
    names: &[String],
    values: &[TypeExpr],
) -> Result<Vec<Field>> {
    match &sd.decl.type_ {
        DeclType::Type(t) => {
            let te = substitute_type_params(&t.type_expr, names, values)?;
            from_type_expr(adl, &te)
        }
        DeclType::NewType(t) => {
            let te = substitute_type_params(&t.type_expr, names, values)?;
            from_type_expr(adl, &te)
        }
        DeclType::Struct(s) => {
            let mut result = Vec::new();
            for f in &s.fields {
                result.extend(from_field(adl, f, names, values)?);
            }
            Ok(result)
        }
        DeclType::Union(_) => {
            bail!("only structs and type aliases are supported as db tables")
        }
    }
}

fn from_type_expr(adl: &LoadedAdl, te: &TypeExpr) -> Result<Vec<Field>> {
    let TypeRef::Reference(sn) = &te.type_ref else {
        bail!("db type expressions must reference a decl");
    };
    let decl = adl.resolve(sn)?;
    let params = decl.decl.type_.type_params().to_vec();
    from_decl(adl, decl, &params, &te.parameters)
}

fn from_field(
    adl: &LoadedAdl,
    f: &Field,
    names: &[String],
    values: &[TypeExpr],
) -> Result<Vec<Field>> {
    let te = substitute_type_params(&f.type_expr, names, values)?;
    if has_annotation(&f.annotations, &db_spread()) {
        return from_type_expr(adl, &te);
    }
    let mut f2 = f.clone();
    f2.type_expr = te;
    Ok(vec![f2])
}

#[cfg(test)]
mod tests {
    use heck::{ToPascalCase, ToSnakeCase};

    #[test]
    fn case_conversion() {
        assert_eq!("AppUserTable".to_snake_case(), "app_user_table");
        assert_eq!("isAdmin".to_snake_case(), "is_admin");
        assert_eq!("app_user".to_pascal_case(), "AppUser");
    }
}
