use super::*;
use crate::schema::{FieldType, MapField, MapKeyType};
use crate::value::Value;

fn map_type(key_type: MapKeyType, value_type: FieldType) -> FieldType {
    FieldType::Map(MapField {
        key_type,
        value_type: Box::new(value_type),
    })
}

#[test]
fn test_normalize_string() {
    assert_eq!(
        normalize_value(&Value::String("  hello  ".to_string())),
        Value::String("hello".to_string())
    );
    assert_eq!(
        normalize_value(&Value::String("hello\r\nworld".to_string())),
        Value::String("hello\nworld".to_string())
    );
}

#[test]
fn test_normalize_float() {
    assert_eq!(normalize_value(&Value::Float(-0.0)), Value::Float(0.0));
    assert_eq!(normalize_value(&Value::Float(1.5)), Value::Float(1.5));
}

#[test]
fn test_normalize_passthrough_variants() {
    // Null, Bool and Bytes have no canonicalization to do; Int/UInt are
    // width-untagged in the canonical Value and pass through unchanged.
    assert_eq!(normalize_value(&Value::Null), Value::Null);
    assert_eq!(normalize_value(&Value::Bool(true)), Value::Bool(true));
    assert_eq!(normalize_value(&Value::Bool(false)), Value::Bool(false));
    assert_eq!(normalize_value(&Value::Int(-5)), Value::Int(-5));
    assert_eq!(normalize_value(&Value::Int(i64::MIN)), Value::Int(i64::MIN));
    assert_eq!(normalize_value(&Value::UInt(7)), Value::UInt(7));
    assert_eq!(
        normalize_value(&Value::UInt(u64::MAX)),
        Value::UInt(u64::MAX)
    );
    assert_eq!(
        normalize_value(&Value::Bytes(vec![1, 2, 3])),
        Value::Bytes(vec![1, 2, 3])
    );
}

