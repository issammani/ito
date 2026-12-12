#!/usr/bin/env bash

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

if [[ "$(uname -s)" != "Linux" ]]; then
    echo "Integration tests require Linux."
    echo "Run: ./scripts/sandbox.sh ./scripts/integration.sh"
    exit 1
fi

cargo build \
    --release \
    --manifest-path "$ROOT/tools/fuse/Cargo.toml"

ITO="${CARGO_TARGET_DIR:-$ROOT/tools/fuse/target}/release/ito"

TEST_DIR="$(mktemp -d)"
IMAGE="$TEST_DIR/ito.img"
MOUNT="$TEST_DIR/mnt"

ITO_PID=""
PASSED=0

mkdir -p "$MOUNT"

cleanup() {
    if mountpoint -q "$MOUNT"; then
        fusermount3 -u "$MOUNT" || return 1
    fi

    if [[ -n "$ITO_PID" ]]; then
        kill "$ITO_PID" 2>/dev/null || true
        wait "$ITO_PID" 2>/dev/null || true
    fi

    rm -rf "$TEST_DIR"
}

trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

mount_image() {
    "$ITO" mount "$IMAGE" "$MOUNT" &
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

    echo "Timed out waiting for Ito to mount"
    return 1
}

unmount_image() {
    fusermount3 -u "$MOUNT"
    wait "$ITO_PID"
    ITO_PID=""
}

assert_equal() {
    local expected="$1"
    local actual="$2"

    if [[ "$expected" != "$actual" ]]; then
        echo "Assertion failed"
        echo "Expected: $expected"
        echo "Actual:   $actual"
        return 1
    fi
}

pass() {
    PASSED=$((PASSED + 1))
    printf '  PASS  %s\n' "$1"
}

used_blocks() {
    "$ITO" stats "$IMAGE" |
        awk '$1 == "Used" { print $2 }'
}

echo
echo "Ito: mounted filesystem integration tests"
echo

"$ITO" format "$IMAGE" 64

BASELINE="$(used_blocks)"

assert_equal "3" "$BASELINE"
pass "empty filesystem allocation"

mount_image

# File creation and reading.

printf 'Hello, Ito!' > "$MOUNT/hello.txt"

assert_equal "Hello, Ito!" "$(cat "$MOUNT/hello.txt")"
assert_equal "11" "$(stat -c '%s' "$MOUNT/hello.txt")"

pass "file creation and reading"

# Empty files.

touch "$MOUNT/empty.txt"

assert_equal "0" "$(stat -c '%s' "$MOUNT/empty.txt")"

pass "empty file creation"

# Overwriting.

printf 'replacement' > "$MOUNT/hello.txt"

assert_equal "replacement" "$(cat "$MOUNT/hello.txt")"

pass "file overwrite"

# Appending.

printf ' appended' >> "$MOUNT/hello.txt"

assert_equal \
    "replacement appended" \
    "$(cat "$MOUNT/hello.txt")"

pass "file append"

# Truncation.

truncate -s 11 "$MOUNT/hello.txt"

assert_equal "replacement" "$(cat "$MOUNT/hello.txt")"
assert_equal "11" "$(stat -c '%s' "$MOUNT/hello.txt")"

pass "file truncation"

# Sparse file creation.

truncate -s 65536 "$MOUNT/sparse.bin"

assert_equal "65536" "$(stat -c '%s' "$MOUNT/sparse.bin")"

dd if=/dev/zero \
    of="$TEST_DIR/zeros.bin" \
    bs=4096 count=16 status=none

cmp "$TEST_DIR/zeros.bin" "$MOUNT/sparse.bin"

pass "sparse file reads return zeros"

# Sparse file writing.

printf 'ito' |
    dd of="$MOUNT/sparse.bin" \
        bs=1 seek=32768 conv=notrunc status=none

printf 'ito' |
    dd of="$TEST_DIR/zeros.bin" \
        bs=1 seek=32768 conv=notrunc status=none

cmp "$TEST_DIR/zeros.bin" "$MOUNT/sparse.bin"

pass "sparse file random-offset write"

# Incompressible data.

dd if=/dev/urandom \
    of="$TEST_DIR/random.bin" \
    bs=4096 count=16 status=none

