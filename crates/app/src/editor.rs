use std::cell::Cell;

use collection::{
    Auth, AuthField, AuthSource, Body, BodyField, FileEntry, GraphqlBody, HttpDetails,
    InheritedSettings, KeyValue, MultipartEntry, MultipartKind, MultipartValue, OAuth1, OAuth2,
    OAuth2Flow, Param, ParamKind, Placement, PrivateKey, PrivateKeyKind, RequestFile, Settings,
};
use eframe::egui::{self, TextEdit, Ui};
use serde_json::Value;

use crate::details;

pub const METHODS: [&str; 7] = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Params,
    Headers,
    Body,
    Auth,
    Variables,
    Scripts,
    Assertions,
    Tests,
    Docs,
    Settings,
}

pub const TABS: [(Tab, &str); 10] = [
    (Tab::Params, "Params"),
    (Tab::Headers, "Headers"),
    (Tab::Body, "Body"),
    (Tab::Auth, "Auth"),
    (Tab::Variables, "Variables"),
    (Tab::Scripts, "Scripts"),
    (Tab::Assertions, "Assertions"),
    (Tab::Tests, "Tests"),
    (Tab::Docs, "Docs"),
    (Tab::Settings, "Settings"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyKind {
    None,
    Json,
    Text,
    Xml,
    Sparql,
    Form,
    Multipart,
    File,
    Graphql,
    Unsupported,
}

const BODY_KINDS: [(BodyKind, &str); 8] = [
    (BodyKind::None, "No body"),
    (BodyKind::Json, "JSON"),
    (BodyKind::Text, "Text"),
    (BodyKind::Xml, "XML"),
    (BodyKind::Sparql, "SPARQL"),
    (BodyKind::Form, "Form URL-encoded"),
    (BodyKind::Multipart, "Multipart form"),
    (BodyKind::File, "File"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthKind {
    None,
    Inherit,
    Basic,
    Digest,
    Wsse,
    Bearer,
    Apikey,
    Ntlm,
    OAuth1,
    OAuth2,
    AwsV4,
    EdgeGrid,
    Unsupported,
}

const AUTH_KINDS: [(AuthKind, &str); 12] = [
    (AuthKind::None, "No auth"),
    (AuthKind::Inherit, "Inherit"),
    (AuthKind::Basic, "Basic"),
    (AuthKind::Digest, "Digest"),
    (AuthKind::Ntlm, "NTLM"),
    (AuthKind::Wsse, "WSSE"),
    (AuthKind::Bearer, "Bearer"),
    (AuthKind::Apikey, "API key"),
    (AuthKind::OAuth1, "OAuth 1"),
    (AuthKind::OAuth2, "OAuth 2"),
    (AuthKind::AwsV4, "AWS Signature 4"),
    (AuthKind::EdgeGrid, "Akamai EdgeGrid"),
];

const FLOWS: [(OAuth2Flow, &str); 4] = [
    (OAuth2Flow::AuthorizationCode, "Authorization code"),
    (OAuth2Flow::ClientCredentials, "Client credentials"),
    (OAuth2Flow::ResourceOwnerPasswordCredentials, "Password"),
    (OAuth2Flow::Implicit, "Implicit"),
];

pub fn oauth2_config(auth: Option<&AuthField>) -> Option<&OAuth2> {
    match auth {
        Some(AuthField::Known(Auth::Oauth2(config))) => Some(config),
        _ => None,
    }
}

pub fn body_kind(body: &Option<BodyField>) -> BodyKind {
    match body {
        None => BodyKind::None,
        Some(BodyField::Known(Body::Json { .. })) => BodyKind::Json,
        Some(BodyField::Known(Body::Text { .. })) => BodyKind::Text,
        Some(BodyField::Known(Body::Xml { .. })) => BodyKind::Xml,
        Some(BodyField::Known(Body::Sparql { .. })) => BodyKind::Sparql,
        Some(BodyField::Known(Body::File { .. })) => BodyKind::File,
        Some(BodyField::Known(Body::Graphql(_))) => BodyKind::Graphql,
        Some(BodyField::Known(Body::FormUrlencoded { .. })) => BodyKind::Form,
        Some(BodyField::Known(Body::MultipartForm { .. })) => BodyKind::Multipart,
        Some(BodyField::Variants(_) | BodyField::Unsupported(_)) => BodyKind::Unsupported,
    }
}

pub fn convert_body(body: Option<BodyField>, to: BodyKind) -> Option<BodyField> {
    let data = match body {
        Some(BodyField::Known(
            Body::Json { data } | Body::Text { data } | Body::Xml { data } | Body::Sparql { data },
        )) => data,
        _ => String::new(),
    };
    let body = match to {
        BodyKind::None | BodyKind::Graphql | BodyKind::Unsupported => return None,
        BodyKind::Json => Body::Json { data },
        BodyKind::Text => Body::Text { data },
        BodyKind::Xml => Body::Xml { data },
        BodyKind::Sparql => Body::Sparql { data },
        BodyKind::File => Body::File { data: Vec::new() },
        BodyKind::Form => Body::FormUrlencoded { data: Vec::new() },
        BodyKind::Multipart => Body::MultipartForm { data: Vec::new() },
    };
    Some(BodyField::Known(body))
}

pub fn auth_kind(auth: &Option<AuthField>) -> AuthKind {
    match auth {
        None => AuthKind::None,
        Some(AuthField::Keyword(word)) if word == "inherit" => AuthKind::Inherit,
        Some(AuthField::Known(Auth::Basic { .. })) => AuthKind::Basic,
        Some(AuthField::Known(Auth::Digest { .. })) => AuthKind::Digest,
        Some(AuthField::Known(Auth::Wsse { .. })) => AuthKind::Wsse,
        Some(AuthField::Known(Auth::Bearer { .. })) => AuthKind::Bearer,
        Some(AuthField::Known(Auth::Apikey { .. })) => AuthKind::Apikey,
        Some(AuthField::Known(Auth::Ntlm { .. })) => AuthKind::Ntlm,
        Some(AuthField::Known(Auth::Oauth1(_))) => AuthKind::OAuth1,
        Some(AuthField::Known(Auth::Oauth2(_))) => AuthKind::OAuth2,
        Some(AuthField::Known(Auth::Awsv4(_))) => AuthKind::AwsV4,
        Some(AuthField::Known(Auth::EdgeGrid(_))) => AuthKind::EdgeGrid,
        Some(AuthField::Keyword(_) | AuthField::Unsupported(_)) => AuthKind::Unsupported,
    }
}

fn source_name(source: &AuthSource) -> String {
    match source {
        AuthSource::Folder(name) => format!("folder {name}"),
        _ => "the collection".to_string(),
    }
}

pub fn inherited_label(auth: Option<&AuthField>, source: &AuthSource) -> String {
    format!(
        "Inherited from {}: {}.",
        source_name(source),
        auth.map_or("no auth", runner::auth_name)
    )
}

const SETTING_LABELS: [(&str, &str); 4] = [
    ("encodeUrl", "Encode URL"),
    ("timeout", "Timeout"),
    ("followRedirects", "Follow redirects"),
    ("maxRedirects", "Max redirects"),
];

pub fn convert_auth(to: AuthKind) -> Option<AuthField> {
    let auth = match to {
        AuthKind::None | AuthKind::Unsupported => return None,
        AuthKind::Inherit => return Some(AuthField::Keyword("inherit".into())),
        AuthKind::Basic => Auth::Basic {
            username: None,
            password: None,
        },
        AuthKind::Digest => Auth::Digest {
            username: None,
            password: None,
        },
        AuthKind::Wsse => Auth::Wsse {
            username: None,
            password: None,
        },
        AuthKind::Bearer => Auth::Bearer { token: None },
        AuthKind::Apikey => Auth::Apikey {
            key: None,
            value: None,
            placement: None,
        },
        AuthKind::Ntlm => Auth::Ntlm {
            username: None,
            password: None,
            domain: None,
        },
        AuthKind::OAuth1 => Auth::Oauth1(Box::default()),
        AuthKind::AwsV4 => Auth::Awsv4(Box::default()),
        AuthKind::EdgeGrid => Auth::EdgeGrid(Box::default()),
        AuthKind::OAuth2 => Auth::Oauth2(Box::new(OAuth2 {
            flow: OAuth2Flow::ClientCredentials,
            authorization_url: None,
            access_token_url: None,
            refresh_token_url: None,
            callback_url: None,
            state: None,
            pkce: None,
            credentials: None,
            resource_owner: None,
            scope: None,
            token_config: None,
            settings: None,
            other: Default::default(),
        })),
    };
    Some(AuthField::Known(auth))
}

pub fn enabled_checkbox(ui: &mut Ui, disabled: &mut Option<bool>) {
    let mut enabled = *disabled != Some(true);
    if ui
        .checkbox(&mut enabled, "")
        .accessible_name("Enabled")
        .changed()
    {
        *disabled = if enabled { None } else { Some(true) };
    }
}

/// Space in a row that the text fields cannot use: the checkbox, the buttons, and the gaps.
const ROW_RESERVE: f32 = 130.0;

/// The narrowest a text field in a row may become.
const MIN_FIELD_WIDTH: f32 = 80.0;

/// The part of a row, from 0 to 1, that the name field uses. The value field uses the rest.
const NAME_SHARE: f32 = 0.3;

/// Returns the widths of the name field and the value field for a row.
///
/// `reserved` is the width of the other widgets in the row. The two fields share
/// the remaining width of `ui`, and neither field is narrower than `MIN_FIELD_WIDTH`.
pub fn field_widths(ui: &Ui, reserved: f32) -> (f32, f32) {
    let free = (ui.available_width() - reserved - ROW_RESERVE).max(2.0 * MIN_FIELD_WIDTH);
    let name = (free * NAME_SHARE).max(MIN_FIELD_WIDTH);
    (name, free - name)
}

fn combo_reserve(ui: &Ui) -> f32 {
    ui.spacing().combo_width + ui.spacing().item_spacing.x
}

/// Adds a text field that is exactly `width` wide.
///
/// A grid cell caps `TextEdit::desired_width` at the width of the previous frame,
/// so the field would stay narrow. A sized layout has no such cap.
pub fn add_field(ui: &mut Ui, width: f32, edit: TextEdit) -> egui::Response {
    ui.add_sized([width, ui.spacing().interact_size.y], edit)
}

/// Shows a single-line text field for an optional string.
///
/// The field writes `Some` only after the user edits it. Until then, `value` keeps its old state.
fn text_option(ui: &mut Ui, value: &mut Option<String>, hint: &str, password: bool, width: f32) {
    let mut text = value.clone().unwrap_or_default();
    let edit = TextEdit::singleline(&mut text)
        .hint_text(hint)
        .password(password);
    if add_field(ui, width, edit).accessible_name(hint).changed() {
        *value = Some(text);
    }
}

fn auth_row(ui: &mut Ui, label: &str, value: &mut Option<String>, width: f32) {
    ui.label(label);
    let password = label == "Password" || label.to_lowercase().contains("secret");
    text_option(ui, value, label, password, width);
    ui.end_row();
}

pub fn rows<T>(
    ui: &mut Ui,
    id: &str,
    rows: &mut Vec<T>,
    add_label: &str,
    new_row: impl Fn() -> T,
    mut row_ui: impl FnMut(&mut Ui, usize, &mut T),
) {
    let mut remove = None;
    egui::Grid::new(id).striped(true).show(ui, |ui| {
        for (i, row) in rows.iter_mut().enumerate() {
            row_ui(ui, i, row);
            if ui.button("Remove").clicked() {
                remove = Some(i);
            }
            ui.end_row();
        }
    });
    if let Some(i) = remove {
        rows.remove(i);
    }
    if ui.button(add_label).clicked() {
        rows.push(new_row());
    }
}

/// Shows an editable list of name and value pairs, such as headers.
pub fn key_values(ui: &mut Ui, id: &str, entries: &mut Vec<KeyValue>, add_label: &str) {
    let (name_width, value_width) = field_widths(ui, 0.0);
    rows(
        ui,
        id,
        entries,
        add_label,
        || KeyValue {
            name: String::new(),
            value: String::new(),
            disabled: None,
            other: Default::default(),
        },
        |ui, _, entry| {
            enabled_checkbox(ui, &mut entry.disabled);
            add_field(
                ui,
                name_width,
                TextEdit::singleline(&mut entry.name).hint_text("Name"),
            )
            .accessible_name("Name");
            add_field(
                ui,
                value_width,
                TextEdit::singleline(&mut entry.value).hint_text("Value"),
            )
            .accessible_name("Value");
        },
    );
}

fn show_inherited_headers(ui: &mut Ui, own: &[KeyValue], inherited: &[(KeyValue, AuthSource)]) {
    if inherited.is_empty() {
        return;
    }
    ui.add_space(8.0);
    ui.strong("Inherited headers");
    let width = ui.available_width() / 4.0;
    egui::Grid::new("inherited-headers")
        .max_col_width(2.0 * width)
        .show(ui, |ui| {
            for (header, source) in inherited {
                let replaced = own
                    .iter()
                    .any(|h| h.disabled != Some(true) && h.name.eq_ignore_ascii_case(&header.name));
                let note = if replaced {
                    " The request replaces it."
                } else {
                    ""
                };
                for text in [&header.name, &header.value] {
                    ui.scope(|ui| {
                        ui.set_max_width(width);
                        ui.add(egui::Label::new(text).truncate());
                    });
                }
                ui.weak(format!("From {}.{note}", source_name(source)));
                ui.end_row();
            }
        });
}

/// Shows the query and path parameters of a request.
fn params(ui: &mut Ui, params: &mut Vec<Param>) {
    let (name_width, value_width) = field_widths(ui, combo_reserve(ui));
    rows(
        ui,
        "params",
        params,
        "Add param",
        || Param {
            name: String::new(),
            value: String::new(),
            kind: ParamKind::Query,
            disabled: None,
            other: Default::default(),
        },
        |ui, i, param| {
            enabled_checkbox(ui, &mut param.disabled);
            add_field(
                ui,
                name_width,
                TextEdit::singleline(&mut param.name).hint_text("Name"),
            )
            .accessible_name("Name");
            add_field(
                ui,
                value_width,
                TextEdit::singleline(&mut param.value).hint_text("Value"),
            )
            .accessible_name("Value");
            let label = match param.kind {
                ParamKind::Query => "query",
                ParamKind::Path => "path",
            };
            egui::ComboBox::from_id_salt(("param-kind", i))
                .selected_text(label)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut param.kind, ParamKind::Query, "query");
                    ui.selectable_value(&mut param.kind, ParamKind::Path, "path");
                })
                .response
                .accessible_name("Param type");
        },
    );
}

/// The width of the content type field in a multipart row.
const MULTIPART_TYPE_WIDTH: f32 = 120.0;

/// Shows the fields of a multipart form body.
fn multipart(ui: &mut Ui, entries: &mut Vec<MultipartEntry>) {
    let gap = ui.spacing().item_spacing.x;
    let (name_width, value_width) =
        field_widths(ui, combo_reserve(ui) + MULTIPART_TYPE_WIDTH + gap);
    rows(
        ui,
        "multipart",
        entries,
        "Add field",
        || MultipartEntry {
            name: String::new(),
            kind: MultipartKind::Text,
            value: MultipartValue::One(String::new()),
            content_type: None,
            disabled: None,
            other: Default::default(),
        },
        |ui, i, entry| {
            enabled_checkbox(ui, &mut entry.disabled);
            add_field(
                ui,
                name_width,
                TextEdit::singleline(&mut entry.name).hint_text("Name"),
            )
            .accessible_name("Name");
            let label = match entry.kind {
                MultipartKind::Text => "text",
                MultipartKind::File => "file",
            };
            egui::ComboBox::from_id_salt(("multipart-kind", i))
                .selected_text(label)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut entry.kind, MultipartKind::Text, "text");
                    ui.selectable_value(&mut entry.kind, MultipartKind::File, "file");
                })
                .response
                .accessible_name("Field type");
            match &entry.value {
                MultipartValue::Many(values) if values.len() > 1 => {
                    ui.label(format!("{} files", values.len()));
                }
                value => {
                    let mut text = match value {
                        MultipartValue::One(text) => text.clone(),
                        MultipartValue::Many(values) => values.concat(),
                    };
                    let hint = match entry.kind {
                        MultipartKind::Text => "Value",
                        MultipartKind::File => "File path",
                    };
                    if add_field(
                        ui,
                        value_width,
                        TextEdit::singleline(&mut text).hint_text(hint),
                    )
                    .accessible_name(hint)
                    .changed()
                    {
                        entry.value = match entry.kind {
                            MultipartKind::Text => MultipartValue::One(text),
                            MultipartKind::File => MultipartValue::Many(vec![text]),
                        };
                    }
                }
            }
            text_option(
                ui,
                &mut entry.content_type,
                "Content type",
                false,
                MULTIPART_TYPE_WIDTH,
            );
        },
    );
}

