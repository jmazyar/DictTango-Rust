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
  const aboutButton = document.getElementById("about-dictionaries");
  const orderButton = document.getElementById("order-dictionaries");
  const expandButton = document.getElementById("expand-dictionaries");
  const collapseButton = document.getElementById("collapse-dictionaries");
  const orderDialog = document.getElementById("dictionary-order-dialog");
  const orderList = document.getElementById("dictionary-order-list");
  const moveUpButton = document.getElementById("dictionary-order-up");
  const moveDownButton = document.getElementById("dictionary-order-down");

  const SUGGESTION_LIMIT = 200;
  const dictionaryJumps = document.getElementById("dictionary-jumps");
  const dictionaryBody = document.querySelector(".dict-body");
  const indexDivider = document.getElementById("index-divider");
  const dictionariesDivider = document.getElementById("dictionaries-divider");
  const jumpList = document.getElementById("dictionary-jump-list");
  const entryFrames = new Map();
  const pageSections = [];
  const selectionMenu = document.getElementById("definition-menu");
  const lookupSelection = document.getElementById("definition-lookup");
  const copySelection = document.getElementById("definition-copy");
  let selectedText = "";
  let menuSource = null;

  let library = null;
  let currentPage = null;
  let expandAll = false;
  let showingAbout = false;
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
    resetDefinitions();
    definitions.appendChild(box);
  }

  async function chooseFolder() {
    const folder = await call("choose_folder");
    if (folder) await openFolder(folder);
  }

  async function openFolder(folder) {
    ++lookupRequest;
    library = null;
    updateSuggestions();
    chooseButton.disabled = reloadButton.disabled = aboutButton.disabled = orderButton.disabled = true;
    folderLabel.textContent = folder;
    folderLabel.title = folder;
    setStatus("Loading dictionaries…");
    showMessage("Loading dictionaries…", "Large dictionaries can take a few seconds to index.");
    try {
      library = await call("open_folder", { path: folder });
      currentFolder = folder;
      applyDictionaryOrder(library.dictionary_order);
      const count = library.dictionaries.length;
      aboutButton.disabled = !count;
      orderButton.disabled = count < 2;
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
      } else if (showingAbout) {
        showAbout();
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

  function showAbout() {
    if (!library?.dictionaries.length) return;
    ++lookupRequest;
    showingAbout = true;
    const pages = library.dictionaries.map(({ id, title }) => ({ dict_id: id, title }));
    renderPages("About dictionaries", pages, "about");
  }

  function applyDictionaryOrder(files) {
    const ranks = new Map(files.map((file, index) => [file, index]));
    const rank = dictionary => ranks.get(dictionary.file) ?? files.length;
    library.dictionaries.sort((a, b) => rank(a) - rank(b));
  }

  function updateOrderButtons() {
    const index = orderList.selectedIndex;
    moveUpButton.disabled = index <= 0;
    moveDownButton.disabled = index < 0 || index >= orderList.length - 1;
  }

  function moveDictionary(delta) {
    const option = orderList.selectedOptions[0];
    const neighbor = orderList.options[orderList.selectedIndex + delta];
    if (!option || !neighbor) return;
    orderList.insertBefore(delta < 0 ? option : neighbor, delta < 0 ? neighbor : option);
    option.selected = true;
    updateOrderButtons();
  }

  // ------------------------------------------------------------ suggestions

  async function updateSuggestions() {
    const prefix = input.value.trim();
    const request = ++suggestRequest;
    if (!library) {
      renderSuggestions([]);
      return;
    }
    const words = await call("suggest_words", { prefix, limit: SUGGESTION_LIMIT });
    if (request === suggestRequest && prefix === input.value.trim()) renderSuggestions(words);
  }

  function clearSearch() {
    clearTimeout(suggestTimer);
    input.value = "";
    updateSuggestions();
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
    showingAbout = false;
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

    // Resolve the fallback against the requested word, even if the index
    // still shows results for an empty or earlier search.
    if (!results.length) {
      const [fallback] = await call("suggest_words", { prefix: word, limit: 1 });
      if (request !== lookupRequest) return;
      if (fallback && fallback !== word) {
        results = await call("lookup_word", { word: fallback });
        if (request !== lookupRequest) return;
        if (results.length) {
          if (suggestions[0] === fallback) select(0);
          renderDefinitions(fallback, results);
          return;
        }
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

  function showDictionaryJumps(visible) {
    dictionaryJumps.hidden = dictionariesDivider.hidden = !visible;
    dictionaryBody.classList.toggle("has-dictionary-jumps", visible);
  }

  function resetDefinitions() {
    closeSelectionMenu();
    definitions.replaceChildren();
    definitions.scrollTop = 0;
    entryFrames.clear();
    pageSections.length = 0;
    currentPage = null;
    expandButton.disabled = collapseButton.disabled = true;
    jumpList.replaceChildren();
    showDictionaryJumps(false);
  }

  function renderDefinitions(word, results) {
    if (!results.length) {
      showMessage(`No entry for “${word}”`, "Check the spelling or pick a word from the list.");
      return;
    }
    renderPages(word, results, `entry=${encodeURIComponent(word)}`);
  }

  function renderPages(title, results, query) {
    resetDefinitions();
    currentPage = { title, results, query };
    const heading = document.createElement("h1");
    heading.className = "headword";
    heading.textContent = title;
    definitions.appendChild(heading);

    showDictionaryJumps(true);
    expandButton.disabled = collapseButton.disabled = false;
    const resultsByDictionary = new Map(results.map(result => [result.dict_id, result]));
    for (const dictionary of library.dictionaries) {
      const result = resultsByDictionary.get(dictionary.id);
      if (!result) continue;
      const section = document.createElement("section");
      section.className = "dict-result";

      const header = document.createElement("button");
      header.type = "button";
      header.className = "dict-title";
      header.textContent = result.title;
      header.title = "Collapse or expand";
      if (query === "about" && dictionary.icon) {
        const icon = document.createElement("img");
        icon.alt = "";
        icon.addEventListener("error", () => {
          icon.remove();
          header.classList.remove("with-icon");
        }, { once: true });
        icon.src = resourceUrl(dictionary.id, dictionary.icon);
        header.prepend(icon);
        header.classList.add("with-icon");
      }

      const frame = document.createElement("iframe");
      frame.className = "dict-frame";
      frame.title = result.title;
      frame.setAttribute("sandbox", "allow-scripts");
      section.append(header, frame);
      definitions.appendChild(section);
      entryFrames.set(frame.contentWindow, { frame, dictId: result.dict_id });
      const page = { section, header, frame, url: `${dictionaryBase(result.dict_id)}?${query}` };
      setExpanded(page, expandAll || !pageSections.length);
      pageSections.push(page);
      header.addEventListener("click", () => {
        if (section.classList.contains("collapsed")) {
          openSection(page);
          header.scrollIntoView({ block: "nearest" });
        } else {
          setExpanded(page, false);
        }
      });

      const jump = document.createElement("button");
      jump.type = "button";
      const filename = dictionary.file.split(/[\\/]/).pop();
      jump.textContent = filename.replace(/\.mdx$/i, "");
      jump.title = dictionary.file;
      jump.addEventListener("click", () => {
        openSection(page);
        header.focus({ preventScroll: true });
        section.scrollIntoView({ block: "start" });
      });
      jumpList.appendChild(jump);
    }
  }

  function setExpanded({ section, header, frame, url }, expanded) {
    section.classList.toggle("collapsed", !expanded);
    header.setAttribute("aria-expanded", String(expanded));
    if (expanded && !frame.hasAttribute("src")) frame.src = url;
  }

  function openSection(page) {
    if (!expandAll) {
      for (const other of pageSections) {
        if (other !== page) setExpanded(other, false);
      }
    }
    setExpanded(page, true);
  }

  function setAllExpanded(expanded) {
    expandAll = expanded;
    expandButton.setAttribute("aria-pressed", String(expanded));
    for (const page of pageSections) setExpanded(page, expanded);
  }

  function dictionaryBase(dictId) {
    return `${resourceBase}${dictId}/`;
  }

  window.addEventListener("message", event => {
    const entry = entryFrames.get(event.source);
    if (!entry || event.origin !== "null" || !event.data) return;
    const { frame, dictId } = entry;
    const { type, value } = event.data;
    if (type === "height" && Number.isFinite(value)) {
      frame.style.height = `${Math.max(1, Math.min(value, 1_000_000))}px`;
    } else if (type === "anchor" && Number.isFinite(value)) {
      const offset = frame.getBoundingClientRect().top - definitions.getBoundingClientRect().top;
      definitions.scrollBy({ top: offset + value, behavior: "smooth" });
    } else if (type === "dismiss-menu") {
      closeSelectionMenu();
    } else if (type === "selection-menu" && typeof value?.text === "string" &&
        Number.isFinite(value.x) && Number.isFinite(value.y) && frame.getClientRects().length) {
      const bounds = frame.getBoundingClientRect();
      const style = getComputedStyle(frame);
      openSelectionMenu(
        value.text,
        bounds.left + parseFloat(style.paddingLeft) + value.x,
        bounds.top + parseFloat(style.paddingTop) + value.y,
        frame
      );
    } else if (typeof value === "string" && value.length <= 8192) {
      if (type === "lookup") lookup(safeDecode(value));
      if (type === "sound") playSound(resourceUrl(dictId, safeDecode(value)));
    }
  });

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

  function setupSidebarDivider(divider, sidebar, widthProperty, direction) {
    const minWidth = 120;
    const maxWidth = () => Math.floor(dictionaryBody.clientWidth * 0.33);
    const width = () => Math.round(sidebar.getBoundingClientRect().width);
    const updateRange = () => {
      if (divider.hidden || !width()) return;
      divider.setAttribute("aria-valuemax", maxWidth());
      divider.setAttribute("aria-valuenow", width());
    };
    const resize = nextWidth => {
      const clamped = Math.max(minWidth, Math.min(nextWidth, maxWidth()));
      dictionaryBody.style.setProperty(widthProperty, `${clamped}px`);
      updateRange();
    };
    divider.setAttribute("aria-valuemin", minWidth);
    const observer = new ResizeObserver(updateRange);
    observer.observe(sidebar);
    observer.observe(dictionaryBody);

    let drag;
    divider.addEventListener("pointerdown", event => {
      if (event.button !== 0 || !event.isPrimary) return;
      event.preventDefault();
      divider.focus();
      drag = { x: event.clientX, width: width() };
      divider.setPointerCapture(event.pointerId);
      divider.classList.add("dragging");
      dictionaryBody.classList.add("resizing-sidebars");
    });
    divider.addEventListener("pointermove", event => {
      if (!drag || !divider.hasPointerCapture(event.pointerId)) return;
      resize(drag.width + direction * (event.clientX - drag.x));
    });
    divider.addEventListener("lostpointercapture", () => {
      drag = null;
      divider.classList.remove("dragging");
      dictionaryBody.classList.remove("resizing-sidebars");
    });
    divider.addEventListener("keydown", event => {
      const widths = {
        ArrowLeft: width() - direction * 16,
        ArrowRight: width() + direction * 16,
        Home: minWidth,
        End: maxWidth(),
      };
      if (!Object.hasOwn(widths, event.key)) return;
      event.preventDefault();
      resize(widths[event.key]);
    });
  }

  // ----------------------------------------------------------------- events

  setupSidebarDivider(indexDivider, wordList, "--index-width", 1);
  setupSidebarDivider(dictionariesDivider, dictionaryJumps, "--dictionaries-width", -1);

  function openSelectionMenu(text, x, y, source) {
    if (!text.trim()) return;
    selectedText = text;
    menuSource = source;
    selectionMenu.hidden = false;
    selectionMenu.style.left = `${Math.max(0, Math.min(x, innerWidth - selectionMenu.offsetWidth))}px`;
    selectionMenu.style.top = `${Math.max(0, Math.min(y, innerHeight - selectionMenu.offsetHeight))}px`;
    lookupSelection.focus({ preventScroll: true });
  }

  function closeSelectionMenu(restoreFocus = false) {
    selectionMenu.hidden = true;
    if (restoreFocus) menuSource?.focus({ preventScroll: true });
    menuSource = null;
    selectedText = "";
  }

  definitions.addEventListener("contextmenu", event => {
    const selection = window.getSelection();
    const text = selection?.toString();
    if (!text?.trim() || !definitions.contains(selection.anchorNode)) return;
    event.preventDefault();
    openSelectionMenu(text, event.clientX, event.clientY, definitions);
  });
  lookupSelection.addEventListener("click", () => {
    const word = selectedText;
    closeSelectionMenu();
    input.focus();
    lookup(word);
  });
  copySelection.addEventListener("click", async () => {
    const text = selectedText;
    closeSelectionMenu(true);
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      const active = document.activeElement;
      const buffer = document.createElement("textarea");
      buffer.value = text;
      buffer.style.cssText = "position: fixed; opacity: 0;";
      document.body.appendChild(buffer);
      buffer.select();
      if (!document.execCommand("copy")) setStatus("Could not copy the selected text.");
      buffer.remove();
      active?.focus({ preventScroll: true });
    }
  });
  selectionMenu.addEventListener("keydown", event => {
    if (event.key === "Escape") closeSelectionMenu(true);
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      (document.activeElement === lookupSelection ? copySelection : lookupSelection).focus();
    }
  });
  selectionMenu.addEventListener("focusout", event => {
    if (event.relatedTarget && !selectionMenu.contains(event.relatedTarget)) closeSelectionMenu();
  });
  document.addEventListener("pointerdown", event => {
    if (!selectionMenu.contains(event.target)) closeSelectionMenu();
  }, true);
  definitions.addEventListener("scroll", () => closeSelectionMenu());
  window.addEventListener("resize", () => closeSelectionMenu());

  input.addEventListener("input", () => {
    clearTimeout(suggestTimer);
    suggestTimer = setTimeout(updateSuggestions, 80);
  });
  input.addEventListener("keydown", event => {
    if (event.key === "Enter") {
      event.preventDefault();
      lookup(input.value);
    } else if (event.key === "ArrowDown") {
      event.preventDefault();
      moveSelection(1);
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      moveSelection(-1);
    } else if (event.key === "Escape") {
      clearSearch();
    }
  });
  document.addEventListener("keydown", event => {
    if (!document.getElementById("tab-dictionary").classList.contains("active")) return;
    if (event.altKey && event.key === "ArrowLeft") goHistory(-1);
    if (event.altKey && event.key === "ArrowRight") goHistory(1);
  });
  document.getElementById("dict-search").addEventListener("click", () => lookup(input.value));
  document.getElementById("dict-clear").addEventListener("click", () => {
    clearSearch();
    input.focus();
  });
  backButton.addEventListener("click", () => goHistory(-1));
  forwardButton.addEventListener("click", () => goHistory(1));
  chooseButton.addEventListener("click", chooseFolder);
  aboutButton.addEventListener("click", showAbout);
  orderButton.addEventListener("click", () => {
    orderList.replaceChildren(...library.dictionaries.map(dictionary =>
      new Option(dictionary.title, dictionary.file)));
    orderList.selectedIndex = 0;
    updateOrderButtons();
    orderDialog.returnValue = "";
    orderDialog.showModal();
  });
  orderList.addEventListener("change", updateOrderButtons);
  moveUpButton.addEventListener("click", () => moveDictionary(-1));
  moveDownButton.addEventListener("click", () => moveDictionary(1));
  document.getElementById("dictionary-order-sort").addEventListener("click", () => {
    const selected = orderList.value;
    const options = [...orderList.options].sort((a, b) =>
      a.text.localeCompare(b.text, undefined, { numeric: true, sensitivity: "base" }));
    orderList.replaceChildren(...options);
    orderList.value = selected;
    updateOrderButtons();
  });
  orderDialog.addEventListener("close", async () => {
    if (orderDialog.returnValue !== "save") return;
    const folder = currentFolder;
    const files = Array.from(orderList.options, option => option.value);
    try {
      await call("save_dictionary_order", { folder, files });
    } catch (error) {
      setStatus(String(error));
      return;
    }
    if (!library || currentFolder !== folder) return;
    applyDictionaryOrder(files);
    if (currentPage) {
      const { title, results, query } = currentPage;
      renderPages(title, results, query);
    } else {
      showWelcome();
    }
  });
  expandButton.addEventListener("click", () => setAllExpanded(true));
  collapseButton.addEventListener("click", () => setAllExpanded(false));
  reloadButton.addEventListener("click", () => currentFolder && openFolder(currentFolder));

  // ---------------------------------------------------------------- startup

  (async () => {
    const saved = await call("saved_folder");
    if (saved) {
      await openFolder(saved);
    } else {
      showMessage(
        "Welcome to MDict Rust",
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