#[test]
fn test_normalize_object_sorts_keys() {
    let mut obj = IndexMap::new();
    obj.insert("z".to_string(), Value::Int(1));
    obj.insert("a".to_string(), Value::Int(2));
    let normalized = normalize_value(&Value::Object(obj));

    // IndexMap equality ignores order, so assert the iteration order
    // directly through the Debug rendering of the normalized object.
    let debug = format!("{normalized:?}");
    let a = debug.find(r#""a": Int(2)"#).expect("a key must exist");
    let z = debug.find(r#""z": Int(1)"#).expect("z key must exist");
    assert!(a < z, "keys must be sorted, got: {debug}");
}

#[test]
fn test_normalize_array_recursively_in_order() {
    // Element order is preserved (it is data, not key ordering)
    let arr = Value::Array(vec![
        Value::String("  a  ".to_string()),
        Value::Float(-0.0),
        Value::Array(vec![Value::String("b\r\n".to_string())]),
    ]);
    assert_eq!(
        normalize_value(&arr),
        Value::Array(vec![
            Value::String("a".to_string()),
            Value::Float(0.0),
            // trim() strips the trailing newline, and interior CR is dropped
            Value::Array(vec![Value::String("b".to_string())]),
        ])
    );
    // Interior carriage returns are removed, leading/trailing space trimmed
    assert_eq!(
        normalize_value(&Value::String(" a\r\nb ".to_string())),
        Value::String("a\nb".to_string())
    );
    // Empty containers normalize to themselves
    assert_eq!(normalize_value(&Value::Array(vec![])), Value::Array(vec![]));
    let mut empty_obj = IndexMap::new();
    empty_obj.insert("only".to_string(), Value::Null);
    assert_eq!(
        normalize_value(&Value::Object(empty_obj)),
        Value::Object({
            let mut m = IndexMap::new();
            m.insert("only".to_string(), Value::Null);
            m
        })
    );
}

#[test]
fn test_normalize_typed_value_preserves_metadata() {
    let typed = TypedValue {
        value: Value::String("  pad  ".to_string()),
        location: crate::value::SourceLocation::new("cells.xlsx").with_row(4),
        schema_type: Some("String".to_string()),
    };
    let normalized = normalize_typed_value(&typed);
    assert_eq!(normalized.value, Value::String("pad".to_string()));
    assert_eq!(normalized.location, typed.location);
    assert_eq!(normalized.schema_type.as_deref(), Some("String"));

    // Without schema type, it stays absent
    let plain = normalize_typed_value(&TypedValue::new(
        Value::Float(-0.0),
        crate::value::SourceLocation::new("cells.xlsx"),
    ));
    assert_eq!(plain.value, Value::Float(0.0));
    assert!(plain.schema_type.is_none());
}

#[test]
fn test_normalize_document_canonicalizes_and_is_deterministic() {
    use crate::value::{Document, Row, Table};

    let mut doc = Document::new();
    doc.metadata.format = "json".to_string();
    doc.metadata.parsed_at = Some("2024-01-01T00:00:00Z".to_string());
    doc.metadata
        .custom
        .insert("origin".to_string(), Value::String("xlsx".to_string()));

    let mut meta_obj = IndexMap::new();
    meta_obj.insert("z".to_string(), Value::Int(1));
    meta_obj.insert("a".to_string(), Value::Int(2));
    let mut fields = IndexMap::new();
    fields.insert(
        "name".to_string(),
        TypedValue::new(
            Value::String("  Sword \r\n".to_string()),
            crate::value::SourceLocation::new("items.json").with_row(1),
        ),
    );
    fields.insert(
        "ratio".to_string(),
        TypedValue::new(
            Value::Float(-0.0),
            crate::value::SourceLocation::new("items.json").with_row(1),
        ),
    );
    fields.insert(
        "tags".to_string(),
        TypedValue::new(
            Value::Array(vec![Value::String(" x ".to_string()), Value::Float(-0.0)]),
            crate::value::SourceLocation::new("items.json").with_row(1),
        ),
    );
    fields.insert(
        "meta".to_string(),
        TypedValue::new(
            Value::Object(meta_obj),
            crate::value::SourceLocation::new("items.json").with_row(1),
        ),
    );

    let mut table = Table {
        name: "Item".to_string(),
        primary_key_fields: vec!["id".to_string()],
        rows: vec![Row {
            primary_key: vec![Value::String("  1 ".to_string())],
            fields,
            location: crate::value::SourceLocation::new("items.json").with_row(1),
            index: 0,
        }],
        source_file: "items.json".to_string(),
        sheet: None,
    };
    // A second row keeps its index; an empty table survives as-is
    table.rows.push(Row {
        primary_key: vec![Value::UInt(2)],
        fields: IndexMap::new(),
        location: crate::value::SourceLocation::new("items.json").with_row(2),
        index: 1,
    });
    doc.add_table(table);
    doc.add_table(Table {
        name: "Empty".to_string(),
        primary_key_fields: vec![],
        rows: vec![],
        source_file: "empty.json".to_string(),
        sheet: Some("Sheet1".to_string()),
    });

    let normalized = normalize_document(&doc);

    assert_eq!(normalized.tables.len(), 2);
    // add_table appends each table's source_file, so the normalized
    // document re-records one entry per table; every original entry must
    // still survive normalization.
    for f in &doc.source_files {
        assert!(normalized.source_files.contains(f), "lost source file {f}");
    }
    assert_eq!(normalized.metadata.format, "json");
    assert_eq!(
        normalized.metadata.parsed_at.as_deref(),
        Some("2024-01-01T00:00:00Z")
    );

    let item = &normalized.tables["Item"];
    assert_eq!(item.name, "Item");
    assert_eq!(item.source_file, "items.json");
    assert!(item.sheet.is_none());
    assert_eq!(item.rows.len(), 2);
    assert_eq!(item.rows[0].index, 0);

    let row = &item.rows[0];
    // Primary key values are normalized too
    assert_eq!(row.primary_key, vec![Value::String("1".to_string())]);
    // Field insertion order is preserved
    assert_eq!(
        row.fields.keys().collect::<Vec<_>>(),
        vec!["name", "ratio", "tags", "meta"]
    );
    assert_eq!(
        row.fields["name"].value,
        // trim() removes the trailing CRLF entirely
        Value::String("Sword".to_string())
    );
    assert_eq!(row.fields["ratio"].value, Value::Float(0.0));
    assert_eq!(
        row.fields["tags"].value,
        Value::Array(vec![Value::String("x".to_string()), Value::Float(0.0)])
    );
    // Nested object keys are sorted
    assert!(format!("{:?}", row.fields["meta"].value).contains(r#""a": Int(2), "z": Int(1)"#));
    // Locations survive normalization
    assert_eq!(row.fields["name"].location, row.location);

    let empty = &normalized.tables["Empty"];
    assert!(empty.rows.is_empty());
    assert_eq!(empty.sheet.as_deref(), Some("Sheet1"));

    // Same document normalized twice yields byte-identical output
    let again = normalize_document(&doc);
    assert_eq!(
        serde_json::to_string(&normalized).unwrap(),
        serde_json::to_string(&again).unwrap()
    );
}

#[test]
fn fill_field_defaults_fills_absent_and_null_keeps_present_and_unfillable() {
    use crate::value::{Document, Row, Table};

    let schema: crate::schema::Schema = serde_yaml::from_str(
        r#"enums: {}
tables:
  T:
    name: T
    primary_key: [id]
    fields:
      id: { name: id, type: { kind: Int32 }, required: true }
      lvl: { name: lvl, type: { kind: Int32 }, default: 1 }
      note: { name: note, type: { kind: String }, default: "" }
      keep: { name: keep, type: { kind: Int32 }, default: 9 }
      bad: { name: bad, type: { kind: String }, default: 5 }
"#,
    )
    .expect("parse schema");

    let loc = |r: usize| crate::value::SourceLocation::new("t.json").with_row(r);
    let mut fields = IndexMap::new();
    fields.insert("id".to_string(), TypedValue::new(Value::Int(1), loc(1)));
    fields.insert("keep".to_string(), TypedValue::new(Value::Int(7), loc(1)));
    // lvl absent, note null, bad null
    fields.insert("note".to_string(), TypedValue::new(Value::Null, loc(1)));
    fields.insert("bad".to_string(), TypedValue::new(Value::Null, loc(1)));

    let mut fields2 = IndexMap::new();
    fields2.insert("id".to_string(), TypedValue::new(Value::Int(2), loc(2)));
    fields2.insert("lvl".to_string(), TypedValue::new(Value::Int(5), loc(2)));

    let mut doc = Document::new();
    doc.add_table(Table {
        name: "T".to_string(),
        primary_key_fields: vec!["id".to_string()],
        rows: vec![
            Row {
                primary_key: vec![Value::Int(1)],
                fields,
                location: loc(1),
                index: 0,
            },
            Row {
                primary_key: vec![Value::Int(2)],
                fields: fields2,
                location: loc(2),
                index: 1,
            },
        ],
        source_file: "t.json".to_string(),
        sheet: None,
    });
    // A table absent from the schema is left untouched.
    doc.add_table(Table {
        name: "Ghost".to_string(),
        primary_key_fields: vec![],
        rows: vec![],
        source_file: "ghost.json".to_string(),
        sheet: None,
    });

    fill_field_defaults(&schema, &mut doc);

    let rows = &doc.tables["T"].rows;
    // absent → default, null → default, present non-null kept,
    // unfillable default (int on String) left as null.
    assert_eq!(rows[0].fields["lvl"].value, Value::Int(1), "absent filled");
    assert_eq!(
        rows[0].fields["note"].value,
        Value::String(String::new()),
        "null filled"
    );
    assert_eq!(rows[0].fields["keep"].value, Value::Int(7), "present kept");
    assert_eq!(rows[0].fields["bad"].value, Value::Null, "unfillable left");
    // A filled value anchors at the row with the field name.
    assert_eq!(rows[0].fields["lvl"].location.field.as_deref(), Some("lvl"));
    assert_eq!(rows[1].fields["lvl"].value, Value::Int(5), "present kept");
    assert_eq!(
        rows[1].fields["note"].value,
        Value::String(String::new()),
        "absent filled in second row"
    );
    assert!(doc.tables.contains_key("Ghost"));
}

#[test]
fn split_cell_arrays_splits_and_coerces_keeps_present_arrays_and_bad_tokens() {
    use crate::value::{Document, Row, Table};

    let schema: crate::schema::Schema = serde_yaml::from_str(
        r#"enums: {}
tables:
  T:
    name: T
    primary_key: [id]
    fields:
      id: { name: id, type: { kind: Int32 }, required: true }
      tags: { name: tags, type: { kind: Array, value: { kind: String } }, separator: "," }
      nums: { name: nums, type: { kind: Array, value: { kind: Int32 } }, separator: "|" }
      arr: { name: arr, type: { kind: Array, value: { kind: String } }, separator: "," }
      bad: { name: bad, type: { kind: Array, value: { kind: Int32 } }, separator: "," }
"#,
    )
    .expect("parse schema");

    let loc = |r: usize| crate::value::SourceLocation::new("t.json").with_row(r);
    let mut fields = IndexMap::new();
    fields.insert("id".to_string(), TypedValue::new(Value::Int(1), loc(1)));
    // " a , b " → trimmed tokens → ["a", "b"]
    fields.insert(
        "tags".to_string(),
        TypedValue::new(Value::String(" a , b ".to_string()), loc(1)),
    );
    // "1|2|3" → coerced ints
    fields.insert(
        "nums".to_string(),
        TypedValue::new(Value::String("1|2|3".to_string()), loc(1)),
    );
    // already an array — untouched
    fields.insert(
        "arr".to_string(),
        TypedValue::new(Value::Array(vec![Value::String("x".to_string())]), loc(1)),
    );
    // "1,oops" — "oops" cannot coerce to Int32 → cell left as-is
    fields.insert(
        "bad".to_string(),
        TypedValue::new(Value::String("1,oops".to_string()), loc(1)),
    );

    let mut doc = Document::new();
    doc.add_table(Table {
        name: "T".to_string(),
        primary_key_fields: vec!["id".to_string()],
        rows: vec![Row {
            primary_key: vec![Value::Int(1)],
            fields,
            location: loc(1),
            index: 0,
        }],
        source_file: "t.json".to_string(),
        sheet: None,
    });

    split_cell_arrays(&schema, &mut doc);

    let row = &doc.tables["T"].rows[0];
    assert_eq!(
        row.fields["tags"].value,
        Value::Array(vec![
            Value::String("a".to_string()),
            Value::String("b".to_string())
        ]),
        "split + trimmed"
    );
    assert_eq!(
        row.fields["nums"].value,
        Value::Array(vec![Value::Int(1), Value::Int(2), Value::Int(3)]),
        "coerced to element type"
    );
    assert_eq!(
        row.fields["arr"].value,
        Value::Array(vec![Value::String("x".to_string())]),
        "already-array kept"
    );
    assert_eq!(
        row.fields["bad"].value,
        Value::String("1,oops".to_string()),
        "uncoercible token leaves cell as string for L2 to report"
    );
}

#[test]
fn split_cell_arrays_builds_tagged_union_from_single_cell() {
    use crate::value::{Document, Row, Table};

    let schema: crate::schema::Schema = serde_yaml::from_str(
        r#"enums: {}
tables:
  T:
    name: T
    primary_key: [id]
    fields:
      id: { name: id, type: { kind: Int32 }, required: true }
      fx:
        name: fx
        type:
          kind: TaggedUnion
          value:
            tag: "$type"
            branches:
              Damage: { amount: { kind: Int32 }, element: { kind: String } }
              Heal: { amount: { kind: Int32 }, duration: { kind: Float32 } }
        separator: "|"
"#,
    )
    .expect("parse schema");

    let loc = |r: usize| crate::value::SourceLocation::new("t.json").with_row(r);
    let mut fields = IndexMap::new();
    fields.insert("id".to_string(), TypedValue::new(Value::Int(1), loc(1)));
    fields.insert(
        "fx".to_string(),
        TypedValue::new(Value::String("Damage|410|wind".to_string()), loc(1)),
    );
    let mut fields2 = IndexMap::new();
    fields2.insert("id".to_string(), TypedValue::new(Value::Int(2), loc(2)));
    fields2.insert(
        "fx".to_string(),
        TypedValue::new(Value::String("Heal|20|1.5".to_string()), loc(2)),
    );
    let mut fields3 = IndexMap::new();
    fields3.insert("id".to_string(), TypedValue::new(Value::Int(3), loc(3)));
    fields3.insert(
        "fx".to_string(),
        TypedValue::new(Value::String("Damage|oops|wind".to_string()), loc(3)),
    );
    let mut fields4 = IndexMap::new();
    fields4.insert("id".to_string(), TypedValue::new(Value::Int(4), loc(4)));
    fields4.insert(
        "fx".to_string(),
        TypedValue::new(Value::String("Damage|410".to_string()), loc(4)),
    );

    let mut doc = Document::new();
    doc.add_table(Table {
        name: "T".to_string(),
        primary_key_fields: vec!["id".to_string()],
        rows: vec![
            Row {
                primary_key: vec![Value::Int(1)],
                fields,
                location: loc(1),
                index: 0,
            },
            Row {
                primary_key: vec![Value::Int(2)],
                fields: fields2,
                location: loc(2),
                index: 1,
            },
            Row {
                primary_key: vec![Value::Int(3)],
                fields: fields3,
                location: loc(3),
                index: 2,
            },
            Row {
                primary_key: vec![Value::Int(4)],
                fields: fields4,
                location: loc(4),
                index: 3,
            },
        ],
        source_file: "t.json".to_string(),
        sheet: None,
    });

    split_cell_arrays(&schema, &mut doc);

    let rows = &doc.tables["T"].rows;
    assert_eq!(
        rows[0].fields["fx"].value,
        Value::Object(IndexMap::from([
            ("$type".to_string(), Value::String("Damage".to_string())),
            ("amount".to_string(), Value::Int(410)),
            ("element".to_string(), Value::String("wind".to_string())),
        ])),
        "tag + payload positional map"
    );
    assert_eq!(
        rows[1].fields["fx"].value,
        Value::Object(IndexMap::from([
            ("$type".to_string(), Value::String("Heal".to_string())),
            ("amount".to_string(), Value::Int(20)),
            ("duration".to_string(), Value::Float(1.5)),
        ])),
        "second branch coerced"
    );
    assert_eq!(
        rows[2].fields["fx"].value,
        Value::String("Damage|oops|wind".to_string()),
        "uncoercible payload token leaves the cell as-is"
    );
    assert_eq!(
        rows[3].fields["fx"].value,
        Value::String("Damage|410".to_string()),
        "wrong token count leaves the cell as-is"
    );
}

#[test]
fn test_coerce_identity_types() {
    assert_eq!(
        coerce_to_type(&Value::Null, &FieldType::Null),
        Some(Value::Null)
    );
    assert_eq!(
        coerce_to_type(&Value::Bool(false), &FieldType::Bool),
        Some(Value::Bool(false))
    );
    for ft in [
        FieldType::Int8,
        FieldType::Int16,
        FieldType::Int32,
        FieldType::Int64,
    ] {
        assert_eq!(coerce_to_type(&Value::Int(-3), &ft), Some(Value::Int(-3)));
    }
    for ft in [
        FieldType::UInt8,
        FieldType::UInt16,
        FieldType::UInt32,
        FieldType::UInt64,
    ] {
        assert_eq!(coerce_to_type(&Value::UInt(3), &ft), Some(Value::UInt(3)));
    }
    for ft in [FieldType::Float32, FieldType::Float64] {
        assert_eq!(
            coerce_to_type(&Value::Float(2.5), &ft),
            Some(Value::Float(2.5))
        );
    }
    assert_eq!(
        coerce_to_type(&Value::String("x".to_string()), &FieldType::String),
        Some(Value::String("x".to_string()))
    );
    assert_eq!(
        coerce_to_type(&Value::Bytes(vec![9]), &FieldType::Bytes),
        Some(Value::Bytes(vec![9]))
    );
}

#[test]
fn test_coerce_string_to_int() {
    assert_eq!(
        coerce_to_type(&Value::String("42".to_string()), &FieldType::Int32),
        Some(Value::Int(42))
    );
    assert_eq!(
        coerce_to_type(&Value::String("42".to_string()), &FieldType::UInt32),
        Some(Value::UInt(42))
    );
    assert_eq!(
        coerce_to_type(&Value::String("3.14".to_string()), &FieldType::Float64),
        Some(Value::Float(3.14))
    );
}

#[test]
fn test_coerce_string_to_bool() {
    assert_eq!(
        coerce_to_type(&Value::String("true".to_string()), &FieldType::Bool),
        Some(Value::Bool(true))
    );
    assert_eq!(
        coerce_to_type(&Value::String("false".to_string()), &FieldType::Bool),
        Some(Value::Bool(false))
    );
    assert_eq!(
        coerce_to_type(&Value::String("yes".to_string()), &FieldType::Bool),
        Some(Value::Bool(true))
    );
    assert_eq!(
        coerce_to_type(&Value::String("no".to_string()), &FieldType::Bool),
        Some(Value::Bool(false))
    );
    assert_eq!(
        coerce_to_type(&Value::String("1".to_string()), &FieldType::Bool),
        Some(Value::Bool(true))
    );
    assert_eq!(
        coerce_to_type(&Value::String("0".to_string()), &FieldType::Bool),
        Some(Value::Bool(false))
    );
    assert_eq!(
        coerce_to_type(&Value::String("on".to_string()), &FieldType::Bool),
        Some(Value::Bool(true))
    );
    assert_eq!(
        coerce_to_type(&Value::String("off".to_string()), &FieldType::Bool),
        Some(Value::Bool(false))
    );
    assert_eq!(
        coerce_to_type(&Value::String("enabled".to_string()), &FieldType::Bool),
        Some(Value::Bool(true))
    );
    assert_eq!(
        coerce_to_type(&Value::String("disabled".to_string()), &FieldType::Bool),
        Some(Value::Bool(false))
    );
    assert_eq!(
        coerce_to_type(&Value::String("invalid".to_string()), &FieldType::Bool),
        None
    );
}

#[test]
fn test_coerce_numeric_to_bool() {
    assert_eq!(
        coerce_to_type(&Value::Int(0), &FieldType::Bool),
        Some(Value::Bool(false))
    );
    assert_eq!(
        coerce_to_type(&Value::Int(1), &FieldType::Bool),
        Some(Value::Bool(true))
    );
    assert_eq!(
        coerce_to_type(&Value::UInt(0), &FieldType::Bool),
        Some(Value::Bool(false))
    );
    assert_eq!(
        coerce_to_type(&Value::UInt(42), &FieldType::Bool),
        Some(Value::Bool(true))
    );
    assert_eq!(
        coerce_to_type(&Value::Float(0.0), &FieldType::Bool),
        Some(Value::Bool(false))
    );
    assert_eq!(
        coerce_to_type(&Value::Float(1.5), &FieldType::Bool),
        Some(Value::Bool(true))
    );
}

#[test]
fn test_coerce_int_to_uint() {
    assert_eq!(
        coerce_to_type(&Value::Int(42), &FieldType::UInt32),
        Some(Value::UInt(42))
    );
    assert_eq!(coerce_to_type(&Value::Int(-1), &FieldType::UInt32), None);
}

#[test]
fn test_coerce_float_to_int() {
    assert_eq!(
        coerce_to_type(&Value::Float(42.0), &FieldType::Int32),
        Some(Value::Int(42))
    );
    assert_eq!(coerce_to_type(&Value::Float(3.14), &FieldType::Int32), None);
}

#[test]
fn test_coerce_string_bool_case_and_whitespace_insensitive() {
    for s in ["YES", "Yes", " TRUE ", "\ty", "t", "ON", "Enabled"] {
        assert_eq!(
            coerce_to_type(&Value::String(s.to_string()), &FieldType::Bool),
            Some(Value::Bool(true)),
            "expected {s:?} -> true"
        );
    }
    for s in ["NO", "No", " FALSE ", "n", "f", "OFF", "Disabled"] {
        assert_eq!(
            coerce_to_type(&Value::String(s.to_string()), &FieldType::Bool),
            Some(Value::Bool(false)),
            "expected {s:?} -> false"
        );
    }
}

#[test]
fn test_coerce_string_parse_failures() {
    for s in ["abc", "", "1.5", "12x", " 12 , 34"] {
        assert_eq!(
            coerce_to_type(&Value::String(s.to_string()), &FieldType::Int32),
            None,
            "expected {s:?} -> no Int"
        );
    }
    for s in ["abc", "", "-1", "1.5"] {
        assert_eq!(
            coerce_to_type(&Value::String(s.to_string()), &FieldType::UInt32),
            None,
            "expected {s:?} -> no UInt"
        );
    }
    for s in ["abc", "", "1,5"] {
        assert_eq!(
            coerce_to_type(&Value::String(s.to_string()), &FieldType::Float64),
            None,
            "expected {s:?} -> no Float"
        );
    }
    // Every width parses (or rejects) the same textual forms
    for ft in [FieldType::Int8, FieldType::Int16, FieldType::Int64] {
        assert_eq!(
            coerce_to_type(&Value::String("-7".to_string()), &ft),
            Some(Value::Int(-7))
        );
    }
    for ft in [FieldType::UInt8, FieldType::UInt16, FieldType::UInt64] {
        assert_eq!(
            coerce_to_type(&Value::String("7".to_string()), &ft),
            Some(Value::UInt(7))
        );
    }
    for ft in [FieldType::Float32, FieldType::Float64] {
        assert_eq!(
            coerce_to_type(&Value::String("-0.5".to_string()), &ft),
            Some(Value::Float(-0.5))
        );
    }
}

#[test]
fn test_coerce_int_to_uint_all_widths() {
    for ft in [
        FieldType::UInt8,
        FieldType::UInt16,
        FieldType::UInt32,
        FieldType::UInt64,
    ] {
        assert_eq!(
            coerce_to_type(&Value::Int(7), &ft),
            Some(Value::UInt(7)),
            "expected Int(7) -> UInt for {ft:?}"
        );
        // Negative values are rejected by the non-negative guard
        assert_eq!(coerce_to_type(&Value::Int(-7), &ft), None);
    }
    // Zero is non-negative and coerces
    assert_eq!(
        coerce_to_type(&Value::Int(0), &FieldType::UInt8),
        Some(Value::UInt(0))
    );
}

#[test]
fn test_coerce_uint_to_int() {
    for ft in [
        FieldType::Int8,
        FieldType::Int16,
        FieldType::Int32,
        FieldType::Int64,
    ] {
        assert_eq!(
            coerce_to_type(&Value::UInt(42), &ft),
            Some(Value::Int(42)),
            "expected UInt(42) -> Int for {ft:?}"
        );
    }
    // Out-of-range unsigned values do not fit any signed width
    let huge = Value::UInt(i64::MAX as u64 + 1);
    for ft in [
        FieldType::Int8,
        FieldType::Int16,
        FieldType::Int32,
        FieldType::Int64,
    ] {
        assert_eq!(
            coerce_to_type(&huge, &ft),
            None,
            "i64::MAX+1 must not coerce"
        );
    }
    // The largest in-range value still fits
    assert_eq!(
        coerce_to_type(&Value::UInt(i64::MAX as u64), &FieldType::Int64),
        Some(Value::Int(i64::MAX))
    );
}

#[test]
fn test_coerce_float_to_integer_boundaries() {
    // Whole floats coerce in every width
    for ft in [
        FieldType::Int8,
        FieldType::Int16,
        FieldType::Int32,
        FieldType::Int64,
    ] {
        assert_eq!(
            coerce_to_type(&Value::Float(-3.0), &ft),
            Some(Value::Int(-3)),
            "expected -3.0 -> Int for {ft:?}"
        );
    }
    for ft in [
        FieldType::UInt8,
        FieldType::UInt16,
        FieldType::UInt32,
        FieldType::UInt64,
    ] {
        assert_eq!(
            coerce_to_type(&Value::Float(100.0), &ft),
            Some(Value::UInt(100)),
            "expected 100.0 -> UInt for {ft:?}"
        );
    }
    // Fractional floats never coerce to integers
    assert_eq!(coerce_to_type(&Value::Float(-0.5), &FieldType::Int32), None);
    assert_eq!(coerce_to_type(&Value::Float(0.5), &FieldType::UInt8), None);
    // Beyond the signed/unsigned ranges
    assert_eq!(
        coerce_to_type(&Value::Float(9.3e18), &FieldType::Int64),
        None
    );
    assert_eq!(
        coerce_to_type(&Value::Float(-9.3e18), &FieldType::Int64),
        None
    );
    assert_eq!(
        coerce_to_type(&Value::Float(1.9e19), &FieldType::UInt64),
        None
    );
    assert_eq!(coerce_to_type(&Value::Float(-1.0), &FieldType::UInt8), None);
    // Boundary values on both sides of the guard
    assert_eq!(
        coerce_to_type(&Value::Float(i64::MAX as f64), &FieldType::Int64),
        Some(Value::Int(i64::MAX as f64 as i64))
    );
    assert_eq!(
        coerce_to_type(&Value::Float(0.0), &FieldType::UInt8),
        Some(Value::UInt(0))
    );
}

#[test]
fn test_coerce_array_elements() {
    let arr = Value::Array(vec![
        Value::String("1".to_string()),
        Value::String("2".to_string()),
    ]);
    assert_eq!(
        coerce_to_type(&arr, &FieldType::Array(Box::new(FieldType::Int32))),
        Some(Value::Array(vec![Value::Int(1), Value::Int(2)]))
    );
    // Empty array coerces to an empty array
    assert_eq!(
        coerce_to_type(
            &Value::Array(vec![]),
            &FieldType::Array(Box::new(FieldType::Int32))
        ),
        Some(Value::Array(vec![]))
    );
    // Nested arrays coerce recursively
    let nested = Value::Array(vec![Value::Array(vec![Value::Float(1.0)])]);
    assert_eq!(
        coerce_to_type(
            &nested,
            &FieldType::Array(Box::new(FieldType::Array(Box::new(FieldType::Float32))))
        ),
        Some(Value::Array(vec![Value::Array(vec![Value::Float(1.0)])]))
    );
    // One bad element fails the whole array
    let bad = Value::Array(vec![
        Value::String("1".to_string()),
        Value::String("x".to_string()),
    ]);
    assert_eq!(
        coerce_to_type(&bad, &FieldType::Array(Box::new(FieldType::Int32))),
        None
    );
    // Element type mismatch (array vs scalar target) is rejected
    assert_eq!(coerce_to_type(&arr, &FieldType::Int32), None);
    assert_eq!(
        coerce_to_type(
            &Value::Int(1),
            &FieldType::Array(Box::new(FieldType::Int32))
        ),
        None
    );
}

#[test]
fn test_coerce_object_fields() {
    let mut obj = IndexMap::new();
    obj.insert("count".to_string(), Value::String("10".to_string()));
    obj.insert("flag".to_string(), Value::String("yes".to_string()));
    // Extra source keys are not part of the schema and are dropped
    obj.insert("extra".to_string(), Value::String("ignored".to_string()));

    let mut fields = IndexMap::new();
    fields.insert("count".to_string(), FieldType::Int32);
    fields.insert("flag".to_string(), FieldType::Bool);

    let coerced = coerce_to_type(&Value::Object(obj), &FieldType::Object(fields));
    let mut expected = IndexMap::new();
    expected.insert("count".to_string(), Value::Int(10));
    expected.insert("flag".to_string(), Value::Bool(true));
    assert_eq!(coerced, Some(Value::Object(expected)));

    // Missing required key fails
    let mut partial = IndexMap::new();
    partial.insert("count".to_string(), Value::String("10".to_string()));
    let mut fields2 = IndexMap::new();
    fields2.insert("count".to_string(), FieldType::Int32);
    fields2.insert("flag".to_string(), FieldType::Bool);
    assert_eq!(
        coerce_to_type(&Value::Object(partial), &FieldType::Object(fields2)),
        None
    );

    // Inner coercion failure fails the object
    let mut bad = IndexMap::new();
    bad.insert("count".to_string(), Value::String("NaN".to_string()));
    let mut fields3 = IndexMap::new();
    fields3.insert("count".to_string(), FieldType::Int32);
    assert_eq!(
        coerce_to_type(&Value::Object(bad), &FieldType::Object(fields3)),
        None
    );

    // Empty schema object accepts and produces an empty object
    let mut empty_val = IndexMap::new();
    empty_val.insert("anything".to_string(), Value::Int(1));
    assert_eq!(
        coerce_to_type(
            &Value::Object(empty_val),
            &FieldType::Object(IndexMap::new())
        ),
        Some(Value::Object(IndexMap::new()))
    );
    // Scalar against an object target is rejected
    assert_eq!(
        coerce_to_type(&Value::Int(1), &FieldType::Object(IndexMap::new())),
        None
    );
}

#[test]
fn test_coerce_rejects_unrelated_pairs() {
    // The catch-all arm: no coercion exists for these combinations
    assert_eq!(coerce_to_type(&Value::Null, &FieldType::Int32), None);
    assert_eq!(coerce_to_type(&Value::Null, &FieldType::Bool), None);
    assert_eq!(coerce_to_type(&Value::Bool(true), &FieldType::Int32), None);
    assert_eq!(
        coerce_to_type(&Value::Bytes(vec![1]), &FieldType::String),
        None
    );
    assert_eq!(
        coerce_to_type(&Value::String("1".to_string()), &FieldType::Bytes),
        None
    );
}

#[test]
fn test_coerce_map_values_recursively_and_keep_keys() {
    // Every value is coerced by value_type; keys pass through untouched.
    let mut obj = IndexMap::new();
    obj.insert(
        "b".to_string(),
        Value::Array(vec![
            Value::String("1".to_string()),
            Value::String("2".to_string()),
        ]),
    );
    obj.insert("a".to_string(), Value::Array(vec![]));
    let array_map = map_type(
        MapKeyType::String,
        FieldType::Array(Box::new(FieldType::Int32)),
    );
    let mut expected = IndexMap::new();
    expected.insert(
        "b".to_string(),
        Value::Array(vec![Value::Int(1), Value::Int(2)]),
    );
    expected.insert("a".to_string(), Value::Array(vec![]));
    assert_eq!(
        coerce_to_type(&Value::Object(obj), &array_map),
        Some(Value::Object(expected))
    );

    // Numeric string keys stay keys (they are not re-typed), only values are.
    let mut int_keys = IndexMap::new();
    int_keys.insert("42".to_string(), Value::String("7".to_string()));
    int_keys.insert("-1".to_string(), Value::String("8".to_string()));
    let int_map = map_type(MapKeyType::Int, FieldType::Int32);
    let mut expected_int = IndexMap::new();
    expected_int.insert("42".to_string(), Value::Int(7));
    expected_int.insert("-1".to_string(), Value::Int(8));
    assert_eq!(
        coerce_to_type(&Value::Object(int_keys), &int_map),
        Some(Value::Object(expected_int))
    );

    // Empty map stays empty
    assert_eq!(
        coerce_to_type(&Value::Object(IndexMap::new()), &int_map),
        Some(Value::Object(IndexMap::new()))
    );

    // One bad value fails the whole map
    let mut bad = IndexMap::new();
    bad.insert("k".to_string(), Value::String("NaN".to_string()));
    assert_eq!(coerce_to_type(&Value::Object(bad), &int_map), None);

    // Scalar / array values are not maps
    assert_eq!(coerce_to_type(&Value::Int(1), &int_map), None);
    assert_eq!(coerce_to_type(&Value::Array(vec![]), &int_map), None);
}

#[test]
fn test_normalize_map_field_values_deterministically() {
    // A map-typed field (a Value::Object) passes through normalization:
    // keys sorted, values canonicalized, repeated runs byte-identical.
    let mut obj = IndexMap::new();
    obj.insert("z".to_string(), Value::String("  last  ".to_string()));
    obj.insert("a".to_string(), Value::Float(-0.0));
    let typed = TypedValue::new(
        Value::Object(obj),
        crate::value::SourceLocation::new("sheet.json").with_row(1),
    );

    let first = normalize_typed_value(&typed);
    let second = normalize_typed_value(&typed);
    assert_eq!(
        serde_json::to_string(&first).unwrap(),
        serde_json::to_string(&second).unwrap(),
        "map-typed fields must normalize deterministically"
    );
    let debug = format!("{:?}", first.value);
    let a = debug
        .find(r#""a": Float(0.0)"#)
        .expect("float canonicalized to 0.0");
    let z = debug
        .find(r#""z": String("last")"#)
        .expect("string trimmed");
    assert!(a < z, "map keys must be sorted, got: {debug}");
    // Locations survive normalization
    assert_eq!(first.location, typed.location);
}

#[test]
fn test_coerce_object_to_tagged_union() {
    // The Object → TaggedUnion branch (reflow-6): the discriminant key selects a
    // branch and every payload key is coerced per that branch's types.
    let tu = crate::schema::TaggedUnion {
        tag: "$type".to_string(),
        branches: IndexMap::from([(
            "Damage".to_string(),
            IndexMap::from([
                ("amount".to_string(), FieldType::Int32),
                ("element".to_string(), FieldType::String),
            ]),
        )]),
    };
    let ft = FieldType::TaggedUnion(Box::new(tu));

    // Valid: tag + all payload keys coerced (here "410" arrives as a string
    // and is coerced to the branch's Int32, proving per-branch typing).
    let obj = Value::Object(IndexMap::from([
        ("$type".to_string(), Value::String("Damage".to_string())),
        ("amount".to_string(), Value::String("410".to_string())),
        ("element".to_string(), Value::String("wind".to_string())),
    ]));
    assert_eq!(
        coerce_to_type(&obj, &ft),
        Some(Value::Object(IndexMap::from([
            ("$type".to_string(), Value::String("Damage".to_string())),
            ("amount".to_string(), Value::Int(410)),
            ("element".to_string(), Value::String("wind".to_string())),
        ]))),
        "selected branch coerces every payload key, tag passes through"
    );

    // Missing discriminant key → uncoercible (the L2 check reports it).
    let obj = Value::Object(IndexMap::from([("amount".to_string(), Value::Int(1))]));
    assert_eq!(coerce_to_type(&obj, &ft), None, "no tag key → None");

    // Unknown discriminant → uncoercible.
    let obj = Value::Object(IndexMap::from([(
        "$type".to_string(),
        Value::String("Fire".to_string()),
    )]));
    assert_eq!(coerce_to_type(&obj, &ft), None, "unknown branch → None");

    // A payload key that belongs to no branch (or another branch) → None: the
    // union is closed, a stray key must not silently drop.
    let obj = Value::Object(IndexMap::from([
        ("$type".to_string(), Value::String("Damage".to_string())),
        ("stray".to_string(), Value::Int(1)),
    ]));
    assert_eq!(coerce_to_type(&obj, &ft), None, "stray payload key → None");
}

#[test]
fn test_split_cell_arrays_unknown_branch_and_non_array_type_passthrough() {
    use crate::value::{Document, Row, Table};

    let schema: crate::schema::Schema = serde_yaml::from_str(
        r#"enums: {}
tables:
  T:
    name: T
    primary_key: [id]
    fields:
      id: { name: id, type: { kind: Int32 }, required: true }
      fx:
        name: fx
        type:
          kind: TaggedUnion
          value:
            tag: "$type"
            branches:
              Damage: { amount: { kind: Int32 } }
        separator: "|"
      plain:
        name: plain
        type: { kind: String }
        separator: "|"
"#,
    )
    .expect("parse schema");

    let loc = |r: usize| crate::value::SourceLocation::new("t.json").with_row(r);
    let mut row1 = IndexMap::new();
    row1.insert("id".to_string(), TypedValue::new(Value::Int(1), loc(1)));
    // Unknown branch token: the union's discriminant selects no branch.
    row1.insert(
        "fx".to_string(),
        TypedValue::new(Value::String("Fire|410".to_string()), loc(1)),
    );
    // A non-array / non-union field with a separator is left as the scalar.
    row1.insert(
        "plain".to_string(),
        TypedValue::new(Value::String("a|b".to_string()), loc(1)),
    );

    let mut doc = Document::new();
    doc.add_table(Table {
        name: "T".to_string(),
        primary_key_fields: vec!["id".to_string()],
        rows: vec![Row {
            primary_key: vec![Value::Int(1)],
            fields: row1,
            location: loc(1),
            index: 0,
        }],
        source_file: "t.json".to_string(),
        sheet: None,
    });

    split_cell_arrays(&schema, &mut doc);

    let row = &doc.tables["T"].rows[0];
    assert_eq!(
        row.fields["fx"].value,
        Value::String("Fire|410".to_string()),
        "unknown union discriminant leaves the cell as-is for the L2 check"
    );
    assert_eq!(
        row.fields["plain"].value,
        Value::String("a|b".to_string()),
        "a scalar field with a separator is not split (only Array/TaggedUnion are)"
    );
}

#[test]
fn test_split_cell_arrays_skips_absent_and_empty_cells_and_foreign_tables() {
    use crate::value::{Document, Row, Table};

    let schema: crate::schema::Schema = serde_yaml::from_str(
        r#"enums: {}
tables:
  T:
    name: T
    primary_key: [id]
    fields:
      id: { name: id, type: { kind: Int32 }, required: true }
      tags:
        name: tags
        type: { kind: Array, value: { kind: Int32 } }
        separator: ","
"#,
    )
    .expect("parse schema");

    let loc = |r: usize| crate::value::SourceLocation::new("t.json").with_row(r);
    // Row 1: `tags` is absent from the row entirely — the guard must skip it
    // (no panic, no synthesized value). Row 2: `tags` is an empty string —
    // an empty cell is not split (kept empty). Both are valid data shapes.
    let mut row1 = IndexMap::new();
    row1.insert("id".to_string(), TypedValue::new(Value::Int(1), loc(1)));
    let mut row2 = IndexMap::new();
    row2.insert("id".to_string(), TypedValue::new(Value::Int(2), loc(2)));
    row2.insert(
        "tags".to_string(),
        TypedValue::new(Value::String(String::new()), loc(2)),
    );

    let mut doc = Document::new();
    doc.add_table(Table {
        name: "T".to_string(),
        primary_key_fields: vec!["id".to_string()],
        rows: vec![
            Row {
                primary_key: vec![Value::Int(1)],
                fields: row1,
                location: loc(1),
                index: 0,
            },
            Row {
                primary_key: vec![Value::Int(2)],
                fields: row2,
                location: loc(2),
                index: 1,
            },
        ],
        source_file: "t.json".to_string(),
        sheet: None,
    });
    // A table present in the document but absent from the schema (an orphan
    // or a table the schema does not describe) must be skipped untouched.
    let mut orphan_fields = IndexMap::new();
    orphan_fields.insert(
        "tags".to_string(),
        TypedValue::new(Value::String("1,2,3".to_string()), loc(1)),
    );
    doc.add_table(Table {
        name: "Ghost".to_string(),
        primary_key_fields: vec!["id".to_string()],
        rows: vec![Row {
            primary_key: vec![Value::Int(1)],
            fields: orphan_fields,
            location: loc(1),
            index: 0,
        }],
        source_file: "t.json".to_string(),
        sheet: None,
    });

    split_cell_arrays(&schema, &mut doc);

    // Absent field: nothing inserted, value untouched.
    assert!(!doc.tables["T"].rows[0].fields.contains_key("tags"));
    // Empty cell: left as empty string, not turned into an empty array.
    assert_eq!(
        doc.tables["T"].rows[1].fields["tags"].value,
        Value::String(String::new()),
        "an empty cell is not split"
    );
    // Foreign table: its separator field is not split (no schema to act on).
    assert_eq!(
        doc.tables["Ghost"].rows[0].fields["tags"].value,
        Value::String("1,2,3".to_string()),
        "a table absent from the schema is left untouched"
    );
}