fn files(ui: &mut Ui, entries: &mut Vec<FileEntry>) {
    let (type_width, path_width) = field_widths(ui, 0.0);
    let picked = Cell::new(None);
    let first = entries.iter().all(|entry| !entry.selected);
    rows(
        ui,
        "files",
        entries,
        "Add file",
        || FileEntry {
            selected: first,
            ..Default::default()
        },
        |ui, i, entry| {
            let radio = ui.radio(entry.selected, "").on_hover_text("Send this file");
            if radio.accessible_name("Selected file").clicked() {
                picked.set(Some(i));
            }
            for (width, text, hint) in [
                (path_width, &mut entry.file_path, "File path"),
                (type_width, &mut entry.content_type, "Content type"),
            ] {
                add_field(ui, width, TextEdit::singleline(text).hint_text(hint))
                    .accessible_name(hint);
            }
        },
    );
    if let Some(picked) = picked.get() {
        for (i, entry) in entries.iter_mut().enumerate() {
            entry.selected = i == picked;
        }
    }
}

fn body(ui: &mut Ui, body: &mut Option<BodyField>) {
    let Some(BodyField::Variants(variants)) = body else {
        return plain_body(ui, body, &BODY_KINDS);
    };
    let current = collection::selected_variant(variants);
    let mut index = current;
    let title = variants.get(current).map_or("", |v| v.title.as_str());
    egui::ComboBox::from_id_salt("body-variant")
        .selected_text(title)
        .show_ui(ui, |ui| {
            for (i, variant) in variants.iter().enumerate() {
                ui.selectable_value(&mut index, i, &variant.title);
            }
        })
        .response
        .accessible_name("Body variant");
    if index != current {
        for (i, variant) in variants.iter_mut().enumerate() {
            variant.selected = Some(i == index);
        }
    }
    if let Some(variant) = variants.get_mut(index)
        && let Some(BodyField::Known(edit)) = edit_variant(ui, &variant.body)
    {
        variant.body = edit;
    }
}

