use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::Duration;

use collection::OAuth2;
use collection::{
    Auth, AuthField, AuthSource, BodyField, Changes, Collection, Environment, HttpDetails,
    LoadError, MemoryStore, RequestFile, SaveError, Scopes, SecretStore, ValueChanges, Values,
    Workspace, add_to_workspace, change_values, change_variables, copy_environment,
    create_environment, create_workspace, delete_environment, environment_chain, export_collection,
    import_environment, json_text, load_collection, load_workspace, remove_from_workspace,
    rename_environment, resolve_environment, save_environment, save_file, slug,
    workspace_collections,
};
use convert::{Import, Postman};
use eframe::egui;
use engine::{Cookies, EngineError, Live, Response, TokenState, Variables};
use runner::{Exchange, Library, Outcome, Prepared, unsupported_kind};
use serde_json::{Value, json};

use crate::code_window::CodeWindow;
use crate::editor;
use crate::env_manager::{self, EnvManager};
use crate::examples;
use crate::history;
use crate::item_settings::{Closed, ItemSettings};
use crate::preferences::{self, Preferences};
use crate::preview;
use crate::response::{self, ResponseView};
use crate::run_window::{self, Runner};
use crate::tree::{self, Action};

const COLLECTIONS_HEIGHT: f32 = 120.0;
const SIGN_IN_WAIT: Duration = Duration::from_secs(180);

pub struct RequestTab {
    path: PathBuf,
    edit: RequestFile,
    editor_tab: editor::Tab,
    response: Option<ResponseView>,
    in_flight: Option<InFlight>,
    token: TokenJob,
    notice: Option<String>,
}

struct InFlight {
    receiver: Receiver<Outcome>,
    live: Live,
}

impl Drop for InFlight {
    fn drop(&mut self) {
        self.live.stop();
    }
}

#[derive(Default)]
struct TokenJob {
    receiver: Option<Receiver<Result<(), EngineError>>>,
    error: Option<String>,
    cancel: Option<Arc<AtomicBool>>,
}

impl TokenJob {
    fn cancel(&self) {
        if let Some(cancel) = &self.cancel {
            cancel.store(true, Ordering::Relaxed);
        }
    }

    fn start(
        &mut self,
        ctx: &egui::Context,
        config: &OAuth2,
        root: &Path,
        options: &engine::Options,
    ) {
        self.error = None;
        let authorization = if config.flow.needs_browser() {
            match engine::start_authorization(config) {
                Ok(authorization) => Some(authorization),
                Err(error) => {
                    self.error = Some(error.to_string());
                    return;
                }
            }
        } else {
            None
        };
        let cancel = Arc::new(AtomicBool::new(false));
        if let Some(authorization) = &authorization {
            ctx.open_url(egui::OpenUrl::new_tab(&authorization.url));
            self.cancel = Some(cancel.clone());
        }
        let (sender, receiver) = mpsc::channel();
        let (config, options) = (config.clone(), options.clone());
        let (root, ctx) = (root.to_path_buf(), ctx.clone());
        thread::spawn(move || {
            let _ = sender.send(match authorization {
                Some(authorization) => {
                    authorization.finish(&config, &root, &options, &cancel, SIGN_IN_WAIT)
                }
                None => engine::get_token(&config, &root, &options),
            });
            ctx.request_repaint();
        });
        self.receiver = Some(receiver);
    }
}

impl Drop for TokenJob {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl RequestTab {
    fn name(&self) -> String {
        self.edit
            .info
            .as_ref()
            .and_then(|i| i.name.clone())
            .unwrap_or_else(|| {
                self.path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            })
    }

    fn poll(&mut self) -> Option<(Changes, Vec<Exchange>)> {
        let in_flight = self.in_flight.as_ref()?;
        let (view, changes) = match in_flight.receiver.try_recv() {
            Ok(outcome) => {
                let mut view = ResponseView::new(outcome.tests, outcome.result);
                view.console = outcome.console;
                view.script_error = outcome.script_error;
                view.visuals = outcome.visuals;
                view.can_be_example = !self.edit.is_graphql();
                (view, Some((outcome.changes, outcome.exchanges)))
            }
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => (
                ResponseView::new(
                    Vec::new(),
                    Err(EngineError::Request("The request stopped.".into())),
                ),
                None,
            ),
        };
        self.response = Some(view);
        self.in_flight = None;
        changes
    }
}

fn load_logo(ctx: &egui::Context) -> egui::TextureHandle {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))
        .expect("icon.png is a valid PNG");
    let image = egui::ColorImage::from_rgba_unmultiplied(
        [icon.width as usize, icon.height as usize],
        &icon.rgba,
    );
    let options = egui::TextureOptions {
        mipmap_mode: Some(egui::TextureFilter::Linear),
        ..egui::TextureOptions::LINEAR
    };
    ctx.load_texture("logo", image, options)
}

pub struct Store(Box<dyn SecretStore>);

impl Default for Store {
    fn default() -> Self {
        Self(Box::new(MemoryStore::default()))
    }
}

#[derive(Default)]
pub struct App {
    spaces: Vec<Space>,
    current: usize,
    workspace: Option<Workspace>,
    secrets: Store,
    env_manager: Option<EnvManager>,
    manages_global: bool,
    logo: Option<egui::TextureHandle>,
    collection: Option<Collection>,
    error: Option<String>,
    tabs: Vec<RequestTab>,
    active: usize,
    closing: Option<usize>,
    deleting: Option<PathBuf>,
    naming: Option<Naming>,
    environment: Option<String>,
    runtime: Values,
    runner: Option<Runner>,
    preferences: Preferences,
    preferences_editor: Option<preferences::Editor>,
    cookies: Cookies,
    cookies_open: bool,
    asking: Option<Asking>,
    item_settings: Option<ItemSettings>,
    filter: String,
    history: Vec<history::Entry>,
    history_open: bool,
    examples_open: bool,
    code: Option<CodeWindow>,
    code_language: usize,
    session_file: Option<PathBuf>,
    session: Value,
    importing: Option<Receiver<ImportResults>>,
    bru: Option<PathBuf>,
    exporting: Option<(PathBuf, Receiver<Result<Postman, String>>)>,
    imports: Vec<Import>,
    import_notes: Vec<String>,
}

type ImportResults = Vec<Result<Import, String>>;

enum ListAction {
    Select(usize),
    Close(usize),
    CloseWorkspace,
}

#[derive(Default)]
struct Space {
    env_manager: Option<EnvManager>,
    manages_global: bool,
    collection: Option<Collection>,
    tabs: Vec<RequestTab>,
    active: usize,
    environment: Option<String>,
    runtime: Values,
    runner: Option<Runner>,
    asking: Option<Asking>,
    item_settings: Option<ItemSettings>,
    filter: String,
    history: Vec<history::Entry>,
}

struct Asking {
    tab: PathBuf,
    prepared: Prepared,
    answers: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default)]
