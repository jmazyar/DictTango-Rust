# DictTango

DictTango is a Rust and Tauri v2 desktop application.

## Build with Docker Compose

Docker and the Compose plugin are the only host build requirements. The container installs Rust, Tauri CLI, and the Linux libraries needed to build; none of those build dependencies need to be installed on the host.

Run the build from the repository root:

```bash
LOCAL_UID="$(id -u)" LOCAL_GID="$(id -g)" docker compose run --build --rm tauri
```

Linux bundles are written to `src-tauri/target/release/bundle/`. They are built for Linux; this setup does not cross-compile Windows installers.

Put external dictionary files in `dictionary-files/` on the host. The Compose service mounts that directory at `/data/dictionaries`, and its contents persist when the container is removed. The current app still uses its bundled dataset and does not import files from this directory yet.

To open a shell in the build container:

```bash
LOCAL_UID="$(id -u)" LOCAL_GID="$(id -g)" docker compose run --build --rm --entrypoint bash tauri
```

To remove the image and cached Cargo dependencies:

```bash
docker compose down --volumes
```
