mod audio;
mod library;
mod mdict;

use library::{Definition, Library, LibraryInfo};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;

const DT_JSON: &str = include_str!("../resources/dt.json");
const VT_JSON: &str = include_str!("../resources/vt.json");
const KT_JSON: &str = include_str!("../resources/kt.json");

static DATA: OnceLock<Dataset> = OnceLock::new();

#[derive(Clone, Serialize, Deserialize)]
pub struct SearchResult {
    pub word: String,
    pub block: String,
    pub components: String,
    pub minimum_components: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct SearchResponse {
    pub matches: Vec<SearchResult>,
    pub elapsed_ms: u128,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct KeyboardCategory {
    pub name: String,
    pub groups: Vec<String>,
}

struct Record {
    word: String,
    components: String,
}

struct Dataset {
    records: Vec<Record>,
    by_word: HashMap<String, String>,
    variants: HashMap<String, String>,
    keyboard: Vec<KeyboardCategory>,
}

impl Dataset {
    fn load() -> Self {
        let dt: Vec<String> = serde_json::from_str(DT_JSON).expect("invalid dt.json");
        let variants: HashMap<String, String> =
            serde_json::from_str(VT_JSON).expect("invalid vt.json");
        let kt: Vec<String> = serde_json::from_str(KT_JSON).expect("invalid kt.json");

        let mut records = Vec::with_capacity(dt.len());
        let mut by_word = HashMap::with_capacity(dt.len());
        for entry in dt {
            let delimiter = entry.find(|ch| ch == '@' || ch == '!');
            let (word, components) = match delimiter {
                Some(index) => (&entry[..index], &entry[index + 1..]),
                None => (entry.as_str(), ""),
            };
            if word.is_empty() {
                continue;
            }
            by_word.insert(word.to_string(), components.to_string());
            records.push(Record {
                word: word.to_string(),
                components: components.to_string(),
            });
        }

        let keyboard = kt
            .iter()
            .map(|entry| {
                let (name, content) = entry.split_once(':').unwrap_or((entry, ""));
                KeyboardCategory {
                    name: name
                        .split_once(',')
                        .map(|(_, name)| name)
                        .unwrap_or(name)
                        .trim()
                        .to_string(),
                    groups: content
                        .split(',')
                        .map(str::trim)
                        .filter(|group| !group.is_empty())
                        .map(str::to_string)
                        .collect(),
                }
            })
            .collect();

        Self {
            records,
            by_word,
            variants,
            keyboard,
        }
    }

    fn minimum_components(&self, word: &str) -> String {
        let mut cache = HashMap::new();
        self.minimum_recursive(word, &mut cache)
    }

    fn minimum_recursive(&self, word: &str, cache: &mut HashMap<String, String>) -> String {
        if let Some(result) = cache.get(word) {
            return result.clone();
        }
        let mut result = String::new();
        if let Some(components) = self.by_word.get(word) {
            for ch in components.chars() {
                let component = ch.to_string();
                if self.by_word.contains_key(&component) {
                    result.push_str(&self.minimum_recursive(&component, cache));
                } else {
                    result.push(ch);
                }
            }
        } else {
            result.push_str(word);
        }
        cache.insert(word.to_string(), result.clone());
        result
    }

    fn block_number(word: &str) -> u32 {
        let code = word.chars().next().map_or(0, |ch| ch as u32);
        match code {
            0x4E00..=0x9FFF => 1,
            0x3400..=0x4DBF => 2,
            0x20000..=0x2A6DF => 3,
            0x2A700..=0x2B739 => 4,
            0x2B740..=0x2B81D => 5,
            0x2B820..=0x2CEA1 => 6,
            0x2CEB0..=0x2EBE0 => 7,
            0x30000..=0x3134A => 8,
            0x31350..=0x323AF => 9,
            0xF900..=0xFA6D | 0xFA70..=0xFAD9 => 27,
            0x2F800..=0x2FA1D => 29,
            0xF0220..=0x108FC4 => 30,
            _ => 0,
        }
    }

    fn block_name(word: &str) -> &'static str {
        match Self::block_number(word) {
            1 => "BMP",
            2 => "ExA",
            3 => "ExB",
            4 => "ExC",
            5 => "ExD",
            6 => "ExE",
            7 => "ExF",
            8 => "ExG",
            9 => "ExH",
            27 | 28 | 29 => "CMP",
            30 => "SUP",
            _ => "OTH",
        }
    }

    fn canonical(&self, text: &str) -> String {
        text.chars()
            .map(|ch| {
                self.variants
                    .get(&ch.to_string())
                    .cloned()
                    .unwrap_or_else(|| ch.to_string())
            })
            .collect()
    }
}

fn data() -> &'static Dataset {
    DATA.get_or_init(Dataset::load)
}

