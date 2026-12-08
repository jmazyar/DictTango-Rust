# MDict Rust

MDict Rust is a desktop dictionary for MDict files, built with Rust and Tauri v2.

![MDict Rust interface with the folder path, dictionary names, and entry contents hidden](docs/mdict-rust-screenshot.png)

## Using the dictionary

1. Start MDict Rust and click **Choose folder…**.
2. Select the folder that holds your MDict dictionaries. Every `.mdx` file in the folder and its sub-folders is loaded. Matching resource files (`name.mdd`, `name.1.mdd`, …) and files next to the `.mdx` (for example its `.css`) supply images, sounds, and styles.
3. Type a word. Matching headwords appear in the list on the left; press Enter, click a word, or use the arrow keys to see its definitions from every dictionary that contains it.

The chosen folder is remembered and reopened on the next start. Click ⟳ after adding or removing dictionary files.

- Links between entries (`entry://`) open the linked word; use ← / → (or Alt+Left / Alt+Right) to go back and forward.
- Sound links (`sound://`) and audio players in entries play audio stored in the `.mdd` files (MP3, WAV, OGG, M4A). Speex pronunciations (`.spx`), common in older dictionaries, are converted to WAV on the fly, because web views cannot play Speex.
- Click a dictionary's title bar to collapse or expand its section.
- Select a dictionary in the right-hand **Dictionaries** list to jump to its definition for the current word.
- Click **About dictionaries** after a folder loads to browse the About pages for all loaded dictionaries. The list on the right jumps to each page.
- Each lookup opens the first matching dictionary. Opening another closes the previous one. **Expand all** lets sections stay open together, and **Collapse all** closes them and returns to single-section mode.
- Use **Dictionary order** to move dictionaries up or down or sort them by title. The app remembers the order for each folder and uses it for lookups and About pages.
- Select a word in a definition, right-click, and choose **Look up selection**.
- Use **Always on top** to keep the window above other windows. **Hide to tray** hides the window. Choose **Show MDict Rust** in the tray menu to bring it back, or **Quit** to exit.
- Entries can use inline scripts and styles, plus local dictionary resources, for controls such as expandable sections.

Supported: MDict format versions 1.x and 2.x with zlib, LZO, or no compression, including dictionaries with an encrypted key index. Not supported: dictionaries that require a registration code, and the MDict 3.0 format.

The **Character Components** tab contains the built-in Chinese character component search: pick components from the on-screen keyboard, or type them, to find characters that contain them.

## Build with Docker Compose

Docker and the Compose plugin are the only host build requirements. The container installs Rust, Tauri CLI, and the Linux libraries needed to build; none of those build dependencies need to be installed on the host.

Run the build from the repository root:

```bash
LOCAL_UID="$(id -u)" LOCAL_GID="$(id -g)" docker compose run --build --rm tauri
```

Linux bundles are written to `src-tauri/target/release/bundle/`. They are built for Linux; this setup does not cross-compile Windows installers.

## Portable Windows release

Push a version tag such as `v2.0.0` to trigger the Windows x64 build:

```bash
git tag v2.0.0
git push origin v2.0.0
```

To remove the tag locally and from GitHub, replace `v2.0.0` with the tag you want to delete. Run the second command only if you pushed the tag.

```bash
git tag -d v2.0.0
git push origin --delete tag v2.0.0
```

The release workflow builds Windows installer packages and `MDict-Rust-portable-win64.zip`. Use an installer for a standard installation, or extract the ZIP and run `MDict-Rust.exe` directly. The computer must have the Microsoft Edge WebView2 Runtime, which is already present on most current Windows systems.
The portable ZIP is also available as a downloadable artifact on the workflow run for 30 days.

Run the app from a folder you can write to. It creates `mdict-data` beside the executable and stores the selected dictionary folder and dictionary order in `mdict-data/settings.json`. On Windows and Linux, the embedded browser stores its cache under `mdict-data/webview`. On macOS, the embedded browser uses an in-memory profile.

If you have an `M Dict` folder next to the executable, the app opens it the first time you run it. Dictionary files are read in place.

`dictionary-files/` is a convenient, git-ignored place to keep your own `.mdx`/`.mdd` files; select it (or any other folder) with **Choose folder…** in the app. The Compose service also mounts it at `/data/dictionaries` in the build container.

To run the unit tests in the build container:

```bash
LOCAL_UID="$(id -u)" LOCAL_GID="$(id -g)" docker compose run --build --rm tauri cargo test --manifest-path src-tauri/Cargo.toml
```

To open a shell in the build container:

```bash
LOCAL_UID="$(id -u)" LOCAL_GID="$(id -g)" docker compose run --build --rm --entrypoint bash tauri
```

To remove the image and cached Cargo dependencies:

```bash
docker compose down --volumes
```