fn edit_variant(ui: &mut Ui, body: &Body) -> Option<BodyField> {
    let mut edit = Some(BodyField::Known(body.clone()));
    plain_body(ui, &mut edit, &BODY_KINDS[1..]);
    edit
}

fn graphql(ui: &mut Ui, body: &mut GraphqlBody) {
    for (title, label, value, lines) in [
        ("Query", "Query", &mut body.query, 10),
        ("Variables", "Variables text", &mut body.variables, 4),
    ] {
        ui.label(title);
        let mut text = value.clone().unwrap_or_default();
        let edit = TextEdit::multiline(&mut text)
            .id_salt(label)
            .code_editor()
            .desired_rows(lines)
            .desired_width(f32::INFINITY);
        if ui.add(edit).accessible_name(label).changed() {
            *value = Some(text).filter(|text| !text.is_empty());
        }
    }
}

fn body_picker(ui: &mut Ui, body: &mut Option<BodyField>, kinds: &[(BodyKind, &str)]) {
    let kind = body_kind(body);
    let selected = BODY_KINDS
        .iter()
        .find(|(k, _)| *k == kind)
        .map_or("Not supported", |(_, label)| label);
    egui::ComboBox::from_id_salt("body-kind")
        .selected_text(selected)
        .show_ui(ui, |ui| {
            for &(option, label) in kinds {
                if ui.selectable_label(option == kind, label).clicked() && option != kind {
                    *body = convert_body(body.take(), option);
                }
            }
        })
        .response
        .accessible_name("Body type");
    ui.add_space(4.0);
}

fn plain_body(ui: &mut Ui, body: &mut Option<BodyField>, kinds: &[(BodyKind, &str)]) {
    if body_kind(body) != BodyKind::Graphql {
        body_picker(ui, body, kinds);
    }
    match body {
        None => {
            ui.weak("This request has no body.");
        }
        Some(BodyField::Variants(_) | BodyField::Unsupported(_)) => {
            ui.weak(
                "This body type is not supported. Tern keeps it in the file and does not send it.",
            );
        }
        Some(BodyField::Known(
            Body::Json { data } | Body::Text { data } | Body::Xml { data } | Body::Sparql { data },
        )) => {
            ui.add(
                TextEdit::multiline(data)
                    .code_editor()
                    .desired_rows(12)
                    .desired_width(f32::INFINITY),
            )
            .accessible_name("Body text");
        }
        Some(BodyField::Known(Body::FormUrlencoded { data })) => {
            key_values(ui, "form", data, "Add field");
        }
        Some(BodyField::Known(Body::MultipartForm { data })) => {
            multipart(ui, data);
        }
        Some(BodyField::Known(Body::File { data })) => files(ui, data),
        Some(BodyField::Known(Body::Graphql(body))) => graphql(ui, body),
    }
}

/// The width of the label column next to an auth field.
const AUTH_LABEL_WIDTH: f32 = 120.0;