pub struct Clicked {
    pub open: bool,
    pub save_response: bool,
    pub new_collection: Option<String>,
    pub new_workspace: Option<String>,
    pub import: bool,
    pub import_folder: bool,
    pub export: Option<ExportKind>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportKind {
    OpenCollection,
    Postman,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NewKind {
    Collection,
    Import,
    Workspace,
    Folder,
    Request,
    Graphql,
    Example {
        from_response: bool,
    },
    Curl {
        folder: Option<PathBuf>,
        text: String,
    },
    Rename(PathBuf),
}

pub struct Naming {
    kind: NewKind,
    name: String,
}

impl App {
    pub fn with_store(store: Box<dyn SecretStore>) -> Self {
        Self {
            secrets: Store(store),
            ..Self::default()
        }
    }

    fn swap(&mut self, space: &mut Space) {
        std::mem::swap(&mut self.env_manager, &mut space.env_manager);
        std::mem::swap(&mut self.manages_global, &mut space.manages_global);
        std::mem::swap(&mut self.collection, &mut space.collection);
        std::mem::swap(&mut self.tabs, &mut space.tabs);
        std::mem::swap(&mut self.active, &mut space.active);
        std::mem::swap(&mut self.environment, &mut space.environment);
        std::mem::swap(&mut self.runtime, &mut space.runtime);
        std::mem::swap(&mut self.runner, &mut space.runner);
        std::mem::swap(&mut self.asking, &mut space.asking);
        std::mem::swap(&mut self.item_settings, &mut space.item_settings);
        std::mem::swap(&mut self.filter, &mut space.filter);
        std::mem::swap(&mut self.history, &mut space.history);
    }

    fn park(&mut self) {
        let mut space = Space::default();
        self.swap(&mut space);
        if let Some(place) = self.spaces.get_mut(self.current) {
            *place = space;
        }
    }

    fn switch(&mut self, index: usize) {
        if index == self.current {
            return;
        }
        let workspace = self.collection.as_ref().and_then(|c| c.workspace.clone());
        self.park();
        self.enter(index);
        let own = self.collection.as_mut().and_then(|c| c.workspace.as_mut());
        if let (Some(own), Some(workspace)) = (own, workspace)
            && own.root == workspace.root
        {
            *own = workspace;
        }
    }

    fn enter(&mut self, index: usize) {
        self.current = index;
        let mut space = self.spaces.get_mut(index).map(std::mem::take);
        if let Some(space) = &mut space {
            self.swap(space);
        }
    }

    fn collections(&self) -> Vec<&Collection> {
        let spaces = self.spaces.iter().enumerate();
        spaces
            .filter_map(|(i, space)| match i == self.current {
                true => self.collection.as_ref(),
                false => space.collection.as_ref(),
            })
            .collect()
    }

    fn load(&self, dir: &Path) -> Result<Collection, LoadError> {
        let mut collection = load_collection(dir)?;
        if let Some(workspace) = &self.workspace {
            collection.workspace = load_workspace(&workspace.root);
        }
        collection.load_secrets(self.secrets.0.as_ref());
        self.keep_global(&mut collection);
        Ok(collection)
    }

    pub fn open(&mut self, dir: &Path) {
        if dir.join("workspace.yml").is_file() && !dir.join("opencollection.yml").exists() {
            self.open_workspace(dir);
            return;
        }
        if dir.join("bruno.json").is_file() && !dir.join("opencollection.yml").exists() {
            self.bru = Some(dir.to_path_buf());
            return;
        }
        if !self.add(dir) {
            return;
        }
        self.error = None;
        let name = self.collection.as_ref().map(Collection::name);
        if let (Some(workspace), Some(name)) = (&self.workspace, name)
            && let Err(e) = add_to_workspace(&workspace.root, &name, dir)
        {
            self.error = Some(e.to_string());
        }
    }

    fn add(&mut self, dir: &Path) -> bool {
        let roots = self.collections().into_iter().map(|c| c.root.as_path());
        let known = roots.enumerate().find(|(_, root)| *root == dir);
        if let Some((index, _)) = known {
            self.switch(index);
            let dirty: Vec<bool> = (0..self.tabs.len()).map(|i| self.dirty(i)).collect();
            if !self.reload() {
                return false;
            }
            let mut dirty = dirty.into_iter();
            let collection = self.collection.as_ref();
            self.tabs.retain_mut(|tab| {
                if dirty.next() == Some(true) {
                    return true;
                }
                let saved = collection.and_then(|c| c.find(&tab.path));
                if let Some(saved) = saved {
                    tab.edit = saved.clone();
                }
                saved.is_some()
            });
            self.active = self.active.min(self.tabs.len().saturating_sub(1));
            return true;
        }
        match self.load(dir) {
            Ok(collection) => {
                let environment = self.environment.clone();
                self.park();
                self.spaces.push(Space::default());
                self.current = self.spaces.len() - 1;
                self.environment =
                    environment.filter(|name| collection.environment(name).is_some());
                self.collection = Some(collection);
                true
            }
            Err(e) => {
                self.error = Some(e.to_string());
                false
            }
        }
    }

    fn unsaved(&mut self) -> bool {
        let start = self.current;
        let found = (0..self.spaces.len()).any(|i| {
            self.switch(i);
            self.is_changed()
        });
        self.switch(start);
        found
    }

    fn is_changed(&mut self) -> bool {
        let changed = (0..self.tabs.len()).any(|i| self.dirty(i))
            || self.env_manager.as_ref().is_some_and(|m| !m.idle())
            || self.item_settings.is_some();
        if changed {
            let name = self.collection.as_ref().map(Collection::name);
            let name = name.unwrap_or_default();
            self.error = Some(format!("Save or discard the changes in {name} first."));
        }
        changed
    }

    fn close_workspace(&mut self) -> bool {
        if self.unsaved() {
            return false;
        }
        self.swap(&mut Space::default());
        self.spaces.clear();
        self.current = 0;
        self.workspace = None;
        self.error = None;
        true
    }

    fn open_workspace(&mut self, root: &Path) {
        let folders = match workspace_collections(root) {
            Ok(folders) => folders,
            Err(e) => {
                self.error = Some(e.to_string());
                return;
            }
        };
        if !self.close_workspace() {
            return;
        }
        self.workspace = load_workspace(root);
        self.add_all(&folders);
    }

    fn add_all(&mut self, folders: &[PathBuf]) {
        let mut errors = Vec::new();
        for folder in folders {
            if !self.add(folder) {
                errors.extend(self.error.take());
            }
        }
        self.switch(0);
        self.error = (!errors.is_empty()).then(|| errors.join("\n"));
    }

    pub fn with_session(mut self, path: PathBuf) -> Self {
        let text = fs::read_to_string(&path).unwrap_or_default();
        let session: Value = serde_json::from_str(&text).unwrap_or_default();
        let saved = session["collections"].as_array();
        let saved = saved.map(Vec::as_slice).unwrap_or_default();
        let folder = |value: &Value| value.as_str().map(PathBuf::from);
        match folder(&session["workspace"]) {
            Some(root) => self.open_workspace(&root),
            None => {
                let folders = saved.iter().filter_map(|c| folder(&c["path"]));
                self.add_all(&folders.collect::<Vec<_>>());
            }
        }
        for i in 0..self.spaces.len() {
            self.switch(i);
            self.select_environments(saved);
        }
        let mut roots = self.collections().into_iter().map(|c| c.root.clone());
        let active = folder(&session["active"]);
        let active = roots.position(|root| Some(root) == active);
        self.switch(active.unwrap_or(0));
        self.select_environments(saved);
        self.session_file = Some(path);
        self
    }

    fn select_environments(&mut self, saved: &[Value]) {
        let Some(collection) = &mut self.collection else {
            return;
        };
        let Some(saved) = saved
            .iter()
            .find(|c| c["path"].as_str().map(Path::new) == Some(&collection.root))
        else {
            return;
        };
        let known = |environments: &[Environment], name: &Value| {
            let mut names = environments.iter().map(|e| &e.name);
            names.find(|n| Some(n.as_str()) == name.as_str()).cloned()
        };
        self.environment = known(&collection.environments, &saved["environment"]);
        if let Some(workspace) = &mut collection.workspace {
            workspace.selected = known(&workspace.environments, &saved["globalEnvironment"]);
        }
    }

    fn current_session(&self) -> Value {
        let spaces = self.spaces.iter().enumerate();
        let collections = spaces.filter_map(|(i, space)| {
            let (collection, environment) = match i == self.current {
                true => (&self.collection, &self.environment),
                false => (&space.collection, &space.environment),
            };
            let collection = collection.as_ref()?;
            let workspace = collection.workspace.as_ref();
            Some(json!({
                "path": collection.root.to_string_lossy(),
                "environment": environment,
                "globalEnvironment": workspace.and_then(|w| w.selected.as_ref()),
            }))
        });
        let collections: Vec<Value> = collections.collect();
        let active = self.collection.as_ref().map(|c| c.root.to_string_lossy());
        let workspace = self.workspace.as_ref().map(|w| w.root.to_string_lossy());
        json!({ "workspace": workspace, "active": active, "collections": collections })
    }

    fn save_session(&mut self) {
        let Some(path) = &self.session_file else {
            return;
        };
        let session = self.current_session();
        if session == self.session {
            return;
        }
        let folder = path.parent().map_or(Ok(()), fs::create_dir_all);
        if let Err(e) = folder.and_then(|()| fs::write(path, format!("{session:#}\n"))) {
            self.error = Some(format!("Could not save the list of open collections: {e}"));
        }
        self.session = session;
    }

    fn close_collection(&mut self, index: usize) {
        self.switch(index);
        if self.is_changed() {
            return;
        }
        if let (Some(workspace), Some(collection)) = (&self.workspace, &self.collection)
            && let Err(e) = remove_from_workspace(&workspace.root, &collection.root)
        {
            self.error = Some(e.to_string());
            return;
        }
        self.swap(&mut Space::default());
        self.spaces.remove(index);
        self.enter(index.min(self.spaces.len().saturating_sub(1)));
    }

    fn reload(&mut self) -> bool {
        let root = self.collection.as_ref().map(|c| c.root.clone());
        match root.map(|root| self.load(&root)) {
            Some(Ok(collection)) => {
                self.collection = Some(collection);
                true
            }
            Some(Err(e)) => {
                self.error = Some(e.to_string());
                false
            }
            None => false,
        }
    }

    fn collection_list(&self, ui: &mut egui::Ui) -> Option<ListAction> {
        let mut action = None;
        if let Some(workspace) = &self.workspace {
            ui.horizontal(|ui| {
                ui.label(format!("Workspace: {}", workspace.name));
                if ui.button("Close workspace").clicked() {
                    action = Some(ListAction::CloseWorkspace);
                }
            });
        }
        let names = self.collections().into_iter().map(Collection::name);
        let names: Vec<String> = names.collect();
        if names.len() < 2 && self.workspace.is_none() {
            return action;
        }
        let remove = match &self.workspace {
            Some(_) => "Remove from workspace",
            None => "Close collection",
        };
        egui::ScrollArea::vertical()
            .id_salt("collections")
            .max_height(COLLECTIONS_HEIGHT)
            .show(ui, |ui| {
                for (i, name) in names.iter().enumerate() {
                    let row = egui::Button::selectable(i == self.current, name).truncate();
                    let row = ui.push_id(i, |ui| ui.add(row)).inner;
                    if row.clicked() {
                        action = Some(ListAction::Select(i));
                    }
                    row.context_menu(|ui| {
                        if ui.button(remove).clicked() {
                            action = Some(ListAction::Close(i));
                        }
                    });
                }
            });
        ui.separator();
        action
    }

    fn global_environment(&self) -> Option<Environment> {
        let workspace = self.collection.as_ref()?.workspace.as_ref()?;
        workspace.environment()
    }

    fn keep_global(&self, collection: &mut Collection) {
        if let Some(workspace) = &mut collection.workspace {
            let environments = &workspace.environments;
            workspace.selected = self
                .global_environment()
                .map(|environment| environment.name)
                .filter(|name| environments.iter().any(|e| e.name == *name));
        }
    }

    fn tab(&self) -> Option<&RequestTab> {
        self.tabs.get(self.active)
    }

    fn selected(&self) -> Option<&Path> {
        self.tab().map(|t| t.path.as_path())
    }

    fn variables(&self) -> Variables {
        match (&self.collection, self.tab()) {
            (Some(collection), Some(tab)) => {
                let environment = self
                    .environment
                    .as_deref()
                    .and_then(|name| collection.resolved_environment(name));
                let scopes = collection.scopes(&tab.path, environment.as_ref(), &tab.edit);
                Scopes {
                    runtime: self.runtime.clone(),
                    ..scopes
                }
                .texts()
            }
            _ => Variables::new(),
        }
    }

    fn response(&self) -> Option<&Response> {
        match self.tab().and_then(|t| t.response.as_ref()) {
            Some(ResponseView {
                result: Ok(response),
                ..
            }) => Some(response),
            _ => None,
        }
    }

    pub fn save_response(&mut self, path: &Path) {
        if let Some(response) = self.response()
            && let Err(e) = fs::write(path, &response.body)
        {
            self.error = Some(format!("Could not save {}: {e}", path.display()));
        }
    }

    fn suggested_file_name(&self) -> &'static str {
        self.response().map_or("response.txt", response::file_name)
    }

    pub fn select(&mut self, path: PathBuf) {
        if let Some(i) = self.tabs.iter().position(|t| t.path == path) {
            self.active = i;
            return;
        }
        let Some(edit) = self
            .collection
            .as_ref()
            .and_then(|c| c.find(&path))
            .cloned()
        else {
            return;
        };
        self.tabs.push(RequestTab {
            path,
            edit,
            editor_tab: editor::Tab::default(),
            response: None,
            in_flight: None,
            token: TokenJob::default(),
            notice: None,
        });
        self.active = self.tabs.len() - 1;
    }

    pub fn dirty(&self, i: usize) -> bool {
        match (self.tabs.get(i), &self.collection) {
            (Some(tab), Some(collection)) => collection.find(&tab.path) != Some(&tab.edit),
            _ => false,
        }
    }

    pub fn save(&mut self, i: usize) -> bool {
        let (Some(tab), Some(collection)) = (self.tabs.get(i), &mut self.collection) else {
            return false;
        };
        if changed_on_disk(&tab.path, collection.find(&tab.path)) {
            let name = tab.path.file_name().unwrap_or_default().to_string_lossy();
            self.error = Some(format!(
                "{name} changed on the disk. Tern did not save your changes. To read the new file, open the collection again. Your changes stay in the tab, and the next save writes them."
            ));
            return false;
        }
        match collection::save_request(&tab.path, &tab.edit) {
            Ok(()) => {
                if let Some(file) = collection.find_mut(&tab.path) {
                    *file = tab.edit.clone();
                }
                self.error = None;
                true
            }
            Err(e) => {
                self.error = Some(e.to_string());
                false
            }
        }
    }

    pub fn close(&mut self, i: usize) {
        if self.dirty(i) {
            self.closing = Some(i);
        } else {
            self.remove_tab(i);
        }
    }

    fn remove_tab(&mut self, i: usize) {
        self.tabs.remove(i);
        if self.active > i || self.active == self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
    }

    fn unsaved_dialog(&mut self, ctx: &egui::Context) {
        let Some(i) = self.closing else {
            return;
        };
        let choice = egui::Modal::new(egui::Id::unique("unsaved"))
            .show(ctx, |ui| {
                ui.label("This request has unsaved changes.");
                ui.horizontal(|ui| {
                    if ui.button("Save changes").clicked() {
                        Some(UnsavedChoice::Save)
                    } else if ui.button("Discard").clicked() {
                        Some(UnsavedChoice::Discard)
                    } else if ui.button("Cancel").clicked() {
                        Some(UnsavedChoice::Cancel)
                    } else {
                        None
                    }
                })
                .inner
            })
            .inner;
        match choice {
            Some(UnsavedChoice::Save) if self.save(i) => self.remove_tab(i),
            Some(UnsavedChoice::Discard) => self.remove_tab(i),
            Some(_) => {}
            None => return,
        }
        self.closing = None;
    }

    fn delete_dialog(&mut self, ctx: &egui::Context) {
        let Some(path) = self.deleting.clone() else {
            return;
        };
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let (delete, cancel) = egui::Modal::new(egui::Id::unique("delete"))
            .show(ctx, |ui| {
                ui.label(format!("Delete {name}? You cannot undo this."));
                ui.horizontal(|ui| (ui.button("Delete").clicked(), ui.button("Cancel").clicked()))
                    .inner
            })
            .inner;
        if delete {
            self.delete(&path);
        }
        if delete || cancel {
            self.deleting = None;
        }
    }

    fn delete(&mut self, path: &Path) {
        if let Err(e) = collection::delete_item(path) {
            self.error = Some(e.to_string());
            return;
        }
        let active = self.selected().map(Path::to_path_buf);
        self.tabs.retain(|t| !t.path.starts_with(path));
        self.active = active
            .and_then(|a| self.tabs.iter().position(|t| t.path == a))
            .unwrap_or(0);
        self.closing = None;
        self.reload();
    }

    fn relocate(&mut self, old: &Path, new: &Path) {
        let tabs = self.tabs.iter_mut().map(|tab| &mut tab.path);
        let entries = self.history.iter_mut().map(|entry| &mut entry.path);
        for path in tabs.chain(entries) {
            if path == old {
                *path = new.to_path_buf();
            } else if let Ok(rest) = path.strip_prefix(old) {
                *path = new.join(rest);
            }
        }
        self.reload();
        let Some(collection) = &self.collection else {
            return;
        };
        for tab in &mut self.tabs {
            let saved = collection.find(&tab.path).and_then(|f| f.info.as_ref());
            if let Some(saved) = saved {
                let info = tab.edit.info.get_or_insert_with(|| saved.clone());
                info.seq = saved.seq;
            }
        }
    }

    fn duplicate(&mut self, path: &Path, name: &str) {
        match collection::duplicate_item(path, &format!("{name} copy")) {
            Ok(copy) => {
                self.reload();
                self.select(copy);
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    fn move_to(&mut self, path: &Path, folder: &Path) {
        match collection::move_item(path, folder) {
            Ok(new) => self.relocate(path, &new),
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    fn shift(&mut self, path: &Path, down: bool) {
        let Some(collection) = &self.collection else {
            return;
        };
        let result = collection.shift_item(path, down);
        self.relocate(path, path);
        if let Err(e) = result {
            self.error = Some(e.to_string());
        }
    }

    fn rename(&mut self, path: &Path, name: &str) {
        let new = match collection::rename_item(path, name) {
            Ok(new) => new,
            Err(e) => {
                self.error = Some(e.to_string());
                return;
            }
        };
        self.relocate(path, &new);
        if let (Some(collection), Some(tab)) = (
            &self.collection,
            self.tabs.iter_mut().find(|t| t.path == new),
        ) && let Some(saved) = collection.find(&new)
        {
            tab.edit.info = saved.info.clone();
        }
    }

    fn create(&mut self, kind: &NewKind, name: &str) {
        let Some(root) = self.collection.as_ref().map(|c| c.root.clone()) else {
            return;
        };
        let selected = self
            .selected()
            .and_then(Path::parent)
            .map_or(root, Path::to_path_buf);
        let result = match kind {
            NewKind::Folder => collection::create_folder(&selected, name),
            NewKind::Curl { folder, text } => {
                let (http, _) = collection::from_curl(text).unwrap_or_default();
                let folder = folder.as_ref().unwrap_or(&selected);
                collection::create_request_with(folder, name, &http)
            }
            NewKind::Graphql => collection::create_graphql_request(&selected, name),
            _ => collection::create_request(&selected, name),
        };
        match result {
            Ok(path) => {
                self.reload();
                if *kind != NewKind::Folder {
                    self.select(path);
                }
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    pub fn create_collection_in(&mut self, parent: &Path, name: &str) {
        match collection::create_collection(parent, name) {
            Ok(root) => self.open(&root),
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    pub fn create_workspace_in(&mut self, parent: &Path, name: &str) {
        match create_workspace(parent, name) {
            Ok(root) => self.open(&root),
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    pub fn import(&mut self, files: Vec<PathBuf>, ctx: &egui::Context) {
        let (sender, receiver) = mpsc::channel();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let _ = sender.send(
                files
                    .iter()
                    .map(|file| convert::read(file, &Value::Null))
                    .collect(),
            );
            ctx.request_repaint();
        });
        self.importing = Some(receiver);
    }

    fn poll_import(&mut self) -> bool {
        let Some(results) = self.importing.as_ref().and_then(|r| r.try_recv().ok()) else {
            return false;
        };
        self.importing = None;
        let (imports, errors): (Vec<_>, Vec<_>) = results.into_iter().partition(Result::is_ok);
        let errors: Vec<String> = errors.into_iter().filter_map(Result::err).collect();
        self.error = (!errors.is_empty()).then(|| errors.join("\n"));
        self.imports = imports.into_iter().flatten().collect();
        self.imports
            .sort_by_key(|import| import.collection.is_none());
        let workspace = self.workspace.as_ref().map(|w| w.root.join("collections"));
        let needs_folder = self
            .imports
            .iter()
            .any(|import| import.collection.is_some());
        if needs_folder && workspace.is_none() {
            return true;
        }
        self.write_imports(workspace.as_deref());
        false
    }

    pub fn write_imports(&mut self, parent: Option<&Path>) {
        let mut errors: Vec<String> = self.error.take().into_iter().collect();
        for import in std::mem::take(&mut self.imports) {
            let store = self.secrets.0.as_ref();
            let environments = &import.environments;
            let result = match (&import.collection, parent, &self.collection) {
                (Some(_), Some(parent), _) => {
                    import.save(parent, store).map(|root| self.open(&root))
                }
                (Some(_), None, _) => break,
                (None, _, Some(collection)) => environments
                    .iter()
                    .try_for_each(|e| import_environment(&collection.root, e, store).map(drop))
                    .map(|()| _ = self.reload())
                    .map_err(|e| e.to_string()),
                (None, _, None) => {
                    errors.push("Open a collection before you import an environment.".into());
                    continue;
                }
            };
            if result.is_ok() {
                self.import_notes.extend(import.notes);
            }
            errors.extend(result.err());
            errors.extend(self.error.take());
        }
        self.error = (!errors.is_empty()).then(|| errors.join("\n"));
    }

    fn export_name(&self, kind: ExportKind) -> String {
        let name = self.collection.as_ref().map(Collection::name);
        let extension = match kind {
            ExportKind::OpenCollection => "yml",
            ExportKind::Postman => "json",
        };
        format!("{}.{extension}", slug(&name.unwrap_or_default()))
    }

    pub fn export(&mut self, path: &Path, kind: ExportKind, ctx: &egui::Context) {
        let Some(collection) = &self.collection else {
            return;
        };
        let document = match export_collection(collection) {
            Ok(document) => document,
            Err(e) => {
                self.error = Some(e.to_string());
                return;
            }
        };
        let mut notes: Vec<String> = collection
            .errors
            .iter()
            .map(|e| format!("Not in the file: {e}"))
            .collect();
        if (0..self.tabs.len()).any(|i| self.dirty(i)) {
            notes.push("Not in the file: changes that are not saved.".into());
        }
        if kind == ExportKind::OpenCollection {
            let mut folders = path.ancestors().skip(1);
            if folders.any(|dir| dir.join("opencollection.yml").exists()) {
                self.error = Some("Select a folder that is not in a collection.".into());
                return;
            }
            match save_file(path, &document) {
                Ok(()) => self.import_notes = notes,
                Err(e) => self.error = Some(e.to_string()),
            }
            return;
        }
        let (sender, receiver) = mpsc::channel();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let result = convert::to_postman(&document).map(|mut postman| {
                postman.notes.splice(0..0, notes);
                postman
            });
            let _ = sender.send(result);
            ctx.request_repaint();
        });
        self.exporting = Some((path.to_path_buf(), receiver));
    }

    fn poll_export(&mut self) {
        let Some((path, receiver)) = &self.exporting else {
            return;
        };
        let Ok(result) = receiver.try_recv() else {
            return;
        };
        let result = result.and_then(|postman| {
            fs::write(path, postman.file)
                .map(|()| postman.notes)
                .map_err(|e| format!("Could not save {}: {e}", path.display()))
        });
        self.exporting = None;
        match result {
            Ok(notes) => self.import_notes = notes,
            Err(message) => self.error = Some(message),
        }
    }

    fn bru_window(&mut self, ctx: &egui::Context) {
        let Some(folder) = self.bru.clone() else {
            return;
        };
        let (convert, cancel) = egui::Modal::new(egui::Id::unique("bru"))
            .show(ctx, |ui| {
                ui.set_width(440.0);
                ui.label(format!("{} is a .bru collection.", folder.display()));
                ui.label(
                    "Tern converts it to YAML in a new folder. The old folder does not change.",
                );
                ui.horizontal(|ui| {
                    let convert = ui.button("Convert to YAML").clicked();
                    (convert, ui.button("Cancel").clicked())
                })
                .inner
            })
            .inner;
        if convert || cancel {
            self.bru = None;
        }
        if convert {
            self.import(vec![folder], ctx);
        }
    }

    fn import_window(&mut self, ctx: &egui::Context) -> bool {
        let needs_folder = self.poll_import();
        self.poll_export();
        let busy = self.importing.is_some() || self.exporting.is_some();
        if !busy && self.import_notes.is_empty() {
            return needs_folder;
        }
        let close = egui::Modal::new(egui::Id::unique("import"))
            .show(ctx, |ui| {
                if busy {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(match self.exporting {
                            Some(_) => "Exporting the collection",
                            None => "Importing the files",
                        });
                    });
                    return ui.button("Cancel").clicked();
                }
                ui.set_width(440.0);
                ui.label("Complete, with these notes:");
                egui::ScrollArea::vertical()
                    .max_height(300.0)
                    .show(ui, |ui| {
                        for note in &self.import_notes {
                            ui.label(note);
                        }
                    });
                ui.button("Close").clicked()
            })
            .inner;
        if close {
            self.importing = None;
            self.exporting = None;
            self.import_notes.clear();
        }
        needs_folder
    }

    fn add_example(&mut self, name: &str, from_response: bool) {
        let response = self.response().filter(|_| from_response);
        let http = self.tab().map(|tab| tab.edit.request());
        match examples::build(name, &http.unwrap_or_default(), response) {
            Ok(example) => {
                examples::add(&mut self.tabs[self.active].edit, example);
                self.examples_open = true;
                self.error = None;
            }
            Err(message) => self.error = Some(message.into()),
        }
    }

    fn examples_window(&mut self, ctx: &egui::Context) {
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        if !tab.edit.is_graphql() && examples::window(ctx, &mut tab.edit, &mut self.examples_open) {
            self.naming = Some(Naming {
                kind: NewKind::Example {
                    from_response: false,
                },
                name: String::new(),
            });
        }
    }

    fn naming_dialog(&mut self, ctx: &egui::Context) -> Option<Naming> {
        let naming = self.naming.as_mut()?;
        let (title, button) = match &naming.kind {
            NewKind::Collection | NewKind::Import => ("Name of the new collection", "Create"),
            NewKind::Workspace => ("Name of the new workspace", "Create"),
            NewKind::Folder => ("Name of the new folder", "Create"),
            NewKind::Request | NewKind::Graphql => ("Name of the new request", "Create"),
            NewKind::Curl { .. } => ("Import a cURL command as a new request", "Create"),
            NewKind::Example { .. } => ("Name of the new example", "Create"),
            NewKind::Rename(_) => ("New name", "Rename"),
        };
        let (create, cancel) = egui::Modal::new(egui::Id::unique("naming"))
            .show(ctx, |ui| {
                ui.label(title);
                ui.add(egui::TextEdit::singleline(&mut naming.name).hint_text("Name"))
                    .accessible_name("Name");
                if naming.kind == (NewKind::Example { from_response: true }) {
                    ui.weak("The file keeps the headers and the body of the response. They can hold secret values.");
                }
                let mut workspace = naming.kind == NewKind::Workspace;
                if matches!(naming.kind, NewKind::Collection | NewKind::Workspace)
                    && ui.checkbox(&mut workspace, "Workspace").changed()
                {
                    naming.kind = if workspace {
                        NewKind::Workspace
                    } else {
                        NewKind::Collection
                    };
                }
                if naming.kind == NewKind::Collection {
                    let import = ui.button("Import files");
                    let import = import.on_hover_text("OpenCollection, Postman, Insomnia, OpenAPI and WSDL files");
                    if import.clicked() {
                        naming.kind = NewKind::Import;
                    }
                }
                let mut graphql = naming.kind == NewKind::Graphql;
                if matches!(naming.kind, NewKind::Request | NewKind::Graphql)
                    && ui.checkbox(&mut graphql, "GraphQL request").changed()
                {
                    naming.kind = if graphql {
                        NewKind::Graphql
                    } else {
                        NewKind::Request
                    };
                }
                if naming.kind == NewKind::Request && ui.button("Import cURL").clicked() {
                    naming.kind = NewKind::Curl {
                        folder: None,
                        text: String::new(),
                    };
                }
                let mut valid = true;
                if let NewKind::Curl { text, .. } = &mut naming.kind {
                    valid = curl_field(ui, text);
                }
                ui.horizontal(|ui| {
                    let ready = valid && !naming.name.trim().is_empty();
                    let create = ui.add_enabled(ready, egui::Button::new(button)).clicked();
                    (create, ui.button("Cancel").clicked())
                })
                .inner
            })
            .inner;
        if cancel {
            self.naming = None;
        }
        if self
            .naming
            .as_ref()
            .is_some_and(|n| n.kind == NewKind::Import)
        {
            return self.naming.take();
        }
        if !create {
            return None;
        }
        let Naming { kind, name } = self.naming.take()?;
        let name = name.trim().to_string();
        match kind {
            NewKind::Collection if let Some(workspace) = &self.workspace => {
                let root = workspace.root.clone();
                self.create_collection_in(&root.join("collections"), &name);
            }
            NewKind::Collection | NewKind::Workspace => return Some(Naming { kind, name }),
            NewKind::Example { from_response } => self.add_example(&name, from_response),
            NewKind::Rename(path) => self.rename(&path, &name),
            kind => self.create(&kind, &name),
        }
        None
    }

    fn prompt_dialog(&mut self, ctx: &egui::Context) {
        let Some(asking) = &mut self.asking else {
            return;
        };
        let (send, cancel) = egui::Modal::new(egui::Id::unique("prompts"))
            .show(ctx, |ui| {
                ui.heading("Values for this request");
                for (name, value) in &mut asking.answers {
                    ui.label(name.as_str());
                    ui.text_edit_singleline(value)
                        .accessible_name(name.as_str());
                }
                ui.horizontal(|ui| {
                    let send = ui.button("Send request").clicked();
                    (send, ui.button("Cancel").clicked())
                })
                .inner
            })
            .inner;
        if !send && !cancel {
            return;
        }
        let asked = self.asking.take().filter(|_| send);
        if let (Some(mut asked), Some(collection)) = (asked, &self.collection)
            && let Some(tab) = self.tabs.iter_mut().find(|t| t.path == asked.tab)
        {
            for (name, value) in asked.answers {
                let prompts = &mut asked.prepared.scopes.prompts;
                prompts.insert(format!("?{name}"), value);
            }
            tab.in_flight = Some(spawn_send(
                asked.prepared,
                collection.root.clone(),
                ctx.clone(),
            ));
        }
    }

    pub fn with_preferences(mut self, path: PathBuf) -> Self {
        self.preferences = Preferences::load(path).unwrap_or_else(|(preferences, error)| {
            self.error = Some(error);
            preferences
        });
        self
    }

    fn preferences_window(&mut self, ctx: &egui::Context) {
        let Some(editor) = &mut self.preferences_editor else {
            return;
        };
        if let Some(saved) = editor.show(ctx) {
            if saved {
                self.preferences = editor.edit.clone();
            }
            self.preferences_editor = None;
        }
    }

    fn open_settings(&mut self, settings: Result<ItemSettings, LoadError>) {
        match settings {
            Ok(settings) => self.item_settings = Some(settings),
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    fn settings_window(&mut self, ctx: &egui::Context, save_key: bool) {
        let Some(settings) = &mut self.item_settings else {
            return;
        };
        let Some(closed) = settings.show(ctx, save_key) else {
            return;
        };
        self.item_settings = None;
        if closed == Closed::Saved {
            self.reload();
        }
    }

    fn start_run(&mut self, scope: PathBuf, title: String, ctx: &egui::Context) {
        let Some(collection) = &self.collection else {
            return;
        };
        let environment = self
            .environment
            .as_deref()
            .and_then(|name| collection.resolved_environment(name));
        let mut jobs = runner::jobs(collection, &scope, environment.as_ref(), &self.runtime);
        let tls = self.preferences.tls();
        let cookies = self.preferences.cookies.then_some(&self.cookies);
        jobs.iter_mut()
            .for_each(|job| job.set_network(&tls, cookies));
        self.runner = Some(Runner::start(
            title,
            jobs,
            collection.root.clone(),
            ctx.clone(),
        ));
    }

    fn apply_changes(&mut self, changes: Changes) {
        change_values(&mut self.runtime, &changes.runtime);
        let Some(collection) = &mut self.collection else {
            return;
        };
        if let Err(e) = collection.change_variables(&changes.collection) {
            self.error = Some(e.to_string());
        }
        let store = self.secrets.0.as_ref();
        let mut results = vec![save_changes(
            &collection.root,
            &mut collection.environments,
            self.environment.as_deref(),
            &changes.environment,
            store,
        )];
        if let Some(workspace) = &mut collection.workspace {
            results.push(save_changes(
                &workspace.root,
                &mut workspace.environments,
                workspace.selected.as_deref(),
                &changes.global,
                store,
            ));
        }
        for error in results.into_iter().filter_map(Result::err) {
            self.error = Some(error.to_string());
        }
    }

    fn open_manager(&mut self, global: bool) {
        self.env_manager = self.collection.as_ref().map(|collection| {
            let (environments, selected) = match &collection.workspace {
                Some(workspace) if global => (&workspace.environments, &workspace.selected),
                _ => (&collection.environments, &self.environment),
            };
            let mut all = environments.iter();
            let path = all.find(|e| Some(&e.name) == selected.as_ref());
            EnvManager::new(environments, path.map(|e| e.path.as_path()))
        });
        self.manages_global = global;
    }

    fn env_manager_window(&mut self, ctx: &egui::Context) {
        let (Some(manager), Some(collection)) = (&mut self.env_manager, &self.collection) else {
            return;
        };
        let workspace = collection.workspace.as_ref();
        let (root, environments, selected) = match workspace.filter(|_| self.manages_global) {
            Some(workspace) => (
                &workspace.root,
                &workspace.environments,
                workspace.selected.as_deref(),
            ),
            None => (
                &collection.root,
                &collection.environments,
                self.environment.as_deref(),
            ),
        };
        let mut global = self.manages_global;
        let action = egui::Window::new("Environment manager")
            .collapsible(false)
            .show(ctx, |ui| {
                if workspace.is_some() {
                    ui.add_enabled_ui(manager.idle(), |ui| {
                        ui.horizontal(|ui| {
                            ui.selectable_value(&mut global, false, "Collection environments");
                            ui.selectable_value(&mut global, true, "Global environments");
                        });
                    });
                    ui.separator();
                }
                manager.show(ui, environments)
            })
            .and_then(|r| r.inner)
            .flatten();
        if global != self.manages_global {
            self.open_manager(global);
            return;
        }
        let Some(action) = action else {
            return;
        };
        let store = self.secrets.0.as_ref();
        let mut active = environments
            .iter()
            .find(|e| Some(e.name.as_str()) == selected)
            .map(|e| e.path.clone());
        let result = match action {
            env_manager::Action::Close => {
                self.env_manager = None;
                return;
            }
            env_manager::Action::Save(environment) => {
                save_environment(root, &environment, store).map(|()| Some(environment.path))
            }
            env_manager::Action::Create(name) => create_environment(root, &name)
                .inspect(|path| {
                    active.get_or_insert_with(|| path.clone());
                })
                .map(Some),
            env_manager::Action::Copy(path, name) => {
                copy_environment(root, &path, &name, store).map(Some)
            }
            env_manager::Action::Rename(path, name) => {
                rename_environment(root, &path, &name, store)
                    .inspect(|new| {
                        if active.as_ref() == Some(&path) {
                            active = Some(new.clone());
                        }
                    })
                    .map(Some)
            }
            env_manager::Action::Delete(path) => {
                delete_environment(root, &path, store).map(|()| None)
            }
        };
        match result {
            Ok(path) => {
                self.reload();
                self.env_manager = self.collection.as_mut().map(|collection| {
                    let (environments, selected) = match &mut collection.workspace {
                        Some(workspace) if self.manages_global => {
                            (&workspace.environments, &mut workspace.selected)
                        }
                        _ => (&collection.environments, &mut self.environment),
                    };
                    *selected = environments
                        .iter()
                        .find(|e| Some(&e.path) == active.as_ref())
                        .map(|e| e.name.clone());
                    EnvManager::new(environments, path.as_deref())
                });
            }
            Err(e) => manager.error = Some(e.to_string()),
        }
    }

    fn runner_window(&mut self, ctx: &egui::Context) {
        let Some(runner) = &mut self.runner else {
            return;
        };
        let close = egui::Window::new("Runner")
            .collapsible(false)
            .show(ctx, |ui| run_window::show(ui, runner))
            .and_then(|r| r.inner)
            .unwrap_or(false);
        let changes = std::mem::take(&mut runner.changes);
        for (path, name, exchanges) in std::mem::take(&mut runner.exchanges) {
            history::add(&mut self.history, path, name, exchanges);
        }
        if close {
            self.runner = None;
        }
        for change in changes {
            self.apply_changes(change);
        }
    }

    fn tab_bar(&mut self, ui: &mut egui::Ui) {
        let dirty: Vec<bool> = (0..self.tabs.len()).map(|i| self.dirty(i)).collect();
        let mut close = None;
        ui.horizontal_wrapped(|ui| {
            for (i, tab) in self.tabs.iter().enumerate() {
                let name = tab.name();
                let label = if dirty[i] {
                    format!("{name} •")
                } else {
                    name.clone()
                };
                if ui
                    .selectable_label(i == self.active, &label)
                    .accessible_name(format!("Tab: {label}"))
                    .clicked()
                {
                    self.active = i;
                }
                if ui
                    .small_button("×")
                    .accessible_name(format!("Close {name}"))
                    .clicked()
                {
                    close = Some(i);
                }
                ui.separator();
            }
        });
        if let Some(i) = close {
            self.close(i);
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui) -> Clicked {
        let mut finished = Vec::new();
        for tab in &mut self.tabs {
            if let Some((changes, exchanges)) = tab.poll() {
                history::add(&mut self.history, tab.path.clone(), tab.name(), exchanges);
                finished.push(changes);
            }
        }
        for changes in finished {
            self.apply_changes(changes);
        }
        let mut clicked = Clicked::default();
        let mut run = None;
        let save_key = ui.input_mut(|i| {
            i.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                egui::Key::S,
            ))
        });
        let send_key = ui.input_mut(|i| {
            i.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                egui::Key::Enter,
            ))
        });
        let settings_key = save_key && self.item_settings.is_some();
        let save_key = save_key && !settings_key;
        let send_key = send_key && self.item_settings.is_none();
        let preferences_key = ui.input_mut(|i| {
            i.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                egui::Key::Comma,
            ))
        });
        egui::Panel::top("toolbar").show(ui, |ui| {
            if !self.preferences.verify {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    "TLS certificate checks are off. Change this in the preferences.",
                );
            }
            ui.horizontal(|ui| {
                let logo = self.logo.get_or_insert_with(|| load_logo(ui.ctx()));
                egui::Frame::new()
                    .fill(egui::Color32::from_rgb(0xF4, 0xEE, 0xE6))
                    .corner_radius(5)
                    .inner_margin(1)
                    .show(ui, |ui| {
                        ui.add(
                            egui::Image::new((logo.id(), egui::vec2(20.0, 20.0)))
                                .alt_text("Tern logo"),
                        );
                    });
                clicked.open = ui
                    .button("Open collection")
                    .on_hover_text("Select the folder of a collection or of a workspace.")
                    .clicked();
                let mut new = None;
                if ui.button("New collection").clicked() {
                    new = Some(NewKind::Collection);
                }
                let can_add = self.collection.is_some();
                for (kind, label) in [
                    (NewKind::Folder, "New folder"),
                    (NewKind::Request, "New request"),
                ] {
                    if ui
                        .add_enabled(can_add, egui::Button::new(label))
                        .on_disabled_hover_text("Open a collection first.")
                        .clicked()
                    {
                        new = Some(kind);
                    }
                }
                if let Some(kind) = new {
                    self.naming = Some(Naming {
                        kind,
                        name: String::new(),
                    });
                }
                if let Some(collection) = &mut self.collection {
                    environment_selector(
                        ui,
                        ("Environment", "No environment"),
                        &collection.environments,
                        &mut self.environment,
                    );
                    if ui.button("Environments").clicked() {
                        self.open_manager(false);
                    }
                }
                if ui
                    .add_enabled(can_add, egui::Button::new("Run collection"))
                    .clicked()
                    && let Some(collection) = &self.collection
                {
                    run = Some((
                        collection.root.clone(),
                        format!("Run {}", collection.name()),
                    ));
                }
            });
            let collection = self.collection.as_mut();
            if let Some(workspace) = collection.and_then(|c| c.workspace.as_mut()) {
                ui.horizontal(|ui| {
                    ui.label("Global environment");
                    environment_selector(
                        ui,
                        ("Select the global environment", "No global environment"),
                        &workspace.environments,
                        &mut workspace.selected,
                    );
                });
            }
        });
        if let Some((scope, title)) = run {
            self.start_run(scope, title, ui.ctx());
        }
        let variables = self.variables();
        let mut action = None;
        let mut collection_settings = false;
        let mut list_action = None;
        let mut code_clicked = false;
        let mut runtime = std::mem::take(&mut self.runtime);
        egui::Panel::left("tree").show(ui, |ui| {
            egui::Panel::bottom("preferences").show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .button("Preferences")
                        .on_hover_text("Command+,")
                        .clicked()
                        || preferences_key
                    {
                        self.preferences_editor = Some(preferences::Editor::new(&self.preferences));
                    }
                    if ui
                        .button("Cookies")
                        .accessible_name("Stored cookies")
                        .clicked()
                    {
                        self.cookies_open = true;
                    }
                    if ui.button("History").clicked() {
                        self.history_open = true;
                    }
                    let request = self.tab().map(|tab| &tab.edit);
                    if let Some(file) = request.filter(|file| !file.is_graphql()) {
                        let label = match examples::count(file) {
                            0 => "Examples".to_string(),
                            count => format!("Examples ({count})"),
                        };
                        if ui.button(label).clicked() {
                            self.examples_open = true;
                        }
                    }
                    code_clicked = self.tab().is_some() && ui.button("Code").clicked();
                });
            });
            list_action = self.collection_list(ui);
            match &self.collection {
                None => {
                    ui.weak("No collection open");
                }
                Some(collection) => {
                    ui.horizontal(|ui| {
                        ui.heading(collection.name());
                        if ui
                            .small_button("Settings")
                            .accessible_name("Collection settings")
                            .clicked()
                        {
                            collection_settings = true;
                        }
                        ui.menu_button("Export", |ui| {
                            for (kind, label) in [
                                (ExportKind::OpenCollection, "OpenCollection file"),
                                (ExportKind::Postman, "Postman file"),
                            ] {
                                if ui.button(label).clicked() {
                                    clicked.export = Some(kind);
                                }
                            }
                        });
                    });
                    ui.horizontal(|ui| {
                        let clear = !self.filter.is_empty() && ui.button("Clear").clicked();
                        ui.add(
                            egui::TextEdit::singleline(&mut self.filter)
                                .hint_text("Filter requests")
                                .desired_width(ui.available_width()),
                        )
                        .accessible_name("Filter requests");
                        if clear {
                            self.filter.clear();
                        }
                    });
                    let filter = self.filter.trim();
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        if !filter.is_empty()
                            && !collection
                                .items
                                .iter()
                                .any(|item| tree::matches(item, filter))
                        {
                            ui.weak("No request matches.");
                        }
                        action = tree::show(
                            ui,
                            &collection.items,
                            self.selected(),
                            &collection.folder_paths(),
                            filter,
                        );
                        ui.separator();
                        runtime_panel(ui, &mut runtime);
                        let errors = collection.errors.iter().map(ToString::to_string);
                        let workspace = collection.workspace.as_ref();
                        let global = workspace.map(|w| w.errors.clone()).unwrap_or_default();
                        let errors: Vec<String> = errors.chain(global).collect();
                        if !errors.is_empty() {
                            ui.separator();
                            ui.colored_label(
                                ui.visuals().error_fg_color,
                                format!("{} files could not load", errors.len()),
                            );
                            for error in &errors {
                                ui.small(error);
                            }
                        }
                    });
                }
            }
        });
        self.runtime = runtime;
        if let (true, Some(collection)) = (collection_settings, &self.collection) {
            let name = collection.name();
            let settings = ItemSettings::collection(collection.root.clone(), &name);
            self.open_settings(settings);
        }
        match action {
            Some(Action::Open(path)) => self.select(path),
            Some(Action::Rename(path, name)) => {
                self.naming = Some(Naming {
                    kind: NewKind::Rename(path),
                    name,
                })
            }
            Some(Action::ImportCurl(path)) => {
                self.naming = Some(Naming {
                    kind: NewKind::Curl {
                        folder: Some(path),
                        text: String::new(),
                    },
                    name: String::new(),
                })
            }
            Some(Action::Delete(path)) => self.deleting = Some(path),
            Some(Action::Duplicate(path, name)) => self.duplicate(&path, &name),
            Some(Action::Shift { path, down }) => self.shift(&path, down),
            Some(Action::MoveTo(path, folder)) => self.move_to(&path, &folder),
            Some(Action::Settings(path, name)) => {
                self.open_settings(ItemSettings::folder(path, &name));
            }
            Some(Action::Run(path, name)) => {
                self.start_run(path, format!("Run folder {name}"), ui.ctx())
            }
            None => {}
        }
        if let Some(tab) = self.tabs.get_mut(self.active)
            && (tab.response.is_some() || tab.in_flight.is_some())
        {
            let height = ui.available_height();
            egui::Panel::bottom("response")
                .resizable(true)
                .default_size(height * 0.4)
                .min_size(120.0)
                .show(ui, |ui| {
                    if let Some(view) = &mut tab.response {
                        let entries = self.history.iter();
                        let timeline: Vec<_> = entries.filter(|e| e.path == tab.path).collect();
                        match response::show(ui, view, &timeline) {
                            Some(response::Action::Save) => clicked.save_response = true,
                            Some(response::Action::OpenPage(page)) => {
                                let folder = std::env::temp_dir();
                                self.error = preview::open(ui.ctx(), &page, &folder).err();
                            }
                            Some(response::Action::Example) => {
                                self.naming = Some(Naming {
                                    kind: NewKind::Example {
                                        from_response: true,
                                    },
                                    name: String::new(),
                                });
                            }
                            None => {}
                        }
                    } else {
                        ui.set_min_height(ui.available_height());
                        let live = tab.in_flight.as_ref().map(|f| f.live.clone());
                        let live = live.unwrap_or_default();
                        match live.view(|r| response::show_live(ui, r)) {
                            Some(true) => live.stop(),
                            Some(false) => {}
                            None => _ = ui.spinner(),
                        }
                    }
                });
        }
        let environment = self
            .collection
            .as_ref()
            .zip(self.environment.as_deref())
            .and_then(|(c, name)| c.resolved_environment(name));
        let mut asking = None;
        let mut open_manager = None;
        egui::CentralPanel::default().show(ui, |ui| {
            if let Some(error) = &self.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            self.tab_bar(ui);
            let dirty = self.dirty(self.active);
            let (Some(tab), Some(collection)) =
                (self.tabs.get_mut(self.active), self.collection.as_ref())
            else {
                ui.weak("Select a request");
                return;
            };
            let resolve = |http: &HttpDetails| collection.auth(&tab.path, http.auth.as_ref());
            if let Some(kind) = unsupported_kind(&tab.edit) {
                ui.weak(format!(
                    "{kind} requests are not supported. Tern shows them in the tree only."
                ));
                return;
            }
            let original = tab.edit.request();
            let mut http = original.clone();
            let (auth, source) = resolve(&http);
            let blocked = source != AuthSource::Request
                && matches!(
                    auth,
                    Some(AuthField::Unsupported(_) | AuthField::Keyword(_))
                );
            let inherited = match source {
                AuthSource::Request => String::new(),
                _ => editor::inherited_label(auth.as_ref(), &source),
            };
            let mut sent = http.clone();
            sent.auth = auth;
            sent.body = sent.body.and_then(BodyField::selected);
            sent.headers = collection.headers(&tab.path, &http.headers);
            let busy = tab.in_flight.is_some() || blocked;
            let (send_clicked, save_clicked, copy_clicked) = ui
                .horizontal(|ui| {
                    editor::request_line(ui, &mut http);
                    let send = ui
                        .add_enabled(!busy, egui::Button::new("Send"))
                        .on_hover_text("Command+Enter")
                        .clicked();
                    let save = ui
                        .add_enabled(dirty, egui::Button::new("Save"))
                        .on_hover_text("Command+S")
                        .clicked();
                    let copy = ui
                        .add_enabled(!blocked, egui::Button::new("Copy as cURL"))
                        .on_hover_text("Scripts do not run. Secret values stay as {{name}}.")
                        .clicked();
                    if busy {
                        ui.spinner();
                    }
                    (send, save, copy)
                })
                .inner;
            if let Some(notice) = &tab.notice {
                ui.weak(notice);
            }
            if let (true, Some(auth)) = (blocked, &sent.auth) {
                ui.colored_label(
                    ui.visuals().error_fg_color,
                    format!(
                        "The inherited auth type {} is not supported. Tern does not send this request.",
                        runner::auth_name(auth)
                    ),
                );
            }
            let unused = runner::unused_parts(
                collection,
                &tab.path,
                &tab.edit,
                &sent,
                environment.as_ref(),
            );
            if let Some(message) = runner::unused_message(&unused) {
                ui.colored_label(ui.visuals().warn_fg_color, message);
            }
            let (chain, broken) = self
                .environment
                .as_deref()
                .map(|name| collection.environment_chain(name))
                .unwrap_or_default();
            let workspace = collection.workspace.as_ref();
            let (global_chain, broken_global) = workspace
                .and_then(|w| Some(environment_chain(&w.environments, w.selected.as_deref()?)))
                .unwrap_or_default();
            for message in broken.into_iter().chain(broken_global) {
                ui.colored_label(ui.visuals().warn_fg_color, message);
            }
            let missing = engine::missing_variables(&sent, &variables);
            if !missing.is_empty() {
                let has_missing = |e: &&&Environment| {
                    let names = secret_names(e);
                    missing.iter().any(|name| names.contains(name))
                };
                let secret = chain.iter().rev().find(has_missing);
                let global_secret = global_chain.iter().rev().find(has_missing);
                ui.horizontal(|ui| {
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        format!(
                            "Missing variables: {}. Tern sends them as {{{{name}}}}.",
                            missing.join(", ")
                        ),
                    );
                    let environments = match (secret, workspace) {
                        (None, Some(workspace)) => &workspace.environments,
                        _ => &collection.environments,
                    };
                    if let Some(environment) = secret.or(global_secret)
                        && ui.button("Edit secrets").clicked()
                    {
                        let manager = EnvManager::new(environments, Some(&environment.path));
                        open_manager = Some((manager, secret.is_none()));
                    }
                });
            }
            ui.separator();
            let token_config = (tab.editor_tab == editor::Tab::Auth)
                .then(|| engine::interpolate(&sent, &variables).auth)
                .flatten();
            let inherited_settings = collection.settings(&tab.path, tab.edit.settings.as_ref());
            let tls = self.preferences.tls();
            let prepare = |file: &RequestFile| {
                runner::prepare(
                    collection,
                    &tab.path,
                    file,
                    environment.as_ref(),
                    &self.runtime,
                )
                .map(|mut prepared| {
                    prepared.options.tls = tls.clone();
                    prepared.options.cookies =
                        self.preferences.cookies.then(|| self.cookies.clone());
                    prepared
                })
            };
            let token_options = editor::oauth2_config(token_config.as_ref())
                .and_then(|_| prepare(&tab.edit).ok())
                .map(|prepared| prepared.options);
            egui::ScrollArea::vertical().show(ui, |ui| {
                editor::show(
                    ui,
                    &mut http,
                    &mut tab.edit,
                    &mut tab.editor_tab,
                    &inherited,
                    &inherited_settings,
                    &collection.inherited_headers(&tab.path),
                );
                if let (Some(config), Some(options)) = (
                    editor::oauth2_config(token_config.as_ref()),
                    &token_options,
                ) {
                    token_row(ui, config, &collection.root, options, &mut tab.token);
                }
            });
            let send_now = send_clicked || (send_key && !busy);
            if send_now || copy_clicked || code_clicked {
                let mut file = tab.edit.clone();
                file.set_request(http.clone());
                let prepared = prepare(&file).map(|prepared| Prepared {
                    library: Some(Library::new(collection, environment.as_ref())),
                    ..prepared
                });
                tab.notice = None;
                if let (true, Ok(prepared)) = (copy_clicked || code_clicked, &prepared) {
                    let global = workspace.and_then(Workspace::environment);
                    let secrets = environment.iter().chain(&global);
                    let secrets = secrets.flat_map(secret_names).collect();
                    if copy_clicked {
                        let notice = copy_curl(ui.ctx(), prepared, &collection.root, &secrets);
                        tab.notice = Some(notice);
                    } else {
                        self.code = Some(CodeWindow::new(tab.name(), prepared, &secrets));
                    }
                }
                if send_now {
                    tab.response = None;
                    match prepared {
                        Ok(prepared) if !prepared.prompts.is_empty() => {
                            asking = Some(Asking {
                                tab: tab.path.clone(),
                                answers: prepared
                                    .prompts
                                    .iter()
                                    .map(|name| (name.clone(), String::new()))
                                    .collect(),
                                prepared,
                            });
                        }
                        prepared => {
                            tab.in_flight = prepared.ok().map(|prepared| {
                                spawn_send(prepared, collection.root.clone(), ui.ctx().clone())
                            });
                        }
                    }
                }
            }
            if http != original {
                tab.edit.set_request(http);
            }
            if save_clicked || (save_key && dirty) {
                self.save(self.active);
            }
        });
        if let Some((manager, global)) = open_manager {
            self.env_manager = Some(manager);
            self.manages_global = global;
        }
        if asking.is_some() {
            self.asking = asking;
        }
        self.examples_window(ui.ctx());
        let language = &mut self.code_language;
        self.code.take_if(|code| !code.show(ui.ctx(), language));
        self.prompt_dialog(ui.ctx());
        self.runner_window(ui.ctx());
        self.env_manager_window(ui.ctx());
        self.preferences_window(ui.ctx());
        self.settings_window(ui.ctx(), settings_key);
        cookies_window(ui.ctx(), &self.cookies, &mut self.cookies_open);
        if let Some(path) = history::window(ui.ctx(), &mut self.history, &mut self.history_open) {
            self.select(path);
        }
        self.bru_window(ui.ctx());
        clicked.import_folder = self.import_window(ui.ctx());
        self.unsaved_dialog(ui.ctx());
        self.delete_dialog(ui.ctx());
        match self.naming_dialog(ui.ctx()) {
            Some(new) if new.kind == NewKind::Workspace => clicked.new_workspace = Some(new.name),
            Some(new) if new.kind == NewKind::Import => clicked.import = true,
            new => clicked.new_collection = new.map(|new| new.name),
        }
        if list_action.is_some() {
            ui.ctx().request_repaint();
        }
        match list_action {
            Some(ListAction::Select(index)) => self.switch(index),
            Some(ListAction::Close(index)) => self.close_collection(index),
            Some(ListAction::CloseWorkspace) => _ = self.close_workspace(),
            None => {}
        }
        self.save_session();
        clicked
    }
}

