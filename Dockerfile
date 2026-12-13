# Built natively on each runner (amd64 on x86, arm64 on a real ARM runner), no QEMU.
FROM rust:1-alpine AS build
RUN apk add --no-cache musl-dev ca-certificates tzdata
WORKDIR /src
# Build dependencies first so code changes don't rebuild them (this layer is reused from the GHA cache)
COPY Cargo.toml Cargo.lock ./
RUN mkdir src && echo 'fn main() {}' > src/main.rs && cargo build --release --locked && rm -rf src
COPY src ./src
RUN touch src/main.rs && cargo build --release --locked

FROM alpine:3
# Certificates and time zones are plain data files: copy them instead of a second apk install
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=build /usr/share/zoneinfo /usr/share/zoneinfo
COPY --from=build /src/target/release/oci-arm-capacity /usr/local/bin/oci-arm-capacity
WORKDIR /data
ENTRYPOINT ["oci-arm-capacity"]
