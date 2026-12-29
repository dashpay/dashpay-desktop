#!/usr/bin/env bash
# .github/actions/pool-runner, on a runner of the build pool: a fresh ubuntu-24.04 VM with git, Node, jq and Docker,
# but no compiler. Adds what jobs that compile Rust take from GitHub's ubuntu-24.04 image (docs/ci.md, "Runners").
set -euo pipefail
rustup=1.29.4
rustup_sha256=dd881cd289f588cae10e098b675fe77e2dc66cba7246a2ef2381f33a0f363c13

# A Rust build can come close to the VM's 16 GB, and it has no swap.
sudo fallocate -l 8G /swapfile
sudo chmod 600 /swapfile
sudo mkswap /swapfile > /dev/null
sudo swapon /swapfile

apt=(sudo DEBIAN_FRONTEND=noninteractive apt-get -qq -o Acquire::Retries=3 -o DPkg::Lock::Timeout=300)
"${apt[@]}" update
"${apt[@]}" install -y --no-install-recommends build-essential clang libclang-dev cmake libssl-dev pkg-config > /dev/null

curl -fsSL --retry 3 --retry-all-errors --connect-timeout 20 --max-time 120 --retry-max-time 300 -o "$RUNNER_TEMP/rustup-init" \
  "https://static.rust-lang.org/rustup/archive/$rustup/x86_64-unknown-linux-gnu/rustup-init"
echo "$rustup_sha256  $RUNNER_TEMP/rustup-init" | sha256sum -c -
chmod +x "$RUNNER_TEMP/rustup-init"
"$RUNNER_TEMP/rustup-init" -y --no-modify-path --profile minimal --default-toolchain none
echo "$HOME/.cargo/bin" >> "$GITHUB_PATH"

# actions/cache finds an entry only under the paths it was saved with, and main's Rust cache is saved on a hosted
# runner, where the workspace is /home/runner/work/<repo>/<repo>. The same files, at that path too. It unpacks
# relative to the workspace, so ~/.cargo arrives as ../../../.cargo, which is not the home directory here.
work=$(dirname "$(dirname "$GITHUB_WORKSPACE")")
[[ $(dirname "$work") == "$HOME" ]] || ln -s "$HOME/.cargo" "$(dirname "$work")/.cargo"
sudo mkdir -p /home/runner/work
sudo mount --bind "$work" /home/runner/work
echo "workspace=/home/runner/work/${GITHUB_WORKSPACE#"$work"/}" >> "$GITHUB_OUTPUT"
