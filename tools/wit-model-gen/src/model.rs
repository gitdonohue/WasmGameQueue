//! Loads the subset of WIT that `wit-model-gen` understands into a small model.

use anyhow::{Context, Result, bail};
use std::path::Path;
use wit_parser::{Docs, Resolve, Type, TypeDefKind, TypeId};

#[derive(Clone, Debug, PartialEq)]
pub enum Ty {
    Bool,
    U32,
    U64,
    S32,
    S64,
    F64,
    Str,
    /// `list<T>` where `T` is a primitive or a record.
    List(Box<Ty>),
    /// A record of the same interface, by WIT name.
    Record(String),
}

#[derive(Clone, Debug)]
pub struct Field {
    pub name: String,
    pub ty: Ty,
    /// `option<T>` field: omitted from the mapping when absent.
    pub optional: bool,
    pub docs: Option<String>,
}

impl Field {
    /// The mapping key: the WIT name in `snake_case`.
    pub fn key(&self) -> String {
        snake(&self.name)
    }
}

#[derive(Clone, Debug)]
pub struct Record {
    pub name: String,
    pub docs: Option<String>,
    pub fields: Vec<Field>,
}

#[derive(Clone, Debug)]
pub struct Case {
    pub name: String,
    /// The record carried as the payload, by WIT name.
    pub payload: Option<String>,
    pub docs: Option<String>,
}

impl Case {
    /// The `command-kind` / `event-kind` string: the first `-` of the case name becomes a `.`
    /// (`farm-buy-plot` -> `farm.buy-plot`).
    pub fn kind(&self) -> String {
        self.name.replacen('-', ".", 1)
    }
}

#[derive(Clone, Debug)]
pub struct Variant {
    pub name: String,
    pub docs: Option<String>,
    pub cases: Vec<Case>,
}

#[derive(Clone, Debug)]
pub enum Item {
    Record(Record),
    Variant(Variant),
}

#[derive(Clone, Debug)]
pub struct Model {
    /// `namespace:package/interface@version`, for generated headers.
    pub qualified_name: String,
    pub items: Vec<Item>,
}

pub fn load(path: &Path, interface: Option<&str>) -> Result<Model> {
    let mut resolve = Resolve::default();
    let package = resolve
        .push_file(path)
        .with_context(|| format!("failed to parse {}", path.display()))?;
    let pkg = &resolve.packages[package];

    let (iface_name, iface_id) = match interface {
        Some(name) => pkg
            .interfaces
            .get_key_value(name)
            .with_context(|| format!("interface `{name}` not found in {}", path.display()))?,
        None => pkg
            .interfaces
            .first()
            .with_context(|| format!("no interface in {}", path.display()))?,
    };
    let iface = &resolve.interfaces[*iface_id];
    let mut qualified_name = format!("{}:{}/{}", pkg.name.namespace, pkg.name.name, iface_name);
    if let Some(version) = &pkg.name.version {
        qualified_name.push_str(&format!("@{version}"));
    }

    let loader = Loader { resolve: &resolve };
    let mut items = Vec::new();
    for (name, &id) in &iface.types {
        let def = &resolve.types[id];
        let docs = docs_of(&def.docs);
        match &def.kind {
            TypeDefKind::Record(record) => {
                let mut fields = Vec::new();
                for field in &record.fields {
                    let ctx = format!("field `{}` of record `{name}`", field.name);
                    let (ty, optional) = loader.field_ty(field.ty, &ctx)?;
                    fields.push(Field {
                        name: field.name.clone(),
                        ty,
                        optional,
                        docs: docs_of(&field.docs),
                    });
                }
                items.push(Item::Record(Record {
                    name: name.clone(),
                    docs,
                    fields,
                }));
            }
            TypeDefKind::Variant(variant) => {
                let mut cases = Vec::new();
                for case in &variant.cases {
                    let payload = match case.ty {
                        None => None,
                        Some(ty) => match loader
                            .ty(ty, &format!("case `{}` of variant `{name}`", case.name))?
                        {
                            Ty::Record(record) => Some(record),
                            _ => bail!(
                                "case `{}` of variant `{name}`: a case payload must be a record",
                                case.name
                            ),
                        },
                    };
                    cases.push(Case {
                        name: case.name.clone(),
                        payload,
                        docs: docs_of(&case.docs),
                    });
                }
                items.push(Item::Variant(Variant {
                    name: name.clone(),
                    docs,
                    cases,
                }));
            }
            other => bail!(
                "type `{name}`: a top-level {} is not supported (use record or variant)",
                other.as_str()
            ),
        }
    }

    Ok(Model {
        qualified_name,
        items,
    })
}

