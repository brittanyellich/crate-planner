FROM rust:1.100.0-bookworm AS build
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY src/ src/
COPY docs/ docs/
COPY web/ web/
RUN cargo build --locked --release --bin space-templates

FROM debian:bookworm-slim
RUN apt-get update && apt-get install --yes --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=build /build/target/release/space-templates /usr/local/bin/
COPY templates/planner/ /app/planner/
COPY LICENSE THIRD_PARTY_NOTICES.md /app/
COPY web/weekly/FONT-LICENSES.txt /app/FONT-LICENSES.txt
COPY web/vendor/markdown-it.LICENSE /app/MARKDOWN-LICENSES.txt
USER 65532:65532
ENV SPACE_MCP_BIND=0.0.0.0:8080
EXPOSE 8080
ENTRYPOINT ["space-templates", "mcp-hosted-signin", "/app/planner"]