#[tauri::command]
fn search_components(
    query: String,
    variant: bool,
    enabled_blocks: Vec<String>,
    limit: Option<usize>,
) -> SearchResponse {
    let started = std::time::Instant::now();
    let dataset = data();
    let query = query.trim();

    if query.is_empty() {
        return SearchResponse {
            matches: Vec::new(),
            elapsed_ms: started.elapsed().as_millis(),
        };
    }

    let enabled: std::collections::HashSet<&str> =
        enabled_blocks.iter().map(String::as_str).collect();
    let query_chars: Vec<char> = query.chars().collect();
    let canonical_query = if variant {
        dataset.canonical(query)
    } else {
        query.to_string()
    };

    let mut matches: Vec<(u32, usize, SearchResult)> = Vec::new();
    for record in &dataset.records {
        let block = Dataset::block_name(&record.word);
        if !enabled.is_empty() && !enabled.contains(block) {
            continue;
        }

        let minimum = dataset.minimum_components(&record.word);
        let mut matched = record.word == query;
        if !matched && !record.components.is_empty() {
            let components: Vec<char> = record.components.chars().collect();
            if !query_chars.is_empty() && components.first() == query_chars.first() {
                let mut component_index = 0;
                matched = true;
                for query_char in &query_chars {
                    while component_index < components.len()
                        && components[component_index] != *query_char
                    {
                        component_index += 1;
                    }
                    if component_index == components.len() {
                        matched = false;
                        break;
                    }
                    component_index += 1;
                }
            }
        }

        if variant && !matched {
            let canonical_word = dataset.canonical(&record.word);
            let canonical_components = dataset.canonical(&record.components);
            let canonical_minimum = dataset.canonical(&minimum);
            matched = canonical_word == canonical_query
                || canonical_components.starts_with(&canonical_query)
                || (!canonical_minimum.is_empty() && canonical_minimum.contains(&canonical_query));
        }

        if matched {
            let block_number = Dataset::block_number(&record.word);
            matches.push((
                block_number,
                minimum.chars().count(),
                SearchResult {
                    word: record.word.clone(),
                    block: block.to_string(),
                    components: record.components.clone(),
                    minimum_components: minimum,
                },
            ));
        }
    }

    matches.sort_by(|a, b| (a.0, a.1, &a.2.word).cmp(&(b.0, b.1, &b.2.word)));
    matches.dedup_by(|a, b| a.2.word == b.2.word);
    let limit = limit.unwrap_or(99).min(999);
    let matches = matches
        .into_iter()
        .take(limit)
        .map(|(_, _, result)| result)
        .collect();

    SearchResponse {
        matches,
        elapsed_ms: started.elapsed().as_millis(),
    }
}

#[tauri::command]
fn get_keyboard() -> Vec<KeyboardCategory> {
    data().keyboard.clone()
}

#[tauri::command]
fn decompose(word: String) -> String {
    let dataset = data();
    dataset.minimum_components(&word)
}

// ---------------------------------------------------------------------------
// MDict dictionary library
// ---------------------------------------------------------------------------

static LIBRARY: RwLock<Option<Arc<Library>>> = RwLock::new(None);

fn library() -> Option<Arc<Library>> {
    LIBRARY.read().unwrap_or_else(|e| e.into_inner()).clone()
}

#[derive(Default, Serialize, Deserialize)]
struct Settings {
    folder: Option<String>,
    #[serde(default)]
    dictionary_orders: HashMap<String, Vec<String>>,
}

struct PortableStorage {
    directory: PathBuf,
    settings: Mutex<Settings>,
}

impl PortableStorage {
    fn open() -> std::io::Result<Self> {
        let exe = std::env::current_exe()?;
        // AppImage runs the binary from a read-only mount. Use the launcher's path.
        #[cfg(target_os = "linux")]
        let exe = std::env::var_os("APPIMAGE")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .unwrap_or(exe);
        let directory = exe.with_file_name("mdict-data");
        std::fs::create_dir_all(&directory).map_err(|error| {
            std::io::Error::new(error.kind(), format!("Could not create {}: {error}", directory.display()))
        })?;
        let mut settings: Settings = match std::fs::read_to_string(directory.join("settings.json")) {
            Ok(text) => serde_json::from_str(&text)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Settings::default(),
            Err(error) => return Err(error),
        };
        let adjacent_library = exe.with_file_name("M Dict");
        if settings.folder.is_none() && adjacent_library.is_dir() {
            settings.folder = Some(adjacent_library.to_string_lossy().into_owned());
        }
        Ok(Self {
            directory,
            settings: Mutex::new(settings),
        })
    }

