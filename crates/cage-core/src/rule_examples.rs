//! Trial evaluation of a rule's positive/negative examples (review P1-4).
//!
//! Beyond a rule's machine logic (`assert`), the designer can also fill in a
//! Chinese title, a business description, and **positive/negative examples**
//! — positive (sample rows the rule should hold on) and negative (sample
//! rows that should be rejected). This module turns the examples into an
//! executable trial run: it evaluates each sample row with the same
//! expression engine and answers "expected vs actual" for every example, so
//! the designer can confirm with one click in the editor that a rule is
//! written correctly.
//!
//! Trial runs are **advisory** (not part of the main validation chain, and
//! they do not affect the canonical shape): sample rows are hand-written
//! examples, not production data. The semantics of the main validation
//! chain (L6) still look only at real data rows.
//!
//! [`check_examples`] modifies nothing; the `examples` field itself is only
//! carried through the contract verbatim as an optional human layer of
//! `ExpressionRule` (`schema::RuleExample`).

use crate::schema::{ExpressionRule, RuleExample};
use crate::validation::expr::{self, Outcome};
use crate::value::{Row, SourceLocation, TypedValue, Value};
use indexmap::IndexMap;
use serde::Serialize;

/// Expected result: positive example.
pub const EXPECT_PASS: &str = "pass";
/// Expected result: negative example.
pub const EXPECT_VIOLATE: &str = "violate";

/// The trial-run result of one positive/negative example.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ExampleCheck {
    /// The index of this example in `rule.examples` (0-based).
    pub index: usize,
    /// The expected result written by the designer (`"pass"` / `"violate"`).
    pub expected: String,
    /// The result computed by the engine: `"pass"` / `"violate"` /
    /// `"invalid"` (the example itself is malformed) / `"unparseable"` (the
    /// assert cannot be parsed).
    pub actual: String,
    /// Whether the actual result matches the expectation.
    pub ok: bool,
    /// Human-readable note (the reason when the example is malformed or the
    /// assert fails to parse).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Trial-runs all positive/negative examples of a rule, returned in
/// `examples` order.
///
/// The result mapping follows L6's semantics: a field missing or null in the
/// sample row counts as "the rule says nothing" (passes); an incomparable
/// type counts as a violation.
pub fn check_examples(rule: &ExpressionRule) -> Vec<ExampleCheck> {
    let Some(examples) = &rule.examples else {
        return Vec::new();
    };
    examples
        .iter()
        .enumerate()
        .map(|(index, ex)| check_one(index, ex, &rule.assert))
        .collect()
}

fn check_one(index: usize, ex: &RuleExample, assert_text: &str) -> ExampleCheck {
    let expected = ex.expected.trim();
    if expected != EXPECT_PASS && expected != EXPECT_VIOLATE {
        return ExampleCheck {
            index,
            expected: ex.expected.clone(),
            actual: "invalid".to_string(),
            ok: false,
            note: Some(format!(
                "expected result must be {EXPECT_PASS} or {EXPECT_VIOLATE}"
            )),
        };
    }

    let Some(row) = example_row(&ex.row, index) else {
        return ExampleCheck {
            index,
            expected: ex.expected.clone(),
            actual: "invalid".to_string(),
            ok: false,
            note: Some(
                "example row must be a JSON object mapping field names to values".to_string(),
            ),
        };
    };

    let cmp = match expr::parse_assert(assert_text) {
        Ok(cmp) => cmp,
        Err(err) => {
            return ExampleCheck {
                index,
                expected: ex.expected.clone(),
                actual: "unparseable".to_string(),
                ok: false,
                note: Some(err),
            };
        }
    };
    let outcome = expr::evaluate(&cmp, &row);
    let actual = match outcome {
        Outcome::Holds(true) | Outcome::MissingField(_) => EXPECT_PASS,
        Outcome::Holds(false) | Outcome::Incomparable { .. } => EXPECT_VIOLATE,
    };
    let ok = actual == expected;
    let note = if ok {
        None
    } else {
        Some(match actual {
            EXPECT_PASS => "example passes the rule (expected violate)".to_string(),
            _ => "example violates the rule (expected pass)".to_string(),
        })
    };
    ExampleCheck {
        index,
        expected: ex.expected.clone(),
        actual: actual.to_string(),
        ok,
        note,
    }
}

