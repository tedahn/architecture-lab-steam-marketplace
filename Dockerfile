# syntax=docker/dockerfile:1
FROM rust:1.94-bookworm AS builder
WORKDIR /app
COPY . .
RUN cargo build --release -p server -p load-gen

FROM debian:bookworm-slim
WORKDIR /app
COPY --from=builder /app/target/release/server /usr/local/bin/server
COPY --from=builder /app/target/release/load-gen /usr/local/bin/load-gen
COPY dashboard /app/dashboard
ENV DASHBOARD_DIR=/app/dashboard
EXPOSE 8080 9001
CMD ["server"]
