use eframe::egui::{self, TextEdit, Ui};
use serde_json::{Value, json};

use crate::details::plain;
use crate::editor::{add_field, enabled_checkbox};

const PROTOCOLS: [&str; 6] = ["http", "https", "socks4", "socks4a", "socks5", "socks5h"];
const LABEL_WIDTH: f32 = 140.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    System,
    Custom,
    Off,
}

const MODES: [(Mode, &str); 3] = [
    (Mode::System, "System proxy"),
    (Mode::Custom, "Custom proxy"),
    (Mode::Off, "No proxy"),
];

fn at<'a>(value: &'a Value, path: &[&str]) -> &'a Value {
    path.iter().fold(value, |value, key| &value[key])
}

fn object<'a>(value: &'a mut Value, path: &[&str]) -> &'a mut serde_json::Map<String, Value> {
    if !value.is_object() {
        *value = json!({});
    }
    let map = value.as_object_mut().unwrap();
    match path {
        [] => map,
        [key, rest @ ..] => object(map.entry(*key).or_insert_with(|| json!({})), rest),
    }
}

fn field_width(ui: &Ui) -> f32 {
    (ui.available_width() - LABEL_WIDTH).max(160.0)
}

fn set(value: &mut Value, path: &[&str], new: impl Into<Value>) {
    let last = path.len() - 1;
    object(value, &path[..last]).insert(path[last].into(), new.into());
}

fn unset(value: &mut Value, path: &[&str]) {
    let last = path.len() - 1;
    object(value, &path[..last]).remove(path[last]);
}

fn set_disabled(value: &mut Value, path: &[&str], disabled: bool) {
    if disabled {
        set(value, path, true);
    } else {
        unset(value, path);
    }
}

fn text_row(
    ui: &mut Ui,
    width: f32,
    value: &mut Value,
    path: &[&str],
    (label, hint): (&str, &str),
) {
    ui.label(label);
    let mut text = plain(at(value, path));
    let edit = TextEdit::singleline(&mut text)
        .hint_text(hint)
        .password(matches!(label, "Password" | "Passphrase"));
    if add_field(ui, width, edit).accessible_name(label).changed() {
        let port = (label == "Port")
            .then(|| text.parse::<u16>().ok())
            .flatten();
        set(value, path, port.map_or(Value::from(text), Value::from));
    }
    ui.end_row();
}

fn mode(proxy: &Value) -> Mode {
    if proxy["disabled"] == true {
        Mode::Off
    } else if proxy.is_object() && proxy["inherit"] != true {
        Mode::Custom
    } else {
        Mode::System
    }
}

fn set_mode(config: &mut Value, mode: Mode) {
    for (path, default) in [
        (&["protocol"][..], "http"),
        (&["hostname"], ""),
        (&["port"], ""),
        (&["auth", "username"], ""),
        (&["auth", "password"], ""),
        (&["bypassProxy"], ""),
    ] {
        let path = [&["proxy", "config"], path].concat();
        if at(config, &path).is_null() {
            set(config, &path, default);
        }
    }
    set(config, &["proxy", "inherit"], mode != Mode::Custom);
    set_disabled(config, &["proxy", "disabled"], mode == Mode::Off);
}

pub fn proxy(ui: &mut Ui, config: &mut Value) {
    let current = mode(&config["proxy"]);
    ui.horizontal(|ui| {
        for (option, label) in MODES {
            if ui.radio(current == option, label).clicked() && option != current {
                set_mode(config, option);
            }
        }
    });
    if current != Mode::Custom {
        return;
    }
    ui.add_space(8.0);
    let width = field_width(ui);
    egui::Grid::new("proxy").show(ui, |ui| {
        ui.label("Protocol");
        let path = ["proxy", "config", "protocol"];
        let protocol = plain(at(config, &path));
        egui::ComboBox::from_id_salt("protocol")
            .selected_text(if protocol.is_empty() {
                "http"
            } else {
                &protocol
            })
            .show_ui(ui, |ui| {
                for option in PROTOCOLS {
                    if ui.selectable_label(protocol == option, option).clicked() {
                        set(config, &path, option);
                    }
                }
            })
            .response
            .accessible_name("Proxy protocol");
        ui.end_row();
        text_row(
            ui,
            width,
            config,
            &["proxy", "config", "hostname"],
            ("Host name", "proxy.example.com"),
        );
        text_row(
            ui,
            width,
            config,
            &["proxy", "config", "port"],
            ("Port", "8080"),
        );
        ui.label("Sign-in");
        let path = ["proxy", "config", "auth", "disabled"];
        let mut sign_in = at(config, &path) != true;
        if ui
            .checkbox(&mut sign_in, "Send the username and the password")
            .changed()
        {
            set_disabled(config, &path, !sign_in);
        }
        ui.end_row();
        text_row(
            ui,
            width,
            config,
            &["proxy", "config", "auth", "username"],
            ("Username", ""),
        );
        text_row(
            ui,
            width,
            config,
            &["proxy", "config", "auth", "password"],
            ("Password", ""),
        );
        text_row(
            ui,
            width,
            config,
            &["proxy", "config", "bypassProxy"],
            ("No proxy for", "localhost, *.example.com"),
        );
    });
}

