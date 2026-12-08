//! A collection of MDict dictionaries loaded from a folder.

use crate::mdict::MdictFile;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

/// How deep sub-folders are searched for `.mdx` files.
const MAX_SCAN_DEPTH: usize = 6;
/// How many `@@@LINK=` redirects are followed for one entry.
const MAX_REDIRECTS: usize = 5;

#[derive(Clone, Serialize)]
pub struct DictionaryInfo {
    pub id: usize,
    pub title: String,
    pub file: String,
    pub entries: usize,
    pub resource_files: usize,
    pub icon: Option<String>,
}

#[derive(Clone, Serialize)]
pub struct LibraryInfo {
    pub folder: String,
    pub dictionaries: Vec<DictionaryInfo>,
    pub errors: Vec<String>,
}

#[derive(Clone, Serialize)]
pub struct Definition {
    pub dict_id: usize,
    pub title: String,
    #[serde(skip_serializing)]
    pub html: String,
}

pub struct Dictionary {
    title: String,
    path: PathBuf,
    dir: PathBuf,
    mdx: MdictFile,
    mdds: Vec<MdictFile>,
    /// (normalized headword, index into `mdx.keys`), sorted by headword.
    index: Vec<(String, u32)>,
    /// normalized resource path -> (index into `mdds`, index into its keys).
    resources: HashMap<String, (u32, u32)>,
}

pub struct Library {
    folder: PathBuf,
    dictionaries: Vec<Dictionary>,
    errors: Vec<String>,
}

pub fn normalize_word(word: &str) -> String {
    word.trim().to_lowercase()
}

fn normalize_resource(path: &str) -> String {
    path.replace('/', "\\")
        .trim_start_matches('\\')
        .to_lowercase()
}

impl Dictionary {
    fn load(path: &Path) -> Result<(Self, Vec<String>), String> {
        let mdx = MdictFile::open(path, false)?;
        let dir = path.parent().unwrap_or(Path::new(".")).to_path_buf();
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();

        let title = mdx
            .attribute("Title")
            .map(str::trim)
            .filter(|t| !t.is_empty() && !t.contains("Title (No HTML code allowed)"))
            .map(str::to_string)
            .unwrap_or_else(|| stem.clone());

        let mut warnings = Vec::new();
        let mut mdds = Vec::new();
        for mdd_path in find_resource_files(&dir, &stem) {
            match MdictFile::open(&mdd_path, true) {
                Ok(mdd) => mdds.push(mdd),
                Err(e) => warnings.push(format!("{}: {e}", mdd_path.display())),
            }
        }

        let mut index: Vec<(String, u32)> = mdx
            .keys
            .iter()
            .enumerate()
            .map(|(i, key)| (normalize_word(&key.text), i as u32))
            .collect();
        index.sort_unstable();

        let mut resources = HashMap::new();
        for (m, mdd) in mdds.iter().enumerate() {
            for (k, key) in mdd.keys.iter().enumerate() {
                resources
                    .entry(normalize_resource(&key.text))
                    .or_insert((m as u32, k as u32));
            }
        }

        Ok((
            Self {
                title,
                path: path.to_path_buf(),
                dir,
                mdx,
                mdds,
                index,
                resources,
            },
            warnings,
        ))
    }

    fn matching<'a>(&'a self, normalized: &'a str) -> impl Iterator<Item = u32> + 'a {
        let start = self
            .index
            .partition_point(|(key, _)| key.as_str() < normalized);
        self.index[start..]
            .iter()
            .take_while(move |(key, _)| key == normalized)
            .map(|(_, i)| *i)
    }

    fn definitions(&self, word: &str, depth: usize, seen: &mut HashSet<u32>) -> Vec<String> {
        let mut out = Vec::new();
        let indices: Vec<u32> = self.matching(&normalize_word(word)).collect();
        for index in indices {
            if !seen.insert(index) {
                continue;
            }
            let text = match self.mdx.record_text(index as usize) {
                Ok(text) => text,
                Err(e) => {
                    out.push(format!("<p><em>Could not read this entry: {}</em></p>", escape(&e)));
                    continue;
                }
            };
            match text.trim_start().strip_prefix("@@@LINK=") {
                Some(target) if depth < MAX_REDIRECTS => {
                    let target = target.lines().next().unwrap_or("").trim();
                    out.extend(self.definitions(target, depth + 1, seen));
                }
                Some(_) => {}
                None => out.push(text),
            }
        }
        out
    }

