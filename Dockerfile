# syntax=docker/dockerfile:1

FROM docker.io/lukemathwalker/cargo-chef:latest-rust-1-bookworm AS chef
WORKDIR /app

FROM chef AS planner
COPY . .
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS builder
COPY --from=planner /app/recipe.json recipe.json
RUN cargo chef cook --release --locked --package lomus-server --recipe-path recipe.json

COPY . .
ENV SQLX_OFFLINE=true
RUN cargo build --release --locked --bin lomus-server

FROM gcr.io/distroless/cc-debian12 AS runtime
WORKDIR /app
COPY --from=builder /app/target/release/lomus-server /usr/local/bin/lomus-server

USER 65532:65532
ENV RUST_LOG=lomus_server=info,lomus_core=info
EXPOSE 8080

ENTRYPOINT ["/usr/local/bin/lomus-server"]