fn certificate(ui: &mut Ui, i: usize, entry: &mut Value) -> bool {
    let mut remove = false;
    ui.horizontal(|ui| {
        let mut disabled = entry["disabled"].as_bool();
        let before = disabled;
        enabled_checkbox(ui, &mut disabled);
        if disabled != before {
            set_disabled(entry, &["disabled"], disabled == Some(true));
        }
        ui.strong(format!("Certificate {}", i + 1));
        remove = ui.button("Remove").clicked();
    });
    let is_pkcs12 = entry["type"] == "pkcs12";
    let width = field_width(ui);
    egui::Grid::new(("certificate", i)).show(ui, |ui| {
        text_row(
            ui,
            width,
            entry,
            &["domain"],
            ("Domain", "api.example.com or *.example.com"),
        );
        ui.label("Type");
        ui.horizontal(|ui| {
            if ui.radio(!is_pkcs12, "PEM").clicked() && is_pkcs12 {
                unset(entry, &["pkcs12FilePath"]);
                set(entry, &["type"], "pem");
                set(entry, &["certificateFilePath"], "");
                set(entry, &["privateKeyFilePath"], "");
            }
            if ui.radio(is_pkcs12, "PKCS 12").clicked() && !is_pkcs12 {
                unset(entry, &["certificateFilePath"]);
                unset(entry, &["privateKeyFilePath"]);
                set(entry, &["type"], "pkcs12");
                set(entry, &["pkcs12FilePath"], "");
            }
        });
        ui.end_row();
        if is_pkcs12 {
            text_row(
                ui,
                width,
                entry,
                &["pkcs12FilePath"],
                ("File", "certs/client.p12"),
            );
        } else {
            text_row(
                ui,
                width,
                entry,
                &["certificateFilePath"],
                ("Certificate file", "certs/client.pem"),
            );
            text_row(
                ui,
                width,
                entry,
                &["privateKeyFilePath"],
                ("Key file", "certs/client.key"),
            );
        }
        text_row(ui, width, entry, &["passphrase"], ("Passphrase", ""));
    });
    remove
}