    fn resource(&self, relative: &str) -> Option<Vec<u8>> {
        let relative = relative.replace('\\', "/");
        let relative = relative.trim_start_matches('/');
        if let Some(bytes) = self
            .local_resource(relative)
            .or_else(|| self.versioned_stylesheet(relative))
            .and_then(|path| std::fs::read(path).ok())
        {
            return Some(bytes);
        }

        let &(mdd, key) = self.resources.get(&normalize_resource(relative))?;
        self.mdds[mdd as usize].record_bytes(key as usize).ok()
    }

    fn local_resource(&self, relative: &str) -> Option<PathBuf> {
        let path = Path::new(relative);
        if relative.is_empty() || !path.components().all(|part| matches!(part, Component::Normal(_))) {
            return None;
        }
        let path = self.dir.join(path);
        path.is_file().then_some(path)
    }

    fn versioned_stylesheet(&self, relative: &str) -> Option<PathBuf> {
        let requested = Path::new(relative);
        if relative.contains('/') || !requested.extension()?.eq_ignore_ascii_case("css") {
            return None;
        }
        let requested_stem = requested.file_stem()?.to_str()?.to_lowercase();
        let dictionary_stem = self.path.file_stem()?.to_str()?.to_lowercase();
        // For example, an entry can link to oald10.css while its dictionary
        // ships the stylesheet as OALD10.2020.css.
        if dictionary_stem != requested_stem
            && !dictionary_stem
                .strip_prefix(&requested_stem)
                .is_some_and(|suffix| suffix.starts_with('.'))
        {
            return None;
        }
        let stylesheet = self.path.with_extension("css");
        stylesheet.is_file().then_some(stylesheet)
    }

    fn icon(&self) -> Option<String> {
        const FORMATS: &[&str] = &["png", "ico", "svg", "webp", "jpg", "jpeg", "gif", "bmp"];
        let stem = self.path.file_stem()?.to_str()?;
        for extension in FORMATS {
            for extension in [extension.to_string(), extension.to_uppercase()] {
                let name = format!("{stem}.{extension}");
                if self.local_resource(&name).is_some() {
                    return Some(name);
                }
            }
        }
        for name in [stem, "icon", "favicon", "logo"] {
            for extension in FORMATS {
                let path = format!("{name}.{extension}");
                if self.resources.contains_key(&normalize_resource(&path)) {
                    return Some(path);
                }
            }
        }

        static IMAGE_SOURCE: OnceLock<regex::Regex> = OnceLock::new();
        let sources = IMAGE_SOURCE.get_or_init(|| {
            regex::Regex::new(r#"(?i)<img\b[^>]*?\s+src\s*=\s*(?:"([^"]+)"|'([^']+)'|([^\s>"']+))"#)
                .unwrap()
        });
        for image in sources.captures_iter(self.mdx.attribute("Description")?) {
            let source = image.iter().skip(1).flatten().next()?.as_str();
            if source.starts_with("//") || source.contains(':') {
                continue;
            }
            let path = source.replace('\\', "/");
            let path = path.trim_start_matches('/').trim_start_matches("./");
            let supported = Path::new(path)
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| FORMATS.contains(&extension.to_ascii_lowercase().as_str()));
            if supported && (self.local_resource(path).is_some()
                || self.resources.contains_key(&normalize_resource(path))) {
                return Some(path.into());
            }
        }
        None
    }
}

/// Finds `<stem>.mdd`, `<stem>.1.mdd`, `<stem>.2.mdd`, ... next to an `.mdx` file.
fn find_resource_files(dir: &Path, stem: &str) -> Vec<PathBuf> {
    let stem = stem.to_lowercase();
    let mut found: Vec<(u32, PathBuf)> = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_lowercase();
        let Some(base) = name.strip_suffix(".mdd") else { continue };
        if base == stem {
            found.push((0, path));
        } else if let Some(number) = base.strip_prefix(&stem).and_then(|s| s.strip_prefix('.')) {
            if let Ok(number) = number.parse::<u32>() {
                found.push((number.saturating_add(1), path));
            }
        }
    }
    found.sort();
    found.into_iter().map(|(_, path)| path).collect()
}

fn find_dictionary_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if depth < MAX_SCAN_DEPTH {
                find_dictionary_files(&path, depth + 1, out);
            }
        } else if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("mdx"))
        {
            out.push(path);
        }
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