    fn save(&self, settings: &Settings) -> Result<(), String> {
        let text = serde_json::to_vec_pretty(settings).map_err(|error| error.to_string())?;
        let temp = self.directory.join(format!("settings-{}.tmp", std::process::id()));
        std::fs::write(&temp, text)
            .and_then(|()| std::fs::rename(&temp, self.directory.join("settings.json")))
            .map_err(|error| {
                let _ = std::fs::remove_file(temp);
                format!("Could not save settings in {}: {error}", self.directory.display())
            })
    }
}

/// The dictionary folder chosen in a previous session, if any.
#[tauri::command]
fn saved_folder(storage: State<'_, PortableStorage>) -> Option<String> {
    storage
        .settings
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .folder
        .clone()
}

/// Shows a folder picker and returns the chosen path.
#[tauri::command]
async fn choose_folder(
    app: AppHandle,
    storage: State<'_, PortableStorage>,
) -> Result<Option<String>, String> {
    let mut dialog = app
        .dialog()
        .file()
        .set_title("Select the folder that contains your MDict (.mdx) files");
    if let Some(folder) = saved_folder(storage) {
        dialog = dialog.set_directory(folder);
    }
    Ok(dialog
        .blocking_pick_folder()
        .and_then(|path| path.into_path().ok())
        .map(|path| path.to_string_lossy().into_owned()))
}

#[derive(Serialize)]
struct OpenFolderResponse {
    #[serde(flatten)]
    library: LibraryInfo,
    dictionary_order: Vec<String>,
}

/// Loads every dictionary in `path` and remembers the folder for next time.
#[tauri::command]
async fn open_folder(
    storage: State<'_, PortableStorage>,
    path: String,
) -> Result<OpenFolderResponse, String> {
    let folder = PathBuf::from(&path);
    let loaded = tauri::async_runtime::spawn_blocking(move || Library::load(&folder))
        .await
        .map_err(|e| e.to_string())??;
    let response = {
        let mut settings = storage.settings.lock().unwrap_or_else(|e| e.into_inner());
        let dictionary_order = settings
            .dictionary_orders
            .get(&path)
            .cloned()
            .unwrap_or_default();
        let previous_folder = settings.folder.replace(path);
        if let Err(error) = storage.save(&settings) {
            settings.folder = previous_folder;
            return Err(error);
        }
        OpenFolderResponse {
            library: loaded.info(),
            dictionary_order,
        }
    };
    *LIBRARY.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(loaded));
    Ok(response)
}

#[tauri::command]
fn save_dictionary_order(
    storage: State<'_, PortableStorage>,
    folder: String,
    files: Vec<String>,
) -> Result<(), String> {
    let mut settings = storage.settings.lock().unwrap_or_else(|e| e.into_inner());
    let previous_order = settings.dictionary_orders.insert(folder.clone(), files);
    if let Err(error) = storage.save(&settings) {
        match previous_order {
            Some(order) => {
                settings.dictionary_orders.insert(folder, order);
            }
            None => {
                settings.dictionary_orders.remove(&folder);
            }
        }
        return Err(error);
    }
    Ok(())
}

#[tauri::command]
async fn suggest_words(prefix: String, limit: Option<usize>) -> Vec<String> {
    library()
        .map(|lib| lib.suggest(&prefix, limit.unwrap_or(200).min(1000)))
        .unwrap_or_default()
}

