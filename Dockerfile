FROM rust:1-bookworm AS builder

WORKDIR /usr/src/app
COPY . .
RUN cargo build --release --bin cmp

FROM debian:bookworm-slim

RUN apt-get update \
  && apt-get install -y --no-install-recommends ca-certificates \
  && rm -rf /var/lib/apt/lists/*

COPY --from=builder /usr/src/app/target/release/cmp /usr/local/bin/cmp

ENV CMP_DB_PATH=/tmp/codememory_prime.db

ENTRYPOINT ["cmp"]
