//! Plain JSON Schema (draft 2020-12) documents as input (issue #212).
//!
//! The document root and the members of `$defs` become named types. The
//! IR has no operations, and [`Ir::root_type`] names the root.

use std::collections::HashSet;

use forge_ir::{ApiInfo, Ir};
use serde_json::Value as J;

use crate::ctx::Ctx;
use crate::diag;
use crate::pointer::Ptr;
use crate::schema::{parse_schema, walk_resolved_schema_at_pointer, NameHint};
use crate::{external, finalize, sanitize, ParseError, ParseOutput};

const DRAFT_2020_12: &str = "https://json-schema.org/draft/2020-12/schema";

/// Lower a JSON Schema document. `name` is the configured name of the root
/// type; without it, the name comes from `title` and then from `stem`.
pub(crate) fn parse(
    source: &str,
    file: Option<&str>,
    resolver: Box<dyn external::Resolver>,
    main_doc: std::path::PathBuf,
    name: Option<&str>,
    stem: &str,
) -> Result<ParseOutput, ParseError> {
    if source.trim().is_empty() {
        return Err(ParseError::Empty);
    }
    let root: J =
        serde_json::from_str(source).map_err(|e| ParseError::InvalidJson(e.to_string()))?;
    let J::Object(map) = &root else {
        return Err(ParseError::NotObject);
    };

    let mut ctx = Ctx::with_resolver(file, resolver, main_doc);
    ctx.is_json_schema = true;
    ctx.doc_roots
        .insert(ctx.current_doc.clone(), std::sync::Arc::new(root.clone()));
    let mut ptr = Ptr::new();

    if !check_dialect(&mut ctx, &root, &mut ptr) {
        return Ok(ParseOutput {
            spec: None,
            diagnostics: ctx.diagnostics,
        });
    }

    let title = map.get("title").and_then(J::as_str);
    let root_name = name
        .or(title.filter(|t| !t.trim().is_empty()))
        .unwrap_or(stem);
    let empty = serde_json::Map::new();
    let defs = map.get("$defs").and_then(J::as_object).unwrap_or(&empty);

    // A root that is only a `$ref` to a `$defs` member adds no type: the
    // root type is that member.
    let alias = map
        .get("$ref")
        .and_then(J::as_str)
        .and_then(|r| r.strip_prefix("#/$defs/"))
        .filter(|name| defs.contains_key(*name));
    let root_id = sanitize::ident(alias.unwrap_or(root_name));

    // Register every name before the walk, so that forward references and
    // references back from other files find their targets.
    let main = ctx.current_doc.clone();
    ctx.refs_mut().register_root(&root_id);
    ctx.external_ref_to_id
        .insert((main.clone(), String::new()), root_id.clone());
    let mut seen: HashSet<String> = HashSet::new();
    if alias.is_none() {
        seen.insert(root_id.clone());
    }
    for name in defs.keys() {
        let id = sanitize::ident(name);
        if !seen.insert(id.clone()) {
            let message = if id == root_id {
                format!(
                    "`$defs` member `{name}` has the same name as the root type; \
                     set `name` in `[input]` to give the root another name"
                )
            } else {
                format!("`$defs` member `{name}` has the same id `{id}` as another member")
            };
            let loc = ptr.with_token("$defs", |ptr| ptr.with_token(name, |ptr| ptr.loc(ctx.file)));
            ctx.push_diag(diag::err(diag::E_DUPLICATE_TYPE_NAME, message, loc));
        }
        ctx.refs_mut().register_def(&id);
        ctx.external_ref_to_id
            .insert((main.clone(), def_fragment(name)), id);
    }
    if !ctx.diagnostics.is_empty() {
        return Ok(ParseOutput {
            spec: None,
            diagnostics: ctx.diagnostics,
        });
    }
    crate::pre_register_external_named_hints(&mut ctx, defs);

    // Walk the root. This walks each `$defs` member that it needs. Then walk
    // the members that nothing refers to.
    let root_key = (main.clone(), String::new());
    ctx.walking.insert(root_key.clone());
    let hint = NameHint::Named(root_name.to_string());
    let root_type = parse_schema(&mut ctx, &root, &mut ptr, hint);
    ctx.walking.remove(&root_key);
    for name in defs.keys() {
        let hint = NameHint::Named(name.clone());
        let fragment = def_fragment(name);
        walk_resolved_schema_at_pointer(&mut ctx, &main, &fragment, &fragment, &mut ptr, &hint);
    }

    let mut ir = Ir {
        info: ApiInfo {
            title: title.unwrap_or(root_name).to_string(),
            version: String::new(),
            summary: None,
            description: crate::schema::description(map),
            terms_of_service: None,
            contact: None,
            license_name: None,
            license_url: None,
            license_identifier: None,
            extensions: vec![],
        },
        operations: vec![],
        types: ctx.types.values().cloned().collect(),
        security_schemes: vec![],
        servers: vec![],
        webhooks: vec![],
        external_docs: None,
        tags: vec![],
        json_schema_dialect: map.get("$schema").and_then(J::as_str).map(String::from),
        self_url: map.get("$id").and_then(J::as_str).map(String::from),
        root_type,
        values: std::mem::take(&mut ctx.values).finish(),
    };
    let mut diagnostics = std::mem::take(&mut ctx.diagnostics);
    diagnostics.extend(finalize::canonicalize(&mut ir));
    Ok(ParseOutput {
        spec: Some(ir),
        diagnostics,
    })
}

