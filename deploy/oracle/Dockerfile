# Compila dch-server para las dos máquinas gratuitas de Oracle: AMD (x86_64) y Ampere (aarch64).
# Uso, desde la raíz: docker build -f deploy/oracle/Dockerfile -o target/oracle .
FROM rust:1-slim-bookworm AS build
RUN apt-get update && apt-get install -y --no-install-recommends gcc-aarch64-linux-gnu libc6-dev-arm64-cross \
 && rustup target add aarch64-unknown-linux-gnu
ENV CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p dch-server --target x86_64-unknown-linux-gnu --target aarch64-unknown-linux-gnu

FROM scratch
COPY --from=build /src/target/x86_64-unknown-linux-gnu/release/dch-server /dch-server-x86_64
COPY --from=build /src/target/aarch64-unknown-linux-gnu/release/dch-server /dch-server-aarch64
COPY deploy/oracle/instalar.sh /instalar.sh
