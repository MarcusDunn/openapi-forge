//! Plain JSON Schema documents as input (issue #212).

use forge_ir::{Ir, Severity, TypeDef};
use forge_parser::{parse_json_schema_path, parse_json_schema_str, ParseOutput};

fn event(name: Option<&str>) -> Ir {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/json_schema/event.schema.json"
    );
    let out = parse_json_schema_path(path.as_ref(), name).unwrap();
    let bad: Vec<_> = out
        .diagnostics
        .iter()
        .filter(|d| d.severity != Severity::Info)
        .collect();
    assert!(bad.is_empty(), "{bad:#?}");
    out.spec.unwrap()
}

fn definition<'a>(ir: &'a Ir, id: &str) -> &'a TypeDef {
    let ids: Vec<&str> = ir.types.iter().map(|t| t.id.as_str()).collect();
    let found = ir.types.iter().find(|t| t.id == id);
    &found
        .unwrap_or_else(|| panic!("no `{id}` in {ids:?}"))
        .definition
}

/// `(member, type id)` for each property.
fn members<'a>(ir: &'a Ir, id: &str) -> Vec<(&'a str, &'a str)> {
    let TypeDef::Object(o) = definition(ir, id) else {
        panic!("`{id}` is not an object");
    };
    o.properties
        .iter()
        .map(|p| (p.name.as_str(), p.r#type.as_str()))
        .collect()
}

fn errors(source: &str) -> Vec<String> {
    let out: ParseOutput = parse_json_schema_str(source, None).unwrap();
    out.diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.code.clone())
        .collect()
}

#[test]
fn lowers_root_defs_and_sibling_files() {
    let ir = event(None);
    assert!(ir.operations.is_empty());
    assert_eq!(ir.root_type.as_deref(), Some("event"));
    assert_eq!(ir.info.title, "event");
    assert_eq!(
        members(&ir, "event"),
        [
            ("id", "event_property_id"),
            ("body", "event_property_body"),
            ("cause", "event"),
            ("address", "address__address"),
            ("city", "address__City"),
            ("extra", "event_property_extra"),
        ]
    );
    assert!(matches!(
        definition(&ir, "event_property_extra"),
        TypeDef::Any
    ));
    // References from the other file go back to the types of this one.
    assert_eq!(
        members(&ir, "address__address"),
        [
            ("city", "address__City"),
            ("next", "address__address"),
            ("event", "event"),
            ("user", "User"),
        ]
    );
    // `allOf` finds a member that is declared later; an alias resolves.
    let created: Vec<&str> = members(&ir, "Created").iter().map(|m| m.0).collect();
    assert_eq!(created, ["at", "type"]);
    assert_eq!(members(&ir, "Deleted")[1], ("by", "User"));
    // A member that nothing refers to is a type too.
    assert!(matches!(definition(&ir, "Unused"), TypeDef::Primitive(_)));
}

/// JSON Schema has no `discriminator`, and the parser does not guess one.
#[test]
fn one_of_is_an_untagged_union() {
    let ir = event(None);
    let TypeDef::Union(u) = definition(&ir, "event_property_body") else {
        panic!("not a union");
    };
    assert!(u.discriminator.is_none());
    let variants: Vec<&str> = u.variants.iter().map(|v| v.r#type.as_str()).collect();
    assert_eq!(variants, ["Created", "Deleted"]);
}

#[test]
fn root_name_comes_from_config_then_title_then_file() {
    assert_eq!(event(Some("Message")).root_type.as_deref(), Some("Message"));
    let root = |source: &str| {
        let out = parse_json_schema_str(source, None).unwrap();
        out.spec.unwrap().root_type
    };
    assert_eq!(
        root(r#"{"title":"Order","type":"object"}"#).as_deref(),
        Some("Order")
    );
    assert_eq!(root(r#"{"type":"object"}"#).as_deref(), Some("Root"));
}

#[test]
fn root_that_refers_to_a_def_is_that_def() {
    let source = r##"{"title":"Order","$ref":"#/$defs/Order","$defs":{
        "Order":{"type":"object","properties":{"parent":{"$ref":"#"}}}}}"##;
    let out = parse_json_schema_str(source, None).unwrap();
    assert!(out.diagnostics.iter().all(|d| d.severity == Severity::Info));
    let ir = out.spec.unwrap();
    assert_eq!(ir.root_type.as_deref(), Some("Order"));
    assert_eq!(ir.types.len(), 1);
    assert_eq!(members(&ir, "Order"), [("parent", "Order")]);
}

#[test]
fn unsupported_input_gives_a_clear_error() {
    for (source, code) in [
        (
            r#"{"$schema":"http://json-schema.org/draft-07/schema#"}"#,
            "parser/E-UNSUPPORTED-VERSION",
        ),
        (
            r#"{"title":"A","$defs":{"A":{"type":"string"}}}"#,
            "parser/E-DUPLICATE-TYPE-NAME",
        ),
        (
            r#"{"$defs":{"a-b":{"type":"string"},"a.b":{"type":"string"}}}"#,
            "parser/E-DUPLICATE-TYPE-NAME",
        ),
        (
            r#"{"$defs":{"A":{"$id":"a.json","type":"string"}}}"#,
            "parser/E-JSON-SCHEMA-UNSUPPORTED",
        ),
        (
            r##"{"items":{"$dynamicRef":"#x"},"type":"array"}"##,
            "parser/E-JSON-SCHEMA-UNSUPPORTED",
        ),
        (
            r##"{"type":"array","items":{"$ref":"#anchor"}}"##,
            "parser/E-EXTERNAL-REF",
        ),
        (
            r##"{"type":"array","items":{"$ref":"#/properties/a"}}"##,
            "parser/E-EXTERNAL-REF",
        ),
        (
            r##"{"type":"array","items":{"$ref":"#/$defs/No"}}"##,
            "parser/E-DANGLING-REF",
        ),
    ] {
        let found = errors(source);
        assert!(found.iter().any(|c| c == code), "{source}: {found:?}");
    }
}

#[test]
fn keywords_beside_a_ref_give_a_warning() {
    let source = r##"{"type":"array","items":{"$ref":"#/$defs/S","maxLength":3},
        "$defs":{"S":{"type":"string"}}}"##;
    let out = parse_json_schema_str(source, None).unwrap();
    assert_eq!(out.diagnostics.len(), 1, "{:?}", out.diagnostics);
    assert_eq!(out.diagnostics[0].code, "parser/W-REF-SIBLINGS-DROPPED");
}