struct Loader<'a> {
    resolve: &'a Resolve,
}

impl Loader<'_> {
    fn field_ty(&self, ty: Type, ctx: &str) -> Result<(Ty, bool)> {
        if let Type::Id(id) = ty
            && let TypeDefKind::Option(inner) = &self.def(id).kind
        {
            return Ok((self.ty(*inner, ctx)?, true));
        }
        Ok((self.ty(ty, ctx)?, false))
    }

    fn ty(&self, ty: Type, ctx: &str) -> Result<Ty> {
        Ok(match ty {
            Type::Bool => Ty::Bool,
            Type::U32 => Ty::U32,
            Type::U64 => Ty::U64,
            Type::S32 => Ty::S32,
            Type::S64 => Ty::S64,
            Type::F64 => Ty::F64,
            Type::String => Ty::Str,
            Type::Id(id) => {
                let def = self.def(id);
                match &def.kind {
                    TypeDefKind::Type(alias) => self.ty(*alias, ctx)?,
                    TypeDefKind::Record(_) => {
                        Ty::Record(def.name.clone().context("anonymous record")?)
                    }
                    TypeDefKind::List(inner) => match self.ty(*inner, ctx)? {
                        Ty::List(_) => bail!("{ctx}: nested lists are not supported"),
                        elem => Ty::List(Box::new(elem)),
                    },
                    TypeDefKind::Option(_) => {
                        bail!("{ctx}: option<T> is only supported directly on a record field")
                    }
                    TypeDefKind::Variant(_) => {
                        bail!("{ctx}: variants are only supported as top-level command/event sets")
                    }
                    other => bail!("{ctx}: {} is not supported", other.as_str()),
                }
            }
            other => bail!(
                "{ctx}: {other:?} is not supported (use bool, u32, u64, s32, s64, f64 or string)"
            ),
        })
    }

    fn def(&self, id: TypeId) -> &wit_parser::TypeDef {
        &self.resolve.types[id]
    }
}

fn docs_of(docs: &Docs) -> Option<String> {
    docs.contents
        .as_ref()
        .map(|d| d.trim_end().to_string())
        .filter(|d| !d.is_empty())
}

/// The binary encoding writes a list length and requires every element to take at least one byte,
/// so a record without fields cannot be a list element.
pub fn check_binary(model: &Model) -> Result<()> {
    let empty: Vec<&str> = model
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Record(r) if r.fields.is_empty() => Some(r.name.as_str()),
            _ => None,
        })
        .collect();
    for item in &model.items {
        if let Item::Record(r) = item {
            for f in &r.fields {
                if let Ty::List(elem) = &f.ty
                    && let Ty::Record(name) = elem.as_ref()
                    && empty.contains(&name.as_str())
                {
                    bail!(
                        "field `{}` of record `{}`: the binary encoding does not support a list of the empty record `{name}`",
                        f.name,
                        r.name
                    );
                }
            }
        }
    }
    Ok(())
}

pub fn snake(name: &str) -> String {
    name.replace('-', "_")
}

pub fn pascal(name: &str) -> String {
    name.split('-')
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect()
}

pub fn camel(name: &str) -> String {
    let p = pascal(name);
    let mut chars = p.chars();
    match chars.next() {
        Some(first) => first.to_ascii_lowercase().to_string() + chars.as_str(),
        None => p,
    }
}
