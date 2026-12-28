use collection::{Assertion, Other, RequestInfo, Script, Variable, is_supported_action};
use eframe::egui::{self, TextEdit, Ui};
use serde_json::{Value, json};

use crate::editor::{add_field, enabled_checkbox, field_widths, rows};

const OPERATORS: [&str; 16] = [
    "eq",
    "neq",
    "gt",
    "gte",
    "lt",
    "lte",
    "in",
    "notIn",
    "contains",
    "notContains",
    "length",
    "matches",
    "notMatches",
    "startsWith",
    "endsWith",
    "between",
];

const UNARY_OPERATORS: [&str; 12] = [
    "isEmpty",
    "isNotEmpty",
    "isNull",
    "isUndefined",
    "isDefined",
    "isTruthy",
    "isFalsy",
    "isJson",
    "isNumber",
    "isString",
    "isBoolean",
    "isArray",
];

const OPERATOR_WIDTH: f32 = 110.0;

fn text_field(ui: &mut Ui, width: f32, text: &mut String, label: &str) -> bool {
    let edit = TextEdit::singleline(text).hint_text(label);
    add_field(ui, width, edit).accessible_name(label).changed()
}

fn code_field(ui: &mut Ui, id: (&str, usize), text: &mut String, label: &str) -> bool {
    let edit = TextEdit::multiline(text)
        .id_salt(id)
        .code_editor()
        .desired_rows(8)
        .desired_width(f32::INFINITY);
    ui.add(edit).accessible_name(label).changed()
}

pub fn edit_part<T: Clone + Default + PartialEq>(part: &mut Option<T>, edit: impl FnOnce(&mut T)) {
    let before = part.clone().unwrap_or_default();
    let mut after = before.clone();
    edit(&mut after);
    if after != before {
        *part = (after != T::default()).then_some(after);
    }
}

pub fn variables(ui: &mut Ui, variables: &mut Vec<Variable>) {
    let (name_width, value_width) = field_widths(ui, 0.0);
    rows(
        ui,
        "variables",
        variables,
        "Add variable",
        || Variable {
            secret: None,
            name: Some(String::new()),
            value: Some(String::new().into()),
            disabled: None,
            other: Default::default(),
        },
        |ui, _, variable| {
            enabled_checkbox(ui, &mut variable.disabled);
            let mut name = variable.name.clone().unwrap_or_default();
            if text_field(ui, name_width, &mut name, "Name") {
                variable.name = Some(name);
            }
            let mut value = variable.text().unwrap_or_default();
            if text_field(ui, value_width, &mut value, "Value") {
                variable.set_text(value);
            }
        },
    );
}

