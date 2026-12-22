# Headless Weave for Ubuntu servers: CLI, REST API, MCP and the web editor.
FROM node:22-bookworm-slim AS ui
WORKDIR /src/ui
COPY ui/package.json ui/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY ui/ ./
COPY docs/guide /src/docs/guide
RUN npm run build

FROM rust:1-bookworm AS build
WORKDIR /src
COPY . .
COPY --from=ui /src/ui/dist ui/dist
RUN cargo build --release -p weave-cli

FROM debian:bookworm-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends chromium ca-certificates fonts-liberation \
 && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/weave /usr/local/bin/weave
# Chromium's sandbox needs user namespaces, which most containers lack.
ENV WEAVE_NO_SANDBOX=1
WORKDIR /work
ENTRYPOINT ["weave"]
CMD ["--help"]
