use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::OnceLock;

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

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler!(
            search_components,
            get_keyboard,
            decompose
        ))
        .run(tauri::generate_context!())
        .expect("error while running DictTango");
}
