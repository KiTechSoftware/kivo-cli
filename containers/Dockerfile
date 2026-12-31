FROM rust:1.100.1-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --locked --release

FROM debian:bookworm-slim
COPY --from=build /src/target/release/kivo /usr/local/bin/kivo
WORKDIR /work
USER 65532:65532
ENTRYPOINT ["/usr/local/bin/kivo"]
CMD ["--help"]
