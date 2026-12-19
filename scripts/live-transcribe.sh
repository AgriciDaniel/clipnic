#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p "$PWD/t"
export TMPDIR="$PWD/t" PATH="$HOME/.cargo/bin:$PATH" CARGO_PROFILE_DEV_DEBUG=0
export CLIPNIC_TEST_MEDIA="$(realpath -e "${1:?Pass a spoken English recording}")"
test -f "$CLIPNIC_TEST_MEDIA"
export CLIPNIC_DATA_DIR="$PWD/t/live-data"
unset CLIPNIC_TRANSCRIBE_CMD
run_test() {
    timeout -k 10 "$1" taskset -c 0-5,8-13 cargo test --offline -j 6 -p vh-transcript --test public "$2" -- --exact --ignored --nocapture < /dev/null
}
run_test 7500 live_install
run_test 3900 live_recording
