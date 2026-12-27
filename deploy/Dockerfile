# Servidor de DCH Remote. Se construye desde la raíz del proyecto (ver compose.yaml).
FROM rust:1-slim-bookworm AS build
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p dch-server

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/* \
 && useradd --system --uid 10001 dch && mkdir /datos && chown dch /datos
COPY --from=build /src/target/release/dch-server /usr/local/bin/dch-server
USER dch
VOLUME /datos
ENTRYPOINT ["dch-server", "--datos", "/datos"]