#[tauri::command]
async fn lookup_word(word: String) -> Vec<Definition> {
    library().map(|lib| lib.lookup(&word)).unwrap_or_default()
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = |b: u8| (b as char).to_digit(16);
            if let (Some(high), Some(low)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((high * 16 + low) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn mime_type(path: &str) -> &'static str {
    let extension = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match extension.as_str() {
        "css" => "text/css; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "html" | "htm" => "text/html; charset=utf-8",
        "txt" => "text/plain; charset=utf-8",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" | "oga" => "audio/ogg",
        "m4a" => "audio/mp4",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    }
}

// Dictionary scripts run in an opaque-origin frame, with access to local
// dictionary resources. Keep this policy separate from the app's own CSP.
const ENTRY_CSP: &str = "sandbox allow-scripts; default-src 'none'; \
    script-src 'unsafe-inline' mdict: http://mdict.localhost; \
    style-src 'unsafe-inline' mdict: http://mdict.localhost; \
    img-src data: blob: mdict: http://mdict.localhost; \
    font-src data: mdict: http://mdict.localhost; \
    media-src blob: data: mdict: http://mdict.localhost; \
    connect-src mdict: http://mdict.localhost; object-src 'none'; form-action 'none'; \
    base-uri mdict: http://mdict.localhost";

fn entry_document(html: &str) -> String {
    static ROOT_URL: OnceLock<regex::Regex> = OnceLock::new();
    // Keep root-relative resource attributes within this dictionary.
    let root_url = ROOT_URL.get_or_init(|| {
        regex::Regex::new(r#"(?i)(\b(?:src|href)\s*=\s*["'])/([^/])"#).unwrap()
    });
    let html = root_url.replace_all(html, "${1}${2}");
    format!(
        "{}{}{}",
        include_str!("entry-frame.html"),
        html,
        "</body></html>"
    )
}

/// Serves `mdict://localhost/<dictionary id>/<resource path>`: files next to
/// the `.mdx` file first, then resources stored in its `.mdd` files.
/// A query on the dictionary root serves a definition or About page.
fn serve_resource(
    library: Option<&Library>,
    uri_path: &str,
    query: Option<&str>,
) -> tauri::http::Response<Vec<u8>> {
    let decoded = percent_decode(uri_path.trim_start_matches('/'));
    let found = decoded.split_once('/').and_then(|(id, path)| {
        let id = id.parse::<usize>().ok()?;
        let library = library?;
        if path.is_empty() {
            let query = query?;
            let html = if query == "about" {
                library.about(id)?
            } else {
                let word = percent_decode(query.strip_prefix("entry=")?);
                library.definition(id, &word)?.html
            };
            return Some((
                entry_document(&html).into_bytes(),
                "text/html; charset=utf-8",
            ));
        }
        let bytes = library.resource(id, path)?;
        if audio::is_speex(path) {
            // Web views cannot play Speex, so convert it to WAV.
            return match audio::speex_to_wav(&bytes) {
                Ok(wav) => Some((wav, "audio/wav")),
                Err(e) => {
                    eprintln!("{path}: {e}");
                    None
                }
            };
        }
        Some((bytes, mime_type(path)))
    });
    let builder = tauri::http::Response::builder()
        .header("Access-Control-Allow-Origin", "*")
        .header("Content-Security-Policy", ENTRY_CSP)
        .header("X-Content-Type-Options", "nosniff");
    match found {
        Some((bytes, mime)) => builder
            .status(200)
            .header("Content-Type", mime)
            .header(
                "Cache-Control",
                if query.is_some() { "no-store" } else { "max-age=3600" },
            )
            .body(bytes),
        None => builder.status(404).body(Vec::new()),
    }
    .unwrap_or_default()
}

#[tauri::command]
fn set_window_on_top(window: tauri::WebviewWindow, enabled: bool) -> Result<(), String> {
    window
        .set_always_on_top(enabled)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn hide_to_tray(window: tauri::WebviewWindow) -> Result<(), String> {
    if window.app_handle().tray_by_id("dictionary").is_none() {
        return Err("The system tray is unavailable.".into());
    }
    window.hide().map_err(|error| error.to_string())
}

fn create_tray(app: &AppHandle) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::TrayIconBuilder;

    let show = MenuItem::with_id(app, "show_dictionary", "Show MDict Rust", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit_dictionary", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &quit])?;
    let mut tray = TrayIconBuilder::with_id("dictionary")
        .tooltip("MDict Rust")
        .menu(&menu)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "show_dictionary" => {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.show();
                    let _ = window.unminimize();
                    let _ = window.set_focus();
                }
            }
            "quit_dictionary" => app.exit(0),
            _ => {}
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let storage = PortableStorage::open()?;
            let window = tauri::WebviewWindowBuilder::from_config(app.handle(), &app.config().app.windows[0])?;
            #[cfg(not(target_os = "macos"))]
            let window = window.data_directory(storage.directory.join("webview"));
            #[cfg(target_os = "macos")]
            let window = window.incognito(true);
            app.manage(storage);
            window.build()?;
            if let Err(error) = create_tray(app.handle()) {
                eprintln!("Could not create the system tray icon: {error}");
            }
            Ok(())
        })
        .register_asynchronous_uri_scheme_protocol("mdict", |_ctx, request, responder| {
            std::thread::spawn(move || {
                responder.respond(serve_resource(
                    library().as_deref(),
                    request.uri().path(),
                    request.uri().query(),
                ))
            });
        })
        .invoke_handler(tauri::generate_handler!(
            search_components,
            get_keyboard,
            decompose,
            saved_folder,
            choose_folder,
            open_folder,
            save_dictionary_order,
            suggest_words,
            lookup_word,
            set_window_on_top,
            hide_to_tray
        ))
        .run(tauri::generate_context!())
        .expect("error while running MDict Rust");
}
