# The server, for a container: docker build -t neutrino .
FROM rust:1.100-slim-bookworm AS build
WORKDIR /src
COPY keys keys
COPY server server
RUN mkdir /data
RUN cargo build --release --locked --manifest-path server/Cargo.toml --bin chat-server

FROM gcr.io/distroless/cc-debian12:nonroot
COPY --from=build /src/server/target/release/chat-server /chat-server
COPY --from=build --chown=nonroot:nonroot /data /data
ENV PORT=8080 DATABASE_PATH=/data/neutrino.db FILES_DIR=/data/files
EXPOSE 8080
ENTRYPOINT ["/chat-server"]