/// Sample-row JSON object -> the `Row` used for evaluation (values only, no
/// source-location info).
/// Returns `None` when it is not a JSON object (the example itself is
/// malformed, not a problem with the rule).
fn example_row(json: &serde_json::Value, index: usize) -> Option<Row> {
    let obj = json.as_object()?;
    let mut fields: IndexMap<String, TypedValue> = IndexMap::new();
    for (key, value) in obj {
        fields.insert(
            key.clone(),
            TypedValue::new(
                Value::from_json(value.clone()),
                SourceLocation::new("<rule-example>"),
            ),
        );
    }
    Some(Row {
        primary_key: Vec::new(),
        fields,
        location: SourceLocation::new("<rule-example>"),
        index,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::ExpressionRule;
    use serde_json::json;

    fn rule(assert: &str, examples: &serde_json::Value) -> ExpressionRule {
        ExpressionRule {
            name: "r".to_string(),
            assert: assert.to_string(),
            message: None,
            warning_only: false,
            title: None,
            description: None,
            examples: Some(
                examples
                    .as_array()
                    .cloned()
                    .unwrap()
                    .into_iter()
                    .map(|v| serde_json::from_value(v).expect("example shape"))
                    .collect(),
            ),
        }
    }

    fn check(assert: &str, examples: &serde_json::Value) -> Vec<ExampleCheck> {
        check_examples(&rule(assert, examples))
    }

    fn actuals(checks: &[ExampleCheck]) -> Vec<&str> {
        checks.iter().map(|c| c.actual.as_str()).collect()
    }

    #[test]
    fn positive_and_negative_examples_report_what_the_engine_answers() {
        let checks = check(
            "price <= cap",
            &json!([
                { "row": { "price": 10, "cap": 20 }, "expected": "pass" },
                { "row": { "price": 30, "cap": 20 }, "expected": "violate" }
            ]),
        );
        assert_eq!(actuals(&checks), ["pass", "violate"]);
        assert!(
            checks.iter().all(|c| c.ok),
            "all examples match: {checks:?}"
        );
    }

    #[test]
    fn a_mismatched_expectation_is_flagged_with_a_note() {
        let checks = check(
            "price <= cap",
            &json!([
                { "row": { "price": 30, "cap": 20 }, "expected": "pass" }
            ]),
        );
        assert!(!checks[0].ok);
        assert_eq!(checks[0].actual, "violate");
        assert!(checks[0].note.as_deref().unwrap().contains("expected pass"));
    }

    #[test]
    fn a_missing_optional_field_counts_as_pass_like_l6() {
        let checks = check(
            "level >= 10",
            &json!([
                { "row": {}, "expected": "pass" }
            ]),
        );
        assert_eq!(checks[0].actual, "pass");
        assert!(checks[0].ok);
    }

    #[test]
    fn a_bad_example_shape_is_invalid_not_a_pass() {
        let checks = check(
            "price <= cap",
            &json!([
                { "row": [1, 2], "expected": "pass" },
                { "row": { "price": 1 }, "expected": "maybe" }
            ]),
        );
        assert_eq!(checks[0].actual, "invalid");
        assert_eq!(checks[1].actual, "invalid");
        assert!(!checks[0].ok && !checks[1].ok);
    }

    #[test]
    fn an_unparseable_assert_is_unparseable() {
        let checks = check(
            "price << cap",
            &json!([
                { "row": { "price": 1 }, "expected": "pass" }
            ]),
        );
        assert_eq!(checks[0].actual, "unparseable");
        assert!(!checks[0].ok);
    }

    #[test]
    fn no_examples_means_no_checks() {
        let rule = ExpressionRule {
            name: "r".to_string(),
            assert: "a <= b".to_string(),
            message: None,
            warning_only: false,
            title: None,
            description: None,
            examples: None,
        };
        assert_eq!(check_examples(&rule).len(), 0);
    }

    #[test]
    fn the_human_layer_round_trips_through_json() {
        let rule = ExpressionRule {
            name: "r".to_string(),
            assert: "a <= b".to_string(),
            message: Some("超了".to_string()),
            warning_only: false,
            title: Some("a 不得高于 b".to_string()),
            description: Some("同表两字段大小关系".to_string()),
            examples: Some(vec![RuleExample {
                row: json!({ "a": 1, "b": 2 }),
                expected: "pass".to_string(),
                note: Some("正常".to_string()),
            }]),
        };
        let v = serde_json::to_value(&rule).unwrap();
        assert_eq!(v["title"], "a 不得高于 b");
        assert_eq!(v["description"], "同表两字段大小关系");
        assert_eq!(v["examples"][0]["expected"], "pass");
        assert_eq!(v["examples"][0]["row"]["a"], 1);
        let back: ExpressionRule = serde_json::from_value(v).unwrap();
        assert_eq!(back, rule);
        assert_eq!(check_examples(&back).len(), 1);
    }

    #[test]
    fn a_rule_without_the_human_layer_omits_the_fields() {
        let rule = ExpressionRule {
            name: "r".to_string(),
            assert: "a <= b".to_string(),
            message: None,
            warning_only: false,
            title: None,
            description: None,
            examples: None,
        };
        let v = serde_json::to_value(&rule).unwrap();
        // Contract backward compatibility: absent means fully omitted, so an
        // old Schema stays byte-for-byte unchanged.
        assert_eq!(v, json!({ "name": "r", "assert": "a <= b" }));
    }
}
