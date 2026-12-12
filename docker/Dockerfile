FROM rust:1.89-bookworm

ENV RUSTUP_TOOLCHAIN=1.89.0

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        btrfs-progs \
        e2fsprogs \
        fuse3 \
        fio \
        git \
        pkg-config \
        sqlite3 \
        time \
    && rm -rf /var/lib/apt/lists/*

RUN rustup component add clippy rustfmt \
    && rustup target add thumbv7em-none-eabihf

COPY docker/entrypoint.sh /usr/local/bin/ito-entrypoint

RUN chmod +x /usr/local/bin/ito-entrypoint

WORKDIR /ito

ENTRYPOINT ["/usr/local/bin/ito-entrypoint"]

CMD ["bash"]