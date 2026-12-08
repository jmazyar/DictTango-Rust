const invoke = (...args) => window.__TAURI__.core.invoke(...args);
const queryInput = document.getElementById("query");
const matchesElement = document.getElementById("matches");
const summaryElement = document.getElementById("summary");
const variantInput = document.getElementById("variant");
const blockNames = ["BMP","ExA","ExB","ExC","ExD","ExE","ExF","ExG","ExH","CMP","SUP","OTH"];
const enabledBlocks = new Set(blockNames);
let categories = [];
let selectedCategory = 0;
let keyboardGroups = [];
let debounceTimer;

async function search() {
  const query = queryInput.value.trim();
  if (!query) {
    matchesElement.replaceChildren();
    summaryElement.textContent = "Ready";
    return;
  }
  const response = await invoke("search_components", {
    query,
    variant: variantInput.checked,
    enabledBlocks: [...enabledBlocks],
    limit: 99
  });
  renderMatches(response.matches, query, response.elapsed_ms);
}

function renderMatches(matches, query, elapsedMs) {
  matchesElement.replaceChildren();
  for (const result of matches) {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "match";
    button.dataset.block = result.block;
    button.textContent = result.word;
    button.title = `Components: ${result.minimum_components || result.components}`;
    button.addEventListener("click", () => {
      queryInput.value = result.word;
      search();
    });
    matchesElement.appendChild(button);
  }
  summaryElement.textContent =
    `“${query}”: ${matches.length >= 99 ? "more than " : ""}${matches.length} ` +
    `character${matches.length === 1 ? "" : "s"} (${elapsedMs / 1000} s)`;
}

function appendComponent(component) {
  queryInput.value += component;
  queryInput.focus();
  search();
}

async function decompose() {
  const word = queryInput.value.trim();
  if (!word) return;
  const result = await invoke("decompose", { word });
  if (result) queryInput.value = result;
  search();
}

async function loadKeyboard() {
  categories = await invoke("get_keyboard");
  const categoryElement = document.getElementById("categories");
  categoryElement.replaceChildren();
  categories.forEach((category, index) => {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "category";
    button.textContent = category.name;
    button.addEventListener("click", () => selectCategory(index));
    categoryElement.appendChild(button);
  });
  selectCategory(0);
}

function splitKeyboardGroups(category) {
  const raw = category.groups || [];
  if (!raw.length) return [];
  return raw.map(group => [...group].filter(ch => ch !== ","));
}

function selectCategory(index) {
  selectedCategory = index;
  document.querySelectorAll(".category").forEach((element, i) =>
    element.classList.toggle("active", i === index)
  );
  keyboardGroups = splitKeyboardGroups(categories[index]);
  renderKeyboard(keyboardGroups);
}

function renderKeyboard(groups) {
  const keyboard = document.getElementById("keyboard");
  keyboard.replaceChildren();
  for (const group of groups) {
    for (const component of group) {
      if (!component.trim()) continue;
      const key = document.createElement("button");
      key.type = "button";
      key.className = "key";
      key.textContent = component;
      key.title = component;
      key.addEventListener("click", () => appendComponent(component));
      keyboard.appendChild(key);
    }
  }
}

function setupBlocks() {
  const labels = {
    BMP:"Basic", ExA:"Ext. A", ExB:"Ext. B", ExC:"Ext. C", ExD:"Ext. D",
    ExE:"Ext. E", ExF:"Ext. F", ExG:"Ext. G", ExH:"Ext. H",
    CMP:"Compatibility", SUP:"Private use", OTH:"Other"
  };
  const container = document.getElementById("block-options");
  for (const block of blockNames) {
    const label = document.createElement("label");
    const checkbox = document.createElement("input");
    checkbox.type = "checkbox";
    checkbox.checked = true;
    checkbox.addEventListener("change", () => {
      if (checkbox.checked) enabledBlocks.add(block);
      else enabledBlocks.delete(block);
      search();
    });
    label.append(checkbox, document.createTextNode(labels[block]));
    container.appendChild(label);
  }
  document.getElementById("block-toggle").addEventListener("click", () =>
    container.classList.toggle("open")
  );
}

document.getElementById("clear").addEventListener("click", () => {
  queryInput.value = "";
  queryInput.focus();
  search();
});
document.getElementById("backspace").addEventListener("click", () => {
  queryInput.value = [...queryInput.value].slice(0, -1).join("");
  search();
});
document.getElementById("decompose").addEventListener("click", decompose);
document.getElementById("search").addEventListener("click", search);
variantInput.addEventListener("change", search);
queryInput.addEventListener("input", () => {
  clearTimeout(debounceTimer);
  debounceTimer = setTimeout(search, 120);
});
queryInput.addEventListener("keydown", event => {
  if (event.key === "Enter") search();
  if (event.key === "Escape") {
    queryInput.value = "";
    search();
  }
});

document.querySelectorAll(".tab").forEach(tab =>
  tab.addEventListener("click", () => {
    document.querySelectorAll(".tab").forEach(t => t.classList.toggle("active", t === tab));
    document.querySelectorAll(".tab-panel").forEach(panel =>
      panel.classList.toggle("active", panel.id === `tab-${tab.dataset.tab}`)
    );
  })
);

setupBlocks();
loadKeyboard();

(() => {
  const onTop = document.getElementById("window-on-top");
  const toTray = document.getElementById("window-to-tray");
  const errorMessage = document.getElementById("window-error");

  async function runWindowAction(button, action) {
    errorMessage.hidden = true;
    button.disabled = true;
    try {
      await action();
    } catch (error) {
      errorMessage.textContent = String(error);
      errorMessage.hidden = false;
    } finally {
      button.disabled = false;
    }
  }

  onTop.addEventListener("click", () => runWindowAction(onTop, async () => {
    const enabled = onTop.getAttribute("aria-pressed") !== "true";
    await window.__TAURI__.core.invoke("set_window_on_top", { enabled });
    onTop.setAttribute("aria-pressed", String(enabled));
  }));
  toTray.addEventListener("click", () => runWindowAction(toTray, () => {
    return window.__TAURI__.core.invoke("hide_to_tray");
  }));
})();
