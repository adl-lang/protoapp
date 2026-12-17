//! The ADL syntax tree, as the generated sys.adlast types of the adl_rt
//! runtime, deserialized from the json written by `adlc ast
//! --combined-output`, plus helpers over it.

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Map, Value};
use std::collections::HashMap;

pub use adl_rt::sys::adlast::{
    Annotations, Decl, DeclType, Field, Module, NewType, ScopedName, Struct, TypeDef, TypeExpr,
    TypeRef, Union,
};

/// A scoped name from its parts
pub fn sn(module_name: &str, name: &str) -> ScopedName {
    ScopedName::new(module_name.to_string(), name.to_string())
}

pub trait ScopedNameExt {
    /// The fully qualified name, eg `sys.types.Maybe`
    fn key(&self) -> String;
}

impl ScopedNameExt for ScopedName {
    fn key(&self) -> String {
        format!("{}.{}", self.module_name, self.name)
    }
}

pub trait DeclTypeExt {
    fn type_params(&self) -> &[String];
}

impl DeclTypeExt for DeclType {
    fn type_params(&self) -> &[String] {
        match self {
            DeclType::Struct(s) => &s.type_params,
            DeclType::Union(u) => &u.type_params,
            DeclType::Type(t) => &t.type_params,
            DeclType::Newtype(t) => &t.type_params,
        }
    }
}

#[derive(Clone)]
pub struct ScopedDecl {
    pub module_name: String,
    pub decl: Decl,
}

impl ScopedDecl {
    pub fn scoped_name(&self) -> ScopedName {
        sn(&self.module_name, &self.decl.name)
    }
}

/// All of the loaded adl modules
pub struct LoadedAdl {
    /// In module name order
    pub modules: Vec<(String, Module)>,
    index: HashMap<String, ScopedDecl>,
}

impl LoadedAdl {
    pub fn new(mut modules: Vec<(String, Module)>) -> Self {
        modules.sort_by(|a, b| a.0.cmp(&b.0));
        let mut index = HashMap::new();
        for (mname, m) in &modules {
            for d in m.decls.values() {
                index.insert(
                    format!("{}.{}", mname, d.name),
                    ScopedDecl {
                        module_name: mname.clone(),
                        decl: d.clone(),
                    },
                );
            }
        }
        LoadedAdl { modules, index }
    }

    pub fn resolve(&self, sn: &ScopedName) -> Result<&ScopedDecl> {
        self.index
            .get(&sn.key())
            .ok_or_else(|| anyhow!("Unable to resolve ADL type {}", sn.key()))
    }

    pub fn module(&self, name: &str) -> Option<&Module> {
        self.modules.iter().find(|(n, _)| n == name).map(|(_, m)| m)
    }

    /// Visit every decl, in module name order then declaration order
    pub fn for_each_decl(&self, mut f: impl FnMut(&ScopedDecl)) {
        let mut all: Vec<&ScopedDecl> = self.index.values().collect();
        all.sort_by(|a, b| (&a.module_name, &a.decl.name).cmp(&(&b.module_name, &b.decl.name)));
        for sd in all {
            f(sd);
        }
    }
}

/// The value of the annotation with the given name, if present
pub fn get_annotation<'a>(anns: &'a Annotations, sn: &ScopedName) -> Option<&'a Value> {
    anns.0.get(sn)
}

pub fn has_annotation(anns: &Annotations, sn: &ScopedName) -> bool {
    get_annotation(anns, sn).is_some()
}

/// A type expression, decoded to distinguish the primitives
#[derive(Clone)]
pub enum DecodedTypeExpr {
    Void,
    Bool,
    Int8,
    Int16,
    Int32,
    Int64,
    Word8,
    Word16,
    Word32,
    Word64,
    Float,
    Double,
    Bytes,
    String,
    Json,
    Vector(Box<DecodedTypeExpr>),
    StringMap(Box<DecodedTypeExpr>),
    Nullable(Box<DecodedTypeExpr>),
    TypeParam(String),
    Reference {
        name: ScopedName,
        parameters: Vec<DecodedTypeExpr>,
    },
}

impl DecodedTypeExpr {
    /// The primitive's name as used by the db profiles
    pub fn kind(&self) -> &'static str {
        use DecodedTypeExpr::*;
        match self {
            Void => "Void",
            Bool => "Bool",
            Int8 => "Int8",
            Int16 => "Int16",
            Int32 => "Int32",
            Int64 => "Int64",
            Word8 => "Word8",
            Word16 => "Word16",
            Word32 => "Word32",
            Word64 => "Word64",
            Float => "Float",
            Double => "Double",
            Bytes => "Bytes",
            String => "String",
            Json => "Json",
            Vector(_) => "Vector",
            StringMap(_) => "StringMap",
            Nullable(_) => "Nullable",
            TypeParam(_) => "TypeParam",
            Reference { .. } => "Reference",
        }
    }
}