fn action_text(action: &Value, object: &str, key: &str) -> String {
    match &action[object][key] {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn set_action_text(action: &mut Value, object: &str, key: &str, text: String) {
    if !action[object].is_object() {
        action[object] = json!({});
    }
    action[object][key] = text.into();
}

fn action_row(ui: &mut Ui, (name_width, value_width): (f32, f32), action: &mut Value) {
    if !is_supported_action(action) {
        ui.label("");
        ui.weak("Not supported");
        ui.weak(format!(
            "Type {}, phase {}",
            action["type"], action["phase"]
        ));
        return;
    }
    let mut disabled = action["disabled"].as_bool();
    let before = disabled;
    enabled_checkbox(ui, &mut disabled);
    if disabled != before {
        action["disabled"] = (disabled == Some(true)).into();
    }
    let mut name = action_text(action, "variable", "name");
    if text_field(ui, name_width, &mut name, "Name") {
        set_action_text(action, "variable", "name", name);
    }
    let mut expression = action_text(action, "selector", "expression");
    if text_field(ui, value_width, &mut expression, "Expression") {
        set_action_text(action, "selector", "expression", expression);
    }
}

pub fn actions(ui: &mut Ui, other: &mut Other) {
    let before = other
        .get("actions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut actions = before.clone();
    let widths = field_widths(ui, 0.0);
    rows(
        ui,
        "actions",
        &mut actions,
        "Add variable after the response",
        || {
            json!({
                "type": "set-variable",
                "phase": "after-response",
                "selector": { "expression": "", "method": "jsonq" },
                "variable": { "name": "", "scope": "runtime" },
            })
        },
        |ui, _, action| action_row(ui, widths, action),
    );
    if actions.is_empty() && !before.is_empty() {
        other.remove("actions");
    } else if actions != before {
        other.insert("actions".into(), actions.into());
    }
}

pub fn all_variables(ui: &mut Ui, own: &mut Vec<Variable>, other: &mut Other) {
    ui.strong("Before the request");
    variables(ui, own);
    ui.add_space(8.0);
    ui.strong("After the response");
    ui.weak("Tern writes the result of each expression, for example res.body.token, into a runtime variable.");
    actions(ui, other);
}

pub fn script(ui: &mut Ui, scripts: &mut Vec<Script>, kind: &str, label: &str) {
    let mut found = 0;
    scripts.retain_mut(|script| {
        if script.kind != kind {
            return true;
        }
        let changed = code_field(ui, (kind, found), &mut script.code, label);
        found += 1;
        !changed || !script.code.is_empty()
    });
    if found > 0 {
        return;
    }
    let mut code = String::new();
    if code_field(ui, (kind, 0), &mut code, label) {
        scripts.push(Script {
            kind: kind.into(),
            code,
            other: Default::default(),
        });
    }
}

pub fn scripts(ui: &mut Ui, scripts: &mut Vec<Script>) {
    for (kind, label) in [
        ("before-request", "Before the request"),
        ("after-response", "After the response"),
    ] {
        ui.strong(label);
        script(ui, scripts, kind, &format!("Script: {label}"));
        ui.add_space(8.0);
    }
}

fn operator(ui: &mut Ui, i: usize, assertion: &mut Assertion) {
    let current = assertion.operator.clone().unwrap_or_else(|| "eq".into());
    egui::ComboBox::from_id_salt(("operator", i))
        .selected_text(&current)
        .width(OPERATOR_WIDTH)
        .show_ui(ui, |ui| {
            for option in OPERATORS.into_iter().chain(UNARY_OPERATORS) {
                if ui.selectable_label(current == option, option).clicked() {
                    assertion.operator = Some(option.into());
                    if UNARY_OPERATORS.contains(&option) {
                        assertion.value = None;
                    }
                }
            }
        })
        .response
        .accessible_name("Operator");
}

pub fn assertions(ui: &mut Ui, assertions: &mut Vec<Assertion>) {
    let gap = 2.0 * ui.spacing().item_spacing.x;
    let (left, right) = field_widths(ui, OPERATOR_WIDTH + gap);
    let width = (left + right) / 2.0;
    rows(
        ui,
        "assertions",
        assertions,
        "Add assertion",
        || Assertion {
            expression: Some(String::new()),
            operator: Some("eq".into()),
            value: Some(String::new().into()),
            disabled: None,
            other: Default::default(),
        },
        |ui, i, assertion| {
            enabled_checkbox(ui, &mut assertion.disabled);
            let mut expression = assertion.expression.clone().unwrap_or_default();
            if text_field(ui, width, &mut expression, "Expression") {
                assertion.expression = Some(expression);
            }
            operator(ui, i, assertion);
            let unary = assertion.operator.as_deref();
            if unary.is_some_and(|name| UNARY_OPERATORS.contains(&name)) {
                ui.label("");
                return;
            }
            let mut value = match &assertion.value {
                None => String::new(),
                Some(Value::String(text)) => text.clone(),
                Some(other) => other.to_string(),
            };
            if text_field(ui, width, &mut value, "Value") {
                assertion.value = Some(value.into());
            }
        },
    );
}

pub fn docs(ui: &mut Ui, other: &mut Other, new: impl FnOnce(String) -> Value) {
    let docs = other.get("docs");
    let content = docs.and_then(|docs| docs.get("content"));
    let mut text = content
        .or(docs)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    ui.weak("Markdown text about this item.");
    if !code_field(ui, ("docs", 0), &mut text, "Docs text") {
        return;
    }
    match other.get_mut("docs") {
        _ if text.is_empty() => {
            other.remove("docs");
        }
        Some(Value::Object(docs)) => {
            docs.insert("content".into(), text.into());
        }
        _ => {
            other.insert("docs".into(), new(text));
        }
    }
}

pub fn tags(ui: &mut Ui, info: &mut Option<RequestInfo>, kind: &str) {
    let before: Vec<Value> = info
        .as_ref()
        .and_then(|info| info.other.get("tags")?.as_array().cloned())
        .unwrap_or_default();
    let mut tags = before.clone();
    ui.horizontal_wrapped(|ui| {
        ui.label("Tags");
        tags.retain(|tag| {
            let name = tag.as_str().map_or_else(|| tag.to_string(), String::from);
            !ui.button(format!("{name} ×"))
                .on_hover_text("Remove this tag")
                .clicked()
        });
        let id = ui.scope_id().with("new-tag");
        let mut text = ui
            .data(|data| data.get_temp::<String>(id))
            .unwrap_or_default();
        let edit = TextEdit::singleline(&mut text)
            .hint_text("New tag")
            .desired_width(120.0);
        let field = ui.add(edit).accessible_name("New tag");
        let enter = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
        if ui.button("Add tag").clicked() || enter {
            let tag = Value::from(text.trim());
            if tag != "" && !tags.contains(&tag) {
                tags.push(tag);
            }
            text.clear();
        }
        ui.data_mut(|data| data.insert_temp(id, text));
    });
    if tags == before {
        return;
    }
    let info = info.get_or_insert_with(|| RequestInfo {
        name: None,
        seq: None,
        other: Other::from([("type".into(), kind.into())]),
    });
    if tags.is_empty() {
        info.other.remove("tags");
    } else {
        info.other.insert("tags".into(), tags.into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use collection::RequestFile;
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    type Show = fn(&mut Ui, &mut RequestFile);

    fn harness(yaml: &str, show: Show) -> Harness<'static, RequestFile> {
        let file: RequestFile = serde_saphyr::from_str(yaml).unwrap();
        Harness::new_ui_state(show, file)
    }

    fn click(harness: &mut Harness<'static, RequestFile>, label: &str) {
        harness.get_by_label(label).click();
        harness.run();
    }

    fn type_into(
        harness: &mut Harness<'static, RequestFile>,
        label: &str,
        index: usize,
        text: &str,
    ) {
        let field = |harness: &Harness<'static, RequestFile>,
                     act: fn(&egui_kittest::Node, &str)| {
            let nodes = harness.get_all_by_label(label);
            let mut fields = nodes.filter(|n| n.accesskit_node().role() != Role::Label);
            act(&fields.nth(index).unwrap(), text);
        };
        field(harness, |node, _| node.focus());
        harness.run();
        field(harness, |node, text| node.type_text(text));
        harness.run();
    }

    fn clear(harness: &mut Harness<'static, RequestFile>, label: &str) {
        harness.get_by_label(label).focus();
        harness.run();
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness.key_press(egui::Key::Backspace);
        harness.run();
    }

    fn json(harness: &Harness<'static, RequestFile>) -> Value {
        serde_json::to_value(harness.state()).unwrap()
    }

    fn show_variables(ui: &mut Ui, file: &mut RequestFile) {
        edit_part(&mut file.runtime, |r| {
            all_variables(ui, &mut r.variables, &mut r.other)
        });
    }

    fn show_scripts(ui: &mut Ui, file: &mut RequestFile) {
        edit_part(&mut file.runtime, |r| scripts(ui, &mut r.scripts));
    }

    #[test]
    fn variables_can_be_edited() {
        let mut harness = harness("{}", show_variables);
        assert_eq!(json(&harness), json!({}));
        click(&mut harness, "Add variable");
        type_into(&mut harness, "Name", 0, "id");
        type_into(&mut harness, "Value", 0, "7");
        assert_eq!(
            json(&harness),
            json!({ "runtime": { "variables": [{ "name": "id", "value": "7" }] } })
        );
        harness.get_by_role(Role::CheckBox).click();
        harness.run();
        assert_eq!(json(&harness)["runtime"]["variables"][0]["disabled"], true);
        click(&mut harness, "Remove");
        assert_eq!(json(&harness), json!({}));
    }

    #[test]
    fn actions_can_be_edited() {
        let mut harness = harness("{}", show_variables);
        click(&mut harness, "Add variable after the response");
        type_into(&mut harness, "Name", 0, "token");
        type_into(&mut harness, "Expression", 0, "res.body.token");
        let action = json!({
            "type": "set-variable",
            "phase": "after-response",
            "selector": { "expression": "res.body.token", "method": "jsonq" },
            "variable": { "name": "token", "scope": "runtime" },
        });
        assert_eq!(
            json(&harness),
            json!({ "runtime": { "actions": [action] } })
        );
        for disabled in [true, false] {
            harness.get_by_role(Role::CheckBox).click();
            harness.run();
            let now = &json(&harness)["runtime"]["actions"][0]["disabled"];
            assert_eq!(*now, disabled);
        }
        click(&mut harness, "Remove");
        assert_eq!(json(&harness), json!({}));
    }

    #[test]
    fn unusual_actions_stay() {
        let yaml = "runtime:\n  actions:\n    - {type: wait, phase: before-request, ms: 5}\n    - {type: set-variable, phase: after-response, variable: 3, selector: {expression: 5}}\n";
        let mut harness = harness(yaml, show_variables);
        let before = json(&harness);
        harness.get_by_label("Type \"wait\", phase \"before-request\"");
        type_into(&mut harness, "Name", 0, "x");
        let after = json(&harness);
        let actions = |file: &Value, i: usize| file["runtime"]["actions"][i].clone();
        assert_eq!(actions(&after, 0), actions(&before, 0));
        assert_eq!(
            actions(&after, 1),
            json!({"type": "set-variable", "phase": "after-response", "variable": {"name": "x"}, "selector": {"expression": 5}})
        );
    }

    #[test]
    fn scripts_can_be_edited() {
        let mut harness = harness("{}", show_scripts);
        type_into(&mut harness, "Script: Before the request", 0, "a()");
        type_into(&mut harness, "Script: After the response", 0, "b()");
        assert_eq!(
            json(&harness)["runtime"]["scripts"],
            json!([
                { "type": "before-request", "code": "a()" },
                { "type": "after-response", "code": "b()" },
            ])
        );
        clear(&mut harness, "Script: Before the request");
        clear(&mut harness, "Script: After the response");
        assert_eq!(json(&harness), json!({}));
    }

    #[test]
    fn tests_can_be_edited() {
        let yaml = "runtime:\n  scripts:\n    - {type: tests, code: a}\n    - {type: before-request, code: b}\n    - {type: tests, code: c, note: keep}\n";
        let mut harness = harness(yaml, |ui, file| {
            edit_part(&mut file.runtime, |r| {
                script(ui, &mut r.scripts, "tests", "Tests text")
            });
        });
        type_into(&mut harness, "Tests text", 1, "d");
        let scripts = &json(&harness)["runtime"]["scripts"];
        assert_eq!(scripts[0]["code"], "a");
        assert_eq!(scripts[1]["code"], "b");
        assert_eq!(scripts[2]["note"], "keep");
        assert!(scripts[2]["code"].as_str().unwrap().contains('d'));
    }

    #[test]
    fn assertions_can_be_edited() {
        let mut harness = harness("{}", |ui, file| {
            edit_part(&mut file.runtime, |r| assertions(ui, &mut r.assertions));
        });
        click(&mut harness, "Add assertion");
        type_into(&mut harness, "Expression", 0, "res.status");
        click(&mut harness, "Operator");
        click(&mut harness, "neq");
        type_into(&mut harness, "Value", 0, "500");
        let first = |harness: &Harness<'static, RequestFile>| {
            json(harness)["runtime"]["assertions"][0].clone()
        };
        assert_eq!(
            first(&harness),
            json!({ "expression": "res.status", "operator": "neq", "value": "500" })
        );
        click(&mut harness, "Operator");
        harness.get_by_label("isNumber").scroll_to_me();
        harness.run();
        click(&mut harness, "isNumber");
        assert_eq!(
            first(&harness),
            json!({ "expression": "res.status", "operator": "isNumber" })
        );
        assert!(harness.query_by_label("Value").is_none());
    }

    #[test]
    fn assertion_values_can_be_numbers_or_missing() {
        let yaml = "runtime:\n  assertions:\n    - {expression: res.status, operator: eq, value: 200}\n    - {expression: res.body}\n";
        let harness = harness(yaml, |ui, file| {
            edit_part(&mut file.runtime, |r| assertions(ui, &mut r.assertions));
        });
        let values: Vec<_> = harness
            .get_all_by_label("Value")
            .filter(|n| n.accesskit_node().role() == Role::TextInput)
            .map(|n| n.accesskit_node().value().unwrap_or_default())
            .collect();
        assert_eq!(values, ["200", ""]);
    }

    #[test]
    fn docs_can_be_edited() {
        for (yaml, expected) in [
            ("{}", json!("x")),
            (
                "docs: {content: '', type: text/markdown}",
                json!({ "content": "x", "type": "text/markdown" }),
            ),
        ] {
            let mut harness = harness(yaml, |ui, file| docs(ui, &mut file.other, Value::from));
            type_into(&mut harness, "Docs text", 0, "x");
            assert_eq!(json(&harness)["docs"], expected);
            clear(&mut harness, "Docs text");
            assert_eq!(json(&harness), json!({}));
        }
    }

    #[test]
    fn tags_can_be_edited() {
        let mut harness = harness("{}", |ui, file| tags(ui, &mut file.info, "http"));
        type_into(&mut harness, "New tag", 0, " smoke ");
        click(&mut harness, "Add tag");
        assert_eq!(
            json(&harness),
            json!({ "info": { "type": "http", "tags": ["smoke"] } })
        );
        type_into(&mut harness, "New tag", 0, "smoke");
        harness.key_press(egui::Key::Enter);
        harness.run();
        click(&mut harness, "Add tag");
        assert_eq!(json(&harness)["info"]["tags"], json!(["smoke"]));
        click(&mut harness, "smoke ×");
        assert_eq!(json(&harness), json!({ "info": { "type": "http" } }));
    }
}