/// The JSON pointer of a `$defs` member.
fn def_fragment(name: &str) -> String {
    format!("/$defs/{}", name.replace('~', "~0").replace('/', "~1"))
}

/// `true` if the document declares draft 2020-12 or no dialect.
pub(crate) fn is_supported_dialect(root: &J) -> bool {
    root.get("$schema").is_none_or(|declared| {
        declared.as_str().map(|s| s.trim_end_matches('#')) == Some(DRAFT_2020_12)
    })
}

/// `event.schema.json` and `event.json` both give `event`.
pub(crate) fn stem(file_name: &str) -> &str {
    let name = file_name.strip_suffix(".json").unwrap_or(file_name);
    name.strip_suffix(".schema").unwrap_or(name)
}

/// Refuse a document that declares a dialect other than draft 2020-12.
fn check_dialect(ctx: &mut Ctx, root: &J, ptr: &mut Ptr) -> bool {
    if is_supported_dialect(root) {
        return true;
    }
    let declared = &root["$schema"];
    ptr.with_token("$schema", |ptr| {
        ctx.push_diag(diag::err(
            diag::E_UNSUPPORTED_VERSION,
            format!("unsupported `$schema` {declared}; only `{DRAFT_2020_12}` is supported"),
            ptr.loc(ctx.file),
        ));
    });
    false
}

/// Report the keywords that change how a reference resolves and that the
/// parser cannot follow. Returns `false` if the schema has one.
pub(crate) fn check_keywords(
    ctx: &mut Ctx,
    map: &serde_json::Map<String, J>,
    ptr: &mut Ptr,
) -> bool {
    let mut ok = true;
    let nested_id = map.contains_key("$id") && !ptr.is_root();
    for (key, found, message) in [
        (
            "$id",
            nested_id,
            "`$id` is supported at the root of a document only",
        ),
        (
            "$dynamicRef",
            map.contains_key("$dynamicRef"),
            "`$dynamicRef` is not supported",
        ),
    ] {
        if found {
            ok = false;
            ptr.with_token(key, |ptr| {
                ctx.push_diag(diag::err(
                    diag::E_JSON_SCHEMA_UNSUPPORTED,
                    message,
                    ptr.loc(ctx.file),
                ));
            });
        }
    }
    ok
}

/// The parser follows a `$ref` and does not merge the keywords beside it.
/// Warn if one of them can change which values are valid.
pub(crate) fn warn_ref_siblings(ctx: &mut Ctx, map: &serde_json::Map<String, J>, ptr: &mut Ptr) {
    const NO_EFFECT: &[&str] = &[
        "$ref",
        "$schema",
        "$id",
        "$defs",
        "$anchor",
        "$comment",
        "title",
        "description",
        "default",
        "examples",
        "deprecated",
        "readOnly",
        "writeOnly",
    ];
    let dropped: Vec<&str> = map
        .keys()
        .map(String::as_str)
        .filter(|k| !NO_EFFECT.contains(k) && !k.starts_with("x-"))
        .collect();
    if !dropped.is_empty() {
        ctx.push_diag(diag::warn(
            diag::W_REF_SIBLINGS_DROPPED,
            format!(
                "keywords beside `$ref` are not merged yet; dropping `{}`",
                dropped.join("`, `")
            ),
            ptr.loc(ctx.file),
        ));
    }
}
