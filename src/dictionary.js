(() => {
  const tauri = window.__TAURI__;
  const call = (...args) => tauri.core.invoke(...args);
  // "mdict://localhost/" on Linux/macOS, "http://mdict.localhost/" on Windows.
  const resourceBase = tauri.core.convertFileSrc("", "mdict");

  const input = document.getElementById("dict-query");
  const wordList = document.getElementById("word-list");
  const definitions = document.getElementById("definitions");
  const folderLabel = document.getElementById("folder-label");
  const statusElement = document.getElementById("dict-status");
  const backButton = document.getElementById("dict-back");
  const forwardButton = document.getElementById("dict-forward");
  const reloadButton = document.getElementById("reload-folder");
  const chooseButton = document.getElementById("choose-folder");

  const SUGGESTION_LIMIT = 200;
  const FRAME_STYLE = `
    html, body { margin: 0; overflow-y: hidden; }
    body {
      padding: 2px 4px 8px;
      color: #1f2937;
      font: 15px/1.55 "Segoe UI", system-ui, "Microsoft YaHei", sans-serif;
      overflow-wrap: anywhere;
    }
    img { max-width: 100%; height: auto; }
    hr.dt-entry-separator { border: 0; border-top: 1px dashed #cbd5e1; margin: 14px 0; }
  `;

  let library = null;
  let currentFolder = null;
  let suggestions = [];
  let selectedIndex = -1;
  let suggestTimer;
  let suggestRequest = 0;
  let lookupRequest = 0;
  const history = [];
  let historyIndex = -1;
  const audio = new Audio();

  // ---------------------------------------------------------------- library

  function setStatus(text, title = "") {
    statusElement.textContent = text;
    statusElement.title = title;
  }

  function showMessage(title, body, withButton = false) {
    const box = document.createElement("div");
    box.className = "placeholder";
    const heading = document.createElement("h2");
    heading.textContent = title;
    box.appendChild(heading);
    for (const line of [].concat(body)) {
      const paragraph = document.createElement("p");
      paragraph.textContent = line;
      box.appendChild(paragraph);
    }
    if (withButton) {
      const button = document.createElement("button");
      button.type = "button";
      button.className = "primary";
      button.textContent = "Choose dictionary folder…";
      button.addEventListener("click", chooseFolder);
      box.appendChild(button);
    }
    definitions.replaceChildren(box);
  }

  async function chooseFolder() {
    const folder = await call("choose_folder");
    if (folder) await openFolder(folder);
  }

  async function openFolder(folder) {
    chooseButton.disabled = reloadButton.disabled = true;
    folderLabel.textContent = folder;
    folderLabel.title = folder;
    setStatus("Loading dictionaries…");
    showMessage("Loading dictionaries…", "Large dictionaries can take a few seconds to index.");
    try {
      library = await call("open_folder", { path: folder });
      currentFolder = folder;
      const count = library.dictionaries.length;
      const titles = library.dictionaries
        .map(d => `${d.title} — ${d.entries.toLocaleString()} entries` +
          (d.resource_files ? ` (+${d.resource_files} .mdd)` : ""))
        .join("\n");
      const problems = library.errors.length
        ? ` · ${library.errors.length} problem${library.errors.length === 1 ? "" : "s"}`
        : "";
      setStatus(
        `${count} dictionar${count === 1 ? "y" : "ies"} loaded${problems}`,
        [titles, ...library.errors].filter(Boolean).join("\n\n")
      );
      if (!count) {
        showMessage(
          "No dictionaries found",
          [`No .mdx files were found in “${folder}” or its sub-folders.`, ...library.errors],
          true
        );
      } else if (input.value.trim()) {
        lookup(input.value.trim());
      } else {
        showWelcome();
      }
      updateSuggestions();
    } catch (error) {
      library = null;
      setStatus("");
      showMessage("Could not open the folder", String(error), true);
    } finally {
      chooseButton.disabled = false;
      reloadButton.disabled = !currentFolder;
    }
  }

  function showWelcome() {
    const lines = library.dictionaries.map(d => `• ${d.title} (${d.entries.toLocaleString()} entries)`);
    showMessage("Type a word to look it up", lines);
  }

  // ------------------------------------------------------------ suggestions

  async function updateSuggestions() {
    const prefix = input.value.trim();
    const request = ++suggestRequest;
    if (!library || !prefix) {
      renderSuggestions([]);
      return;
    }
    const words = await call("suggest_words", { prefix, limit: SUGGESTION_LIMIT });
    if (request === suggestRequest) renderSuggestions(words);
  }

  function renderSuggestions(words) {
    suggestions = words;
    selectedIndex = -1;
    wordList.replaceChildren();
    words.forEach((word, index) => {
      const item = document.createElement("button");
      item.type = "button";
      item.className = "word";
      item.textContent = word;
      item.addEventListener("click", () => {
        select(index);
        lookup(word, { keepInput: true });
      });
      wordList.appendChild(item);
    });
  }

  function select(index) {
    const items = wordList.children;
    if (selectedIndex >= 0 && items[selectedIndex]) items[selectedIndex].classList.remove("selected");
    selectedIndex = index;
    if (items[index]) {
      items[index].classList.add("selected");
      items[index].scrollIntoView({ block: "nearest" });
    }
  }

  function moveSelection(delta) {
    if (!suggestions.length) return;
    const next = Math.max(0, Math.min(suggestions.length - 1, selectedIndex + delta));
    select(next);
    lookup(suggestions[next], { keepInput: true });
  }

  // ----------------------------------------------------------------- lookup

  async function lookup(word, { record = true, keepInput = false } = {}) {
    word = word.trim();
    if (!word) return;
    if (!library) {
      showMessage("No dictionaries loaded", "Choose the folder that contains your .mdx files first.", true);
      return;
    }
    if (!keepInput && input.value.trim() !== word) {
      input.value = word;
      updateSuggestions();
    }
    if (record) {
      history.splice(historyIndex + 1);
      if (history[history.length - 1] !== word) history.push(word);
      historyIndex = history.length - 1;
    }
    updateHistoryButtons();

    const request = ++lookupRequest;
    let results = await call("lookup_word", { word });
    if (request !== lookupRequest) return;

    // Nothing for the exact word: fall back to the first suggestion.
    if (!results.length && suggestions.length && suggestions[0] !== word) {
      const fallback = suggestions[0];
      const fallbackResults = await call("lookup_word", { word: fallback });
      if (request !== lookupRequest) return;
      if (fallbackResults.length) {
        select(0);
        renderDefinitions(fallback, fallbackResults);
        return;
      }
    }
    renderDefinitions(word, results);
  }

  function updateHistoryButtons() {
    backButton.disabled = historyIndex <= 0;
    forwardButton.disabled = historyIndex >= history.length - 1;
  }

  function goHistory(delta) {
    const index = historyIndex + delta;
    if (index < 0 || index >= history.length) return;
    historyIndex = index;
    lookup(history[index], { record: false });
  }

  // -------------------------------------------------------------- rendering

  function renderDefinitions(word, results) {
    definitions.replaceChildren();
    definitions.scrollTop = 0;
    if (!results.length) {
      showMessage(`No entry for “${word}”`, "Check the spelling or pick a word from the list.");
      return;
    }
    const heading = document.createElement("h1");
    heading.className = "headword";
    heading.textContent = word;
    definitions.appendChild(heading);

    for (const result of results) {
      const section = document.createElement("section");
      section.className = "dict-result";

      const header = document.createElement("button");
      header.type = "button";
      header.className = "dict-title";
      header.textContent = result.title;
      header.title = "Collapse or expand";
      header.addEventListener("click", () => section.classList.toggle("collapsed"));

      const frame = document.createElement("iframe");
      frame.className = "dict-frame";
      frame.title = result.title;
      frame.addEventListener("load", () => setupFrame(frame, result));
      frame.srcdoc = buildDocument(result);

      section.append(header, frame);
      definitions.appendChild(section);
    }
  }

  function dictionaryBase(dictId) {
    return `${resourceBase}${dictId}/`;
  }

  function buildDocument(result) {
    // Root-relative URLs ("/style.css") would lose the dictionary id, so make
    // them relative to the dictionary's own base URL.
    const html = result.html.replace(/((?:src|href)\s*=\s*["'])\/(?!\/)/gi, "$1");
    return `<!doctype html><html><head><meta charset="utf-8">` +
      `<base href="${dictionaryBase(result.dict_id)}">` +
      `<style>${FRAME_STYLE}</style></head><body>${html}</body></html>`;
  }

  function setupFrame(frame, result) {
    const doc = frame.contentDocument;
    if (!doc) return;
    const resize = () => {
      frame.style.height = `${doc.documentElement.scrollHeight}px`;
    };
    resize();
    new ResizeObserver(resize).observe(doc.body);
    doc.addEventListener("click", event => onFrameClick(event, doc, result));
    loadEmbeddedMedia(doc);
  }

  // Audio is fetched and played from memory: on Linux the media engine
  // cannot stream from the app's custom mdict:// scheme directly.
  const blobUrls = new Map();

  async function audioBlobUrl(url) {
    if (!blobUrls.has(url)) {
      const response = await fetch(url);
      if (!response.ok) throw new Error(`HTTP ${response.status}`);
      blobUrls.set(url, URL.createObjectURL(await response.blob()));
      if (blobUrls.size > 50) {
        const [oldest, blob] = blobUrls.entries().next().value;
        URL.revokeObjectURL(blob);
        blobUrls.delete(oldest);
      }
    }
    return blobUrls.get(url);
  }

  async function playSound(url) {
    try {
      audio.pause();
      audio.src = await audioBlobUrl(url);
      await audio.play();
    } catch {
      setStatus("This sound could not be played (missing file or unsupported format).");
    }
  }

  // <audio>/<video> elements inside entries get the same treatment.
  function loadEmbeddedMedia(doc) {
    for (const element of doc.querySelectorAll("audio[src], video[src], source[src]")) {
      const url = element.src;
      if (!url.startsWith(resourceBase)) continue;
      audioBlobUrl(url)
        .then(blob => {
          element.src = blob;
          const media = element.closest("audio, video");
          if (media && element !== media) media.load();
        })
        .catch(() => {});
    }
  }

  function resourceUrl(dictId, path) {
    const clean = path.replace(/\\/g, "/").replace(/^\/+/, "");
    return dictionaryBase(dictId) + clean.split("/").map(encodeURIComponent).join("/");
  }

  function safeDecode(text) {
    try {
      return decodeURIComponent(text);
    } catch {
      return text;
    }
  }

  function scrollToAnchor(doc, name) {
    const target = doc.getElementById(name) || doc.getElementsByName(name)[0];
    if (target) target.scrollIntoView({ behavior: "smooth", block: "start" });
  }

  function onFrameClick(event, doc, result) {
    const link = event.target.closest && event.target.closest("a[href]");
    if (!link) return;
    const href = link.getAttribute("href").trim();
    const lower = href.toLowerCase();
    event.preventDefault();

    if (lower.startsWith("entry://") || lower.startsWith("bword://")) {
      const target = href.slice(8);
      if (target.startsWith("#")) {
        scrollToAnchor(doc, target.slice(1));
      } else {
        lookup(safeDecode(target.split("#")[0]));
      }
    } else if (lower.startsWith("sound://")) {
      playSound(resourceUrl(result.dict_id, safeDecode(href.slice(8))));
    } else if (href.startsWith("#")) {
      scrollToAnchor(doc, href.slice(1));
    }
    // Other links (web pages, files) are not opened inside the app.
  }

  // ----------------------------------------------------------------- events

  input.addEventListener("input", () => {
    clearTimeout(suggestTimer);
    suggestTimer = setTimeout(updateSuggestions, 80);
  });
  input.addEventListener("keydown", event => {
    if (event.key === "Enter") {
      event.preventDefault();
      clearTimeout(suggestTimer);
      lookup(input.value);
    } else if (event.key === "ArrowDown") {
      event.preventDefault();
      moveSelection(1);
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      moveSelection(-1);
    } else if (event.key === "Escape") {
      input.value = "";
      renderSuggestions([]);
    }
  });
  document.addEventListener("keydown", event => {
    if (!document.getElementById("tab-dictionary").classList.contains("active")) return;
    if (event.altKey && event.key === "ArrowLeft") goHistory(-1);
    if (event.altKey && event.key === "ArrowRight") goHistory(1);
  });
  document.getElementById("dict-search").addEventListener("click", () => lookup(input.value));
  document.getElementById("dict-clear").addEventListener("click", () => {
    input.value = "";
    renderSuggestions([]);
    input.focus();
  });
  backButton.addEventListener("click", () => goHistory(-1));
  forwardButton.addEventListener("click", () => goHistory(1));
  chooseButton.addEventListener("click", chooseFolder);
  reloadButton.addEventListener("click", () => currentFolder && openFolder(currentFolder));

  // ---------------------------------------------------------------- startup

  (async () => {
    const saved = await call("saved_folder");
    if (saved) {
      await openFolder(saved);
    } else {
      showMessage(
        "Welcome to DictTango",
        [
          "Choose the folder that holds your MDict dictionaries.",
          "Every .mdx file in the folder and its sub-folders is loaded, together with matching .mdd resource files (images, sounds, styles).",
        ],
        true
      );
    }
    input.focus();
  })();
})();