/// Shows the auth type picker and the fields of the chosen type.
pub fn auth(ui: &mut Ui, auth: &mut Option<AuthField>, inherited: Option<&str>, none: &str) {
    let kind = auth_kind(auth);
    let selected = AUTH_KINDS
        .iter()
        .find(|(k, _)| *k == kind)
        .map_or("Not supported", |(_, label)| label);
    egui::ComboBox::from_id_salt("auth-kind")
        .height(400.0)
        .selected_text(selected)
        .show_ui(ui, |ui| {
            for (option, label) in AUTH_KINDS {
                if option == AuthKind::Inherit && inherited.is_none() {
                    continue;
                }
                if ui.selectable_label(option == kind, label).clicked() && option != kind {
                    *auth = convert_auth(option);
                }
            }
        })
        .response
        .accessible_name("Auth type");
    ui.add_space(4.0);
    match auth {
        None => {
            ui.weak(none);
        }
        Some(AuthField::Keyword(word)) if word == "inherit" => {
            ui.label(inherited.unwrap_or_default());
        }
        Some(AuthField::Keyword(_) | AuthField::Unsupported(_)) => {
            ui.weak(
                "This auth type is not supported. Tern keeps it in the file and sends no auth.",
            );
        }
        Some(AuthField::Known(known)) => {
            let width = (ui.available_width() - AUTH_LABEL_WIDTH).max(2.0 * MIN_FIELD_WIDTH);
            egui::Grid::new("auth-fields").show(ui, |ui| match known {
                Auth::Basic { username, password }
                | Auth::Digest { username, password }
                | Auth::Wsse { username, password } => {
                    ui.label("Username");
                    text_option(ui, username, "Username", false, width);
                    ui.end_row();
                    ui.label("Password");
                    text_option(ui, password, "Password", true, width);
                    ui.end_row();
                }
                Auth::Ntlm {
                    username,
                    password,
                    domain,
                } => {
                    auth_row(ui, "Username", username, width);
                    auth_row(ui, "Password", password, width);
                    auth_row(ui, "Domain", domain, width);
                }
                Auth::Bearer { token } => {
                    ui.label("Token");
                    text_option(ui, token, "Token", false, width);
                    ui.end_row();
                }
                Auth::Apikey {
                    key,
                    value,
                    placement,
                } => {
                    ui.label("Key");
                    text_option(ui, key, "Key", false, width);
                    ui.end_row();
                    ui.label("Value");
                    text_option(ui, value, "Value", false, width);
                    ui.end_row();
                    ui.label("Add to");
                    let current = placement.unwrap_or(Placement::Header);
                    egui::ComboBox::from_id_salt("placement")
                        .selected_text(match current {
                            Placement::Header => "Header",
                            Placement::Query => "Query params",
                        })
                        .show_ui(ui, |ui| {
                            for (option, label) in [
                                (Placement::Header, "Header"),
                                (Placement::Query, "Query params"),
                            ] {
                                if ui.selectable_label(option == current, label).clicked() {
                                    *placement = Some(option);
                                }
                            }
                        })
                        .response
                        .accessible_name("Add API key to");
                    ui.end_row();
                }
                Auth::Oauth1(config) => oauth1_fields(ui, config, width),
                Auth::Oauth2(config) => oauth2_fields(ui, config, width),
                Auth::Awsv4(config) => {
                    for (label, value) in [
                        ("Access key ID", &mut config.access_key_id),
                        ("Secret access key", &mut config.secret_access_key),
                        ("Session token", &mut config.session_token),
                        ("Service", &mut config.service),
                        ("Region", &mut config.region),
                        ("Profile name", &mut config.profile_name),
                    ] {
                        auth_row(ui, label, value, width);
                    }
                }
                Auth::EdgeGrid(config) => {
                    for (label, value) in [
                        ("Access token", &mut config.access_token),
                        ("Client token", &mut config.client_token),
                        ("Client secret", &mut config.client_secret),
                        ("Nonce", &mut config.nonce),
                        ("Timestamp", &mut config.timestamp),
                        ("Base URL", &mut config.base_url),
                        ("Headers to sign", &mut config.headers_to_sign),
                    ] {
                        auth_row(ui, label, value, width);
                    }
                    ui.label("Max body size");
                    number_field(ui, &mut config.max_body_size, "Max body size");
                    ui.end_row();
                }
            });
        }
    }
}

fn choice(ui: &mut Ui, label: &str, options: &[(&str, &str)], value: &mut Option<String>) {
    ui.label(label);
    let current = value.clone().filter(|text| !text.is_empty());
    let current = current.as_deref().unwrap_or(options[0].0);
    let selected = options.iter().find(|(option, _)| *option == current);
    egui::ComboBox::from_id_salt(label)
        .selected_text(selected.map_or(current, |(_, name)| name))
        .show_ui(ui, |ui| {
            for (option, name) in options {
                if ui.selectable_label(*option == current, *name).clicked() {
                    *value = Some(option.to_string());
                }
            }
        })
        .response
        .accessible_name(label);
    ui.end_row();
}

fn oauth1_fields(ui: &mut Ui, config: &mut OAuth1, width: f32) {
    let methods = [
        "HMAC-SHA1",
        "HMAC-SHA256",
        "HMAC-SHA512",
        "RSA-SHA1",
        "RSA-SHA256",
        "RSA-SHA512",
        "PLAINTEXT",
    ];
    let methods = methods.map(|name| (name, name));
    choice(
        ui,
        "Signature method",
        &methods,
        &mut config.signature_method,
    );
    auth_row(ui, "Consumer key", &mut config.consumer_key, width);
    let method = config.signature_method.as_deref().unwrap_or_default();
    if method.starts_with("RSA-") {
        private_key_fields(ui, &mut config.private_key, width);
    } else {
        auth_row(ui, "Consumer secret", &mut config.consumer_secret, width);
    }
    let places = [
        ("header", "Header"),
        ("query", "Query params"),
        ("body", "Form body"),
    ];
    for (label, value) in [
        ("Access token", &mut config.access_token),
        ("Token secret", &mut config.access_token_secret),
        ("Callback URL", &mut config.callback_url),
        ("Verifier", &mut config.verifier),
        ("Timestamp", &mut config.timestamp),
        ("Nonce", &mut config.nonce),
        ("Version", &mut config.version),
        ("Realm", &mut config.realm),
    ] {
        auth_row(ui, label, value, width);
    }
    choice(ui, "Add parameters to", &places, &mut config.placement);
    ui.label("Body hash");
    let mut include = config.include_body_hash == Some(true);
    if ui.checkbox(&mut include, "Include body hash").changed() {
        config.include_body_hash = Some(include);
    }
    ui.end_row();
}

fn private_key_fields(ui: &mut Ui, field: &mut Option<PrivateKey>, width: f32) {
    let mut key = field.clone().unwrap_or_default();
    let mut kind = (key.kind == PrivateKeyKind::File).then(|| "file".to_string());
    let kinds = [("text", "Text"), ("file", "File")];
    choice(ui, "Private key type", &kinds, &mut kind);
    key.kind = match kind.as_deref() {
        Some("file") => PrivateKeyKind::File,
        _ => PrivateKeyKind::Text,
    };
    ui.label("Private key");
    let edit = match key.kind {
        PrivateKeyKind::Text => TextEdit::multiline(&mut key.value)
            .desired_rows(4)
            .hint_text("-----BEGIN PRIVATE KEY-----"),
        PrivateKeyKind::File => {
            TextEdit::singleline(&mut key.value).hint_text("A path from the collection folder")
        }
    };
    add_field(ui, width, edit).accessible_name("Private key");
    ui.end_row();
    if key != field.clone().unwrap_or_default() {
        *field = Some(key);
    }
}

fn oauth2_fields(ui: &mut Ui, config: &mut OAuth2, width: f32) {
    ui.label("Grant type");
    let selected = FLOWS
        .iter()
        .find(|(flow, _)| *flow == config.flow)
        .map_or("", |(_, label)| label);
    egui::ComboBox::from_id_salt("grant-type")
        .selected_text(selected)
        .show_ui(ui, |ui| {
            for (option, label) in FLOWS {
                if ui.selectable_label(option == config.flow, label).clicked() {
                    config.flow = option;
                }
            }
        })
        .response
        .accessible_name("OAuth 2 grant type");
    ui.end_row();
    let implicit = config.flow == OAuth2Flow::Implicit;
    if config.flow.needs_browser() {
        for (label, hint, value) in [
            ("Authorization URL", "", &mut config.authorization_url),
            (
                "Callback URL",
                "A local address with a port, for example http://localhost:9876/callback. Register the same URL with the provider.",
                &mut config.callback_url,
            ),
        ] {
            let name = ui.label(label);
            if !hint.is_empty() {
                name.on_hover_text(hint);
            }
            text_option(ui, value, label, false, width);
            ui.end_row();
        }
    }
    if config.flow == OAuth2Flow::AuthorizationCode {
        ui.label("PKCE");
        let mut pkce = config.pkce.clone().unwrap_or_default();
        let mut enabled = pkce.disabled != Some(true);
        if ui.checkbox(&mut enabled, "Use PKCE").changed() {
            pkce.disabled = (!enabled).then_some(true);
            config.pkce = Some(pkce);
        }
        ui.end_row();
    }
    if !implicit {
        let url = &mut config.access_token_url;
        ui.label("Access token URL");
        text_option(ui, url, "Access token URL", false, width);
        ui.end_row();
    }
    let mut credentials = config.credentials.clone().unwrap_or_default();
    ui.label("Client ID");
    text_option(ui, &mut credentials.client_id, "Client ID", false, width);
    ui.end_row();
    if !implicit {
        let secret = &mut credentials.client_secret;
        ui.label("Client secret");
        text_option(ui, secret, "Client secret", true, width);
        ui.end_row();
    }
    if credentials != config.credentials.clone().unwrap_or_default() {
        config.credentials = Some(credentials);
    }
    if config.flow == OAuth2Flow::ResourceOwnerPasswordCredentials {
        let mut owner = config.resource_owner.clone().unwrap_or_default();
        ui.label("Username");
        text_option(ui, &mut owner.username, "Username", false, width);
        ui.end_row();
        ui.label("Password");
        text_option(ui, &mut owner.password, "Password", true, width);
        ui.end_row();
        if owner != config.resource_owner.clone().unwrap_or_default() {
            config.resource_owner = Some(owner);
        }
    }
    ui.label("Scope");
    text_option(ui, &mut config.scope, "Scope", false, width);
    ui.end_row();
}

