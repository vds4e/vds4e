FROM rust:1.91.1-slim-bookworm AS builder

RUN apt-get update && apt-get install -y --no-install-recommends \
    gcc \
    libc6-dev \
    pkg-config \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /src
COPY . .

RUN cargo build --locked --release -p vds-mcp --bin vds-mcp

FROM debian:bookworm-slim AS runtime

RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --system vds4e \
    && useradd --system --gid vds4e --home-dir /nonexistent --shell /usr/sbin/nologin vds4e

COPY --from=builder /src/target/release/vds-mcp /usr/local/bin/vds-mcp

LABEL org.opencontainers.image.source="https://github.com/vds4e/vds4e" \
      org.opencontainers.image.licenses="Apache-2.0" \
      org.opencontainers.image.description="Model Context Protocol (MCP) server for VDS4E virtual Embedded Linux peripherals" \
      io.modelcontextprotocol.server.name="io.github.vds4e/vds4e"

USER vds4e
ENTRYPOINT ["vds-mcp"]
