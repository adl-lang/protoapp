//! The subset of the ADL AST (sys.adlast) that the tools use, deserialized
//! from the json written by `adlc ast --combined-output`, plus helpers over it.

use anyhow::{anyhow, bail, Result};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScopedName {
    pub module_name: String,
    pub name: String,
}

impl ScopedName {
    pub fn new(module_name: &str, name: &str) -> Self {
        ScopedName {
            module_name: module_name.into(),
            name: name.into(),
        }
    }
    pub fn key(&self) -> String {
        format!("{}.{}", self.module_name, self.name)
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct Annotation {
    pub k: ScopedName,
    pub v: Value,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TypeRef {
    Primitive(String),
    TypeParam(String),
    Reference(ScopedName),
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TypeExpr {
    pub type_ref: TypeRef,
    pub parameters: Vec<TypeExpr>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Field {
    pub name: String,
    pub serialized_name: String,
    pub type_expr: TypeExpr,
    /// "nothing" or {"just": v}
    pub default: Value,
    pub annotations: Vec<Annotation>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Struct {
    pub type_params: Vec<String>,
    pub fields: Vec<Field>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TypeDef {
    pub type_params: Vec<String>,
    pub type_expr: TypeExpr,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewType {
    pub type_params: Vec<String>,
    pub type_expr: TypeExpr,
    pub default: Value,
}

#[derive(Clone, Debug, Deserialize)]
pub enum DeclType {
    #[serde(rename = "struct_")]
    Struct(Struct),
    #[serde(rename = "union_")]
    Union(Struct),
    #[serde(rename = "type_")]
    Type(TypeDef),
    #[serde(rename = "newtype_")]
    NewType(NewType),
}

impl DeclType {
    pub fn type_params(&self) -> &[String] {
        match self {
            DeclType::Struct(s) | DeclType::Union(s) => &s.type_params,
            DeclType::Type(t) => &t.type_params,
            DeclType::NewType(t) => &t.type_params,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct Decl {
    pub name: String,
    /// "nothing" or {"just": n}
    pub version: Value,
    pub type_: DeclType,
    pub annotations: Vec<Annotation>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Module {
    pub decls: HashMap<String, Decl>,
}

#[derive(Clone, Debug)]
pub struct ScopedDecl {
    pub module_name: String,
    pub decl: Decl,
}

impl ScopedDecl {
    pub fn scoped_name(&self) -> ScopedName {
        ScopedName::new(&self.module_name, &self.decl.name)
    }
}

/// All of the loaded adl modules
#[derive(Debug)]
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
pub fn get_annotation<'a>(anns: &'a [Annotation], sn: &ScopedName) -> Option<&'a Value> {
    anns.iter().find(|a| &a.k == sn).map(|a| &a.v)
}

pub fn has_annotation(anns: &[Annotation], sn: &ScopedName) -> bool {
    get_annotation(anns, sn).is_some()
}

/// A type expression, decoded to distinguish the primitives
#[derive(Clone, Debug)]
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
    let (params, inner) = match (&sd.decl.type_, want_newtype) {
        (DeclType::Type(t), false) => (&t.type_params, &t.type_expr),
        (DeclType::NewType(t), true) => (&t.type_params, &t.type_expr),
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
pub fn is_enum(u: &Struct) -> bool {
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

fn annotations_json(anns: &[Annotation]) -> Value {
    Value::Array(
        anns.iter()
            .map(|a| {
                json!({
                    "k": {"moduleName": a.k.module_name, "name": a.k.name},
                    "v": a.v,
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

fn struct_json(s: &Struct) -> Value {
    let fields: Vec<Value> = s
        .fields
        .iter()
        .map(|f| {
            json!({
                "name": f.name,
                "serializedName": f.serialized_name,
                "typeExpr": type_expr_json(&f.type_expr),
                "default": f.default,
                "annotations": annotations_json(&f.annotations),
            })
        })
        .collect();
    json!({ "typeParams": s.type_params, "fields": fields })
}

/// The json encoding of a decl (sys.adlast.Decl), with keys in the order of
/// the ADL field declarations, as the adl json binding writes them
pub fn decl_to_json(d: &Decl) -> Value {
    let mut type_ = Map::new();
    match &d.type_ {
        DeclType::Struct(s) => {
            type_.insert("struct_".into(), struct_json(s));
        }
        DeclType::Union(s) => {
            type_.insert("union_".into(), struct_json(s));
        }
        DeclType::Type(t) => {
            type_.insert(
                "type_".into(),
                json!({"typeParams": t.type_params, "typeExpr": type_expr_json(&t.type_expr)}),
            );
        }
        DeclType::NewType(t) => {
            type_.insert(
                "newtype_".into(),
                json!({
                    "typeParams": t.type_params,
                    "typeExpr": type_expr_json(&t.type_expr),
                    "default": t.default,
                }),
            );
        }
    }
    json!({
        "name": d.name,
        "version": d.version,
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