fn number_field(ui: &mut Ui, value: &mut Option<Value>, label: &str) {
    let mut text = match value {
        None => String::new(),
        Some(Value::String(text)) => text.clone(),
        Some(other) => other.to_string(),
    };
    let edit = TextEdit::singleline(&mut text).hint_text("default");
    if add_field(ui, 80.0, edit).accessible_name(label).changed() {
        let text = text.trim();
        if text.is_empty() {
            *value = None;
        } else if let Ok(number) = text.parse::<u64>() {
            *value = Some(number.into());
        }
    }
}

pub fn settings(ui: &mut Ui, settings: &mut Option<Settings>, inherited: &InheritedSettings) {
    let before = settings.clone().unwrap_or_default();
    let mut current = before.clone();
    egui::Grid::new("settings").show(ui, |ui| {
        ui.label("Timeout in milliseconds (0 is 30 seconds)");
        number_field(ui, &mut current.timeout, "Timeout");
        ui.end_row();
        ui.label("Maximum number of redirects");
        number_field(ui, &mut current.max_redirects, "Max redirects");
        ui.end_row();
    });
    let mut follow = current.follow_redirects().unwrap_or(true);
    if ui.checkbox(&mut follow, "Follow redirects").changed() {
        current.follow_redirects = Some(follow.into());
    }
    let mut encode = current.encode_url().unwrap_or(false);
    if ui
        .checkbox(&mut encode, "Encode URL")
        .on_hover_text("Percent-encode the names and values of the query parameters.")
        .changed()
    {
        current.encode_url = Some(encode.into());
    }
    if current != before {
        *settings = Some(current);
    }
    let values = serde_json::to_value(&inherited.settings).unwrap_or_default();
    for (name, label) in SETTING_LABELS {
        if let Some(source) = inherited
            .sources
            .get(name)
            .filter(|s| **s != AuthSource::Request)
        {
            ui.weak(format!(
                "Inherited from {}: {label} {}.",
                source_name(source),
                values[name]
            ));
        }
    }
}

pub fn request_line(ui: &mut Ui, http: &mut HttpDetails) {
    let current = http.method.clone().unwrap_or_else(|| "GET".into());
    egui::ComboBox::from_id_salt("method")
        .selected_text(&current)
        .width(90.0)
        .show_ui(ui, |ui| {
            for method in METHODS {
                if ui
                    .selectable_label(current.eq_ignore_ascii_case(method), method)
                    .clicked()
                {
                    http.method = Some(method.into());
                }
            }
        })
        .response
        .accessible_name("Method");
    let mut url = http.url.clone().unwrap_or_default();
    let edit = TextEdit::singleline(&mut url)
        .hint_text("https://api.example.com")
        .desired_width(ui.available_width() - 250.0);
    if ui.add(edit).accessible_name("URL").changed() {
        http.url = Some(url);
    }
}

