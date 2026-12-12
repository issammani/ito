#!/usr/bin/env bash

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

IMAGE_SIZE=64
FILE_SIZE=1M
BLOCK_SIZE=4k
RUNS=5

if [[ "$(uname -s)" != "Linux" ]]; then
    echo "Comparative benchmarks require Linux."
    exit 1
fi

cargo build \
    --release \
    --manifest-path "$ROOT/tools/fuse/Cargo.toml"

ITO="${CARGO_TARGET_DIR:-$ROOT/tools/fuse/target}/release/ito"

TEST_DIR="$(mktemp -d)"
MOUNT="$TEST_DIR/mnt"

ITO_PID=""
CURRENT_FS=""

mkdir -p "$MOUNT"

cleanup() {
    if mountpoint -q "$MOUNT"; then
        if [[ "$CURRENT_FS" == "ito" ]]; then
            fusermount3 -u "$MOUNT" || return 1
        else
            umount "$MOUNT" || return 1
        fi
    fi

    if [[ -n "$ITO_PID" ]]; then
        wait "$ITO_PID" 2>/dev/null || true
    fi

    rm -rf "$TEST_DIR"
}

trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

mount_image() {
    local filesystem="$1"
    local image="$2"

    CURRENT_FS="$filesystem"

    case "$filesystem" in
        ito)
            "$ITO" mount "$image" "$MOUNT" &
            ITO_PID=$!

            for ((attempt = 0; attempt < 100; attempt++)); do
                if mountpoint -q "$MOUNT"; then
                    return
                fi

                if ! kill -0 "$ITO_PID" 2>/dev/null; then
                    echo "Ito exited before mounting"
                    return 1
                fi

                sleep 0.1
            done

            echo "Timed out waiting for Ito"
            return 1
            ;;
        ext4)
            mount -t ext4 -o loop "$image" "$MOUNT"
            ;;
        btrfs)
            mount -t btrfs -o loop,compress=zstd "$image" "$MOUNT"
            ;;
    esac
}

unmount_image() {
    sync

    if [[ "$CURRENT_FS" == "ito" ]]; then
        fusermount3 -u "$MOUNT"
        wait "$ITO_PID"
        ITO_PID=""
    else
        umount "$MOUNT"
    fi

    CURRENT_FS=""
}

format_image() {
    local filesystem="$1"
    local image="$2"

    case "$filesystem" in
        ito)
            "$ITO" format "$image" "$IMAGE_SIZE"
            ;;
        ext4)
            truncate -s "${IMAGE_SIZE}M" "$image"

            mkfs.ext4 \
                -q -F \
                -E lazy_itable_init=0,lazy_journal_init=0 \
                "$image"
            ;;
        btrfs)
            truncate -s 256M "$image"
            mkfs.btrfs -q -f "$image"
            ;;
    esac
}

run_io() {
    local workload="$1"
    local run="$2"

    echo
    echo "Workload: $workload ($run/$RUNS)"

    fio \
        --name="$workload" \
        --filename="$MOUNT/benchmark.bin" \
        --size="$FILE_SIZE" \
        --bs="$BLOCK_SIZE" \
        --rw="$workload" \
        --ioengine=sync \
        --iodepth=1 \
        --numjobs=1 \
        --direct=0 \
        --overwrite=1 \
        --refill_buffers=1 \
        --randrepeat=1 \
        --fsync=1 \
        --group_reporting \
        --eta=never \
        --output-format=terse
}

benchmark_io() {
    echo
    echo "==> I/O performance"

    for ((run = 1; run <= RUNS; run++)); do
        rm -f "$MOUNT/benchmark.bin"

        dd if="$TEST_DIR/random.bin" \
            of="$MOUNT/benchmark.bin" \
            bs=4096 conv=fsync status=none

        run_io write "$run"
        run_io read "$run"
        run_io randwrite "$run"
        run_io randread "$run"
    done

    rm "$MOUNT/benchmark.bin"
}