pub fn decode_type_expr(te: &TypeExpr) -> Result<DecodedTypeExpr> {
    use DecodedTypeExpr::*;
    let elem = |te: &TypeExpr| -> Result<Box<DecodedTypeExpr>> {
        match te.parameters.first() {
            Some(p) => Ok(Box::new(decode_type_expr(p)?)),
            None => bail!("container type without a parameter"),
        }
    };
    Ok(match &te.type_ref {
        TypeRef::Primitive(p) => match p.as_str() {
            "Void" => Void,
            "Bool" => Bool,
            "Int8" => Int8,
            "Int16" => Int16,
            "Int32" => Int32,
            "Int64" => Int64,
            "Word8" => Word8,
            "Word16" => Word16,
            "Word32" => Word32,
            "Word64" => Word64,
            "Float" => Float,
            "Double" => Double,
            "Bytes" => Bytes,
            "String" => String,
            "Json" => Json,
            "Vector" => Vector(elem(te)?),
            "StringMap" => StringMap(elem(te)?),
            "Nullable" => Nullable(elem(te)?),
            other => bail!("unknown ADL primitive {other}"),
        },
        TypeRef::TypeParam(n) => TypeParam(n.clone()),
        TypeRef::Reference(sn) => Reference {
            name: sn.clone(),
            parameters: te
                .parameters
                .iter()
                .map(decode_type_expr)
                .collect::<Result<_>>()?,
        },
    })
}

/// Substitute type parameters (by name) in a type expression
pub fn substitute_type_params(
    te: &TypeExpr,
    names: &[String],
    values: &[TypeExpr],
) -> Result<TypeExpr> {
    let parameters = te
        .parameters
        .iter()
        .map(|p| substitute_type_params(p, names, values))
        .collect::<Result<Vec<_>>>()?;
    if let TypeRef::TypeParam(n) = &te.type_ref {
        if let Some(i) = names.iter().position(|x| x == n) {
            if let Some(v) = values.get(i) {
                if !parameters.is_empty() {
                    bail!("Type param not a concrete type");
                }
                return Ok(v.clone());
            }
        }
    }
    Ok(TypeExpr {
        type_ref: te.type_ref.clone(),
        parameters,
    })
}

fn expand_one(adl: &LoadedAdl, te: &TypeExpr, want_newtype: bool) -> Result<Option<TypeExpr>> {
    let TypeRef::Reference(sn) = &te.type_ref else {
        return Ok(None);
    };
    let sd = adl.resolve(sn)?;
    let (params, inner) = match (&sd.decl.r#type, want_newtype) {
        (DeclType::Type(t), false) => (&t.type_params, &t.type_expr),
        (DeclType::Newtype(t), true) => (&t.type_params, &t.type_expr),
        _ => return Ok(None),
    };
    Ok(Some(substitute_type_params(inner, params, &te.parameters)?))
}

/// If the type expression references a type alias, the aliased type
pub fn expand_type_alias(adl: &LoadedAdl, te: &TypeExpr) -> Result<Option<TypeExpr>> {
    expand_one(adl, te, false)
}

/// If the type expression references a newtype, the underlying type
pub fn expand_new_type(adl: &LoadedAdl, te: &TypeExpr) -> Result<Option<TypeExpr>> {
    expand_one(adl, te, true)
}

/// Recursively expand all type aliases
pub fn expand_type_aliases(adl: &LoadedAdl, te: &TypeExpr) -> Result<TypeExpr> {
    if let Some(e) = expand_type_alias(adl, te)? {
        return expand_type_aliases(adl, &e);
    }
    Ok(TypeExpr {
        type_ref: te.type_ref.clone(),
        parameters: te
            .parameters
            .iter()
            .map(|p| expand_type_aliases(adl, p))
            .collect::<Result<_>>()?,
    })
}

/// Is the union an enum (every case is void)
pub fn is_enum(u: &Union) -> bool {
    u.fields
        .iter()
        .all(|f| matches!(&f.type_expr.type_ref, TypeRef::Primitive(p) if p == "Void"))
}

/// Render a type expression with unscoped reference names, eg `Map<String, Foo>`
pub fn type_expr_to_string_unscoped(te: &TypeExpr) -> String {
    let base = match &te.type_ref {
        TypeRef::Primitive(p) => p.clone(),
        TypeRef::TypeParam(p) => p.clone(),
        TypeRef::Reference(sn) => sn.name.clone(),
    };
    if te.parameters.is_empty() {
        base
    } else {
        let ps: Vec<String> = te
            .parameters
            .iter()
            .map(type_expr_to_string_unscoped)
            .collect();
        format!("{}<{}>", base, ps.join(", "))
    }
}

