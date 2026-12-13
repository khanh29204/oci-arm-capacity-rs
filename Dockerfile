FROM rust:1-alpine AS build
RUN apk add --no-cache musl-dev
WORKDIR /src
# Build dependencies first so code changes don't rebuild them
COPY Cargo.toml Cargo.lock ./
RUN mkdir src && echo 'fn main() {}' > src/main.rs && cargo build --release --locked && rm -rf src
COPY src ./src
RUN touch src/main.rs && cargo build --release --locked

FROM alpine:3
RUN apk add --no-cache ca-certificates tzdata
COPY --from=build /src/target/release/oci-arm-capacity /usr/local/bin/oci-arm-capacity
WORKDIR /data
ENTRYPOINT ["oci-arm-capacity"]
