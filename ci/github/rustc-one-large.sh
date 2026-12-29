#!/usr/bin/env bash
# RUSTC_WRAPPER for the Linux library test build and the fee bounds: dw-engine and dw-app compile one at a time, every other
# crate beside them as usual. dw-engine's library tests take about 11.5 GB to compile and dw-app's
# about 7.5; under -j2 the two ran together, past the runner's 16 GB, and the kernel killed rustc or
# the runner itself ("lost communication with the server", exit code 143; #1312).
set -euo pipefail
rustc=$1
shift
case " $* " in
  *" --crate-name dw_engine "* | *" --crate-name dw_app "*)
    exec flock "${RUNNER_TEMP:-/tmp}/dw-rustc-one-large.lock" "$rustc" "$@"
    ;;
esac
exec "$rustc" "$@"