fn secret_names(environment: &Environment) -> BTreeSet<String> {
    environment
        .variables
        .iter()
        .filter(|v| v.secret == Some(true))
        .filter_map(|v| v.name.clone())
        .collect()
}

fn copy_curl(
    ctx: &egui::Context,
    prepared: &Prepared,
    root: &Path,
    secrets: &BTreeSet<String>,
) -> String {
    match engine::to_curl(&prepared.http, root, &prepared.options, secrets) {
        Ok((text, kept)) => {
            ctx.copy_text(text);
            let copied = match &prepared.http.auth {
                Some(AuthField::Known(Auth::Wsse { .. })) => "Copied without the WSSE header.",
                Some(AuthField::Known(Auth::EdgeGrid(_))) => {
                    "Copied without the EdgeGrid signature."
                }
                Some(AuthField::Known(Auth::Oauth1(_))) => "Copied without the OAuth 1 signature.",
                Some(AuthField::Known(Auth::Awsv4(config)))
                    if config.profile_name.as_ref().is_some_and(|n| !n.is_empty()) =>
                {
                    "Copied without the AWS signature, because the keys are in a profile."
                }
                _ => "Copied.",
            };
            if kept.is_empty() {
                return copied.into();
            }
            let names: Vec<String> = kept.iter().map(|n| format!("{{{{{n}}}}}")).collect();
            format!(
                "{copied} Replace {} before you run the command.",
                names.join(", ")
            )
        }
        Err(error) => error.to_string(),
    }
}

fn curl_field(ui: &mut egui::Ui, text: &mut String) -> bool {
    egui::ScrollArea::vertical()
        .max_height(200.0)
        .show(ui, |ui| {
            ui.add(
                egui::TextEdit::multiline(text)
                    .code_editor()
                    .hint_text("curl https://example.com"),
            )
            .accessible_name("cURL command");
        });
    if text.trim().is_empty() {
        return false;
    }
    match collection::from_curl(text) {
        Ok((_, ignored)) => {
            if !ignored.is_empty() {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    format!("Tern ignores: {}", ignored.join(", ")),
                );
            }
            true
        }
        Err(error) => {
            ui.colored_label(ui.visuals().error_fg_color, error);
            false
        }
    }
}

fn cookies_window(ctx: &egui::Context, cookies: &Cookies, open: &mut bool) {
    egui::Window::new("Stored cookies")
        .collapsible(false)
        .default_pos([80.0, 80.0])
        .default_width(620.0)
        .open(open)
        .show(ctx, |ui| {
            let rows = cookies.rows();
            if rows.is_empty() {
                ui.weak("No cookies. Tern stores the cookies of each response until you close it.");
                return;
            }
            egui::ScrollArea::both().max_height(400.0).show(ui, |ui| {
                egui::Grid::new("stored-cookies")
                    .striped(true)
                    .show(ui, |ui| {
                        for title in ["", "Domain", "Name", "Value", "Path", "Expires"] {
                            ui.strong(title);
                        }
                        ui.end_row();
                        for row in &rows {
                            if ui
                                .button("Delete")
                                .accessible_name(format!("Delete cookie {}", row.name))
                                .clicked()
                            {
                                cookies.delete(row);
                            }
                            ui.label(&row.domain);
                            ui.label(&row.name);
                            ui.scope(|ui| {
                                ui.set_width(200.0);
                                ui.add(egui::Label::new(&row.value).truncate())
                                    .on_hover_text(&row.value);
                            });
                            ui.label(&row.path);
                            ui.label(&row.expires);
                            ui.end_row();
                        }
                    });
            });
            if ui.button("Delete all cookies").clicked() {
                cookies.clear();
            }
        });
}

fn spawn_send(mut prepared: Prepared, base_dir: PathBuf, ctx: egui::Context) -> InFlight {
    let (sender, receiver) = mpsc::channel();
    let live = Live::default();
    prepared.options.live = Some(live.clone());
    let work = move || {
        let _ = sender.send(runner::execute(&prepared, &base_dir));
        ctx.request_repaint();
    };
    let builder = thread::Builder::new().stack_size(runner::STACK_SIZE);
    builder.spawn(work).expect("the thread starts");
    InFlight { receiver, live }
}

fn token_label(state: TokenState) -> &'static str {
    match state {
        TokenState::Missing => "Token: none",
        TokenState::Valid => "Token: valid",
        TokenState::Expired => "Token: expired",
    }
}

