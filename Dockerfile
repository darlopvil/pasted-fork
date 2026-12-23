FROM rust:alpine AS builder

RUN apk add --no-cache -U musl-dev openssl-dev
ENV OPENSSL_DIR=/usr

WORKDIR /usr/src/pasted
COPY . .

# Keep the crate registry and target/ between builds so only what changed is
# recompiled. Cache mounts are not part of the image, so the binary is copied
# out of target/ in the same step.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/src/pasted/target \
    cargo build --release --locked --features include_templates \
    && cp target/release/pasted /usr/local/bin/pasted-release

FROM alpine:latest

COPY --from=builder /usr/local/bin/pasted-release /usr/local/bin/pasted/pasted

WORKDIR /usr/local/bin/pasted

# Busybox's wget comes with Alpine. The check asks /healthz, which never
# reaches upstream sites.
HEALTHCHECK --interval=30s --timeout=5s --start-period=15s --retries=3 \
    CMD wget -q -O /dev/null "http://127.0.0.1:${PORT:-3000}/healthz" || exit 1

CMD ["./pasted"]
