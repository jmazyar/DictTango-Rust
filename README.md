# DictTango

DictTango is a Rust and Tauri v2 desktop application.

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

The GitHub release includes Windows installer packages and `DictTango-portable-win64.zip`. Use an installer for a standard installation, or extract the ZIP and run `DictTango.exe` without installing DictTango. The computer must have the Microsoft Edge WebView2 Runtime, which is already present on most current Windows systems.
The portable ZIP is also available as a downloadable artifact on the workflow run for 30 days.

Put external dictionary files in `dictionary-files/` on the host. The Compose service mounts that directory at `/data/dictionaries`, and its contents persist when the container is removed. The current app still uses its bundled dataset and does not import files from this directory yet.

To open a shell in the build container:

```bash
LOCAL_UID="$(id -u)" LOCAL_GID="$(id -g)" docker compose run --build --rm --entrypoint bash tauri
```

To remove the image and cached Cargo dependencies:

```bash
docker compose down --volumes
```