fn token_row(
    ui: &mut egui::Ui,
    config: &OAuth2,
    root: &Path,
    options: &engine::Options,
    job: &mut TokenJob,
) {
    if let Some(result) = job.receiver.as_ref().and_then(|r| r.try_recv().ok()) {
        job.error = result.err().map(|e| e.to_string());
        job.receiver = None;
        job.cancel = None;
    }
    ui.separator();
    ui.horizontal(|ui| {
        let busy = job.receiver.is_some();
        ui.label(token_label(engine::token_state(config)));
        if ui
            .add_enabled(!busy, egui::Button::new("Get token"))
            .clicked()
        {
            job.start(ui.ctx(), config, root, options);
        }
        if ui
            .add_enabled(!busy, egui::Button::new("Clear token"))
            .clicked()
        {
            engine::clear_token(config);
            job.error = None;
        }
        if busy {
            ui.spinner();
        }
        if job.cancel.is_some() {
            ui.label("Sign in with the browser.");
            if ui.button("Cancel").clicked() {
                job.cancel();
            }
        }
    });
    if let Some(error) = &job.error {
        ui.colored_label(ui.visuals().error_fg_color, error);
    }
}

fn runtime_panel(ui: &mut egui::Ui, runtime: &mut Values) {
    egui::CollapsingHeader::new(format!("Runtime variables ({})", runtime.len()))
        .id_salt("runtime-variables")
        .show(ui, |ui| {
            if runtime.is_empty() {
                ui.weak("Scripts set runtime variables. They are kept until Tern closes.");
            }
            for (name, value) in runtime.iter() {
                ui.label(format!("{name} = {}", json_text(value)));
            }
            if ui
                .add_enabled(
                    !runtime.is_empty(),
                    egui::Button::new("Clear runtime variables"),
                )
                .clicked()
            {
                runtime.clear();
            }
        });
}

const ENVIRONMENT_WIDTH: f32 = 128.0;

fn environment_selector(
    ui: &mut egui::Ui,
    (label, none): (&str, &str),
    environments: &[Environment],
    selected: &mut Option<String>,
) {
    ui.scope(|ui| {
        ui.set_max_width(ENVIRONMENT_WIDTH);
        egui::ComboBox::from_id_salt(label)
            .width(ENVIRONMENT_WIDTH)
            .truncate()
            .selected_text(selected.as_deref().unwrap_or(none))
            .show_ui(ui, |ui| {
                ui.selectable_value(selected, None, none);
                for environment in environments {
                    ui.selectable_value(
                        selected,
                        Some(environment.name.clone()),
                        &environment.name,
                    );
                }
            })
            .response
            .accessible_name(label);
    });
}

fn changed_on_disk(path: &Path, known: Option<&RequestFile>) -> bool {
    let Some(known) = known.filter(|_| path.is_file()) else {
        return false;
    };
    let value = |file: &RequestFile| serde_json::to_value(file).ok();
    collection::load_request(path).map_or(true, |file| value(&file) != value(known))
}

fn save_changes(
    root: &Path,
    environments: &mut [Environment],
    selected: Option<&str>,
    changes: &ValueChanges,
    store: &dyn SecretStore,
) -> Result<(), SaveError> {
    let secrets = selected
        .and_then(|name| resolve_environment(environments, name))
        .map(|environment| secret_names(&environment))
        .unwrap_or_default();
    let mut environments = environments.iter_mut();
    match environments.find(|e| Some(e.name.as_str()) == selected) {
        Some(environment) if !changes.is_empty() => {
            change_variables(&mut environment.variables, changes, &secrets);
            save_environment(root, environment, store)
        }
        _ => Ok(()),
    }
}

#[derive(Debug, Clone, Copy)]
enum UnsavedChoice {
    Save,
    Discard,
    Cancel,
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let clicked = self.show(ui);
        if clicked.open
            && let Some(dir) = rfd::FileDialog::new().pick_folder()
        {
            self.open(&dir);
        }
        if let Some(name) = &clicked.new_collection
            && let Some(parent) = rfd::FileDialog::new().pick_folder()
        {
            self.create_collection_in(&parent, name);
        }
        if let Some(name) = &clicked.new_workspace
            && let Some(parent) = rfd::FileDialog::new().pick_folder()
        {
            self.create_workspace_in(&parent, name);
        }
        if clicked.import
            && let Some(files) = rfd::FileDialog::new()
                .add_filter("API files", &["json", "yaml", "yml", "wsdl", "xml"])
                .pick_files()
        {
            self.import(files, ui.ctx());
        }
        if clicked.import_folder {
            let dialog = rfd::FileDialog::new().set_title("Folder for the new collection");
            self.write_imports(dialog.pick_folder().as_deref());
        }
        if let Some(kind) = clicked.export
            && let Some(path) = rfd::FileDialog::new()
                .set_file_name(self.export_name(kind))
                .save_file()
        {
            self.export(&path, kind, ui.ctx());
        }
        if clicked.save_response
            && let Some(path) = rfd::FileDialog::new()
                .set_file_name(self.suggested_file_name())
                .save_file()
        {
            self.save_response(&path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use collection::secret_key;
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};
    use httpmock::prelude::*;
    use std::time::Duration;

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/collections")
            .join(name)
    }

    fn record(clicked: &mut Clicked, now: Clicked) {
        clicked.open |= now.open;
        clicked.save_response |= now.save_response;
        clicked.import |= now.import;
        clicked.import_folder |= now.import_folder;
        clicked.export = now.export.or(clicked.export);
        if now.new_collection.is_some() {
            clicked.new_collection = now.new_collection;
        }
        if now.new_workspace.is_some() {
            clicked.new_workspace = now.new_workspace;
        }
    }

