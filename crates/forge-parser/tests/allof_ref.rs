//! `allOf` with a `$ref` in a nested schema (#221).

use forge_ir::{Ir, ObjectType, TypeDef};
use forge_parser::{parse_str, ParseOutput};

const TARGET: &str = r#""Target":{"type":"object","properties":{"c":{"type":"string"}}}"#;
const PART: &str = r#"{"type":"object","properties":{"d":{"type":"string"}}}"#;

fn parse(schemas: &[&str]) -> ParseOutput {
    let schemas = schemas.join(",");
    parse_str(&format!(
        r#"{{"openapi":"3.0.3","info":{{"title":"t","version":"1"}},"paths":{{}},
            "components":{{"schemas":{{{schemas}}}}}}}"#
    ))
    .unwrap()
}

fn clean(schemas: &[&str]) -> Ir {
    let out = parse(schemas);
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
    out.spec.unwrap()
}

fn definition<'a>(ir: &'a Ir, id: &str) -> &'a TypeDef {
    let found = ir.types.iter().find(|t| t.id == id);
    &found.unwrap_or_else(|| panic!("no type {id}")).definition
}

fn object<'a>(ir: &'a Ir, id: &str) -> &'a ObjectType {
    match definition(ir, id) {
        TypeDef::Object(o) => o,
        other => panic!("{id} is not an object: {other:?}"),
    }
}

fn members(ir: &Ir, id: &str) -> Vec<String> {
    let names = object(ir, id).properties.iter();
    names.map(|p| p.name.clone()).collect()
}

fn property_type(ir: &Ir, id: &str, name: &str) -> String {
    let mut all = object(ir, id).properties.iter();
    all.find(|p| p.name == name).unwrap().r#type.clone()
}

fn r(name: &str) -> String {
    format!(r##"{{"$ref":"#/components/schemas/{name}"}}"##)
}

fn holder(property: &str) -> String {
    format!(
        r#""Holder":{{"type":"object","properties":{{"b":{property},"s":{{"type":"string"}}}}}}"#
    )
}

#[test]
fn a_single_ref_keeps_the_property_and_the_named_type() {
    let holder = holder(&format!(
        r#"{{"allOf":[{}],"description":"text","readOnly":true}}"#,
        r("Target")
    ));
    for schemas in [[holder.as_str(), TARGET], [TARGET, holder.as_str()]] {
        let ir = clean(&schemas);
        assert_eq!(members(&ir, "Holder"), ["b", "s"]);
        assert_eq!(property_type(&ir, "Holder", "b"), "Target");
        let b = &object(&ir, "Holder").properties[0];
        assert_eq!(b.description.as_deref(), Some("text"));
        assert!(b.read_only);
    }
}

#[test]
fn a_single_ref_can_name_a_type_that_is_not_an_object() {
    let holder = holder(&format!(r#"{{"allOf":[{}]}}"#, r("Color")));
    // The walk is alphabetical, so `Apple` is walked before `Holder`.
    let apple = holder.replace("Color", "Apple");
    for (holder, name) in [(holder, "Color"), (apple, "Apple")] {
        let ir = clean(&[
            &holder,
            &format!(r#""{name}":{{"type":"string","enum":["a"]}}"#),
        ]);
        assert_eq!(property_type(&ir, "Holder", "b"), name);
    }
}

#[test]
fn a_nullable_single_ref_is_a_union_with_null() {
    let property = format!(r#"{{"nullable":true,"allOf":[{}]}}"#, r("Target"));
    let ir = clean(&[&holder(&property), TARGET]);
    let TypeDef::Union(u) = definition(&ir, &property_type(&ir, "Holder", "b")) else {
        panic!("expected a union");
    };
    let variants: Vec<&str> = u.variants.iter().map(|v| v.r#type.as_str()).collect();
    assert_eq!(variants, ["Target", "null"]);
}

#[test]
fn a_merge_in_any_nested_schema_sees_its_target() {
    let merge = format!(r#"{{"allOf":[{},{PART}]}}"#, r("Target"));
    for (schema, id) in [
        (
            format!(r#"{{"type":"object","properties":{{"b":{merge}}}}}"#),
            "Holder_property_b",
        ),
        (
            format!(r#"{{"type":"array","items":{merge}}}"#),
            "Holder_items",
        ),
        (
            format!(r#"{{"type":"object","additionalProperties":{merge}}}"#),
            "Holder_additional_properties",
        ),
        (
            format!(r#"{{"allOf":[{{"type":"object","properties":{{"b":{merge}}}}}]}}"#),
            "Holder_allof_part_0_property_b",
        ),
    ] {
        let ir = clean(&[&format!(r#""Holder":{schema}"#), TARGET]);
        assert_eq!(members(&ir, id), ["c", "d"], "{schema}");
    }
}

#[test]
fn an_escaped_component_name_is_walked_first() {
    let holder = format!(r#""Holder":{{"allOf":[{},{PART}]}}"#, r("a~1b"));
    let ir = clean(&[&holder, &TARGET.replace("Target", "a/b")]);
    assert_eq!(members(&ir, "Holder"), ["c", "d"]);
}

#[test]
fn a_recursive_single_ref_is_not_a_merge() {
    let node = format!(
        r#""Node":{{"type":"object","properties":{{"next":{{"allOf":[{}]}}}}}}"#,
        r("Node")
    );
    let out = parse(&[&node]);
    // The recursion itself gives a note.
    let codes: Vec<&str> = out.diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["parser/W-RECURSIVE-TYPE"]);
    assert_eq!(property_type(&out.spec.unwrap(), "Node", "next"), "Node");
}

#[test]
fn a_merge_of_a_schema_that_contains_it_is_one_error() {
    // `Early` needs `Node` but is not in the cycle, so it stays complete.
    let early = format!(
        r#""Early":{{"allOf":[{},{}]}}"#,
        r("Node"),
        PART.replace("\"d\"", "\"e\"")
    );
    let node = format!(
        r#""Node":{{"type":"object","properties":{{"id":{{"type":"string"}},"next":{{"allOf":[{},{PART}]}}}}}}"#,
        r("Peer")
    );
    let peer = early.replace("Early", "Peer").replace("\"e\"", "\"f\"");
    let out = parse(&[&early, &node, &peer]);
    let codes: Vec<&str> = out.diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["parser/E-COMPOSITION-ALLOF"]);
    assert_eq!(members(&out.spec.unwrap(), "Early"), ["id", "next", "e"]);
}