cat "$TEST_DIR/random.bin" > "$MOUNT/random.bin"

cmp "$TEST_DIR/random.bin" "$MOUNT/random.bin"

pass "incompressible multi-block file"

# Compressible data.

dd if=/dev/zero bs=4096 count=16 status=none |
    tr '\000' 'A' > "$TEST_DIR/repeated.bin"

cat "$TEST_DIR/repeated.bin" > "$MOUNT/repeated.bin"

cmp "$TEST_DIR/repeated.bin" "$MOUNT/repeated.bin"

pass "compressible multi-block file"

# Nested directories.

mkdir -p "$MOUNT/documents/archive"

test -d "$MOUNT/documents/archive"

pass "nested directory creation"

# Rename within a directory.

OLD_INODE="$(stat -c '%i' "$MOUNT/hello.txt")"

mv "$MOUNT/hello.txt" "$MOUNT/renamed.txt"

test ! -e "$MOUNT/hello.txt"

assert_equal \
    "$OLD_INODE" \
    "$(stat -c '%i' "$MOUNT/renamed.txt")"

assert_equal "replacement" "$(cat "$MOUNT/renamed.txt")"

pass "rename preserves inode identity and contents"

# Move between directories.

mv "$MOUNT/renamed.txt" "$MOUNT/documents/archive/"

test ! -e "$MOUNT/renamed.txt"

assert_equal \
    "$OLD_INODE" \
    "$(stat -c '%i' "$MOUNT/documents/archive/renamed.txt")"

assert_equal \
    "replacement" \
    "$(cat "$MOUNT/documents/archive/renamed.txt")"

pass "cross-directory file move"

# Nonempty directory deletion must fail.

if rmdir "$MOUNT/documents" 2>/dev/null; then
    echo "Unexpected removal of nonempty directory"
    exit 1
fi

test -d "$MOUNT/documents/archive"

pass "reject nonempty directory deletion"

# File deletion.

rm "$MOUNT/empty.txt"

test ! -e "$MOUNT/empty.txt"

pass "file deletion"

# Directory deletion.

mkdir "$MOUNT/temporary"
rmdir "$MOUNT/temporary"

test ! -e "$MOUNT/temporary"

pass "empty directory deletion"

# Inode reuse.

printf 'old contents' > "$MOUNT/old.txt"

OLD_INODE="$(stat -c '%i' "$MOUNT/old.txt")"

rm "$MOUNT/old.txt"

printf 'new contents' > "$MOUNT/new.txt"

NEW_INODE="$(stat -c '%i' "$MOUNT/new.txt")"

if [[ "$OLD_INODE" == "$NEW_INODE" ]]; then
    echo "Deleted FUSE inode identity was reused"
    exit 1
fi

assert_equal "new contents" "$(cat "$MOUNT/new.txt")"

pass "deleted inode identity is not reused"

# Persistence.

unmount_image

ALLOCATED="$(used_blocks)"

mount_image

assert_equal \
    "replacement" \
    "$(cat "$MOUNT/documents/archive/renamed.txt")"

assert_equal "new contents" "$(cat "$MOUNT/new.txt")"

cmp "$TEST_DIR/random.bin" "$MOUNT/random.bin"
cmp "$TEST_DIR/repeated.bin" "$MOUNT/repeated.bin"
cmp "$TEST_DIR/zeros.bin" "$MOUNT/sparse.bin"

pass "file and directory persistence across remount"

unmount_image

assert_equal "$ALLOCATED" "$(used_blocks)"

pass "allocation metadata persistence"

# Storage reclamation.

mount_image

rm "$MOUNT/documents/archive/renamed.txt"
rmdir "$MOUNT/documents/archive"
rmdir "$MOUNT/documents"

rm "$MOUNT/random.bin"
rm "$MOUNT/repeated.bin"
rm "$MOUNT/sparse.bin"
rm "$MOUNT/new.txt"

assert_equal "" "$(ls -A "$MOUNT")"

pass "complete directory cleanup"

unmount_image

assert_equal "$BASELINE" "$(used_blocks)"

pass "complete physical storage reclamation"

echo
"$ITO" stats "$IMAGE"

echo
echo "==> All $PASSED integration tests passed"