    fn harness(app: App) -> Harness<'static, (App, Clicked)> {
        Harness::new_ui_state(
            |ui, (app, clicked): &mut (App, Clicked)| record(clicked, app.show(ui)),
            (app, Clicked::default()),
        )
    }

    fn opened(dir: &Path) -> App {
        let mut app = App::default();
        app.open(dir);
        app
    }

    fn with_request(url: &str) -> (tempfile::TempDir, App) {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("opencollection.yml"), "info:\n  name: T\n").unwrap();
        fs::write(
            dir.path().join("ping.yml"),
            format!("info:\n  name: ping\n  seq: 1\nhttp:\n  method: GET\n  url: {url}\n"),
        )
        .unwrap();
        fs::write(
            dir.path().join("pong.yml"),
            "info:\n  name: pong\n  seq: 2\nhttp:\n  url: http://pong\n",
        )
        .unwrap();
        let mut app = opened(dir.path());
        app.select(dir.path().join("ping.yml"));
        (dir, app)
    }

    fn wait_until(harness: &mut Harness<'static, (App, Clicked)>, done: impl Fn(&App) -> bool) {
        for _ in 0..300 {
            harness.step();
            if done(&harness.state().0) {
                harness.run();
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("the wait did not end");
    }

    fn wait_for_response(harness: &mut Harness<'static, (App, Clicked)>) {
        wait_until(harness, |app| {
            app.tab().is_some_and(|t| t.response.is_some())
        });
    }

    #[test]
    fn empty_state_shows_hints() {
        let harness = harness(App::default());
        harness.get_by_label("Open collection");
        harness.get_by_label("No collection open");
        harness.get_by_label("Select a request");
    }

    #[test]
    fn top_bar_shows_logo() {
        let harness = harness(App::default());
        let logo = harness.get_by_label("Tern logo");
        assert!(logo.rect().width() > 0.0);
    }

    #[test]
    fn response_panel_keeps_size_after_slow_send() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.path("/slow");
            then.status(200)
                .delay(Duration::from_millis(300))
                .body("ok");
        });
        let (_dir, app) = with_request(&server.url("/slow"));
        let mut harness = harness(app);
        harness.get_by_label("Send").click();
        harness.run_steps(3);
        wait_for_response(&mut harness);
        let body = harness.get_by_label("Save response").rect();
        assert!(body.top() < 600.0 - 200.0, "{body:?}");
    }

    #[test]
    fn open_button_reports_click() {
        let mut harness = harness(App::default());
        harness.get_by_label("Open collection").click();
        harness.run();
        assert!(harness.state().1.open);
    }

    #[test]
    fn shows_collection_tree() {
        let harness = harness(opened(&fixture("sample")));
        for label in [
            "Sample API",
            "root",
            "Auth",
            "register",
            "login",
            "admin",
            "stats",
            "health",
            "users",
            "get-user",
        ] {
            harness.get_by_label(label);
        }
        assert!(harness.query_by_label("local").is_none());
    }

    #[test]
    fn shows_load_errors() {
        let harness = harness(opened(&fixture("sample")));
        harness.get_by_label("2 files could not load");
    }

    #[test]
    fn clean_collection_shows_no_error_list() {
        let harness = harness(opened(&fixture("minimal")));
        harness.get_by_label("ping");
        assert!(harness.query_by_label_contains("could not load").is_none());
    }

    #[test]
    fn click_selects_request_and_shows_it() {
        let mut harness = harness(opened(&fixture("sample")));
        harness.get_by_label("get-user").click();
        harness.run();
        let path = fixture("sample").join("users/get-user.yml");
        assert_eq!(
            harness.state().0.selected().map(Path::to_path_buf).as_ref(),
            Some(&path)
        );
        assert_eq!(
            harness.get_by_label("URL").value().as_deref(),
            Some("https://api.example.com/users/1")
        );
        harness.get_by_label("Send");
    }

    #[test]
    fn request_without_http_shows_defaults() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("opencollection.yml"), "info:\n  name: T\n").unwrap();
        fs::write(dir.path().join("empty.yml"), "info:\n  name: empty\n").unwrap();
        let mut app = opened(dir.path());
        app.select(dir.path().join("empty.yml"));
        let harness = harness(app);
        assert_eq!(
            harness.get_by_label("Method").value().as_deref(),
            Some("GET")
        );
    }

    #[test]
    fn open_error_is_shown() {
        let harness = harness(opened(&fixture("sample/users")));
        harness.get_by_label_contains("opencollection.yml");
    }

    #[test]
    fn a_bru_collection_opens_in_the_window() {
        let dir = tempfile::tempdir().unwrap();
        let place = dir.path().canonicalize().unwrap();
        let old = place.join("old");
        fs::create_dir(&old).unwrap();
        fs::write(old.join("bruno.json"), r#"{"name": "Shop"}"#).unwrap();
        let text = "meta {\n  name: Get\n  type: http\n}\n\nget {\n  url: http://x\n}\n";
        fs::write(old.join("get.bru"), text).unwrap();
        fs::write(old.join("broken.bru"), "meta {").unwrap();

        let mut harness = harness(opened(&old));
        click(&mut harness, "Cancel");
        assert!(harness.query_by_label("Convert to YAML").is_none());
        assert!(harness.state().0.importing.is_none());
        harness.state_mut().0.open(&old);
        harness.run();
        harness.get_by_label_contains("old is a .bru collection.");
        harness.get_by_label("Convert to YAML").click();
        harness.step();
        assert!(harness.state().0.importing.is_some());
        wait_until(&mut harness, |app| app.importing.is_none());
        assert!(harness.state().1.import_folder);
        harness.state_mut().0.write_imports(Some(&place));
        harness.run();
        harness.get_by_label_contains("Not converted: broken.bru");
        click(&mut harness, "Close");
        row(&harness, "Get");
        let root = &harness.state().0.collection.as_ref().unwrap().root;
        assert_eq!(*root, place.join("shop"));
        assert!(root.join("get.yml").exists() && old.join("get.bru").exists());
    }

    #[test]
    fn open_reads_the_collection_again_and_clears_the_error() {
        let mut app = opened(&fixture("sample"));
        app.select(fixture("sample/health.yml"));
        app.open(&fixture("sample/users"));
        assert!(app.error.is_some());
        assert_eq!(app.tabs.len(), 1);
        app.tabs[0].edit = RequestFile::default();
        app.open(&fixture("sample"));
        assert!(app.error.is_none());
        assert_eq!((app.tabs.len(), app.spaces.len()), (1, 1));
        assert!(app.dirty(0));
        assert_eq!(app.collection.unwrap().name(), "Sample API");
    }

    #[test]
    fn send_shows_response() {
        let server = MockServer::start();
        let mock = server.mock(|when, then| {
            when.path("/ping");
            then.status(200).body("hello");
        });
        let (_dir, app) = with_request(&format!("{}/ping", server.base_url()));
        let mut harness = harness(app);
        harness.get_by_label("Send").click();
        wait_for_response(&mut harness);
        mock.assert();
        harness.get_by_label_contains("200 OK · ");
        harness.get_by_label("hello");
    }

    #[test]
    fn save_response_writes_body_and_reports_errors() {
        let server = MockServer::start();
        server.mock(|_, then| {
            then.status(200).body("{\"ok\":true}");
        });
        let (dir, app) = with_request(&server.base_url());
        let mut harness = harness(app);
        harness.get_by_label("Send").click();
        wait_for_response(&mut harness);
        harness.get_by_label("Save response").click();
        harness.run();
        assert!(harness.state().1.save_response);
        let app = &mut harness.state_mut().0;
        assert_eq!(app.suggested_file_name(), "response.json");
        let target = dir.path().join("out.json");
        app.save_response(&target);
        assert_eq!(fs::read_to_string(&target).unwrap(), "{\"ok\":true}");
        app.save_response(&dir.path().join("missing/out.json"));
        assert!(app.error.as_deref().unwrap().starts_with("Could not save"));
    }

    #[test]
    fn nothing_to_save_without_a_response() {
        let mut app = App::default();
        assert_eq!(app.suggested_file_name(), "response.txt");
        app.save_response(Path::new("/nonexistent/x"));
        assert!(app.error.is_none());
    }

    #[test]
    fn send_error_is_shown() {
        let (_dir, app) = with_request("http://127.0.0.1:1");
        let mut harness = harness(app);
        harness.get_by_label("Send").click();
        wait_for_response(&mut harness);
        harness.get_by_label_contains("Could not connect");
    }

    fn waiting(receiver: Receiver<Outcome>) -> InFlight {
        InFlight {
            receiver,
            live: Live::default(),
        }
    }

    fn event_server(first: String) -> (u16, Receiver<()>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (sender, closed) = mpsc::channel();
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.read(&mut [0; 4096]).unwrap();
            let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n\r\n";
            write!(stream, "{head}{first}").unwrap();
            while stream.write_all(b": wait\n").is_ok() {
                thread::sleep(Duration::from_millis(20));
            }
            sender.send(()).unwrap();
        });
        (port, closed)
    }

    fn live_text(app: &App) -> bool {
        let in_flight = app.tabs[0].in_flight.as_ref();
        in_flight.and_then(|f| f.live.view(|r| !r.body.is_empty())) == Some(true)
    }

    #[test]
    fn an_event_stream_shows_its_text_and_can_be_stopped() {
        let (port, closed) = event_server("data: one\n\n".into());
        let (_dir, app) = with_request(&format!("http://127.0.0.1:{port}"));
        let mut harness = harness(app);
        harness.get_by_label("Send").click();
        for _ in 0..300 {
            harness.step();
            if live_text(&harness.state().0) {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        harness.step();
        harness.get_by_label_contains("data: one");
        harness.get_by_label_contains("200 OK");
        assert!(harness.query_by_label("Showing the last 64 KB.").is_none());
        harness.get_by_label("Stop").click();
        wait_for_response(&mut harness);
        harness.get_by_label_contains("data: one");
        assert!(harness.query_by_label("Stop").is_none());
        closed.recv_timeout(Duration::from_secs(5)).unwrap();
    }

    #[test]
    fn a_closed_tab_stops_its_event_stream() {
        let (port, closed) = event_server("x".repeat(70_000));
        let (_dir, app) = with_request(&format!("http://127.0.0.1:{port}"));
        let mut harness = harness(app);
        harness.get_by_label("Send").click();
        for _ in 0..300 {
            harness.step();
            if harness.query_by_label("Showing the last 64 KB.").is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        harness.get_by_label("Showing the last 64 KB.");
        harness.state_mut().0.tabs.clear();
        closed.recv_timeout(Duration::from_secs(5)).unwrap();
    }

    #[test]
    fn send_is_disabled_while_in_flight() {
        let (_dir, mut app) = with_request("http://127.0.0.1:1");
        let (_sender, receiver) = mpsc::channel();
        app.tabs[0].in_flight = Some(waiting(receiver));
        let mut harness = Harness::new_ui_state(
            |ui, (app, clicked): &mut (App, Clicked)| record(clicked, app.show(ui)),
            (app, Clicked::default()),
        );
        harness.step();
        assert!(harness.get_by_label("Send").accesskit_node().is_disabled());
    }

    #[test]
    fn stopped_request_gives_error() {
        let (_dir, mut app) = with_request("http://127.0.0.1:1");
        let (_, receiver) = mpsc::channel();
        app.tabs[0].in_flight = Some(waiting(receiver));
        let harness = harness(app);
        harness.get_by_label("The request failed: The request stopped.");
        assert!(harness.state().0.tabs[0].in_flight.is_none());
    }

    #[test]
    fn each_tab_keeps_its_own_response() {
        let mut app = opened(&fixture("sample"));
        app.select(fixture("sample").join("root.yml"));
        app.tabs[0].response = Some(ResponseView::new(Vec::new(), Err(EngineError::Timeout)));
        let mut harness = harness(app);
        harness.get_by_label("The request timed out.");
        harness.get_by_label("health").click();
        harness.run();
        assert!(harness.query_by_label("The request timed out.").is_none());
        harness.get_by_label("Tab: root").click();
        harness.run();
        harness.get_by_label("The request timed out.");
    }

    fn type_url(harness: &mut Harness<'static, (App, Clicked)>, text: &str) {
        harness.get_by_label("URL").focus();
        harness.run();
        harness.get_by_label("URL").type_text(text);
        harness.run();
    }

    fn file_url(path: &Path) -> Option<String> {
        collection::load_request(path).unwrap().http.unwrap().url
    }

    #[test]
    fn edit_shows_dot_and_save_writes_file() {
        let (dir, app) = with_request("http://ping");
        let ping = dir.path().join("ping.yml");
        let mut harness = harness(app);
        assert!(harness.get_by_label("Save").accesskit_node().is_disabled());
        type_url(&mut harness, "/v2");
        assert!(harness.state().0.dirty(0));
        harness.get_by_label("Tab: ping •");
        harness.get_by_label("Save").click();
        harness.run();
        assert!(!harness.state().0.dirty(0));
        harness.get_by_label("Tab: ping");
        assert_eq!(file_url(&ping).as_deref(), Some("http://ping/v2"));
    }

    #[test]
    fn a_look_at_each_tab_changes_nothing() {
        let files = [
            "info:\n  name: r\nhttp:\n  url: x\n",
            "info: {name: r, tags: [a, 5]}\nhttp: {url: x}\nruntime:\n  variables: [{name: a}, {name: b, value: {type: number, data: 5}}]\n  scripts: [{type: tests}, {type: other, code: x}]\n  assertions: [{expression: res.status}]\n  actions: [{type: other}, {type: set-variable, phase: after-response}]\ndocs: {type: text/markdown}\n",
        ];
        for content in files {
            let (_dir, app) = with_file(content);
            let mut harness = harness(app);
            for (tab, _) in editor::TABS {
                harness.state_mut().0.tabs[0].editor_tab = tab;
                harness.run();
                assert!(!harness.state().0.dirty(0), "{tab:?}");
            }
        }
    }

    #[test]
    fn edits_in_the_new_tabs_are_saved() {
        let (dir, app) = with_file("info:\n  name: r\nhttp:\n  url: x\n");
        let mut harness = harness(app);
        harness.state_mut().0.tabs[0].editor_tab = editor::Tab::Docs;
        harness.run();
        harness.get_by_label("Docs text").focus();
        harness.run();
        harness.get_by_label("Docs text").type_text("About r");
        harness.run();
        assert!(harness.state().0.dirty(0));
        harness.get_by_label("Save").click();
        harness.run();
        assert!(!harness.state().0.dirty(0));
        let saved = collection::load_request(&dir.path().join("r.yml")).unwrap();
        assert_eq!(saved.other["docs"], "About r");
    }

    #[test]
    fn send_uses_unsaved_edits() {
        let server = MockServer::start();
        let mock = server.mock(|when, then| {
            when.path("/edited");
            then.status(200);
        });
        let (_dir, app) = with_request(&server.base_url());
        let mut harness = harness(app);
        type_url(&mut harness, "/edited");
        harness.get_by_label("Send").click();
        wait_for_response(&mut harness);
        mock.assert();
    }

    #[test]
    fn tabs_open_switch_and_keep_edits() {
        let (dir, app) = with_request("http://ping");
        let mut harness = harness(app);
        type_url(&mut harness, "/a");
        harness.get_by_label("pong").click();
        harness.run();
        assert_eq!(harness.state().0.tabs.len(), 2);
        assert_eq!(
            harness.get_by_label("URL").value().as_deref(),
            Some("http://pong")
        );
        harness.get_by_label("Tab: ping •").click();
        harness.run();
        assert_eq!(
            harness.get_by_label("URL").value().as_deref(),
            Some("http://ping/a")
        );
        harness.get_by_label("pong").click();
        harness.run();
        assert_eq!(harness.state().0.tabs.len(), 2);
        assert_eq!(
            harness.state().0.selected(),
            Some(dir.path().join("pong.yml").as_path())
        );
    }

    #[test]
    fn close_tab_cancel_discard_and_save() {
        let (dir, app) = with_request("http://ping");
        let ping = dir.path().join("ping.yml");
        let mut harness = harness(app);
        harness.get_by_label("pong").click();
        harness.run();
        harness.get_by_label("Close pong").click();
        harness.run();
        assert_eq!(harness.state().0.tabs.len(), 1);

        type_url(&mut harness, "/a");
        harness.get_by_label("Close ping").click();
        harness.run();
        harness.get_by_label("This request has unsaved changes.");
        harness.get_by_label("Cancel").click();
        harness.run();
        assert_eq!(harness.state().0.tabs.len(), 1);
        assert!(harness.state().0.closing.is_none());

        harness.get_by_label("Close ping").click();
        harness.run();
        harness.get_by_label("Discard").click();
        harness.run();
        assert!(harness.state().0.tabs.is_empty());
        assert_eq!(file_url(&ping).as_deref(), Some("http://ping"));

        harness.get_by_label("ping").click();
        harness.run();
        type_url(&mut harness, "/b");
        harness.get_by_label("Close ping").click();
        harness.run();
        harness.get_by_label("Save changes").click();
        harness.run();
        assert!(harness.state().0.tabs.is_empty());
        assert_eq!(file_url(&ping).as_deref(), Some("http://ping/b"));
        assert!(
            harness
                .query_by_label("This request has unsaved changes.")
                .is_none()
        );
    }

    #[test]
    fn closing_a_tab_keeps_the_active_request() {
        let (dir, mut app) = with_request("http://ping");
        app.select(dir.path().join("pong.yml"));
        app.close(0);
        assert_eq!(app.active, 0);
        assert_eq!(app.selected(), Some(dir.path().join("pong.yml").as_path()));
        app.select(dir.path().join("ping.yml"));
        app.active = 0;
        app.close(1);
        assert_eq!(app.active, 0);
    }

    #[test]
    fn failed_save_shows_error_and_keeps_the_tab() {
        let (dir, mut app) = with_request("http://ping");
        app.tabs[0].edit.http = None;
        fs::remove_file(dir.path().join("ping.yml")).unwrap();
        fs::create_dir(dir.path().join("ping.yml")).unwrap();
        fs::write(dir.path().join("ping.yml/x"), "x").unwrap();
        app.closing = Some(0);
        let mut harness = harness(app);
        harness.get_by_label("Save changes").click();
        harness.run();
        let app = &harness.state().0;
        assert!(app.error.as_deref().unwrap().starts_with("cannot write"));
        assert_eq!(app.tabs.len(), 1);
        assert!(app.closing.is_none());
    }

    #[test]
    fn save_without_selection_does_nothing() {
        let mut app = App::default();
        assert!(!app.save(0));
        assert!(!app.dirty(0));
        app.reload();
        assert!(app.error.is_none());
    }

    #[test]
    fn save_of_a_request_outside_the_tree_still_writes() {
        let (dir, mut app) = with_request("http://ping");
        let path = dir.path().join("new.yml");
        app.tabs[0].path = path.clone();
        assert!(app.save(0));
        assert_eq!(file_url(&path).as_deref(), Some("http://ping"));
    }

    #[test]
    fn save_keeps_a_file_that_changed_on_the_disk() {
        let (dir, mut app) = with_request("http://ping");
        let path = dir.path().join("ping.yml");
        let edit = |app: &mut App, url: &str| {
            app.tabs[0].edit.http.as_mut().unwrap().url = Some(url.into());
        };
        edit(&mut app, "http://mine");
        assert!(app.save(0));
        edit(&mut app, "http://again");
        for text in ["http:\n  url: http://theirs\n", "http: [broken"] {
            fs::write(&path, text).unwrap();
            assert!(!app.save(0));
            let error = app.error.as_deref().unwrap();
            assert!(error.contains("ping.yml changed on the disk"), "{error}");
            assert_eq!(fs::read_to_string(&path).unwrap(), text);
        }
        fs::write(&path, "http:\n  url: http://theirs\n").unwrap();
        app.open(dir.path());
        assert!(app.save(0));
        assert_eq!(file_url(&path).as_deref(), Some("http://again"));
        fs::remove_file(&path).unwrap();
        assert!(app.save(0));
        assert!(path.exists());
    }

    fn name_and_create(harness: &mut Harness<'static, (App, Clicked)>, button: &str, name: &str) {
        harness.get_by_label(button).click();
        harness.run();
        harness.get_by_label("Name").focus();
        harness.run();
        harness.get_by_label("Name").type_text(name);
        harness.run();
        harness.get_by_label("Create").click();
        harness.run();
    }

    #[test]
    fn new_request_is_created_and_selected() {
        let (dir, app) = with_request("http://ping");
        let mut harness = harness(app);
        name_and_create(&mut harness, "New request", "Get Users");
        let path = dir.path().join("get-users.yml");
        assert!(path.exists());
        assert_eq!(
            harness.state().0.selected().map(Path::to_path_buf).as_ref(),
            Some(&path)
        );
        harness.get_by_label("Get Users");
        assert!(harness.query_by_label("Name of the new request").is_none());
    }

    #[test]
    fn new_folder_keeps_selection() {
        let (dir, app) = with_request("http://ping");
        let mut harness = harness(app);
        name_and_create(&mut harness, "New folder", "Admin");
        assert!(dir.path().join("admin/folder.yml").exists());
        harness.get_by_label("Admin");
        assert_eq!(
            harness.state().0.selected().map(Path::to_path_buf).as_ref(),
            Some(&dir.path().join("ping.yml"))
        );
    }

    #[test]
    fn new_folder_without_selection_goes_to_root() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("opencollection.yml"), "info:\n  name: T\n").unwrap();
        let mut harness = harness(opened(dir.path()));
        name_and_create(&mut harness, "New folder", "Docs");
        assert!(dir.path().join("docs/folder.yml").exists());
        assert!(harness.state().0.selected().is_none());
    }

    #[test]
    fn new_collection_name_is_reported() {
        let mut harness = harness(App::default());
        name_and_create(&mut harness, "New collection", "  Shop API ");
        assert_eq!(
            harness.state().1.new_collection.as_deref(),
            Some("Shop API")
        );
    }

    #[test]
    fn create_collection_in_opens_it_or_shows_error() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = App::default();
        app.create_collection_in(dir.path(), "Shop API");
        assert_eq!(app.collection.as_ref().unwrap().name(), "Shop API");
        app.create_collection_in(&dir.path().join("missing"), "X");
        assert!(app.error.as_deref().unwrap().starts_with("cannot write"));
    }

    #[test]
    fn naming_dialog_cancel_and_empty_name() {
        let (_dir, app) = with_request("http://ping");
        let mut harness = harness(app);
        harness.get_by_label("New request").click();
        harness.run();
        assert!(
            harness
                .get_by_label("Create")
                .accesskit_node()
                .is_disabled()
        );
        harness.get_by_label("Cancel").click();
        harness.run();
        assert!(harness.state().0.naming.is_none());
    }

    #[test]
    fn new_items_need_a_collection() {
        let harness = harness(App::default());
        assert!(
            harness
                .get_by_label("New request")
                .accesskit_node()
                .is_disabled()
        );
    }

    fn type_curl(harness: &mut Harness<'static, (App, Clicked)>, text: &str) {
        harness.get_by_label("cURL command").focus();
        harness.run();
        harness.get_by_label("cURL command").type_text(text);
        harness.run();
    }

    #[test]
    fn import_curl_creates_a_request_in_the_folder() {
        let (dir, _) = with_request("http://ping");
        fs::create_dir(dir.path().join("users")).unwrap();
        let mut harness = harness(opened(dir.path()));
        harness.get_by_label("users").click_secondary();
        harness.run();
        harness
            .get_all_by_label("Import cURL")
            .last()
            .unwrap()
            .click();
        harness.run();
        type_curl(&mut harness, "wget http://x");
        harness.get_by_label("This is not a cURL command.");
        harness.state_mut().0.naming.as_mut().unwrap().name = "Add user".into();
        harness.run();
        let create = harness.get_by_label("Create");
        assert!(create.accesskit_node().is_disabled());
        harness.state_mut().0.naming.as_mut().unwrap().kind = NewKind::Curl {
            folder: Some(dir.path().join("users")),
            text: String::new(),
        };
        harness.run();
        type_curl(&mut harness, "curl -k http://x/users -d '{\"a\":1}'");
        harness.get_by_label("Tern ignores: -k");
        harness.get_by_label("Create").click();
        harness.run();
        let path = dir.path().join("users/add-user.yml");
        assert_eq!(file_url(&path).as_deref(), Some("http://x/users"));
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("method: POST"), "{text}");
        assert!(text.contains("type: json"), "{text}");
        assert_eq!(harness.state().0.selected(), Some(path.as_path()));
    }

    #[test]
    fn preferences_apply_to_requests_and_runs() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("preferences.json");
        let app = shop().with_preferences(path.clone());
        let mut harness = harness(app);
        pick(&mut harness, "Environment", "production");
        let right = harness.get_by_label("Run collection").rect().right();
        assert!(right <= 800.0, "{right}");
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Comma);
        harness.run();
        harness.get_by_label("Cancel").click();
        harness.run();
        assert!(harness.state().0.preferences_editor.is_none());
        harness.get_by_label("Preferences").click();
        harness.run();
        harness.get_by_label("CA certificate").focus();
        harness.run();
        harness
            .get_by_label("CA certificate")
            .type_text(" /no/ca.pem ");
        harness.run();
        harness.get_by_label("Verify TLS certificates").click();
        harness.run();
        harness.get_by_label("Save preferences").click();
        harness.run();
        harness.get_by_label("The file was not found: /no/ca.pem");
        assert!(harness.state().0.preferences.verify);
        let editor = harness.state_mut().0.preferences_editor.as_mut().unwrap();
        editor.edit.ca_certificate.clear();
        harness.get_by_label("Save preferences").click();
        harness.run();
        harness.get_by_label("TLS certificate checks are off. Change this in the preferences.");
        let app = App::default().with_preferences(path.clone());
        assert!(app.preferences.tls().insecure);
        fs::write(&path, "{").unwrap();
        let app = App::default().with_preferences(path);
        assert!(app.preferences.verify);
        assert!(app.error.unwrap().starts_with("Could not read"));
    }

    #[test]
    fn send_asks_for_prompt_variables() {
        let server = httpmock::MockServer::start();
        let mock = server.mock(|when, then| {
            when.path("/ada/").header("x-user", "ada");
            then.status(200);
        });
        let (_dir, app) = with_file(&format!(
            "info:\n  name: r\nhttp:\n  url: \"{}/{{{{?User name}}}}/{{{{?Page}}}}\"\n  headers:\n    - {{name: x-user, value: \"{{{{?User name}}}}\"}}\n",
            server.base_url()
        ));
        let mut harness = harness(app);
        assert!(
            harness
                .query_by_label_contains("Missing variables")
                .is_none()
        );
        harness.get_by_label("Send").click();
        harness.run();
        harness.get_by_label("Values for this request");
        harness.get_by_label("Cancel").click();
        harness.run();
        assert!(harness.state().0.asking.is_none());
        assert!(harness.state().0.tabs[0].in_flight.is_none());
        harness.get_by_label("Send").click();
        harness.run();
        harness.state_mut().0.asking.as_mut().unwrap().answers[1].1 = "ada".into();
        harness.run();
        harness.get_by_label("Send request").click();
        wait_for_response(&mut harness);
        mock.assert();
        assert!(harness.state().0.runtime.is_empty());
    }

    #[test]
    fn cookies_window_lists_and_deletes() {
        let server = httpmock::MockServer::start();
        server.mock(|when, then| {
            when.path("/set");
            then.status(200)
                .header("set-cookie", "one=1; Path=/")
                .header("set-cookie", "two=2; Path=/");
        });
        let (_dir, app) = with_file(&format!(
            "info:\n  name: r\nhttp:\n  url: {}\n",
            server.url("/set")
        ));
        let mut harness = harness(app);
        let send = |harness: &mut Harness<'static, (App, Clicked)>| {
            harness.state_mut().0.tabs[0].response = None;
            harness.get_by_label("Send").click();
            wait_for_response(harness);
            harness.run();
        };
        harness.state_mut().0.preferences.cookies = false;
        send(&mut harness);
        harness.get_by_label("Stored cookies").click();
        harness.run();
        harness.get_by_label(
            "No cookies. Tern stores the cookies of each response until you close it.",
        );
        harness.state_mut().0.preferences.cookies = true;
        send(&mut harness);
        harness.get_by_label("Delete cookie one").click();
        harness.run();
        assert!(harness.query_by_label("Delete cookie one").is_none());
        harness.get_by_label("Delete cookie two");
        harness.get_by_label("Delete all cookies").click();
        harness.run();
        assert!(harness.state().0.cookies.rows().is_empty());
        harness.get_by_label("Run collection").click();
        harness.step();
        wait_for_run(&mut harness);
        assert_eq!(harness.state().0.cookies.rows().len(), 2);
    }

    #[test]
    fn a_missing_ca_certificate_stops_sends_runs_and_tokens() {
        let (_dir, mut app) = with_file(
            "info:\n  name: r\nhttp:\n  url: http://127.0.0.1:1\n  auth:\n    type: oauth2\n    flow: client_credentials\n    accessTokenUrl: http://127.0.0.1:1/token\n    credentials:\n      clientId: no-ca\n",
        );
        app.preferences.ca_certificate = "/no/ca.pem".into();
        app.tabs[0].editor_tab = editor::Tab::Auth;
        let mut harness = harness(app);
        let message = "The file was not found: /no/ca.pem";
        harness.get_by_label("Get token").click();
        harness.step();
        wait_for_token(&mut harness);
        harness.get_by_label(message);
        harness.state_mut().0.tabs[0].token.error = None;
        harness.get_by_label("Send").click();
        wait_for_response(&mut harness);
        harness.get_by_label(message);
        harness.state_mut().0.tabs[0].response = None;
        harness.get_by_label("Run collection").click();
        harness.step();
        wait_for_run(&mut harness);
        harness.get_by_label(message);
    }

    #[test]
    fn request_buttons_fit_in_the_window() {
        let harness = harness(shop());
        for label in ["Send", "Save", "Copy as cURL"] {
            let right = harness.get_by_label(label).rect().right();
            assert!(right <= 800.0, "{label}: {right}");
        }
    }

    #[test]
    fn import_curl_from_the_new_request_dialog() {
        let (dir, app) = with_request("http://ping");
        let mut harness = harness(app);
        harness.get_by_label("New request").click();
        harness.run();
        harness.get_by_label("Import cURL").click();
        harness.run();
        type_curl(&mut harness, "curl http://x");
        harness.state_mut().0.naming.as_mut().unwrap().name = "X".into();
        harness.run();
        harness.get_by_label("Create").click();
        harness.run();
        assert_eq!(
            file_url(&dir.path().join("x.yml")).as_deref(),
            Some("http://x")
        );
    }

    fn copied(harness: &Harness<'static, (App, Clicked)>) -> Option<String> {
        harness
            .output()
            .platform_output
            .commands
            .iter()
            .find_map(|c| match c {
                egui::OutputCommand::CopyText(text) => Some(text.clone()),
                _ => None,
            })
    }

    fn copy_curl(harness: &mut Harness<'static, (App, Clicked)>) -> Option<String> {
        harness.get_by_label("Copy as cURL").click();
        for _ in 0..5 {
            harness.step();
            if let Some(text) = copied(harness) {
                harness.run();
                return Some(text);
            }
        }
        None
    }

    #[test]
    fn copy_as_curl_keeps_secrets_out() {
        let store = MemoryStore::default();
        let (dir, _) = with_secret(store.clone());
        store
            .set(&secret_key(dir.path(), "local", "token"), "s3cret")
            .unwrap();
        fs::write(
            dir.path().join("r.yml"),
            "info:\n  name: r\nhttp:\n  url: \"{{host}}/?t={{token}}\"\n",
        )
        .unwrap();
        let mut app = App::with_store(Box::new(store));
        app.open(dir.path());
        app.select(dir.path().join("r.yml"));
        app.environment = Some("local".into());
        let mut harness = harness(app);
        let text = copy_curl(&mut harness).unwrap();
        assert!(text.contains("'http://h/?t={{token}}'"), "{text}");
        assert!(!text.contains("s3cret"), "{text}");
        harness.get_by_label("Copied. Replace {{token}} before you run the command.");
    }

    #[test]
    fn copy_as_curl_names_a_missing_signature() {
        for (auth, notice) in [
            ("akamai-edgegrid", "Copied without the EdgeGrid signature."),
            ("oauth1", "Copied without the OAuth 1 signature."),
            (
                "awsv4, profileName: dev",
                "Copied without the AWS signature, because the keys are in a profile.",
            ),
            ("awsv4, profileName: ''", "Copied."),
        ] {
            let (_dir, app) = with_request(&format!("http://ping\n  auth: {{type: {auth}}}"));
            let mut harness = harness(app);
            assert!(!copy_curl(&mut harness).unwrap().contains("aws"));
            harness.get_by_label(notice);
        }
    }

    #[test]
    fn copy_as_curl_names_a_missing_wsse_header() {
        let (_dir, app) = with_request("http://ping\n  auth: {type: wsse, username: u}");
        let mut harness = harness(app);
        let text = copy_curl(&mut harness).unwrap();
        assert!(!text.to_lowercase().contains("wsse"), "{text}");
        harness.get_by_label("Copied without the WSSE header.");
    }

    #[test]
    fn copy_as_curl_shows_errors_and_plain_copies() {
        let (_dir, app) = with_request("http://ping");
        let mut harness = harness(app);
        assert!(
            copy_curl(&mut harness)
                .unwrap()
                .starts_with("curl http://ping/")
        );
        harness.get_by_label("Copied.");
        harness.state_mut().0.tabs[0]
            .edit
            .http
            .as_mut()
            .unwrap()
            .url = Some(String::new());
        harness.run();
        assert_eq!(copy_curl(&mut harness), None);
        harness.get_by_label("The URL is empty.");
    }

    #[test]
    fn create_error_is_shown() {
        let (dir, mut app) = with_request("http://ping");
        app.tabs[0].path = dir.path().join("gone/ping.yml");
        app.create(&NewKind::Request, "X");
        assert!(app.error.as_deref().unwrap().starts_with("cannot write"));
        app.collection = None;
        app.error = None;
        app.create(&NewKind::Folder, "X");
        assert!(app.error.is_none());
    }

    #[test]
    fn command_s_saves_and_command_enter_sends() {
        let server = MockServer::start();
        let mock = server.mock(|when, then| {
            when.path("/k");
            then.status(200);
        });
        let (dir, app) = with_request(&server.base_url());
        let mut harness = harness(app);
        type_url(&mut harness, "/k");
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
        harness.run();
        assert_eq!(
            file_url(&dir.path().join("ping.yml")),
            Some(format!("{}/k", server.base_url()))
        );
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Enter);
        wait_for_response(&mut harness);
        mock.assert();
    }

    fn with_file(content: &str) -> (tempfile::TempDir, App) {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("opencollection.yml"), "info:\n  name: T\n").unwrap();
        fs::write(dir.path().join("r.yml"), content).unwrap();
        let mut app = opened(dir.path());
        app.select(dir.path().join("r.yml"));
        (dir, app)
    }

    fn pick(harness: &mut Harness<'static, (App, Clicked)>, combo: &str, option: &str) {
        harness.get_by_label(combo).click();
        harness.run();
        harness.get_by_label(option).click();
        harness.run();
    }

    fn shop() -> App {
        let mut app = opened(&fixture("bruno-env"));
        app.select(fixture("bruno-env/users/get-user.yml"));
        app
    }

    fn with_secret(store: MemoryStore) -> (tempfile::TempDir, App) {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("opencollection.yml"), "info:\n  name: T\n").unwrap();
        fs::create_dir(dir.path().join("environments")).unwrap();
        fs::write(
            dir.path().join("environments/local.yml"),
            "name: local\nvariables:\n  - name: host\n    value: http://h\n  - secret: true\n    name: token\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("r.yml"),
            "info:\n  name: r\nhttp:\n  url: \"{{host}}/{{token}}\"\n",
        )
        .unwrap();
        let mut app = App::with_store(Box::new(store));
        app.open(dir.path());
        app.environment = Some("local".into());
        app.select(dir.path().join("r.yml"));
        (dir, app)
    }

    #[test]
    fn secret_values_load_from_the_store() {
        let store = MemoryStore::default();
        let (dir, app) = with_secret(store.clone());
        store
            .set(&secret_key(dir.path(), "local", "token"), "s3cret")
            .unwrap();
        let mut app = app;
        app.open(dir.path());
        app.environment = Some("local".into());
        app.select(dir.path().join("r.yml"));
        let harness = harness(app);
        assert!(
            harness
                .query_by_label_contains("Missing variables")
                .is_none()
        );
    }

    #[test]
    fn missing_secret_links_to_the_editor() {
        let (_dir, app) = with_secret(MemoryStore::default());
        let mut harness = harness(app);
        harness.get_by_label("Missing variables: token. Tern sends them as {{name}}.");
        harness.get_by_label("Edit secrets").click();
        harness.run();
        harness.get_by_label("Environment: local");
    }

    #[test]
    fn edit_environment_saves_the_file_and_the_store() {
        let store = MemoryStore::default();
        let (dir, app) = with_secret(store.clone());
        let mut harness = harness(app);
        harness.get_by_label("Environments").click();
        harness.run();
        let value = harness
            .get_all_by_label("Variable value")
            .filter(|n| n.accesskit_node().role() != Role::Label)
            .nth(1)
            .unwrap();
        value.focus();
        harness.run();
        harness
            .get_all_by_label("Variable value")
            .filter(|n| n.accesskit_node().role() != Role::Label)
            .nth(1)
            .unwrap()
            .type_text("s3cret");
        harness.run();
        harness.get_by_label("Save environment").click();
        harness.run();
        let file = fs::read_to_string(dir.path().join("environments/local.yml")).unwrap();
        assert!(!file.contains("s3cret"), "{file}");
        assert_eq!(
            store
                .get(&secret_key(dir.path(), "local", "token"))
                .as_deref(),
            Some("s3cret")
        );
        assert!(
            harness
                .query_by_label_contains("Missing variables")
                .is_none()
        );
        harness.get_by_label("Environment: local");
        harness.get_by_label("Close").click();
        harness.run();
        assert!(harness.query_by_label("Environment: local").is_none());
    }

    #[test]
    fn environment_save_error_is_shown() {
        struct Broken;
        impl SecretStore for Broken {
            fn get(&self, _: &str) -> Option<String> {
                Some("x".into())
            }
            fn set(&self, _: &str, _: &str) -> Result<(), String> {
                Err("keychain is locked".into())
            }
            fn delete(&self, _: &str) -> Result<(), String> {
                Ok(())
            }
        }
        assert_eq!(Broken.delete("k"), Ok(()));
        let (dir, _) = with_secret(MemoryStore::default());
        let mut app = App::with_store(Box::new(Broken));
        app.open(dir.path());
        app.environment = Some("local".into());
        let mut harness = harness(app);
        harness.get_by_label("Environments").click();
        harness.run();
        harness.get_by_label("Save environment").click();
        harness.run();
        harness.get_by_label("cannot save a secret value: keychain is locked");
    }

    #[test]
    fn runtime_variables_come_first_and_can_be_cleared() {
        let (dir, mut app) = with_secret(MemoryStore::default());
        app.runtime.insert("host".into(), "http://runtime".into());
        assert_eq!(
            app.variables().get("host").map(String::as_str),
            Some("http://runtime")
        );
        let mut harness = harness(app);
        harness.get_by_label("Runtime variables (1)").click();
        harness.run();
        harness.get_by_label("host = http://runtime");
        harness.get_by_label("Clear runtime variables").click();
        harness.run();
        assert!(harness.state().0.runtime.is_empty());
        harness.get_by_label("Scripts set runtime variables. They are kept until Tern closes.");
        harness.state_mut().0.runtime.insert("a".into(), "b".into());
        harness.state_mut().0.open(dir.path());
        assert_eq!(harness.state().0.runtime.len(), 1);
    }

    fn chain(server: &MockServer, store: MemoryStore) -> (tempfile::TempDir, App) {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "opencollection.yml",
            "login.yml",
            "profile.yml",
            "orders/folder.yml",
            "orders/list.yml",
            "environments/local.yml",
        ] {
            let target = dir.path().join(name);
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::copy(fixture("chain").join(name), target).unwrap();
        }
        store
            .set(&secret_key(dir.path(), "local", "password"), "pw")
            .unwrap();
        let mut app = App::with_store(Box::new(store));
        app.open(dir.path());
        app.environment = Some("local".into());
        app.runtime
            .insert("baseUrl".into(), server.base_url().into());
        (dir, app)
    }

    struct ChainServer {
        server: &'static MockServer,
        login: httpmock::Mock<'static>,
        profile: httpmock::Mock<'static>,
        token: httpmock::Mock<'static>,
        orders: httpmock::Mock<'static>,
    }

    fn chain_server() -> ChainServer {
        let server = Box::leak(Box::new(MockServer::start()));
        let login = server.mock(|when, then| {
            when.method(POST)
                .path("/login")
                .header("x-client", "tern")
                .json_body(serde_json::json!({"password": "pw"}));
            then.status(200)
                .header("content-type", "application/json")
                .body(r#"{"token":"t1"}"#);
        });
        let profile = server.mock(|when, then| {
            when.path("/profile").header("authorization", "Bearer t1");
            then.status(200).body("{}");
        });
        let token = server.mock(|when, then| {
            when.method(POST)
                .path("/token")
                .header("authorization", "Basic dGVybjpwdw==")
                .body_includes("grant_type=client_credentials")
                .body_includes("scope=orders");
            then.status(200)
                .body(r#"{"access_token":"o1","expires_in":3600}"#);
        });
        let orders = server.mock(|when, then| {
            when.path("/orders").header("authorization", "Bearer o1");
            then.status(200).body("[]");
        });
        ChainServer {
            server,
            login,
            profile,
            token,
            orders,
        }
    }

    #[test]
    fn chain_works_in_the_window() {
        let ChainServer {
            server,
            login,
            profile,
            token,
            orders,
        } = chain_server();
        let (dir, mut app) = chain(server, MemoryStore::default());
        app.select(dir.path().join("login.yml"));
        let mut harness = harness(app);
        harness.get_by_label("Send").click();
        wait_for_response(&mut harness);
        login.assert();
        assert_eq!(
            harness
                .state()
                .0
                .runtime
                .get("token")
                .and_then(|v| v.as_str()),
            Some("t1")
        );
        harness.get_by_label("Console").click();
        harness.run();
        harness.get_by_label("login status 200");
        harness.state_mut().0.select(dir.path().join("profile.yml"));
        harness.run();
        harness.get_by_label("Send").click();
        wait_for_response(&mut harness);
        profile.assert();
        harness
            .state_mut()
            .0
            .select(dir.path().join("orders/list.yml"));
        harness.run();
        harness.get_by_label("Send").click();
        wait_for_response(&mut harness);
        token.assert();
        orders.assert();
    }

    #[test]
    fn chain_works_in_the_runner() {
        let ChainServer {
            server,
            login,
            profile,
            token,
            orders,
        } = chain_server();
        let (_dir, app) = chain(server, MemoryStore::default());
        let mut harness = harness(app);
        harness.get_by_label("Run collection").click();
        harness.step();
        wait_for_run(&mut harness);
        login.assert();
        profile.assert();
        token.assert();
        orders.assert();
        let runner = harness.state().0.runner.as_ref().unwrap();
        assert_eq!(
            runner
                .rows
                .iter()
                .map(|r| r.status.as_str())
                .collect::<Vec<_>>(),
            ["200 OK", "200 OK", "200 OK"]
        );
        assert_eq!(
            harness
                .state()
                .0
                .runtime
                .get("token")
                .and_then(|v| v.as_str()),
            Some("t1")
        );
    }

    fn wait_for_token(harness: &mut Harness<'static, (App, Clicked)>) {
        wait_until(harness, |app| app.tabs[0].token.receiver.is_none());
    }

    fn orders_auth_tab(server: &'static MockServer) -> Harness<'static, (App, Clicked)> {
        let (dir, mut app) = chain(server, MemoryStore::default());
        app.select(dir.path().join("orders/list.yml"));
        app.tabs[0].editor_tab = editor::Tab::Auth;
        std::mem::forget(dir);
        harness(app)
    }

    #[test]
    fn token_can_be_fetched_and_cleared() {
        let chain = chain_server();
        let mut harness = orders_auth_tab(chain.server);
        harness.get_by_label("Inherited from folder Orders: OAuth 2.");
        harness.get_by_label("Token: none");
        harness.get_by_label("Get token").click();
        harness.step();
        wait_for_token(&mut harness);
        chain.token.assert();
        harness.get_by_label("Token: valid");
        harness.get_by_label("Clear token").click();
        harness.run();
        harness.get_by_label("Token: none");
    }

    fn browser_flow(base: &str) -> (tempfile::TempDir, u16, Harness<'static, (App, Clicked)>) {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let (dir, mut app) = with_file(&format!(
            "info:\n  name: r\nhttp:\n  url: {base}/me\n  auth:\n    type: oauth2\n    flow: authorization_code\n    authorizationUrl: http://auth.test/authorize\n    accessTokenUrl: {base}/token\n    callbackUrl: http://127.0.0.1:{port}/callback\n    state: fixed\n    credentials:\n      clientId: window-{port}\n"
        ));
        app.tabs[0].editor_tab = editor::Tab::Auth;
        (dir, port, harness(app))
    }

    fn opened_url(harness: &mut Harness<'static, (App, Clicked)>) -> String {
        for _ in 0..5 {
            harness.step();
            let commands = &harness.output().platform_output.commands;
            if let Some(egui::OutputCommand::OpenUrl(open)) = commands.first() {
                return open.url.clone();
            }
        }
        panic!("no address was opened");
    }

    #[test]
    fn get_token_opens_the_browser() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.path("/token");
            then.status(200).body("{\"access_token\":\"t\"}");
        });
        let (_dir, port, mut harness) = browser_flow(&server.base_url());
        harness.get_by_label("Get token").click();
        let url = opened_url(&mut harness);
        assert!(url.starts_with("http://auth.test/authorize?response_type=code"));
        harness.step();
        harness.get_by_label("Sign in with the browser.");
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        std::io::Write::write_all(
            &mut stream,
            b"GET /callback?state=fixed&code=c HTTP/1.1\r\n\r\n",
        )
        .unwrap();
        wait_for_token(&mut harness);
        harness.get_by_label("Token: valid");
        assert!(harness.query_by_label("Cancel").is_none());
    }

    #[test]
    fn get_token_with_the_implicit_flow() {
        let (_dir, port, mut harness) = browser_flow("http://127.0.0.1:1");
        let auth = &mut harness.state_mut().0.tabs[0]
            .edit
            .http
            .as_mut()
            .unwrap()
            .auth;
        let Some(AuthField::Known(collection::Auth::Oauth2(config))) = auth else {
            panic!("not oauth2");
        };
        config.flow = collection::OAuth2Flow::Implicit;
        harness.run();
        harness.get_by_label("Get token").click();
        let url = opened_url(&mut harness);
        assert!(url.starts_with("http://auth.test/authorize?response_type=token"));
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        std::io::Write::write_all(
            &mut stream,
            b"GET /callback?fragment&state=fixed&access_token=t HTTP/1.1\r\n\r\n",
        )
        .unwrap();
        wait_for_token(&mut harness);
        harness.get_by_label("Token: valid");
    }

    #[test]
    fn the_browser_sign_in_can_be_cancelled() {
        let (_dir, port, mut harness) = browser_flow("http://127.0.0.1:1");
        harness.get_by_label("Get token").click();
        opened_url(&mut harness);
        harness.step();
        harness.get_by_label("Cancel").click();
        harness.step();
        wait_for_token(&mut harness);
        harness.get_by_label("OAuth 2: You stopped the sign-in.");
        harness.get_by_label("Get token").click();
        opened_url(&mut harness);
        harness.state_mut().0.tabs.clear();
        for _ in 0..200 {
            if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("the port is still in use");
    }

    #[test]
    fn a_wrong_callback_url_opens_no_browser() {
        let (_dir, _, mut harness) = browser_flow("http://127.0.0.1:1");
        let app = &mut harness.state_mut().0;
        let auth = &mut app.tabs[0].edit.http.as_mut().unwrap().auth;
        let Some(AuthField::Known(collection::Auth::Oauth2(config))) = auth else {
            panic!("not oauth2");
        };
        config.callback_url = None;
        harness.run();
        harness.get_by_label("Get token").click();
        harness.run();
        harness.get_by_label_contains("Tern needs a local callback URL");
        assert!(harness.state().0.tabs[0].token.receiver.is_none());
    }

    #[test]
    fn token_error_is_shown() {
        let server = Box::leak(Box::new(MockServer::start()));
        let mut harness = orders_auth_tab(server);
        harness.get_by_label("Get token").click();
        harness.step();
        wait_for_token(&mut harness);
        harness.get_by_label_contains("OAuth 2: The token request failed with status 404");
    }

    #[test]
    fn token_labels() {
        assert_eq!(token_label(TokenState::Missing), "Token: none");
        assert_eq!(token_label(TokenState::Valid), "Token: valid");
        assert_eq!(token_label(TokenState::Expired), "Token: expired");
    }

    #[test]
    fn set_env_var_saves_the_file_and_the_store() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.any_request();
            then.status(200);
        });
        let store = MemoryStore::default();
        let (dir, mut app) = with_secret(store.clone());
        fs::write(
            dir.path().join("r.yml"),
            format!(
                "info:\n  name: r\nhttp:\n  url: {}\nruntime:\n  scripts:\n    - type: after-response\n      code: bru.setEnvVar(\"lastId\", \"5\"); bru.setEnvVar(\"token\", \"new\"); bru.setEnvVar(\"host\", \"http://h2\");\n",
                server.base_url()
            ),
        )
        .unwrap();
        app.open(dir.path());
        app.environment = Some("local".into());
        app.select(dir.path().join("r.yml"));
        let mut harness = harness(app);
        harness.get_by_label("Send").click();
        wait_for_response(&mut harness);
        let file = fs::read_to_string(dir.path().join("environments/local.yml")).unwrap();
        assert!(
            file.contains("lastId") && file.contains("http://h2"),
            "{file}"
        );
        assert!(!file.contains("new"), "{file}");
        assert_eq!(
            store
                .get(&secret_key(dir.path(), "local", "token"))
                .as_deref(),
            Some("new")
        );
        assert!(harness.state().0.error.is_none());
    }

    #[test]
    fn scripts_change_and_delete_variables_of_each_level() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.any_request();
            then.status(200);
        });
        let (dir, mut app) = with_secret(MemoryStore::default());
        let request = format!(
            "info:\n  name: r\nhttp:\n  url: {}\nruntime:\n  scripts:\n    - type: after-response\n      code: bru.setCollectionVar(\"size\", 5); bru.deleteEnvVar(\"host\"); bru.deleteVar(\"old\"); bru.setVar(\"list\", [1]);\n",
            server.base_url()
        );
        fs::write(dir.path().join("r.yml"), request).unwrap();
        app.open(dir.path());
        app.environment = Some("local".into());
        app.runtime.insert("old".into(), "x".into());
        app.select(dir.path().join("r.yml"));
        let mut harness = harness(app);
        harness.get_by_label("Send").click();
        wait_for_response(&mut harness);
        let app = &harness.state().0;
        assert_eq!(app.variables()["size"], "5");
        assert_eq!(app.variables()["list"], "[1]");
        assert!(!app.runtime.contains_key("old"));
        let read = |name: &str| fs::read_to_string(dir.path().join(name)).unwrap();
        assert!(read("opencollection.yml").contains("type: number"));
        assert!(!read("environments/local.yml").contains("host"));
        harness.get_by_label("Runtime variables (1)").click();
        harness.run();
        harness.get_by_label("list = [1]");
        fs::remove_dir_all(dir.path()).unwrap();
        harness.state_mut().0.apply_changes(Changes {
            collection: [("a".into(), None)].into(),
            ..Default::default()
        });
        assert!(harness.state().0.error.is_some());
    }

    #[test]
    fn a_script_keeps_an_inherited_secret() {
        let store = MemoryStore::default();
        let (dir, mut app) = with_secret(store.clone());
        let child = dir.path().join("environments/child.yml");
        fs::write(&child, "name: child\nextends: local\n").unwrap();
        fs::write(
            dir.path().join("environments/lost.yml"),
            "name: lost\nextends: gone\n",
        )
        .unwrap();
        app.open(dir.path());
        app.environment = Some("child".into());
        app.select(dir.path().join("r.yml"));
        let mut harness = harness(app);
        harness.get_by_label("Missing variables: token. Tern sends them as {{name}}.");
        harness.get_by_label("Edit secrets").click();
        harness.run();
        harness.get_by_label("Environment: local");
        harness.state_mut().0.env_manager = None;
        harness.state_mut().0.apply_changes(Changes {
            environment: [
                ("token".into(), Some("s3cret".into())),
                ("host".into(), Some("http://h2".into())),
            ]
            .into(),
            ..Default::default()
        });
        harness.run();
        let file = fs::read_to_string(&child).unwrap();
        assert!(file.contains("http://h2"), "{file}");
        assert!(!file.contains("s3cret"), "{file}");
        assert_eq!(
            store
                .get(&secret_key(dir.path(), "child", "token"))
                .as_deref(),
            Some("s3cret")
        );
        assert_eq!(harness.state().0.variables()["token"], "s3cret".to_string());
        harness.get_by_label("Environments").click();
        harness.run();
        harness.get_by_label("The variables of the environment local also apply.");
        harness.state_mut().0.env_manager = None;
        harness.state_mut().0.environment = Some("lost".into());
        harness.run();
        harness.get_by_label("The parent environment \"gone\" was not found.");
    }

    #[test]
    fn env_changes_without_environment_or_with_store_error() {
        let (_dir, mut app) = with_secret(MemoryStore::default());
        app.environment = None;
        app.apply_changes(Changes {
            environment: [("a".into(), Some("b".into()))].into(),
            ..Default::default()
        });
        assert!(app.error.is_none());
        struct Broken;
        impl SecretStore for Broken {
            fn get(&self, _: &str) -> Option<String> {
                None
            }
            fn set(&self, _: &str, _: &str) -> Result<(), String> {
                Err("locked".into())
            }
            fn delete(&self, _: &str) -> Result<(), String> {
                Ok(())
            }
        }
        assert_eq!(Broken.delete("k"), Ok(()));
        let (dir, _) = with_secret(MemoryStore::default());
        let mut app = App::with_store(Box::new(Broken));
        app.open(dir.path());
        app.environment = Some("local".into());
        app.apply_changes(Changes {
            environment: [("token".into(), Some("x".into()))].into(),
            ..Default::default()
        });
        assert_eq!(
            app.error.as_deref(),
            Some("cannot save a secret value: locked")
        );
        let mut app = App::default();
        app.apply_changes(Changes {
            runtime: [("a".into(), Some("b".into()))].into(),
            ..Default::default()
        });
        assert_eq!(app.runtime.get("a").and_then(|v| v.as_str()), Some("b"));
    }

    #[test]
    fn environment_selector_lists_environments() {
        let mut harness = harness(shop());
        assert_eq!(
            harness.get_by_label("Environment").value().as_deref(),
            Some("No environment")
        );
        pick(&mut harness, "Environment", "production");
        assert_eq!(harness.state().0.environment.as_deref(), Some("production"));
        pick(&mut harness, "Environment", "No environment");
        assert_eq!(harness.state().0.environment, None);
    }

    #[test]
    fn inherited_headers_are_shown() {
        let (dir, _) = with_file(
            "info:\n  name: r\nhttp:\n  url: http://x\n  headers:\n    - name: X-A\n      value: own\nruntime:\n  actions:\n    - type: set-variable\n",
        );
        fs::write(
            dir.path().join("opencollection.yml"),
            "info:\n  name: c\nrequest:\n  headers:\n    - name: x-a\n      value: one\n    - name: x-b\n      value: \"{{gone}}\"\n",
        )
        .unwrap();
        let mut app = App::default();
        app.open(dir.path());
        app.select(dir.path().join("r.yml"));
        let mut harness = harness(app);
        harness.get_by_label("Missing variables: gone. Tern sends them as {{name}}.");
        harness.get_by_label("Tern does not use these parts of the request: actions.");
        harness.get_by_label("Headers").click();
        harness.run();
        harness.get_by_label("Inherited headers");
        harness.get_by_label("x-a");
        harness.get_by_label("From the collection. The request replaces it.");
        harness.get_by_label("x-b");
        harness.get_by_label("From the collection.");
    }

    fn in_folder() -> (tempfile::TempDir, Harness<'static, (App, Clicked)>) {
        let (dir, _) = with_file("info:\n  name: r\nhttp:\n  url: http://x\n");
        fs::create_dir(dir.path().join("users")).unwrap();
        let path = dir.path().join("users/list.yml");
        fs::write(&path, "info:\n  name: list\nhttp:\n  url: http://x\n").unwrap();
        let mut app = opened(dir.path());
        app.select(path);
        (dir, harness(app))
    }

    fn add_header(harness: &mut Harness<'static, (App, Clicked)>, name: &str) {
        harness.get_by_label("Add header").click();
        harness.run();
        harness
            .get_by_role_and_label(Role::TextInput, "Name")
            .focus();
        harness.run();
        harness
            .get_by_role_and_label(Role::TextInput, "Name")
            .type_text(name);
        harness.run();
    }

    fn tree_menu(harness: &mut Harness<'static, (App, Clicked)>, item: &str, labels: &[&str]) {
        let nodes = harness.get_all_by_label(item);
        let left = nodes.min_by(|a, b| a.rect().left().total_cmp(&b.rect().left()));
        left.unwrap().click_secondary();
        harness.run();
        for label in labels {
            harness.get_by_label_contains(label).click();
            harness.run();
        }
    }

    #[test]
    fn the_tree_can_be_filtered() {
        let (_dir, mut harness) = in_folder();
        let app = &mut harness.state_mut().0;
        app.tabs.clear();
        let collection = app.collection.as_mut().unwrap();
        for item in &mut collection.items {
            if let collection::ItemKind::Request(file) = &mut item.kind {
                let http = file.http.as_mut().unwrap();
                http.method = Some("PATCH".into());
                http.url = Some("http://shop.test".into());
            }
        }
        harness.run();
        harness.get_by_label("users").click();
        harness.run();
        for (filter, shown) in [
            ("", vec!["r", "users"]),
            ("LIST", vec!["users", "list"]),
            ("user", vec!["users", "list"]),
            ("patch", vec!["r"]),
            ("Shop.", vec!["r"]),
            ("zzz", vec!["No request matches."]),
            ("", vec!["r", "users"]),
        ] {
            harness.state_mut().0.filter = filter.into();
            harness.run();
            for label in ["r", "users", "list", "No request matches."] {
                let found = harness.query_by_label(label).is_some();
                assert_eq!(found, shown.contains(&label), "{filter}: {label}");
            }
        }
        harness.get_by_label("Filter requests").focus();
        harness.run();
        harness.get_by_label("Filter requests").type_text("list");
        harness.run();
        assert_eq!(harness.state().0.filter, "list");
        harness.get_by_label("Clear").click();
        harness.run();
        assert_eq!(harness.state().0.filter, "");
    }

    #[test]
    fn the_tree_menu_duplicates_and_moves() {
        let (dir, mut harness) = in_folder();
        tree_menu(&mut harness, "r", &["Duplicate"]);
        assert_eq!(harness.state().0.tab().unwrap().name(), "r copy");
        assert!(dir.path().join("r-copy.yml").exists());
        let order = |harness: &Harness<'static, (App, Clicked)>| {
            let items = &harness.state().0.collection.as_ref().unwrap().items;
            let names: Vec<_> = items.iter().map(|item| item.name.clone()).collect();
            names.join(" ")
        };
        assert_eq!(order(&harness), "users r copy r");
        tree_menu(&mut harness, "r copy", &["Move down"]);
        assert_eq!(order(&harness), "users r r copy");
        tree_menu(&mut harness, "r copy", &["Move up"]);
        assert_eq!(order(&harness), "users r copy r");
        tree_menu(&mut harness, "list", &["Move to"]);
        harness.get_by_role_and_label(Role::Button, "T").click();
        harness.run();
        assert!(dir.path().join("list.yml").exists());
        assert_eq!(harness.state().0.error, None);
    }

    #[test]
    fn tabs_follow_a_move() {
        let (dir, mut harness) = in_folder();
        let root = dir.path().to_path_buf();
        let app = &mut harness.state_mut().0;
        app.select(root.join("r.yml"));
        app.tabs[0].edit.other.insert("docs".into(), "new".into());
        app.shift(&root.join("users"), false);
        app.move_to(&root.join("users/list.yml"), &root);
        assert_eq!(app.tabs[0].path, root.join("list.yml"));
        assert!(app.dirty(0));
        assert!(!app.dirty(1));
        assert_eq!(app.tabs[0].edit.other["docs"], "new");
        fs::create_dir(root.join("other")).unwrap();
        app.move_to(&root.join("r.yml"), &root.join("other"));
        app.move_to(&root.join("other"), &root.join("users"));
        assert_eq!(app.tabs[1].path, root.join("users/other/r.yml"));
        assert!(!app.dirty(1));
        assert_eq!(app.error, None);
    }

    #[test]
    fn a_move_keeps_the_info_of_open_tabs() {
        let (dir, _) = with_file("info: {name: r, tags: [a]}\nhttp: {url: x}\n");
        let root = dir.path();
        fs::write(root.join("plain.yml"), "http: {url: x}\n").unwrap();
        let mut app = opened(root);
        app.select(root.join("r.yml"));
        app.select(root.join("plain.yml"));
        app.shift(&root.join("r.yml"), false);
        assert!(!app.dirty(0) && !app.dirty(1));
        assert!(app.tabs[1].edit.info.is_some());
        fs::write(root.join("r.yml"), "info: [").unwrap();
        app.relocate(root, root);
        let info = app.tabs[0].edit.info.as_ref().unwrap();
        assert_eq!(info.name.as_deref(), Some("r"));
        assert!(info.other.contains_key("tags"));
    }

    #[test]
    fn move_and_duplicate_errors_are_shown() {
        let (dir, mut harness) = in_folder();
        let root = dir.path().to_path_buf();
        let app = &mut harness.state_mut().0;
        app.move_to(&root.join("users"), &root.join("users"));
        assert!(app.error.take().is_some());
        app.duplicate(&root.join("gone.yml"), "gone");
        assert!(app.error.take().is_some());
        fs::write(root.join("z.yml"), "info: {name: z}\n").unwrap();
        app.reload();
        fs::write(root.join("r.yml"), "info: [").unwrap();
        app.shift(&root.join("r.yml"), true);
        assert!(app.error.take().is_some());
        let mut empty = App::default();
        empty.shift(&root, true);
        empty.relocate(&root, &root);
        assert_eq!(empty.error, None);
    }

    #[test]
    fn folder_settings_apply_to_requests() {
        let (dir, mut harness) = in_folder();
        harness.get_by_label("users").click_secondary();
        harness.run();
        let buttons = harness.get_all_by_role_and_label(Role::Button, "Settings");
        let menu = buttons.min_by(|a, b| a.rect().left().total_cmp(&b.rect().left()));
        menu.unwrap().click();
        harness.run();
        harness.get_by_label("Settings of the folder users");
        add_header(&mut harness, "X-Team");
        harness.get_by_label("Save settings").click();
        harness.run();
        assert!(harness.state().0.item_settings.is_none());
        assert!(dir.path().join("users/folder.yml").exists());
        harness.get_by_label("Headers").click();
        harness.run();
        harness.get_by_label("X-Team");
        harness.get_by_label("From folder users.");
    }

    #[test]
    fn command_s_saves_the_settings() {
        let (dir, mut harness) = in_folder();
        harness.state_mut().0.tabs[0].edit.http = None;
        harness.get_by_label("Collection settings").click();
        harness.run();
        add_header(&mut harness, "X-All");
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Enter);
        harness.run();
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
        harness.run();
        let app = &harness.state().0;
        assert!(app.item_settings.is_none());
        assert!(app.dirty(0));
        assert!(app.tabs[0].response.is_none() && app.tabs[0].in_flight.is_none());
        let text = fs::read_to_string(dir.path().join("opencollection.yml")).unwrap();
        assert!(text.contains("X-All"), "{text}");
        for label in ["Collection settings", "Close"] {
            harness.get_by_label(label).click();
            harness.run();
        }
        assert!(harness.state().0.item_settings.is_none());
    }

    #[test]
    fn settings_of_a_broken_file_show_an_error() {
        let (dir, mut harness) = in_folder();
        fs::write(dir.path().join("opencollection.yml"), "info: [").unwrap();
        harness.get_by_label("Collection settings").click();
        harness.run();
        let app = &harness.state().0;
        assert!(app.item_settings.is_none());
        assert!(app.error.as_ref().unwrap().contains("opencollection.yml"));
    }

    #[test]
    fn missing_variables_are_named() {
        let mut harness = harness(shop());
        harness
            .get_by_label("Missing variables: limit, region, token. Tern sends them as {{name}}.");
        pick(&mut harness, "Environment", "production");
        harness.get_by_label("Missing variables: token. Tern sends them as {{name}}.");
        let (_dir, app) = with_file("info:\n  name: r\nhttp:\n  url: http://x\n");
        assert!(
            self::harness(app)
                .query_by_label_contains("Missing variables")
                .is_none()
        );
    }

    #[test]
    fn open_keeps_environment_only_when_it_exists() {
        let mut app = shop();
        app.environment = Some("local".into());
        app.open(&fixture("bruno-env"));
        assert_eq!(app.environment.as_deref(), Some("local"));
        app.open(&fixture("minimal"));
        assert_eq!(app.environment, None);
        assert!(app.variables().is_empty());
    }

    #[test]
    fn send_uses_selected_environment() {
        let server = MockServer::start();
        let mock = server.mock(|when, then| {
            when.path("/v1/users/request-user")
                .header("authorization", "Bearer t0k");
            then.status(200);
        });
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("shop");
        fs::create_dir_all(root.join("environments")).unwrap();
        for name in [
            "opencollection.yml",
            "users/folder.yml",
            "users/get-user.yml",
        ] {
            let target = root.join(name);
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::copy(fixture("bruno-env").join(name), target).unwrap();
        }
        fs::write(
            root.join("environments/mock.yml"),
            format!(
                "name: mock\nvariables:\n  - name: baseUrl\n    value: {}\n  - name: token\n    value: t0k\n",
                server.base_url()
            ),
        )
        .unwrap();
        let mut app = opened(&root);
        app.select(root.join("users/get-user.yml"));
        let mut harness = harness(app);
        pick(&mut harness, "Environment", "mock");
        harness.get_by_label("Send").click();
        wait_for_response(&mut harness);
        mock.assert();
    }

    fn menu(harness: &mut Harness<'static, (App, Clicked)>, item: &str, entry: &str) {
        harness.get_by_label(item).click_secondary();
        harness.run();
        harness.get_by_label(entry).click();
        harness.run();
    }

    fn folder_collection() -> (tempfile::TempDir, App) {
        let (dir, mut app) = with_request("http://ping");
        let users = dir.path().join("users");
        fs::create_dir(&users).unwrap();
        fs::write(users.join("folder.yml"), "info:\n  name: Users\n  seq: 3\n").unwrap();
        fs::write(users.join("list.yml"), "info:\n  name: List\n").unwrap();
        app.open(dir.path());
        app.select(dir.path().join("ping.yml"));
        app.select(users.join("list.yml"));
        (dir, app)
    }

    #[test]
    fn rename_request_from_the_tree_moves_its_tab() {
        let (dir, app) = with_request("http://ping");
        let mut harness = harness(app);
        type_url(&mut harness, "/a");
        menu(&mut harness, "ping", "Rename");
        harness.get_by_label("New name");
        harness.get_by_label("Name").focus();
        harness.run();
        harness.get_by_label("Name").type_text("er");
        harness.run();
        harness.get_by_label("Rename").click();
        harness.run();
        let new = dir.path().join("pinger.yml");
        assert!(new.exists());
        assert!(!dir.path().join("ping.yml").exists());
        let app = &harness.state().0;
        assert_eq!(app.selected(), Some(new.as_path()));
        assert_eq!(app.tabs[0].name(), "pinger");
        assert!(app.dirty(0));
        harness.get_by_label("Tab: pinger •");
        harness.get_by_label("pinger");
    }

    #[test]
    fn rename_folder_moves_the_tabs_inside() {
        let (dir, mut app) = folder_collection();
        app.rename(&dir.path().join("users"), "Members");
        let new = dir.path().join("members/list.yml");
        assert_eq!(app.tabs[1].path, new);
        assert_eq!(app.tabs[0].path, dir.path().join("ping.yml"));
        assert!(!app.dirty(1));
        let harness = harness(app);
        harness.get_by_label("Members");
    }

    #[test]
    fn rename_error_is_shown() {
        let (dir, mut app) = with_request("http://ping");
        app.rename(&dir.path().join("missing.yml"), "X");
        assert!(app.error.as_deref().unwrap().starts_with("cannot read"));
    }

    #[test]
    fn delete_from_the_tree_asks_first_and_closes_tabs() {
        let (dir, app) = folder_collection();
        let mut harness = harness(app);
        menu(&mut harness, "Users", "Delete");
        harness.get_by_label("Delete users? You cannot undo this.");
        harness.get_by_label("Cancel").click();
        harness.run();
        assert!(dir.path().join("users").exists());
        menu(&mut harness, "Users", "Delete");
        harness.get_by_label("Delete").click();
        harness.run();
        assert!(!dir.path().join("users").exists());
        let app = &harness.state().0;
        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.selected(), Some(dir.path().join("ping.yml").as_path()));
        assert!(harness.query_by_label("Users").is_none());
    }

    #[test]
    fn delete_of_the_active_tab_selects_the_first() {
        let (dir, mut app) = folder_collection();
        app.active = 0;
        app.delete(&dir.path().join("ping.yml"));
        assert_eq!(app.active, 0);
        assert_eq!(app.tabs.len(), 1);
        app.delete(&dir.path().join("ping.yml"));
        assert!(app.error.as_deref().unwrap().starts_with("cannot write"));
    }

    #[test]
    fn reload_error_is_shown() {
        let (dir, mut app) = with_request("http://ping");
        fs::remove_file(dir.path().join("opencollection.yml")).unwrap();
        app.reload();
        assert!(app.error.as_deref().unwrap().contains("opencollection.yml"));
    }

    #[test]
    fn tab_name_falls_back_to_file_name_and_unknown_paths_open_nothing() {
        let (_dir, mut app) = with_file("http:\n  url: http://x\n");
        assert_eq!(app.tabs[0].name(), "r");
        app.select(PathBuf::from("/missing.yml"));
        assert_eq!(app.tabs.len(), 1);
        harness(app).get_by_label("Tab: r");
    }

    #[test]
    fn send_uses_request_settings_and_settings_can_be_edited() {
        let server = MockServer::start();
        server.mock(|_, then| {
            then.status(200).delay(Duration::from_millis(500));
        });
        let (dir, mut app) = with_file(&format!(
            "info:\n  name: r\nhttp:\n  url: {}\nsettings:\n  timeout: 50\n  httpVersion: http2\n",
            server.base_url()
        ));
        app.tabs[0].editor_tab = editor::Tab::Settings;
        let mut harness = harness(app);
        harness.get_by_label("Send").click();
        wait_for_response(&mut harness);
        harness.get_by_label("The request timed out.");
        harness.get_by_label("Follow redirects").click();
        harness.run();
        harness.get_by_label("Tab: r •");
        harness.get_by_label("Save").click();
        harness.run();
        let saved = collection::load_request(&dir.path().join("r.yml")).unwrap();
        let settings = saved.settings.unwrap();
        assert_eq!(settings.follow_redirects(), Some(false));
        assert_eq!(settings.timeout_ms(), Some(50));
        assert_eq!(settings.other["httpVersion"], "http2");
    }

    #[test]
    fn send_checks_assertions() {
        let server = MockServer::start();
        server.mock(|_, then| {
            then.status(200).body("{\"id\":7}");
        });
        let (_dir, app) = with_file(&format!(
            "info:\n  name: r\nhttp:\n  url: {}\nruntime:\n  assertions:\n    - expression: res.status\n      operator: eq\n      value: \"200\"\n    - expression: res.body.id\n      operator: eq\n      value: \"8\"\n",
            server.base_url()
        ));
        let mut harness = harness(app);
        harness.get_by_label("Send").click();
        wait_for_response(&mut harness);
        let tabs = harness.get_all_by_label("Tests");
        let below = tabs.max_by(|a, b| a.rect().top().total_cmp(&b.rect().top()));
        below.unwrap().click();
        harness.run();
        harness.get_by_label("1 passed, 1 failed");
        harness.get_by_label("Actual: 7");
    }

    fn wait_for_run(harness: &mut Harness<'static, (App, Clicked)>) {
        wait_until(harness, |app| {
            app.runner.as_ref().is_some_and(|r| !r.running)
        });
    }

    #[test]
    fn run_collection_and_folder_from_the_window() {
        let mut app = opened(&fixture("bruno-env"));
        app.environment = Some("local".into());
        let mut harness = harness(app);
        harness.get_by_label("Run collection").click();
        wait_for_run(&mut harness);
        harness.get_by_label("Run Shop API");
        harness.get_by_label("Close").click();
        harness.run();
        assert!(harness.state().0.runner.is_none());
        menu(&mut harness, "Legacy", "Run folder");
        wait_for_run(&mut harness);
        harness.get_by_label("Run folder Legacy");
        harness.get_by_label("Done: 1 of 1 requests");
        harness.get_by_label("Skipped: The inherited auth type oauth2 is not supported.");
    }

    #[test]
    fn run_without_a_collection_does_nothing() {
        let mut app = App::default();
        app.start_run(PathBuf::from("/x"), "Run".into(), &egui::Context::default());
        assert!(app.runner.is_none());
    }

    #[test]
    fn stop_button_ends_a_run() {
        let server = MockServer::start();
        server.mock(|_, then| {
            then.status(200).delay(Duration::from_millis(300));
        });
        let (_dir, app) = with_request(&server.base_url());
        let mut harness = harness(app);
        harness.get_by_label("Run collection").click();
        harness.run();
        harness.get_by_label("Stop").click();
        wait_for_run(&mut harness);
        harness.get_by_label_contains("Stopped: ");
    }

    #[test]
    fn inherited_auth_source_is_shown() {
        let mut app = opened(&fixture("bruno-env"));
        app.select(fixture("bruno-env/admin/stats.yml"));
        app.tabs[0].editor_tab = editor::Tab::Auth;
        let harness = harness(app);
        harness.get_by_label("Inherited from folder Admin: Basic.");
        assert!(!harness.get_by_label("Send").accesskit_node().is_disabled());
    }

    #[test]
    fn inherited_settings_sources_are_shown() {
        let mut app = opened(&fixture("bruno-env"));
        app.select(fixture("bruno-env/admin/reports/daily.yml"));
        app.tabs[0].editor_tab = editor::Tab::Settings;
        let harness = harness(app);
        harness.get_by_label("Inherited from folder Admin: Timeout 20000.");
        harness.get_by_label("Inherited from the collection: Max redirects 4.");
        assert!(
            harness
                .query_by_label_contains("Follow redirects true")
                .is_none()
        );
    }

    #[test]
    fn inherited_unsupported_auth_blocks_send() {
        let mut app = opened(&fixture("bruno-env"));
        app.select(fixture("bruno-env/legacy/old-orders.yml"));
        let harness = harness(app);
        harness.get_by_label(
            "The inherited auth type oauth2 is not supported. Tern does not send this request.",
        );
        assert!(harness.get_by_label("Send").accesskit_node().is_disabled());
    }

    #[test]
    fn a_new_graphql_request() {
        let server = MockServer::start();
        let mock = server.mock(|when, then| {
            when.method(POST)
                .body(r#"{"query":"{ a }","variables":{"n":1}}"#);
            then.status(200);
        });
        let (dir, app) = with_file("info:\n  name: r\nhttp:\n  url: x\n");
        let mut harness = harness(app);
        harness.get_by_label("New request").click();
        harness.run();
        for _ in 0..3 {
            harness.get_by_label("GraphQL request").click();
            harness.run();
        }
        assert!(harness.query_by_label("Import cURL").is_none());
        harness.state_mut().0.naming.as_mut().unwrap().name = "All users".into();
        harness.run();
        harness.get_by_label("Create").click();
        harness.run();
        harness.get_by_label("GQL");
        assert!(!harness.state().0.dirty(harness.state().0.active));
        for (label, text) in [
            ("URL", server.base_url()),
            ("Query", "{ a }".into()),
            ("Variables text", "{\"n\":1}".into()),
        ] {
            if label == "Query" {
                harness.get_by_label("Body").click();
                harness.run();
            }
            let field = harness
                .get_all_by_label(label)
                .find(|node| node.accesskit_node().is_text_input())
                .unwrap();
            field.focus();
            field.type_text(&text);
            harness.run();
        }
        harness.get_by_label("Save").click();
        harness.run();
        let path = dir.path().join("all-users.yml");
        let text = fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("graphql:") && !text.contains("http:\n"),
            "{text}"
        );
        let saved = collection::load_request(&path).unwrap();
        assert_eq!(saved, harness.state().0.tabs.last().unwrap().edit);
        harness.get_by_label("Send").click();
        harness.run_steps(3);
        wait_for_response(&mut harness);
        mock.assert();
        harness.state_mut().0.filter = "gql".into();
        harness.run();
        assert!(harness.query_by_label("r").is_none());
    }

    #[test]
    fn other_request_types_are_not_supported() {
        for (kind, label) in [
            ("grpc", "gRPC"),
            ("websocket", "WebSocket"),
            ("soap", "soap"),
        ] {
            let (_dir, app) = with_file(&format!("info:\n  name: r\n  type: {kind}\n"));
            let harness = harness(app);
            harness.get_by_label(&format!(
                "{label} requests are not supported. Tern shows them in the tree only."
            ));
            assert!(harness.query_by_label("Send").is_none());
        }
    }

    #[test]
    fn global_environments_in_the_window() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.path("/one/s3cret");
            then.status(200);
        });
        let dir = tempfile::tempdir().unwrap();
        let place = dir.path();
        let root = place.join("shop");
        for folder in [&root, &place.join("environments")] {
            fs::create_dir(folder).unwrap();
        }
        fs::write(place.join("workspace.yml"), "info:\n  name: W\n").unwrap();
        let file = place.join("environments/shared.yml");
        fs::write(&file, "name: shared\nextends: gone\nvariables:\n  - name: a\n    value: one\n  - name: key\n    secret: true\n").unwrap();
        fs::write(place.join("environments/bad.yml"), "name: [").unwrap();
        fs::write(root.join("opencollection.yml"), "info:\n  name: T\n").unwrap();
        fs::write(
            root.join("r.yml"),
            format!("info:\n  name: r\nhttp:\n  url: \"{}/{{{{a}}}}/{{{{key}}}}\"\nruntime:\n  scripts:\n    - type: after-response\n      code: bru.setGlobalEnvVar(\"a\", \"two\"); bru.setGlobalEnvVar(\"key\", \"new\");\n", server.base_url()),
        )
        .unwrap();
        let store = MemoryStore::default();
        let mut app = App::with_store(Box::new(store.clone()));
        app.open(&root);
        app.select(root.join("r.yml"));
        let mut harness = harness(app);
        harness.get_by_label("1 files could not load");
        harness.get_by_label("Missing variables: a, key. Tern sends them as {{name}}.");
        pick(&mut harness, "Select the global environment", "shared");
        harness.get_by_label("Missing variables: key. Tern sends them as {{name}}.");
        harness.get_by_label("The parent environment \"gone\" was not found.");
        let copied = copy_curl(&mut harness).unwrap();
        assert!(copied.contains("/one/{{key}}"), "{copied}");
        harness.get_by_label("Edit secrets").click();
        harness.run();
        harness.get_by_label("Environment: shared");
        harness.get_by_label("Collection environments").click();
        harness.run();
        harness.get_by_label("There is no environment yet.");
        harness.get_by_label("Global environments").click();
        harness.run();
        harness.get_by_label("Rename").click();
        harness.run();
        let name = harness
            .get_all_by_label("Environment name")
            .find(|n| n.accesskit_node().role() == Role::TextInput)
            .unwrap();
        name.type_text("2");
        harness.run();
        harness.get_by_label("Rename environment").click();
        harness.run();
        let selected = |harness: &Harness<'static, (App, Clicked)>| {
            let environment = harness.state().0.global_environment();
            environment.map(|e| (e.name.clone(), e.path.clone()))
        };
        let (name, file) = selected(&harness).unwrap();
        assert!(name != "shared" && file.exists(), "{name}");
        harness.get_by_label("Close").click();
        harness.run();

        store
            .set(&secret_key(place, &name, "key"), "s3cret")
            .unwrap();
        harness.state_mut().0.reload();
        assert_eq!(selected(&harness).unwrap().0, name);
        harness.run();
        harness.get_by_label("Send").click();
        wait_for_response(&mut harness);
        assert!(harness.state().0.error.is_none());
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.contains("two") && !text.contains("new"), "{text}");
        let saved = store.get(&secret_key(place, &name, "key"));
        assert_eq!(saved.as_deref(), Some("new"));

        fs::remove_file(&file).unwrap();
        harness.state_mut().0.reload();
        assert_eq!(selected(&harness), None);
    }

    fn small(place: &Path, name: &str, url: &str) -> PathBuf {
        let root = place.join(name);
        fs::create_dir_all(root.join("environments")).unwrap();
        fs::write(
            root.join("opencollection.yml"),
            format!("info:\n  name: {name}\n"),
        )
        .unwrap();
        for environment in ["local", &format!("only-{name}")] {
            let file = root.join(format!("environments/{environment}.yml"));
            fs::write(file, format!("name: {environment}\nvariables: []\n")).unwrap();
        }
        let code = "bru.setVar('last', req.getName()); bru.setEnvVar('seen', 'yes');";
        let request = format!(
            "info:\n  name: {name}-request\nhttp:\n  url: \"{url}\"\nruntime:\n  scripts:\n    - type: after-response\n      code: {code}\n"
        );
        fs::write(root.join("r.yml"), request).unwrap();
        root
    }

    fn names(app: &App) -> Vec<String> {
        app.collections()
            .into_iter()
            .map(Collection::name)
            .collect()
    }

    fn click(harness: &mut Harness<'static, (App, Clicked)>, label: &str) {
        harness.get_by_label(label).click();
        harness.run();
    }

    fn row<'a>(
        harness: &'a Harness<'static, (App, Clicked)>,
        name: &'a str,
    ) -> egui_kittest::Node<'a> {
        harness.get_by_role_and_label(Role::Button, name)
    }

    fn row_menu(harness: &mut Harness<'static, (App, Clicked)>, name: &str, entry: &str) {
        row(harness, name).click_secondary();
        harness.run();
        click(harness, entry);
    }

    fn create(harness: &mut Harness<'static, (App, Clicked)>, name: &str) {
        harness.get_by_label("Name").focus();
        harness.run();
        harness.get_by_label("Name").type_text(name);
        harness.run();
        click(harness, "Create");
    }

    #[test]
    fn collections_stay_open() {
        let dir = tempfile::tempdir().unwrap();
        let place = dir.path();
        let roots = ["one", "two", "three"].map(|name| small(place, name, "http://h"));
        let mut app = App::default();
        app.open(&roots[0]);
        app.environment = Some("local".into());
        app.select(roots[0].join("r.yml"));
        app.runtime.insert("a".into(), 1.into());
        app.filter = "one".into();
        app.open(&roots[1]);
        assert_eq!(app.environment.as_deref(), Some("local"));
        assert!(app.tabs.is_empty() && app.runtime.is_empty() && app.filter.is_empty());
        app.environment = Some("only-two".into());
        app.open(&roots[2]);
        assert_eq!(app.environment, None);
        assert_eq!(names(&app), ["one", "two", "three"]);

        let mut harness = harness(app);
        harness.get_by_label("three-request");
        row(&harness, "one").click();
        harness.run();
        let app = &mut harness.state_mut().0;
        assert_eq!((app.current, app.tabs.len()), (0, 1));
        assert_eq!(app.environment.as_deref(), Some("local"));
        assert_eq!((app.runtime.len(), app.filter.as_str()), (1, "one"));
        app.tabs[0].edit.set_request(HttpDetails::default());
        harness.run();
        row_menu(&mut harness, "one", "Close collection");
        harness.get_by_label("Save or discard the changes in one first.");
        row_menu(&mut harness, "three", "Close collection");
        assert_eq!(names(&harness.state().0), ["one", "two"]);
        assert_eq!(harness.state().0.current, 1);

        fs::remove_file(roots[0].join("r.yml")).unwrap();
        let app = &mut harness.state_mut().0;
        app.open(&roots[0]);
        assert_eq!((app.current, app.tabs.len()), (0, 1));
        fs::remove_file(roots[0].join("opencollection.yml")).unwrap();
        app.open(&roots[0]);
        assert!(app.error.is_some());
        app.tabs.clear();
        app.close_collection(0);
        app.close_collection(0);
        assert!(app.collection.is_none() && app.spaces.is_empty());
        app.open(&roots[2]);
        assert_eq!(names(app), ["three"]);
        app.select(roots[2].join("r.yml"));
        fs::remove_file(roots[2].join("r.yml")).unwrap();
        app.open(&roots[2]);
        assert!(app.tabs.is_empty());
    }

    #[test]
    fn a_run_goes_on_in_the_background() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.any_request();
            then.status(200).delay(Duration::from_millis(100));
        });
        let dir = tempfile::tempdir().unwrap();
        let roots = ["one", "two"].map(|name| small(dir.path(), name, &server.base_url()));
        let mut app = App::default();
        app.open(&roots[1]);
        app.environment = Some("local".into());
        app.open(&roots[0]);
        app.environment = Some("local".into());
        let mut harness = harness(app);
        harness.get_by_label("Run collection").click();
        harness.step();
        assert!(harness.state().0.runner.is_some());
        harness.state_mut().0.switch(0);
        harness.step();
        assert!(harness.state().0.runner.is_none());
        std::thread::sleep(Duration::from_millis(300));
        harness.step();
        assert!(harness.state().0.runtime.is_empty());
        harness.state_mut().0.switch(1);
        wait_for_run(&mut harness);
        assert_eq!(harness.state().0.runtime["last"], "one-request");
        let seen = roots.map(|root| {
            let text = fs::read_to_string(root.join("environments/local.yml")).unwrap();
            text.contains("seen")
        });
        assert_eq!(seen, [true, false]);
    }

    fn workspace_in(place: &Path) -> PathBuf {
        let mut app = App::default();
        app.create_workspace_in(&place.join("none"), "W");
        assert!(app.error.is_some());
        app.create_workspace_in(place, "W");
        assert!(app.error.is_none() && app.collection.is_none());
        app.workspace.unwrap().root
    }

    #[test]
    fn a_workspace_opens_its_collections() {
        let dir = tempfile::tempdir().unwrap();
        let place = dir.path().canonicalize().unwrap();
        let root = workspace_in(&place);
        let outside = small(&place, "outside", "http://h/{{a}}");
        fs::write(
            root.join("environments/shared.yml"),
            "name: shared\nvariables:\n  - name: a\n    value: global\n",
        )
        .unwrap();
        let mut app = App::default();
        app.open(&root);
        app.open(&outside);
        let mut harness = harness(app);
        harness.get_by_label("Workspace: W");
        click(&mut harness, "New collection");
        harness.get_by_label("Workspace").click();
        harness.run();
        harness.get_by_label("Name of the new workspace");
        harness.get_by_label("Workspace").click();
        harness.run();
        create(&mut harness, "Inside");
        assert!(harness.state().1.new_collection.is_none());
        assert_eq!(names(&harness.state().0), ["outside", "Inside"]);
        let listed = workspace_collections(&root).unwrap();
        assert_eq!(listed, [outside.clone(), root.join("collections/inside")]);
        pick(&mut harness, "Select the global environment", "shared");
        row(&harness, "outside").click();
        harness.run();
        let app = &mut harness.state_mut().0;
        app.select(outside.join("r.yml"));
        assert_eq!(app.variables()["a"], "global");

        fs::remove_dir_all(&listed[1]).unwrap();
        let file = root.join("workspace.yml");
        app.open(&root);
        assert_eq!(names(app), ["outside"]);
        assert!(app.error.as_ref().is_some_and(|e| e.contains("inside")));
        harness.run();
        fs::rename(&file, root.join("kept")).unwrap();
        row_menu(&mut harness, "outside", "Remove from workspace");
        assert!(harness.state().0.error.is_some());
        assert_eq!(names(&harness.state().0), ["outside"]);
        harness.state_mut().0.open(&place.join("outside"));
        assert!(harness.state().0.error.is_some());
        fs::rename(root.join("kept"), &file).unwrap();
        harness.state_mut().0.close_collection(0);
        harness.run();
        assert_eq!(workspace_collections(&root).unwrap().len(), 1);
        assert!(outside.join("r.yml").exists());
        harness.get_by_label("No collection open");
        click(&mut harness, "Close workspace");
        assert!(harness.state().0.workspace.is_none());
        fs::write(&file, "collections: 5").unwrap();
        harness.state_mut().0.open(&root);
        assert!(harness.state().0.error.is_some());
        click(&mut harness, "New collection");
        click(&mut harness, "Workspace");
        create(&mut harness, "New");
        assert_eq!(harness.state().1.new_workspace.as_deref(), Some("New"));
    }

    #[test]
    fn unsaved_changes_keep_a_workspace_open() {
        let dir = tempfile::tempdir().unwrap();
        let place = dir.path().canonicalize().unwrap();
        let root = workspace_in(&place);
        let mut app = App::default();
        app.open(&root);
        for name in ["one", "two"] {
            app.open(&small(&place, name, "http://h"));
        }
        app.switch(0);
        app.select(place.join("one/r.yml"));
        app.tabs[0].edit = RequestFile::default();
        app.switch(1);
        assert!(!app.close_workspace());
        app.open(&root);
        assert_eq!((names(&app).len(), app.current), (2, 1));
        let error = app.error.clone().unwrap();
        assert_eq!(error, "Save or discard the changes in one first.");
        app.switch(0);
        app.tabs.clear();
        assert!(app.close_workspace());
        assert!(app.collections().is_empty() && app.workspace.is_none());
    }

    #[test]
    fn the_timeline_shows_each_send() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.path("/ping");
            then.status(201).header("x-answer", "yes").body("hello");
        });
        server.mock(|when, then| {
            when.path("/script");
            then.status(200);
        });
        let (dir, mut app) = with_request(&server.url("/ping"));
        app.tabs[0].edit.runtime = Some(
            serde_saphyr::from_str(&format!(
                "scripts:\n  - type: before-request\n    code: \"await bru.sendRequest('{0}')\"\n  - type: after-response\n    code: \"await bru.sendRequest('{0}')\"\n",
                server.url("/script")
            ))
            .unwrap(),
        );
        let mut harness = harness(app);
        harness.get_by_label("Send").click();
        wait_for_response(&mut harness);
        click(&mut harness, "Timeline");
        harness.get_by_label_contains("script before the request");
        harness.get_by_label_contains("script after the request");
        let main = format!("201 Created · GET {} · ", server.url("/ping"));
        harness.get_by_label_contains(&main).click();
        harness.run();
        harness.get_by_label("Sent request");
        harness.get_by_label("x-answer: yes");
        harness.get_by_label("hello");
        assert!(harness.query_by_label("Open request").is_none());
        let app = &mut harness.state_mut().0;
        app.rename(&dir.path().join("ping.yml"), "Renamed");
        harness.run();
        harness.get_by_label_contains(&main);
        harness.state_mut().0.history.clear();
        harness.run();
        harness.get_by_label("No requests");
        let app = &mut harness.state_mut().0;
        app.tabs[0].edit.runtime = None;
        let mut http = app.tabs[0].edit.request();
        http.url = Some("http://127.0.0.1:1/gone".into());
        app.tabs[0].edit.set_request(http);
        harness.run();
        harness.get_by_label("Send").click();
        wait_for_response(&mut harness);
        harness
            .get_by_label_contains("Failed · GET http://127.0.0.1:1/gone")
            .click();
        harness.run();
        harness.get_by_label("Sent request");
    }

    #[test]
    fn the_history_shows_all_requests_of_a_collection() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.path("/big");
            then.status(200).body("x".repeat(runner::BODY_LIMIT));
        });
        let dir = tempfile::tempdir().unwrap();
        let place = dir.path().canonicalize().unwrap();
        let root = small(&place, "one", &server.url("/big"));
        let mut app = opened(&small(&place, "two", "http://h"));
        app.open(&root);
        let mut harness = harness(app);
        click(&mut harness, "History");
        harness.get_by_label_contains("No requests.");
        harness.get_by_label("Run collection").click();
        wait_for_run(&mut harness);
        harness.state_mut().0.runner = None;
        harness.run();
        harness.get_by_label_contains(" · one-request").click();
        harness.run();
        harness.get_by_label("Showing the first 64 KB.");
        click(&mut harness, "Open request");
        assert_eq!(harness.state().0.selected(), Some(&*root.join("r.yml")));
        let app = &mut harness.state_mut().0;
        let exchange = app.history[0].exchange.clone();
        history::add(
            &mut app.history,
            root,
            "new".into(),
            vec![exchange; history::LIMIT],
        );
        assert_eq!(app.history.len(), history::LIMIT);
        assert_eq!(app.history[0].name, "new");
        app.switch(0);
        assert!(app.history.is_empty());
        app.switch(1);
        app.history.truncate(1);
        harness.run();
        click(&mut harness, "Clear history");
        assert!(harness.state().0.history.is_empty());
    }

    #[test]
    fn the_last_collections_open_again() {
        let dir = tempfile::tempdir().unwrap();
        let place = dir.path().canonicalize().unwrap();
        let file = place.join("settings/session.json");
        let (one, two) = (small(&place, "one", "x"), small(&place, "two", "x"));
        let restart = || App::default().with_session(file.clone());
        let mut app = restart();
        assert!(app.error.is_none() && app.collection.is_none());
        app.open(&one);
        app.environment = Some("local".into());
        app.open(&two);
        app.environment = Some("only-two".into());
        app.switch(0);
        harness(app).run();
        let mut app = restart();
        assert_eq!(
            (names(&app), app.current),
            (vec!["one".into(), "two".into()], 0)
        );
        assert_eq!(app.environment.as_deref(), Some("local"));
        app.switch(1);
        assert_eq!(app.environment.as_deref(), Some("only-two"));
        harness(app).run();
        fs::remove_dir_all(&one).unwrap();
        let app = restart();
        assert!(app.error.is_some());
        assert_eq!((names(&app), app.current), (vec!["two".into()], 0));
        assert_eq!(app.environment.as_deref(), Some("only-two"));

        let root = workspace_in(&place);
        for name in ["first", "second"] {
            let text = format!("name: {name}\nvariables: []\n");
            fs::write(root.join(format!("environments/{name}.yml")), text).unwrap();
        }
        let mut app = App::default().with_session(file.clone());
        app.open(&root);
        app.open(&two);
        app.open(&small(&place, "three", "x"));
        let selected = |app: &App| app.global_environment().map(|e| e.name);
        let choose = |app: &mut App, name: &str| {
            let collection = app.collection.as_mut().unwrap();
            collection.workspace.as_mut().unwrap().selected = Some(name.into());
        };
        choose(&mut app, "first");
        app.switch(0);
        choose(&mut app, "second");
        harness(app).run();
        let app = restart();
        assert_eq!(app.workspace.as_ref().unwrap().root, root);
        assert_eq!(
            (names(&app), app.current),
            (vec!["two".into(), "three".into()], 0)
        );
        assert_eq!(selected(&app).as_deref(), Some("second"));

        fs::write(root.join("workspace.yml"), "opencollection: 1.0.0\ninfo:\n  name: W\n  type: workspace\ncollections:\n  - name: new\n    path: ../one\n").unwrap();
        small(&place, "one", "x");
        let app = restart();
        assert_eq!(names(&app), ["one"]);
        assert!(app.environment.is_none());

        fs::write(place.join("blocked"), "").unwrap();
        let mut app = App::default().with_session(place.join("blocked/session.json"));
        app.open(&two);
        let mut harness = harness(app);
        harness.run();
        harness.get_by_label_contains("Could not save the list of open collections");
    }

    #[test]
    fn examples_stay_the_same_after_a_save() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.path("/text");
            then.status(200)
                .header("content-type", "application/json")
                .body("{}");
        });
        server.mock(|when, then| {
            when.path("/binary");
            then.status(200).body([0xff_u8]);
        });
        let (dir, app) = with_request(&server.url("/text"));
        let path = dir.path().join("ping.yml");
        let mut harness = harness(app);
        click(&mut harness, "Examples");
        click(&mut harness, "Add example");
        create(&mut harness, "empty");
        harness.get_by_label("Send").click();
        wait_for_response(&mut harness);
        click(&mut harness, "Save as example");
        harness.get_by_label_contains("They can hold secret values.");
        create(&mut harness, "real");
        harness.get_by_label("Examples (2)");
        harness.get_by_label("200 real");
        let app = &mut harness.state_mut().0;
        assert!(app.dirty(0) && app.save(0) && !app.dirty(0));
        let edit = app.tabs[0].edit.clone();
        assert_eq!(
            opened(dir.path()).collection.unwrap().find(&path),
            Some(&edit)
        );
        assert_eq!(
            edit.other["examples"][1]["response"]["body"]["type"],
            "json"
        );
        let mut http = edit.request();
        http.url = Some(server.url("/binary"));
        app.tabs[0].edit.set_request(http);
        app.examples_open = false;
        let tofu = egui::MissingGlyphPolicy::Tofu;
        harness.ctx.set_missing_glyph_policy(tofu);
        harness.run();
        harness.get_by_label("Send").click();
        wait_for_response(&mut harness);
        click(&mut harness, "Save as example");
        create(&mut harness, "bytes");
        harness.get_by_label("A binary response cannot be an example.");
        assert_eq!(examples::count(&harness.state().0.tabs[0].edit), 2);
    }

    #[test]
    fn the_code_window_shows_and_copies_code() {
        let (_dir, mut app) = with_secret(MemoryStore::default());
        app.select(app.collection.as_ref().unwrap().root.join("r.yml"));
        let mut harness = harness(app);
        click(&mut harness, "Code");
        harness.get_by_label("Replace {{token}} before you run the code.");
        pick(&mut harness, "Language", "Go");
        harness.get_by_label("Copy code").click();
        harness.step();
        let copied = harness.output().platform_output.commands.clone();
        assert!(
            format!("{copied:?}").contains("http://h/{{token}}"),
            "{copied:?}"
        );
        harness.run();
        harness.get_by_label("Close window").click();
        harness.run();
        assert!(harness.state().0.code.is_none());
        for (request, message) in [
            (
                "url: http://h\nauth: { type: digest, username: a, password: b }",
                "The code does not have the Digest authentication.",
            ),
            (
                "url: http://h\nbody: { type: file, data: [{ filePath: a, contentType: a/b, selected: true }] }",
                "The request sends a file. Use Copy as cURL.",
            ),
            ("url: 'http://['", "The URL is not valid"),
        ] {
            let app = &mut harness.state_mut().0;
            let request = serde_saphyr::from_str(request).unwrap();
            app.tabs[0].edit.set_request(request);
            harness.run();
            click(&mut harness, "Code");
            harness.get_by_label_contains(message);
        }
        assert_eq!(harness.state().0.code_language, 4);
    }

    #[test]
    fn a_page_opens_in_the_browser() {
        let server = MockServer::start();
        server.mock(|_, then| {
            then.status(200)
                .header("content-type", "text/html")
                .body("<img src=\"a.png?b=1&amp;c\">");
        });
        let (dir, mut app) = with_request(&server.url("/x/page"));
        app.tabs[0].edit.runtime = Some(
            serde_saphyr::from_str(
                "scripts:\n  - type: after-response\n    code: \"bru.visualize('html', { content: 'v' })\"\n",
            )
            .unwrap(),
        );
        let mut harness = harness(app);
        harness.get_by_label("Send").click();
        wait_for_response(&mut harness);
        harness.get_by_label("Visualize");
        harness.get_by_label("Open in browser").click();
        harness.step();
        let commands = harness.output().platform_output.commands.clone();
        let file = std::env::temp_dir().join("tern-preview.html");
        let expected = format!("file://{}", file.display());
        assert!(format!("{commands:?}").contains(&expected), "{commands:?}");
        let page = fs::read_to_string(file).unwrap();
        assert!(page.contains("<iframe sandbox=\"allow-scripts\" srcdoc=\""));
        let base = format!("<base href=&quot;{}&quot;>", server.url("/x/page"));
        assert!(page.contains(&base), "{page}");
        assert!(
            page.contains("<img src=&quot;a.png?b=1&amp;amp;c&quot;>"),
            "{page}"
        );
        let error = preview::open(&harness.ctx, "", &dir.path().join("none"));
        assert!(error.unwrap_err().starts_with("Could not write the page"));
    }

    #[test]
    fn files_are_imported_in_the_window() {
        let dir = tempfile::tempdir().unwrap();
        let place = dir.path().canonicalize().unwrap();
        let file = |name: &str, text: &str| {
            let path = place.join(name);
            fs::write(&path, text).unwrap();
            path
        };
        let schema = "https://schema.getpostman.com/json/collection/v2.1.0/collection.json";
        let shop = file(
            "shop.json",
            &format!(
                r#"{{"info": {{"name": "Shop", "schema": "{schema}"}}, "auth": {{"type": "hawk"}},
                "item": [{{"name": "Get", "request": {{"method": "GET", "url": "{{{{host}}}}"}}}}]}}"#
            ),
        );
        let stage = file(
            "stage.json",
            r#"{"name": "Stage", "values": [{"key": "host", "value": "http://x"}, {"key": "key", "value": "s3", "type": "secret"}]}"#,
        );
        let broken = file("broken.json", "{}");

        let import = |harness: &mut Harness<'static, (App, Clicked)>, files: &[&PathBuf]| {
            harness.state_mut().1.import_folder = false;
            let ctx = harness.ctx.clone();
            let files = files.iter().map(|file| file.to_path_buf()).collect();
            harness.state_mut().0.import(files, &ctx);
            wait_until(harness, |app| app.importing.is_none());
            harness.run();
            harness.state().1.import_folder
        };
        let error = |harness: &Harness<'static, (App, Clicked)>| {
            harness.state().0.error.clone().unwrap_or_default()
        };

        let mut harness = harness(App::default());
        assert!(!import(&mut harness, &[&stage]));
        let message = "Open a collection before you import an environment.";
        assert_eq!(error(&harness), message);
        assert!(import(&mut harness, &[&shop]));
        harness.state_mut().0.write_imports(None);
        assert!(harness.state().0.collection.is_none() && error(&harness).is_empty());
        import(&mut harness, &[&shop]);
        let none = place.join("none");
        harness.state_mut().0.write_imports(Some(&none));
        assert!(error(&harness).contains("cannot write"));
        assert!(harness.state().0.import_notes.is_empty());

        harness.run();
        click(&mut harness, "New collection");
        click(&mut harness, "Import files");
        assert!(harness.state().1.import);
        assert!(harness.query_by_label("Import files").is_none());
        assert!(import(&mut harness, &[&stage, &broken, &shop]));
        harness.state_mut().0.write_imports(Some(&place));
        let message = error(&harness);
        assert!(
            message.contains("broken.json: The file is not"),
            "{message}"
        );
        let collection = harness.state().0.collection.as_ref().unwrap();
        assert_eq!(collection.root, place.join("shop"));
        let key = collection.environments[0].variables[1].text();
        assert_eq!(key.as_deref(), Some("s3"));
        harness.run();
        harness.get_by_label("The authentication hawk is not imported.");
        click(&mut harness, "Close");
        assert!(harness.query_by_label("Close").is_none());
        row(&harness, "Get");

        fs::remove_dir_all(place.join("shop/environments")).unwrap();
        fs::write(place.join("shop/environments"), "").unwrap();
        assert!(!import(&mut harness, &[&stage]));
        assert!(error(&harness).contains("environments"));

        let root = workspace_in(&place);
        harness.state_mut().0.open(&root);
        assert!(!import(&mut harness, &[&shop]));
        assert!(error(&harness).is_empty());
        let listed = workspace_collections(&root).unwrap();
        assert_eq!(listed, [root.join("collections/shop")]);
        click(&mut harness, "Close");

        let (_sender, receiver) = mpsc::channel();
        harness.state_mut().0.importing = Some(receiver);
        harness.run_steps(3);
        harness.get_by_label("Importing the files");
        harness.get_by_label("Cancel").click();
        harness.step();
        assert!(harness.state().0.importing.is_none());
    }

    #[test]
    fn a_collection_is_exported_in_the_window() {
        let dir = tempfile::tempdir().unwrap();
        let place = dir.path().canonicalize().unwrap();
        let root = collection::create_collection(&place, "My Shop").unwrap();
        let request = collection::create_request(&root, "Get").unwrap();
        let mut harness = harness(opened(&root));
        let export = |harness: &mut Harness<'static, (App, Clicked)>, path: &Path, kind| {
            let ctx = harness.ctx.clone();
            harness.state_mut().0.error = None;
            harness.state_mut().0.export(path, kind, &ctx);
            wait_until(harness, |app| app.exporting.is_none());
            harness.run();
            harness.state().0.error.clone().unwrap_or_default()
        };
        for (label, kind, name) in [
            (
                "OpenCollection file",
                ExportKind::OpenCollection,
                "my-shop.yml",
            ),
            ("Postman file", ExportKind::Postman, "my-shop.json"),
        ] {
            click(&mut harness, "Export");
            click(&mut harness, label);
            assert_eq!(harness.state().1.export, Some(kind));
            assert_eq!(harness.state().0.export_name(kind), name);
            assert_eq!(export(&mut harness, &place.join(name), kind), "");
            assert!(harness.query_by_label("Close").is_none());
            let text = fs::read_to_string(place.join(name)).unwrap();
            assert!(text.contains("My Shop") && text.contains("Get"), "{text}");
            let error = export(&mut harness, &place.join("none").join(name), kind);
            assert!(error.contains("none"), "{error}");
        }
        let inside = root.join("users.yml");
        let error = export(&mut harness, &inside, ExportKind::OpenCollection);
        assert_eq!(error, "Select a folder that is not in a collection.");
        assert!(!inside.exists());

        fs::write(root.join("broken.yml"), "info: [").unwrap();
        harness.state_mut().0.reload();
        harness.state_mut().0.select(request);
        harness.state_mut().0.tabs[0].edit.http = None;
        for kind in [ExportKind::OpenCollection, ExportKind::Postman] {
            export(&mut harness, &place.join("again"), kind);
            harness.get_by_label("Complete, with these notes:");
            harness.get_by_label_contains("Not in the file: cannot parse");
            harness.get_by_label("Not in the file: changes that are not saved.");
            click(&mut harness, "Close");
        }

        fs::write(root.join("bad.js"), [0xff]).unwrap();
        let error = export(
            &mut harness,
            &place.join("more"),
            ExportKind::OpenCollection,
        );
        assert!(error.contains("bad.js"), "{error}");

        let (_sender, receiver) = mpsc::channel();
        let path = place.join("cancelled");
        harness.state_mut().0.exporting = Some((path.clone(), receiver));
        harness.run_steps(3);
        harness.get_by_label("Exporting the collection");
        harness.get_by_label("Cancel").click();
        harness.step();
        assert!(harness.state().0.exporting.is_none() && !path.exists());

        let ctx = harness.ctx.clone();
        App::default().export(&path, ExportKind::Postman, &ctx);
        assert!(!path.exists());
    }
}