/// The annotations in the order `adlc ast` writes them, which is that of the
/// haskell ScopedName: by module name components, then name
fn annotations_json(anns: &Annotations) -> Value {
    let mut entries: Vec<(&ScopedName, &Value)> = anns.0.iter().collect();
    entries.sort_by(|(a, _), (b, _)| {
        let ka: Vec<&str> = a.module_name.split('.').collect();
        let kb: Vec<&str> = b.module_name.split('.').collect();
        (ka, &a.name).cmp(&(kb, &b.name))
    });
    Value::Array(
        entries
            .into_iter()
            .map(|(k, v)| {
                json!({
                    "k": {"moduleName": k.module_name, "name": k.name},
                    "v": v,
                })
            })
            .collect(),
    )
}

fn type_ref_json(tr: &TypeRef) -> Value {
    match tr {
        TypeRef::Primitive(p) => json!({ "primitive": p }),
        TypeRef::TypeParam(p) => json!({ "typeParam": p }),
        TypeRef::Reference(sn) => {
            json!({ "reference": {"moduleName": sn.module_name, "name": sn.name} })
        }
    }
}

fn type_expr_json(te: &TypeExpr) -> Value {
    json!({
        "typeRef": type_ref_json(&te.type_ref),
        "parameters": te.parameters.iter().map(type_expr_json).collect::<Vec<_>>(),
    })
}

fn to_json<T: serde::Serialize>(v: &T) -> Value {
    serde_json::to_value(v).expect("adl values serialize")
}

fn fields_json(type_params: &[String], fields: &[Field]) -> Value {
    let fields: Vec<Value> = fields
        .iter()
        .map(|f| {
            json!({
                "name": f.name,
                "serializedName": f.serialized_name,
                "typeExpr": type_expr_json(&f.type_expr),
                "default": to_json(&f.default),
                "annotations": annotations_json(&f.annotations),
            })
        })
        .collect();
    json!({ "typeParams": type_params, "fields": fields })
}

/// The json encoding of a decl (sys.adlast.Decl), with keys in the order of
/// the ADL field declarations, as the adl json binding writes them
///
/// Not serde_json::to_value(decl): that writes annotations, a Map, in hash
/// order, and the output must be stable.
pub fn decl_to_json(d: &Decl) -> Value {
    let mut type_ = Map::new();
    match &d.r#type {
        DeclType::Struct(s) => {
            type_.insert("struct_".into(), fields_json(&s.type_params, &s.fields));
        }
        DeclType::Union(u) => {
            type_.insert("union_".into(), fields_json(&u.type_params, &u.fields));
        }
        DeclType::Type(t) => {
            type_.insert(
                "type_".into(),
                json!({"typeParams": t.type_params, "typeExpr": type_expr_json(&t.type_expr)}),
            );
        }
        DeclType::Newtype(t) => {
            type_.insert(
                "newtype_".into(),
                json!({
                    "typeParams": t.type_params,
                    "typeExpr": type_expr_json(&t.type_expr),
                    "default": to_json(&t.default),
                }),
            );
        }
    }
    json!({
        "name": d.name,
        "version": to_json(&d.version),
        "type_": Value::Object(type_),
        "annotations": annotations_json(&d.annotations),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn te(json: &str) -> TypeExpr {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn decodes_primitives_and_references() {
        let t = te(
            r#"{"typeRef":{"primitive":"Nullable"},"parameters":[{"typeRef":{"primitive":"Int64"},"parameters":[]}]}"#,
        );
        assert!(matches!(
            decode_type_expr(&t).unwrap(),
            DecodedTypeExpr::Nullable(e) if matches!(*e, DecodedTypeExpr::Int64)
        ));
        let t = te(r#"{"typeRef":{"reference":{"moduleName":"a.b","name":"C"}},"parameters":[]}"#);
        assert!(matches!(
            decode_type_expr(&t).unwrap(),
            DecodedTypeExpr::Reference { name, .. } if name.key() == "a.b.C"
        ));
    }

    #[test]
    fn substitutes_type_params() {
        let t = te(
            r#"{"typeRef":{"primitive":"Vector"},"parameters":[{"typeRef":{"typeParam":"T"},"parameters":[]}]}"#,
        );
        let v = te(r#"{"typeRef":{"primitive":"String"},"parameters":[]}"#);
        let r = substitute_type_params(&t, &["T".to_string()], &[v]).unwrap();
        assert_eq!(type_expr_to_string_unscoped(&r), "Vector<String>");
    }
}
