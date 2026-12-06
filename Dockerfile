FROM rust:1-bookworm

ENV DEBIAN_FRONTEND=noninteractive \
    CARGO_HOME=/usr/local/cargo

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        build-essential \
        curl \
        file \
        libayatana-appindicator3-dev \
        libgtk-3-dev \
        libssl-dev \
        librsvg2-dev \
        libwebkit2gtk-4.1-dev \
        libxdo-dev \
        patchelf \
    && rm -rf /var/lib/apt/lists/*

RUN cargo install tauri-cli --locked \
    && mkdir -p /usr/local/cargo/registry /usr/local/cargo/git \
    && chmod -R a+rwx /usr/local/cargo/registry /usr/local/cargo/git

WORKDIR /workspace

CMD ["cargo", "tauri", "build"]
