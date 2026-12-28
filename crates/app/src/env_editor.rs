use std::collections::BTreeSet;

use collection::{Environment, Variable};
use eframe::egui::{self, TextEdit, Ui};
use serde_json::Value;

use crate::editor::add_field;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Save,
    Close,
}

#[derive(Debug, Clone)]
pub struct EnvEditor {
    pub environment: Environment,
    pub error: Option<String>,
    shown: BTreeSet<usize>,
}

impl EnvEditor {
    pub fn new(environment: Environment) -> Self {
        Self {
            environment,
            error: None,
            shown: BTreeSet::new(),
        }
    }
}

fn new_variable() -> Variable {
    Variable {
        secret: None,
        name: Some(String::new()),
        value: Some(Value::String(String::new())),
        disabled: None,
        other: Default::default(),
    }
}

fn row(ui: &mut Ui, variable: &mut Variable, shown: &mut bool) -> bool {
    let mut enabled = variable.disabled != Some(true);
    if ui
        .checkbox(&mut enabled, "")
        .accessible_name("Enabled")
        .changed()
    {
        variable.disabled = (!enabled).then_some(true);
    }
    let mut name = variable.name.clone().unwrap_or_default();
    if add_field(ui, 140.0, TextEdit::singleline(&mut name).hint_text("Name"))
        .accessible_name("Variable name")
        .changed()
    {
        variable.name = Some(name);
    }
    let secret = variable.secret == Some(true);
    let mut value = variable.text().unwrap_or_default();
    let edit = TextEdit::singleline(&mut value)
        .hint_text("Value")
        .password(secret && !*shown);
    if add_field(ui, 200.0, edit)
        .accessible_name("Variable value")
        .changed()
    {
        variable.set_text(value);
    }
    if secret {
        if ui.button(if *shown { "Hide" } else { "Show" }).clicked() {
            *shown = !*shown;
        }
    } else {
        ui.label("");
    }
    let mut is_secret = secret;
    if ui.checkbox(&mut is_secret, "Secret").changed() {
        variable.secret = is_secret.then_some(true);
    }
    ui.button("Remove").clicked()
}

fn parent(ui: &mut Ui, environment: &mut Environment, parents: &[&str]) {
    let current = environment.parent().map(String::from);
    ui.horizontal(|ui| {
        ui.label("Parent environment");
        egui::ComboBox::from_id_salt("parent-environment")
            .selected_text(current.as_deref().unwrap_or("No parent"))
            .truncate()
            .show_ui(ui, |ui| {
                let options = std::iter::once(None).chain(parents.iter().copied().map(Some));
                for option in options {
                    let selected = current.as_deref() == option;
                    let label = option.unwrap_or("No parent");
                    if ui.selectable_label(selected, label).clicked() {
                        environment.set_parent(option);
                    }
                }
            })
            .response
            .accessible_name("Parent of the environment");
    });
}