benchmark_metadata() {
    echo
    echo "==> Small-file operations"

    mkdir "$MOUNT/small"

    echo "Creating 256 small files"

    time (
        for ((i = 0; i < 256; i++)); do
            printf 'Hello, Ito!' > "$MOUNT/small/file-$i"
        done

        sync
    )

    echo "Reading 256 small files"

    time (
        for ((i = 0; i < 256; i++)); do
            cat "$MOUNT/small/file-$i" > /dev/null
        done
    )

    echo "Deleting 256 small files"

    time (
        for ((i = 0; i < 256; i++)); do
            rm "$MOUNT/small/file-$i"
        done

        sync
    )

    rmdir "$MOUNT/small"
}

used_bytes() {
    local filesystem="$1"
    local image="$2"

    if [[ "$filesystem" == "ito" ]]; then
        "$ITO" stats "$image" |
            awk '$1 == "Used" { printf "%.0f\n", $2 * 4096 }'
    else
        df -B1 --output=used "$MOUNT" |
            tail -n 1 |
            tr -d ' '
    fi
}

measure_storage() {
    local filesystem="$1"
    local image="$2"
    local workload="$3"

    local before
    local after

    if [[ "$filesystem" == "ito" ]]; then
        unmount_image
        before="$(used_bytes "$filesystem" "$image")"
        mount_image "$filesystem" "$image"
    else
        sync
        before="$(used_bytes "$filesystem" "$image")"
    fi

    case "$workload" in
        zero)
            dd if=/dev/zero \
                of="$MOUNT/storage.bin" \
                bs=4096 count=256 conv=fsync status=none
            ;;
        repeated)
            dd if="$TEST_DIR/repeated.bin" \
                of="$MOUNT/storage.bin" \
                bs=4096 conv=fsync status=none
            ;;
        random)
            dd if="$TEST_DIR/random.bin" \
                of="$MOUNT/storage.bin" \
                bs=4096 conv=fsync status=none
            ;;
        sparse)
            truncate -s "$FILE_SIZE" "$MOUNT/storage.bin"
            ;;
    esac

    sync

    if [[ "$filesystem" == "ito" ]]; then
        unmount_image
        after="$(used_bytes "$filesystem" "$image")"
        mount_image "$filesystem" "$image"
    else
        after="$(used_bytes "$filesystem" "$image")"
    fi

    local allocated=$((after - before))

    printf '%-12s %-12s %12d %12d\n' \
        "$filesystem" "$workload" 1048576 "$allocated"

    rm "$MOUNT/storage.bin"
    sync
}

benchmark_storage() {
    local filesystem="$1"
    local image="$2"

    echo
    echo "==> Storage consumption"

    printf '%-12s %-12s %12s %12s\n' \
        "Filesystem" "Workload" "Logical (B)" "Allocated (B)"

    for workload in zero repeated random sparse; do
        measure_storage "$filesystem" "$image" "$workload"
    done
}

benchmark_filesystem() {
    local filesystem="$1"
    local image="$TEST_DIR/$filesystem.img"

    echo
    echo "========================================"
    echo "Filesystem: $filesystem"
    echo "========================================"

    format_image "$filesystem" "$image"
    mount_image "$filesystem" "$image"

    benchmark_io
    benchmark_metadata
    benchmark_storage "$filesystem" "$image"

    unmount_image
}

dd if=/dev/urandom \
    of="$TEST_DIR/random.bin" \
    bs=4096 count=256 status=none

dd if=/dev/zero bs=4096 count=256 status=none |
    tr '\000' 'A' > "$TEST_DIR/repeated.bin"

echo "Ito: comparative filesystem benchmarks"
echo "Kernel: $(uname -r)"
echo "Architecture: $(uname -m)"
echo "File size: $FILE_SIZE"
echo "I/O block size: $BLOCK_SIZE"
echo "Runs: $RUNS"

benchmark_filesystem ito

if command -v mkfs.ext4 >/dev/null &&
    grep -qw ext4 /proc/filesystems; then
    benchmark_filesystem ext4
else
    echo
    echo "Skipping ext4: unavailable"
fi

if command -v mkfs.btrfs >/dev/null &&
    grep -qw btrfs /proc/filesystems; then
    benchmark_filesystem btrfs
else
    echo
    echo "Skipping Btrfs: unavailable"
fi

echo
echo "==> Comparative benchmarks completed"