impl Library {
    pub fn load(folder: &Path) -> Result<Self, String> {
        if !folder.is_dir() {
            return Err(format!("Folder not found: {}", folder.display()));
        }
        let mut files = Vec::new();
        find_dictionary_files(folder, 0, &mut files);
        files.sort();

        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        let mut results = Vec::with_capacity(files.len());
        for chunk in files.chunks(threads) {
            let loaded: Vec<_> = std::thread::scope(|scope| {
                let handles: Vec<_> = chunk
                    .iter()
                    .map(|path| scope.spawn(move || Dictionary::load(path)))
                    .collect();
                handles
                    .into_iter()
                    .map(|h| {
                        h.join()
                            .unwrap_or_else(|_| Err("unexpected error while reading".into()))
                    })
                    .collect()
            });
            results.extend(chunk.iter().cloned().zip(loaded));
        }

        let mut dictionaries = Vec::new();
        let mut errors = Vec::new();
        for (path, result) in results {
            match result {
                Ok((dictionary, warnings)) => {
                    dictionaries.push(dictionary);
                    errors.extend(warnings);
                }
                Err(e) => errors.push(format!("{}: {e}", path.display())),
            }
        }

        Ok(Self {
            folder: folder.to_path_buf(),
            dictionaries,
            errors,
        })
    }

    pub fn info(&self) -> LibraryInfo {
        LibraryInfo {
            folder: self.folder.to_string_lossy().into_owned(),
            dictionaries: self
                .dictionaries
                .iter()
                .enumerate()
                .map(|(id, d)| DictionaryInfo {
                    id,
                    title: d.title.clone(),
                    file: d
                        .path
                        .strip_prefix(&self.folder)
                        .unwrap_or(&d.path)
                        .to_string_lossy()
                        .into_owned(),
                    entries: d.mdx.keys.len(),
                    resource_files: d.mdds.len(),
                    icon: d.icon(),
                })
                .collect(),
            errors: self.errors.clone(),
        }
    }

    /// Headwords starting with `prefix`, merged across all dictionaries.
    /// An empty prefix browses from the beginning of the index.
    pub fn suggest(&self, prefix: &str, limit: usize) -> Vec<String> {
        let prefix = normalize_word(prefix);
        let mut merged: BTreeMap<&str, &str> = BTreeMap::new();
        for dictionary in &self.dictionaries {
            let start = dictionary
                .index
                .partition_point(|(key, _)| key.as_str() < prefix.as_str());
            let mut taken = 0;
            for (key, i) in &dictionary.index[start..] {
                if !key.starts_with(&prefix) || taken >= limit {
                    break;
                }
                if !key.is_empty() && !merged.contains_key(key.as_str()) {
                    merged.insert(key.as_str(), &dictionary.mdx.keys[*i as usize].text);
                    taken += 1;
                }
            }
        }
        merged
            .into_values()
            .take(limit)
            .map(|word| word.trim().to_string())
            .collect()
    }

    /// Definitions of `word` from every dictionary that contains it.
    pub fn lookup(&self, word: &str) -> Vec<Definition> {
        self.dictionaries
            .iter()
            .enumerate()
            .filter_map(|(id, _)| self.definition(id, word))
            .collect()
    }

    pub fn definition(&self, id: usize, word: &str) -> Option<Definition> {
        let dictionary = self.dictionaries.get(id)?;
        let entries = dictionary.definitions(word, 0, &mut HashSet::new());
        (!entries.is_empty()).then(|| Definition {
            dict_id: id,
            title: dictionary.title.clone(),
            html: entries.join("<hr class=\"dt-entry-separator\">"),
        })
    }

    pub fn resource(&self, dict_id: usize, path: &str) -> Option<Vec<u8>> {
        self.dictionaries.get(dict_id)?.resource(path)
    }