pub fn show(ui: &mut Ui, editor: &mut EnvEditor, parents: &[&str]) -> Option<Action> {
    ui.heading(format!("Environment: {}", editor.environment.name));
    parent(ui, &mut editor.environment, parents);
    if let Some(parent) = editor.environment.parent() {
        ui.weak(format!(
            "The variables of the environment {parent} also apply."
        ));
    }
    let mut remove = None;
    egui::Grid::new("environment-variables")
        .num_columns(6)
        .show(ui, |ui| {
            for (i, variable) in editor.environment.variables.iter_mut().enumerate() {
                let mut shown = editor.shown.contains(&i);
                if row(ui, variable, &mut shown) {
                    remove = Some(i);
                }
                if shown {
                    editor.shown.insert(i);
                } else {
                    editor.shown.remove(&i);
                }
                ui.end_row();
            }
        });
    if let Some(i) = remove {
        editor.environment.variables.remove(i);
        editor.shown.clear();
    }
    if ui.button("Add variable").clicked() {
        editor.environment.variables.push(new_variable());
    }
    if let Some(error) = &editor.error {
        ui.colored_label(ui.visuals().error_fg_color, error);
    }
    ui.horizontal(|ui| {
        if ui.button("Save environment").clicked() {
            Some(Action::Save)
        } else if ui.button("Close").clicked() {
            Some(Action::Close)
        } else {
            None
        }
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};
    use serde_json::json;

    type State = (EnvEditor, Option<Action>);

    fn harness(yaml: &str) -> Harness<'static, State> {
        let environment: Environment = serde_saphyr::from_str(yaml).unwrap();
        Harness::new_ui_state(
            |ui, (editor, action): &mut State| {
                if let Some(a) = show(ui, editor, &["base"]) {
                    *action = Some(a);
                }
            },
            (EnvEditor::new(environment), None),
        )
    }

    fn click(harness: &mut Harness<'static, State>, label: &str) {
        harness.get_by_label(label).click();
        harness.run();
    }

    fn field<'a>(
        harness: &'a Harness<'static, State>,
        label: &'a str,
        index: usize,
    ) -> egui_kittest::Node<'a> {
        harness
            .get_all_by_label(label)
            .filter(|n| n.accesskit_node().role() != Role::Label)
            .nth(index)
            .unwrap()
    }

    fn type_into(harness: &mut Harness<'static, State>, label: &str, index: usize, text: &str) {
        field(harness, label, index).focus();
        harness.run();
        field(harness, label, index).type_text(text);
        harness.run();
    }

    fn variables<'a>(harness: &'a Harness<'static, State>) -> &'a [Variable] {
        &harness.state().0.environment.variables
    }

    const LOCAL: &str = "name: local\nvariables:\n  - name: host\n    value: h\n  - secret: true\n    name: token\n    value: s3cret\n";

    #[test]
    fn shows_the_environment_name_and_variables() {
        let harness = harness(LOCAL);
        harness.get_by_label("Environment: local");
        assert_eq!(
            field(&harness, "Variable name", 0).value().as_deref(),
            Some("host")
        );
        assert_eq!(
            field(&harness, "Variable value", 0).value().as_deref(),
            Some("h")
        );
    }

    #[test]
    fn secret_values_show_as_dots_until_show() {
        let mut harness = harness(LOCAL);
        assert_ne!(
            field(&harness, "Variable value", 1).value().as_deref(),
            Some("s3cret")
        );
        click(&mut harness, "Show");
        assert_eq!(
            field(&harness, "Variable value", 1).value().as_deref(),
            Some("s3cret")
        );
        click(&mut harness, "Hide");
        harness.get_by_label("Show");
    }

    #[test]
    fn add_edit_and_remove_variables() {
        let mut harness = harness(LOCAL);
        click(&mut harness, "Add variable");
        type_into(&mut harness, "Variable name", 2, "user");
        type_into(&mut harness, "Variable value", 2, "ada");
        assert_eq!(variables(&harness)[2].name.as_deref(), Some("user"));
        assert_eq!(variables(&harness)[2].value, Some(json!("ada")));
        type_into(&mut harness, "Variable name", 0, "2");
        assert_eq!(variables(&harness)[0].name.as_deref(), Some("host2"));
        harness.get_all_by_label("Remove").next().unwrap().click();
        harness.run();
        assert_eq!(variables(&harness).len(), 2);
        assert_eq!(variables(&harness)[0].name.as_deref(), Some("token"));
    }

    #[test]
    fn enabled_and_secret_checkboxes() {
        let mut harness = harness(LOCAL);
        harness.get_all_by_label("Enabled").next().unwrap().click();
        harness.run();
        assert_eq!(variables(&harness)[0].disabled, Some(true));
        harness.get_all_by_label("Enabled").next().unwrap().click();
        harness.run();
        assert_eq!(variables(&harness)[0].disabled, None);
        harness.get_all_by_label("Secret").next().unwrap().click();
        harness.run();
        assert_eq!(variables(&harness)[0].secret, Some(true));
        harness.get_all_by_label("Secret").nth(1).unwrap().click();
        harness.run();
        assert_eq!(variables(&harness)[1].secret, None);
    }

    #[test]
    fn typed_values_keep_their_type() {
        let mut harness = harness(
            "name: e\nvariables:\n  - name: n\n    value:\n      type: number\n      data: \"5\"\n",
        );
        assert_eq!(
            field(&harness, "Variable value", 0).value().as_deref(),
            Some("5")
        );
        harness.run();
        assert_eq!(
            variables(&harness)[0].value,
            Some(json!({"type": "number", "data": "5"}))
        );
        type_into(&mut harness, "Variable value", 0, "0");
        assert_eq!(
            variables(&harness)[0].value,
            Some(json!({"type": "number", "data": "50"}))
        );
    }

    #[test]
    fn save_close_and_error() {
        let mut harness = harness(LOCAL);
        click(&mut harness, "Save environment");
        assert_eq!(harness.state().1, Some(Action::Save));
        click(&mut harness, "Close");
        assert_eq!(harness.state().1, Some(Action::Close));
        harness.state_mut().0.error = Some("cannot write".into());
        harness.run();
        harness.get_by_label("cannot write");
    }

    #[test]
    fn the_parent_can_be_changed() {
        let mut harness = harness("name: e\n");
        for (option, parent) in [("base", Some("base")), ("No parent", None)] {
            click(&mut harness, "Parent of the environment");
            click(&mut harness, option);
            assert_eq!(harness.state().0.environment.parent(), parent);
        }
        assert!(harness.state().0.environment.other.is_empty());
    }
}
