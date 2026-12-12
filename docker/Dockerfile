FROM rust:1.89-bookworm

ENV RUSTUP_TOOLCHAIN=1.89.0

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        fuse3 \
        fio \
        git \
        pkg-config \
        sqlite3 \
        time \
    && rm -rf /var/lib/apt/lists/*

RUN rustup component add clippy rustfmt \
    && rustup target add thumbv7em-none-eabihf

WORKDIR /ito

CMD ["bash"]