    pub fn about(&self, dict_id: usize) -> Option<String> {
        let dictionary = self.dictionaries.get(dict_id)?;
        let description = dictionary.mdx.attribute("Description").unwrap_or("").trim();
        if !description.is_empty() {
            return Some(description.into());
        }

        Some(format!(
            "<p>{} entries · {} resource files</p><p>No description is included with this dictionary.</p>",
            dictionary.mdx.keys.len(),
            dictionary.mdds.len()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mdict::test_writer::{build, Options};

    #[test]
    fn looks_up_words_and_resources() {
        let dir = std::env::temp_dir().join(format!("mdict-rust-lib-{}", std::process::id()));
        let sub = dir.join("nested");
        std::fs::create_dir_all(&sub).unwrap();

        let mdx = Options { v2: true, utf16: false, encrypt_index: true, compression: 2, title: "Fruits" };
        let entries: [(&str, &[u8]); 4] = [
            ("Apple", b"<p>A fruit <img src=\"/img/a.png\"><script src=\"/toggle.js\"></script></p>"),
            ("apples", b"@@@LINK=Apple\r\n"),
            ("Banana", b"<p>Yellow</p>"),
            ("cherry", b"<p>Red</p>"),
        ];
        std::fs::write(sub.join("Fruits.2020.mdx"), build(&entries, &mdx)).unwrap();
        let mdd = Options { v2: true, utf16: true, encrypt_index: false, compression: 2, title: "" };
        let resources: [(&str, &[u8]); 3] = [
            ("\\img\\a.png", b"PNG"),
            ("\\x.css", b"MDD-CSS"),
            ("\\icon.png", b"MDD-ICON"),
        ];
        std::fs::write(sub.join("Fruits.2020.mdd"), build(&resources, &mdd)).unwrap();
        std::fs::write(sub.join("x.css"), b"FILE-CSS").unwrap();

        let library = Library::load(&dir).unwrap();
        let info = library.info();
        assert!(info.errors.is_empty(), "{:?}", info.errors);
        assert_eq!(info.dictionaries.len(), 1);
        assert_eq!(info.dictionaries[0].title, "Fruits");
        assert_eq!(info.dictionaries[0].resource_files, 1);
        assert_eq!(info.dictionaries[0].icon.as_deref(), Some("icon.png"));
        assert_eq!(library.resource(0, "icon.png").as_deref(), Some(&b"MDD-ICON"[..]));
        std::fs::write(sub.join("Fruits.2020.ICO"), b"SIDECAR-ICON").unwrap();
        assert_eq!(library.info().dictionaries[0].icon.as_deref(), Some("Fruits.2020.ICO"));

        let found = library.lookup("APPLE");
        assert_eq!(found.len(), 1);
        assert!(found[0].html.contains("A fruit"));
        assert!(library.lookup("apples")[0].html.contains("A fruit"));
        assert!(library.lookup("durian").is_empty());

        let page = crate::serve_resource(Some(&library), "/0/", Some("entry=%61pples"));
        assert_eq!(page.status(), 200);
        assert_eq!(page.headers()["Content-Type"], "text/html; charset=utf-8");
        assert_eq!(page.headers()["Cache-Control"], "no-store");
        let csp = page.headers()["Content-Security-Policy"].to_str().unwrap();
        assert!(csp.contains("sandbox allow-scripts;"));
        assert!(csp.contains("script-src 'unsafe-inline' mdict: http://mdict.localhost;"));
        let html = String::from_utf8(page.into_body()).unwrap();
        assert!(html.contains("<img src=\"img/a.png\">"));
        assert!(html.contains("<script src=\"toggle.js\"></script>"));
        assert_eq!(
            crate::serve_resource(Some(&library), "/0/", Some("entry=durian")).status(),
            404
        );
        let about = crate::serve_resource(Some(&library), "/0/", Some("about"));
        assert_eq!(about.status(), 200);
        assert!(String::from_utf8(about.into_body()).unwrap().contains("4 entries"));
        assert_eq!(crate::serve_resource(Some(&library), "/1/", Some("about")).status(), 404);

        assert_eq!(library.suggest("ap", 10), vec!["Apple", "apples"]);
        assert_eq!(library.suggest("B", 10), vec!["Banana"]);
        assert_eq!(library.suggest("", 3), vec!["Apple", "apples", "Banana"]);

        assert_eq!(library.resource(0, "img/a.png").as_deref(), Some(&b"PNG"[..]));
        assert_eq!(library.resource(0, "/IMG/A.PNG").as_deref(), Some(&b"PNG"[..]));
        // Files next to the .mdx take precedence over the .mdd.
        assert_eq!(library.resource(0, "x.css").as_deref(), Some(&b"FILE-CSS"[..]));
        std::fs::write(sub.join("Fruits.2020.css"), b".fruit { color: red; }").unwrap();
        let stylesheet = crate::serve_resource(Some(&library), "/0/fruits.css", None);
        assert_eq!(stylesheet.status(), 200);
        assert_eq!(stylesheet.headers()["Content-Type"], "text/css; charset=utf-8");
        assert_eq!(stylesheet.body(), b".fruit { color: red; }");
        assert!(library.resource(0, "unrelated.css").is_none());
        assert!(library.resource(0, "../fruits.mdx").is_none());

        std::fs::remove_dir_all(dir).unwrap();
    }
}