pub fn certificates(ui: &mut Ui, config: &mut Value) {
    ui.weak("Tern sends the first certificate that matches the domain. Paths start at the collection folder.");
    let before = config["clientCertificates"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut entries = before.clone();
    let mut i = 0;
    entries.retain_mut(|entry| {
        ui.add_space(8.0);
        i += 1;
        !certificate(ui, i - 1, entry)
    });
    ui.add_space(8.0);
    if ui.button("Add certificate").clicked() {
        entries.push(json!({
            "domain": "",
            "type": "pem",
            "certificateFilePath": "",
            "privateKeyFilePath": "",
        }));
    }
    if entries == before {
        return;
    }
    if entries.is_empty() {
        unset(config, &["clientCertificates"]);
    } else {
        set(config, &["clientCertificates"], entries);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    type Window = Harness<'static, Value>;

    fn click(window: &mut Window, label: &str) {
        window.get_by_label(label).click();
        window.run();
    }

    fn type_into(window: &mut Window, label: &str, text: &str) {
        let field = |window: &Window, text: Option<&str>| {
            let mut nodes = window.get_all_by_label(label);
            let node = nodes
                .find(|n| n.accesskit_node().role() != Role::Label)
                .unwrap();
            match text {
                Some(text) => node.type_text(text),
                None => node.focus(),
            }
        };
        field(window, None);
        window.run();
        field(window, Some(text));
        window.run();
    }

    #[test]
    fn the_proxy_can_be_edited() {
        let mut window = Harness::new_ui_state(proxy, json!({}));
        assert_eq!(window.state(), &json!({}));
        click(&mut window, "Custom proxy");
        type_into(&mut window, "Host name", "proxy.test");
        type_into(&mut window, "Port", "8080");
        type_into(&mut window, "Username", "ada");
        type_into(&mut window, "Password", "p");
        type_into(&mut window, "No proxy for", "localhost");
        click(&mut window, "Proxy protocol");
        click(&mut window, "socks5");
        let config = json!({
            "protocol": "socks5",
            "hostname": "proxy.test",
            "port": 8080,
            "auth": { "username": "ada", "password": "p" },
            "bypassProxy": "localhost",
        });
        assert_eq!(
            window.state(),
            &json!({ "proxy": { "inherit": false, "config": config } })
        );
        click(&mut window, "Send the username and the password");
        assert_eq!(window.state()["proxy"]["config"]["auth"]["disabled"], true);
        click(&mut window, "Send the username and the password");
        click(&mut window, "No proxy");
        assert_eq!(
            window.state(),
            &json!({ "proxy": { "inherit": true, "disabled": true, "config": config } })
        );
        assert!(window.query_by_label("Host name").is_none());
        click(&mut window, "System proxy");
        assert_eq!(
            window.state(),
            &json!({ "proxy": { "inherit": true, "config": config } })
        );
    }

    #[test]
    fn a_proxy_port_can_be_a_variable() {
        let mut window = Harness::new_ui_state(proxy, json!({ "proxy": { "config": "x" } }));
        type_into(&mut window, "Port", "{{port}}");
        assert_eq!(
            window.state(),
            &json!({ "proxy": { "config": { "port": "{{port}}" } } })
        );
    }

    #[test]
    fn certificates_can_be_edited() {
        let mut window = Harness::new_ui_state(certificates, json!({}));
        assert_eq!(window.state(), &json!({}));
        click(&mut window, "Add certificate");
        type_into(&mut window, "Domain", "*.test");
        type_into(&mut window, "Certificate file", "c.pem");
        type_into(&mut window, "Key file", "c.key");
        type_into(&mut window, "Passphrase", "secret");
        let entry = |window: &Window| window.state()["clientCertificates"][0].clone();
        assert_eq!(
            entry(&window),
            json!({
                "domain": "*.test",
                "type": "pem",
                "certificateFilePath": "c.pem",
                "privateKeyFilePath": "c.key",
                "passphrase": "secret",
            })
        );
        click(&mut window, "PKCS 12");
        type_into(&mut window, "File", "c.p12");
        window.get_by_role(Role::CheckBox).click();
        window.run();
        assert_eq!(
            entry(&window),
            json!({
                "domain": "*.test",
                "type": "pkcs12",
                "pkcs12FilePath": "c.p12",
                "passphrase": "secret",
                "disabled": true,
            })
        );
        window.get_by_role(Role::CheckBox).click();
        window.run();
        click(&mut window, "PEM");
        assert_eq!(
            entry(&window),
            json!({
                "domain": "*.test",
                "type": "pem",
                "certificateFilePath": "",
                "privateKeyFilePath": "",
                "passphrase": "secret",
            })
        );
        click(&mut window, "Remove");
        assert_eq!(window.state(), &json!({}));
    }

    #[test]
    fn the_fields_fill_the_width() {
        let show = |ui: &mut Ui, (config, used, free): &mut (Value, f32, f32)| {
            *free = ui.available_width();
            proxy(ui, config);
            certificates(ui, config);
            *used = ui.min_rect().width();
        };
        let config = json!({ "proxy": {}, "clientCertificates": [{}, { "type": "pkcs12" }] });
        let window = Harness::new_ui_state(show, (config, 0.0, 0.0));
        let (_, used, free) = window.state();
        assert!(used <= free && *used > 700.0, "{used} of {free}");
    }
}
