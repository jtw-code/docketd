# Build only the test toolchain, with an empty context.
FROM node:22-bookworm-slim AS node
FROM rust:1-slim
COPY --from=node /usr/local/bin/node /usr/local/bin/node
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
  build-essential libwebkit2gtk-4.1-dev libxdo-dev libssl-dev libayatana-appindicator3-dev \
  librsvg2-dev libdbus-1-dev pkg-config file xvfb xauth dbus-x11 fonts-dejavu-core procps \
  && rm -rf /var/lib/apt/lists/*
WORKDIR /source
