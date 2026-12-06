# Build: one static-ish Rust binary; templates are compiled into it.
FROM rust:1-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY templates ./templates
RUN cargo build --release --locked

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=build /src/target/release/founder-outreach /usr/local/bin/founder-outreach
COPY static ./static
COPY data/*.csv ./data/
ENV APP_ROOT=/app DB_PATH=/app/state/app.db BIND=0.0.0.0:8080
RUN mkdir -p /app/state
EXPOSE 8080
CMD ["founder-outreach"]