pub fn show(
    ui: &mut Ui,
    http: &mut HttpDetails,
    file: &mut RequestFile,
    tab: &mut Tab,
    inherited: &str,
    inherited_settings: &InheritedSettings,
    inherited_headers: &[(KeyValue, AuthSource)],
) {
    ui.horizontal_wrapped(|ui| {
        for (option, label) in TABS {
            ui.selectable_value(tab, option, label);
        }
    });
    ui.add_space(4.0);
    match tab {
        Tab::Params => params(ui, &mut http.params),
        Tab::Headers => {
            key_values(ui, "headers", &mut http.headers, "Add header");
            show_inherited_headers(ui, &http.headers, inherited_headers);
        }
        Tab::Body => body(ui, &mut http.body),
        Tab::Auth => auth(
            ui,
            &mut http.auth,
            Some(inherited),
            "This request sends no auth.",
        ),
        Tab::Variables => details::edit_part(&mut file.runtime, |runtime| {
            details::all_variables(ui, &mut runtime.variables, &mut runtime.other);
        }),
        Tab::Scripts => details::edit_part(&mut file.runtime, |runtime| {
            details::scripts(ui, &mut runtime.scripts);
        }),
        Tab::Assertions => details::edit_part(&mut file.runtime, |runtime| {
            details::assertions(ui, &mut runtime.assertions);
        }),
        Tab::Tests => details::edit_part(&mut file.runtime, |runtime| {
            details::script(ui, &mut runtime.scripts, "tests", "Tests text");
        }),
        Tab::Docs => details::docs(ui, &mut file.other, Value::from),
        Tab::Settings => {
            settings(ui, &mut file.settings, inherited_settings);
            ui.add_space(8.0);
            details::tags(ui, &mut file.info, "http");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    type State = (HttpDetails, Tab, RequestFile);

    fn harness(yaml: &str, tab: Tab) -> Harness<'static, State> {
        let http: HttpDetails = serde_saphyr::from_str(yaml).unwrap();
        with_settings(http, tab, None)
    }

    fn with_settings(
        http: HttpDetails,
        tab: Tab,
        settings: Option<Settings>,
    ) -> Harness<'static, State> {
        Harness::new_ui_state(
            |ui, (http, tab, file): &mut State| {
                ui.horizontal(|ui| request_line(ui, http));
                show(
                    ui,
                    http,
                    file,
                    tab,
                    "Inherited from the collection: no auth.",
                    &InheritedSettings::default(),
                    &[],
                );
            },
            (
                http,
                tab,
                RequestFile {
                    settings,
                    ..Default::default()
                },
            ),
        )
    }

    fn oauth2(harness: &Harness<'static, State>) -> OAuth2 {
        let http = http(harness);
        oauth2_config(http.auth.as_ref()).cloned().unwrap()
    }

    fn click(harness: &mut Harness<'static, State>, label: &str) {
        harness.get_by_label(label).click();
        harness.run();
    }

    fn pick(harness: &mut Harness<'static, State>, combo: &str, option: &str) {
        click(harness, combo);
        click(harness, option);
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

    fn http<'a>(harness: &'a Harness<'static, State>) -> &'a HttpDetails {
        &harness.state().0
    }

    #[test]
    fn method_can_change() {
        let mut harness = harness("url: http://x\n", Tab::Params);
        pick(&mut harness, "Method", "PATCH");
        assert_eq!(http(&harness).method.as_deref(), Some("PATCH"));
    }

    #[test]
    fn url_can_change() {
        let mut harness = harness("method: GET\n", Tab::Params);
        type_into(&mut harness, "URL", 0, "localhost");
        assert_eq!(http(&harness).url.as_deref(), Some("localhost"));
    }

    #[test]
    fn tabs_switch() {
        let mut harness = harness("{}\n", Tab::Params);
        for (label, tab) in [
            ("Headers", Tab::Headers),
            ("Body", Tab::Body),
            ("Auth", Tab::Auth),
            ("Settings", Tab::Settings),
            ("Params", Tab::Params),
        ] {
            click(&mut harness, label);
            assert_eq!(harness.state().1, tab);
        }
    }

    #[test]
    fn params_add_edit_toggle_kind_and_remove() {
        let mut harness = harness("{}\n", Tab::Params);
        click(&mut harness, "Add param");
        type_into(&mut harness, "Name", 0, "id");
        type_into(&mut harness, "Value", 0, "7");
        pick(&mut harness, "Param type", "path");
        let param = &http(&harness).params[0];
        assert_eq!((param.name.as_str(), param.value.as_str()), ("id", "7"));
        assert_eq!(param.kind, ParamKind::Path);
        harness.get_by_role(Role::CheckBox).click();
        harness.run();
        assert_eq!(http(&harness).params[0].disabled, Some(true));
        harness.get_by_role(Role::CheckBox).click();
        harness.run();
        assert_eq!(http(&harness).params[0].disabled, None);
        click(&mut harness, "Remove");
        assert!(http(&harness).params.is_empty());
    }

    #[test]
    fn headers_add_and_edit() {
        let mut harness = harness("{}\n", Tab::Headers);
        click(&mut harness, "Add header");
        type_into(&mut harness, "Name", 0, "Accept");
        type_into(&mut harness, "Value", 0, "text/html");
        let header = &http(&harness).headers[0];
        assert_eq!(
            (header.name.as_str(), header.value.as_str()),
            ("Accept", "text/html")
        );
    }

    type WidthState = (HttpDetails, Tab, RequestFile, f32, f32);

    fn used_width(tab: Tab, steps: &[&str]) -> f32 {
        let mut harness = Harness::new_ui_state(
            |ui, (http, tab, file, used, free): &mut WidthState| {
                *free = ui.available_width();
                show(ui, http, file, tab, "", &InheritedSettings::default(), &[]);
                *used = ui.min_rect().width();
            },
            (
                HttpDetails::default(),
                tab,
                RequestFile::default(),
                0.0,
                0.0,
            ),
        );
        for step in steps {
            harness.get_by_label(step).click();
            harness.run();
        }
        let (.., used, free) = *harness.state();
        assert!(used <= free, "rows use {used} of {free}");
        used
    }

    #[test]
    fn header_fields_fill_the_width() {
        assert!(used_width(Tab::Headers, &["Add header"]) > 600.0);
    }

    #[test]
    fn param_fields_fill_the_width() {
        assert!(used_width(Tab::Params, &["Add param"]) > 600.0);
    }

    #[test]
    fn file_fields_fill_the_width() {
        assert!(used_width(Tab::Body, &["Body type", "File", "Add file"]) > 600.0);
    }

    #[test]
    fn a_file_body_can_be_edited() {
        let mut harness = harness("body: {type: text, data: x}\n", Tab::Body);
        pick(&mut harness, "Body type", "SPARQL");
        assert_eq!(
            http(&harness).body,
            Some(BodyField::Known(Body::Sparql { data: "x".into() }))
        );
        pick(&mut harness, "Body type", "File");
        let files = |harness: &_| {
            let body = serde_json::to_value(&http(harness).body).unwrap();
            serde_json::from_value::<Vec<FileEntry>>(body["data"].clone()).unwrap()
        };
        for _ in 0..2 {
            harness.get_by_label("Add file").click();
            harness.run();
        }
        let selected = |harness: &_| {
            files(harness)
                .iter()
                .map(|f| f.selected)
                .collect::<Vec<_>>()
        };
        assert_eq!(selected(&harness), [true, false]);
        for (label, text) in [("File path", "a.png"), ("Content type", "image/png")] {
            let field = harness.get_all_by_label(label).next().unwrap();
            field.focus();
            field.type_text(text);
            harness.run();
        }
        assert_eq!(files(&harness)[0].file_path, "a.png");
        assert_eq!(files(&harness)[0].content_type, "image/png");
        let radio = harness.get_all_by_label("Selected file").nth(1).unwrap();
        radio.click();
        harness.run();
        assert_eq!(selected(&harness), [false, true]);
        harness.get_all_by_label("Remove").next().unwrap().click();
        harness.run();
        assert_eq!(files(&harness).len(), 1);
    }

    #[test]
    fn graphql_can_be_edited() {
        let text = "body: {type: graphql, query: a, more: 1}\n";
        let mut harness = harness(text, Tab::Body);
        let before = serde_saphyr::from_str::<HttpDetails>(text).unwrap();
        assert_eq!(http(&harness), &before);
        assert!(harness.query_by_label("Body type").is_none());
        for (label, text) in [("Variables text", "{}"), ("Query", "b")] {
            let field = harness.get_by_role_and_label(Role::MultilineTextInput, label);
            field.focus();
            field.type_text(text);
            harness.run();
        }
        let value = serde_json::to_value(&http(&harness).body).unwrap();
        assert_eq!(value["variables"], "{}");
        assert!(value["query"] == "ab" || value["query"] == "ba");
        assert_eq!(value["more"], 1);
        assert_eq!(body_kind(&http(&harness).body), BodyKind::Graphql);
        assert_eq!(convert_body(None, BodyKind::Graphql), None);
    }

    #[test]
    fn variants_can_be_edited() {
        let text = "body:\n  - {title: Small, body: {type: json, data: a}}\n  - {title: Big, selected: true, note: keep, body: {type: json, data: b}}\n";
        let mut harness = harness(text, Tab::Body);
        let before = serde_saphyr::from_str::<HttpDetails>(text).unwrap();
        assert_eq!(http(&harness), &before);
        pick(&mut harness, "Body type", "Text");
        click(&mut harness, "Body type");
        assert!(harness.query_by_label("No body").is_none());
        click(&mut harness, "SPARQL");
        pick(&mut harness, "Body type", "Text");
        pick(&mut harness, "Body variant", "Small");
        let value = serde_json::to_value(&http(&harness).body).unwrap();
        assert_eq!(
            value,
            serde_json::json!([
                {"title": "Small", "selected": true, "body": {"type": "json", "data": "a"}},
                {"title": "Big", "selected": false, "note": "keep", "body": {"type": "text", "data": "b"}},
            ])
        );
        let harness = self::harness("body: []\n", Tab::Body);
        assert_eq!(http(&harness).body, Some(BodyField::Variants(vec![])));
    }

    #[test]
    fn multipart_fields_fill_the_width() {
        assert!(used_width(Tab::Body, &["Body type", "Multipart form", "Add field"]) > 600.0);
    }

    #[test]
    fn auth_fields_fill_the_width() {
        assert!(used_width(Tab::Auth, &["Auth type", "Bearer"]) > 600.0);
    }

    #[test]
    fn oauth1_fields_stay_in_the_window() {
        assert!(used_width(Tab::Auth, &["Auth type", "OAuth 1"]) > 600.0);
    }

    #[test]
    fn oauth2_fields_stay_in_the_window() {
        let steps = [
            "Auth type",
            "OAuth 2",
            "OAuth 2 grant type",
            "Authorization code",
        ];
        assert!(used_width(Tab::Auth, &steps) > 600.0);
    }

    #[test]
    fn body_kind_changes_keep_text() {
        let mut harness = harness("{}\n", Tab::Body);
        harness.get_by_label("This request has no body.");
        pick(&mut harness, "Body type", "JSON");
        type_into(&mut harness, "Body text", 0, "{}");
        pick(&mut harness, "Body type", "Text");
        assert_eq!(
            http(&harness).body,
            Some(BodyField::Known(Body::Text { data: "{}".into() }))
        );
        pick(&mut harness, "Body type", "XML");
        assert_eq!(body_kind(&http(&harness).body), BodyKind::Xml);
        pick(&mut harness, "Body type", "XML");
        assert_eq!(body_kind(&http(&harness).body), BodyKind::Xml);
        pick(&mut harness, "Body type", "No body");
        assert_eq!(http(&harness).body, None);
    }

    #[test]
    fn form_body_rows() {
        let mut harness = harness("{}\n", Tab::Body);
        pick(&mut harness, "Body type", "Form URL-encoded");
        click(&mut harness, "Add field");
        type_into(&mut harness, "Name", 0, "user");
        let Some(BodyField::Known(Body::FormUrlencoded { data })) = &http(&harness).body else {
            panic!("not a form body");
        };
        assert_eq!(data[0].name, "user");
    }

    #[test]
    fn multipart_body_rows() {
        let mut harness = harness(
            "body:\n  type: multipart-form\n  data:\n    - name: many\n      type: file\n      value: [a.txt, b.txt]\n    - name: one\n      type: file\n      value: [c.txt]\n    - name: old\n      type: file\n      value: d.txt\n",
            Tab::Body,
        );
        harness.get_by_label("2 files");
        type_into(&mut harness, "File path", 0, "2");
        type_into(&mut harness, "File path", 1, "2");
        click(&mut harness, "Add field");
        type_into(&mut harness, "Name", 3, "avatar");
        harness
            .get_all_by_label("Field type")
            .nth(3)
            .unwrap()
            .click();
        harness.run();
        click(&mut harness, "file");
        type_into(&mut harness, "File path", 2, "files/a.png");
        type_into(&mut harness, "Content type", 3, "image/png");
        let Some(BodyField::Known(Body::MultipartForm { data })) = &http(&harness).body else {
            panic!("not a multipart body");
        };
        let many = |path: &str| MultipartValue::Many(vec![path.into()]);
        assert_eq!(data[1].value, many("c.txt2"));
        assert_eq!(data[2].value, many("d.txt2"));
        assert_eq!(data[3].name, "avatar");
        assert_eq!(data[3].kind, MultipartKind::File);
        assert_eq!(data[3].value, many("files/a.png"));
        assert_eq!(data[3].content_type.as_deref(), Some("image/png"));
        click(&mut harness, "Add field");
        type_into(&mut harness, "Value", 0, "hi");
        let body = serde_json::to_value(&http(&harness).body).unwrap();
        assert_eq!(body["data"][4]["value"], "hi");
    }

    #[test]
    fn multipart_from_another_kind_starts_empty() {
        let mut harness = harness("body:\n  type: json\n  data: '{}'\n", Tab::Body);
        pick(&mut harness, "Body type", "Multipart form");
        assert_eq!(
            http(&harness).body,
            Some(BodyField::Known(Body::MultipartForm { data: vec![] }))
        );
    }

    #[test]
    fn unsupported_body_is_kept_until_changed() {
        let mut harness = harness("body:\n  type: new\n  data: x\n", Tab::Body);
        harness.get_by_label_contains("This body type is not supported.");
        assert_eq!(body_kind(&http(&harness).body), BodyKind::Unsupported);
        pick(&mut harness, "Body type", "Text");
        assert_eq!(
            http(&harness).body,
            Some(BodyField::Known(Body::Text {
                data: String::new()
            }))
        );
    }

    #[test]
    fn auth_basic_and_bearer() {
        let mut harness = harness("{}\n", Tab::Auth);
        harness.get_by_label("This request sends no auth.");
        pick(&mut harness, "Auth type", "Basic");
        type_into(&mut harness, "Username", 0, "admin");
        type_into(&mut harness, "Password", 0, "secret");
        assert_eq!(
            http(&harness).auth,
            Some(AuthField::Known(Auth::Basic {
                username: Some("admin".into()),
                password: Some("secret".into()),
            }))
        );
        pick(&mut harness, "Auth type", "Bearer");
        type_into(&mut harness, "Token", 0, "t0k");
        assert_eq!(
            http(&harness).auth,
            Some(AuthField::Known(Auth::Bearer {
                token: Some("t0k".into())
            }))
        );
    }

    #[test]
    fn ntlm_can_be_edited() {
        let mut harness = harness("{}\n", Tab::Auth);
        pick(&mut harness, "Auth type", "NTLM");
        for name in ["Username", "Password", "Domain"] {
            type_into(&mut harness, name, 0, &name[..1]);
        }
        let expected = "{type: ntlm, username: U, password: P, domain: D}";
        assert_eq!(
            http(&harness).auth,
            Some(serde_saphyr::from_str(expected).unwrap())
        );
    }

    #[test]
    fn oauth1_can_be_edited() {
        let mut harness = harness("{}\n", Tab::Auth);
        let choose = |harness: &mut Harness<'static, State>, combo: &str, option: &str| {
            field(harness, combo, 0).click();
            harness.run();
            click(harness, option);
        };
        let check = |harness: &Harness<'static, State>, expected: &str| {
            let expected = serde_saphyr::from_str(&format!("{{type: oauth1, {expected}}}"));
            assert_eq!(http(harness).auth, Some(expected.unwrap()));
        };
        pick(&mut harness, "Auth type", "OAuth 1");
        type_into(&mut harness, "Consumer secret", 0, "s");
        check(&harness, "consumerSecret: s");
        choose(&mut harness, "Signature method", "RSA-SHA256");
        type_into(&mut harness, "Private key", 0, "k");
        let start = "consumerSecret: s, signatureMethod: RSA-SHA256";
        check(
            &harness,
            &format!("{start}, privateKey: {{type: text, value: k}}"),
        );
        choose(&mut harness, "Private key type", "File");
        choose(&mut harness, "Add parameters to", "Form body");
        click(&mut harness, "Include body hash");
        check(
            &harness,
            &format!(
                "{start}, privateKey: {{type: file, value: k}}, placement: body, includeBodyHash: true"
            ),
        );
    }

    #[test]
    fn signed_auth_can_be_edited() {
        let mut aws = harness("{}\n", Tab::Auth);
        pick(&mut aws, "Auth type", "AWS Signature 4");
        type_into(&mut aws, "Access key ID", 0, "id");
        type_into(&mut aws, "Region", 0, "eu-west-1");
        let expected = "{type: awsv4, accessKeyId: id, region: eu-west-1}";
        assert_eq!(
            http(&aws).auth,
            Some(serde_saphyr::from_str(expected).unwrap())
        );
        let mut edge = harness("{}\n", Tab::Auth);
        pick(&mut edge, "Auth type", "Akamai EdgeGrid");
        type_into(&mut edge, "Base URL", 0, "https://h");
        type_into(&mut edge, "Max body size", 0, "9");
        let expected = "{type: akamai-edgegrid, baseURL: 'https://h', maxBodySize: 9}";
        assert_eq!(
            http(&edge).auth,
            Some(serde_saphyr::from_str(expected).unwrap())
        );
        edge.run();
        assert_eq!(auth_kind(&http(&edge).auth), AuthKind::EdgeGrid);
    }

    #[test]
    fn digest_and_wsse_can_be_edited() {
        for (label, kind) in [("Digest", "digest"), ("WSSE", "wsse")] {
            let mut harness = harness("{}\n", Tab::Auth);
            pick(&mut harness, "Auth type", label);
            type_into(&mut harness, "Username", 0, "admin");
            type_into(&mut harness, "Password", 0, "secret");
            let text = format!("{{type: {kind}, username: admin, password: secret}}");
            assert_eq!(
                http(&harness).auth,
                Some(serde_saphyr::from_str(&text).unwrap())
            );
        }
    }

    #[test]
    fn auth_apikey_placement() {
        let mut harness = harness("{}\n", Tab::Auth);
        pick(&mut harness, "Auth type", "API key");
        type_into(&mut harness, "Key", 0, "x-key");
        type_into(&mut harness, "Value", 0, "v");
        pick(&mut harness, "Add API key to", "Query params");
        assert_eq!(
            http(&harness).auth,
            Some(AuthField::Known(Auth::Apikey {
                key: Some("x-key".into()),
                value: Some("v".into()),
                placement: Some(Placement::Query),
            }))
        );
        pick(&mut harness, "Add API key to", "Header");
        assert_eq!(auth_kind(&http(&harness).auth), AuthKind::Apikey);
    }

    #[test]
    fn auth_oauth2_fields() {
        let mut harness = harness("{}\n", Tab::Auth);
        pick(&mut harness, "Auth type", "OAuth 2");
        type_into(&mut harness, "Access token URL", 0, "https://a/token");
        type_into(&mut harness, "Client ID", 0, "id");
        type_into(&mut harness, "Client secret", 0, "s");
        type_into(&mut harness, "Scope", 0, "read");
        pick(&mut harness, "OAuth 2 grant type", "Password");
        type_into(&mut harness, "Username", 0, "ada");
        type_into(&mut harness, "Password", 0, "pw");
        let config = oauth2(&harness);
        assert_eq!(config.flow, OAuth2Flow::ResourceOwnerPasswordCredentials);
        assert_eq!(config.access_token_url.as_deref(), Some("https://a/token"));
        let credentials = config.credentials.unwrap();
        assert_eq!(credentials.client_id.as_deref(), Some("id"));
        assert_eq!(credentials.client_secret.as_deref(), Some("s"));
        let owner = config.resource_owner.unwrap();
        assert_eq!(owner.username.as_deref(), Some("ada"));
        assert_eq!(owner.password.as_deref(), Some("pw"));
        assert_eq!(config.scope.as_deref(), Some("read"));
        pick(&mut harness, "OAuth 2 grant type", "Client credentials");
        assert_eq!(oauth2(&harness).flow, OAuth2Flow::ClientCredentials);
        assert!(harness.query_by_label("Username").is_none());
        assert_eq!(auth_kind(&http(&harness).auth), AuthKind::OAuth2);
    }

    #[test]
    fn auth_oauth2_authorization_code_fields() {
        let mut harness = harness("{}\n", Tab::Auth);
        pick(&mut harness, "Auth type", "OAuth 2");
        pick(&mut harness, "OAuth 2 grant type", "Authorization code");
        type_into(&mut harness, "Authorization URL", 0, "https://a/authorize");
        type_into(&mut harness, "Callback URL", 0, "http://localhost:9876/cb");
        assert_eq!(oauth2(&harness).pkce, None);
        click(&mut harness, "Use PKCE");
        let config = oauth2(&harness);
        assert_eq!(config.flow, OAuth2Flow::AuthorizationCode);
        assert_eq!(
            config.authorization_url.as_deref(),
            Some("https://a/authorize")
        );
        assert_eq!(
            config.callback_url.as_deref(),
            Some("http://localhost:9876/cb")
        );
        assert_eq!(config.pkce.unwrap().disabled, Some(true));
        click(&mut harness, "Use PKCE");
        assert_eq!(oauth2(&harness).pkce.unwrap().disabled, None);
        assert!(harness.query_by_label("Username").is_none());
    }

    #[test]
    fn auth_oauth2_implicit_fields() {
        let mut harness = harness("{}\n", Tab::Auth);
        pick(&mut harness, "Auth type", "OAuth 2");
        pick(&mut harness, "OAuth 2 grant type", "Implicit");
        type_into(&mut harness, "Authorization URL", 0, "https://a/authorize");
        type_into(&mut harness, "Callback URL", 0, "http://localhost:9876/cb");
        type_into(&mut harness, "Client ID", 0, "id");
        type_into(&mut harness, "Scope", 0, "read");
        let config = oauth2(&harness);
        assert_eq!(config.flow, OAuth2Flow::Implicit);
        assert_eq!(config.credentials.unwrap().client_id.as_deref(), Some("id"));
        for label in ["Use PKCE", "Access token URL", "Client secret"] {
            assert!(harness.query_by_label(label).is_none(), "{label}");
        }
    }

    #[test]
    fn untouched_oauth2_auth_does_not_change() {
        let yaml = "auth:\n  type: oauth2\n  flow: resource_owner_password_credentials\n";
        let harness = harness(yaml, Tab::Auth);
        let original: HttpDetails = serde_saphyr::from_str(yaml).unwrap();
        assert_eq!(http(&harness).auth, original.auth);
    }

    #[test]
    fn auth_inherit_and_unsupported() {
        let mut harness = harness("auth: inherit\n", Tab::Auth);
        harness.get_by_label("Inherited from the collection: no auth.");
        pick(&mut harness, "Auth type", "No auth");
        assert_eq!(http(&harness).auth, None);
        pick(&mut harness, "Auth type", "Inherit");
        assert_eq!(auth_kind(&http(&harness).auth), AuthKind::Inherit);

        let harness = self::harness("auth:\n  type: oauth2\n", Tab::Auth);
        harness.get_by_label_contains("This auth type is not supported.");
        let harness = self::harness("auth: none\n", Tab::Auth);
        assert_eq!(auth_kind(&http(&harness).auth), AuthKind::Unsupported);
    }

    #[test]
    fn inherited_labels_name_the_source_and_type() {
        let folder = AuthSource::Folder("Admin".into());
        let label = |auth: &str, source| {
            let auth: Option<AuthField> = serde_saphyr::from_str(auth).unwrap();
            inherited_label(auth.as_ref(), source)
        };
        assert_eq!(
            label("type: basic", &folder),
            "Inherited from folder Admin: Basic."
        );
        for (kind, name) in [
            ("digest", "Digest"),
            ("wsse", "WSSE"),
            ("ntlm", "NTLM"),
            ("oauth1", "OAuth 1"),
            ("awsv4", "AWS Signature 4"),
            ("akamai-edgegrid", "Akamai EdgeGrid"),
        ] {
            assert_eq!(
                label(&format!("type: {kind}"), &folder),
                format!("Inherited from folder Admin: {name}.")
            );
        }
        assert_eq!(
            label("type: bearer", &AuthSource::Collection),
            "Inherited from the collection: Bearer."
        );
        assert_eq!(
            label("type: apikey", &folder),
            "Inherited from folder Admin: API key."
        );
        assert_eq!(
            label("type: oauth2", &folder),
            "Inherited from folder Admin: oauth2."
        );
        assert_eq!(
            label("type: oauth2\nflow: client_credentials", &folder),
            "Inherited from folder Admin: OAuth 2."
        );
        assert_eq!(
            label("token: x", &folder),
            "Inherited from folder Admin: unknown."
        );
        assert_eq!(label("none", &folder), "Inherited from folder Admin: none.");
        assert_eq!(
            label("~", &AuthSource::Collection),
            "Inherited from the collection: no auth."
        );
    }

    fn settings_of(harness: &Harness<'static, State>) -> Settings {
        harness.state().2.settings.clone().unwrap()
    }

    #[test]
    fn settings_tab_edits_each_value() {
        let mut harness = with_settings(HttpDetails::default(), Tab::Settings, None);
        assert_eq!(field(&harness, "Timeout", 0).value().as_deref(), Some(""));
        assert!(harness.state().2.settings.is_none());
        type_into(&mut harness, "Timeout", 0, "250");
        assert_eq!(settings_of(&harness).timeout_ms(), Some(250));
        type_into(&mut harness, "Max redirects", 0, "2");
        assert_eq!(settings_of(&harness).max_redirects(), Some(2));
        click(&mut harness, "Follow redirects");
        assert_eq!(settings_of(&harness).follow_redirects(), Some(false));
        click(&mut harness, "Encode URL");
        assert_eq!(settings_of(&harness).encode_url(), Some(true));
    }

    #[test]
    fn settings_tab_ignores_bad_numbers_and_clears_empty_ones() {
        let settings: Settings =
            serde_json::from_value(serde_json::json!({ "timeout": 5, "httpVersion": "http2" }))
                .unwrap();
        let mut harness = with_settings(HttpDetails::default(), Tab::Settings, Some(settings));
        type_into(&mut harness, "Timeout", 0, "x");
        assert_eq!(settings_of(&harness).timeout_ms(), Some(5));
        field(&harness, "Timeout", 0).focus();
        harness.run();
        harness.key_press(egui::Key::Backspace);
        harness.run();
        assert_eq!(settings_of(&harness).timeout, None);
        assert_eq!(settings_of(&harness).other["httpVersion"], "http2");
        let inherit: Settings =
            serde_json::from_value(serde_json::json!({ "maxRedirects": "inherit" })).unwrap();
        let harness = with_settings(HttpDetails::default(), Tab::Settings, Some(inherit));
        assert_eq!(
            field(&harness, "Max redirects", 0).value().as_deref(),
            Some("inherit")
        );
    }

    #[test]
    fn converting_to_unsupported_clears() {
        assert_eq!(convert_body(None, BodyKind::Unsupported), None);
        assert_eq!(convert_auth(AuthKind::Unsupported), None);
    }
}
