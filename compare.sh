#!/bin/bash
set -euo pipefail
root=$PWD
export CARGO_TARGET_DIR="$RUNNER_TEMP/bind-target"
export GUNGRAUN_RUNNER="$(command -v gungraun-runner)"
export GUNGRAUN_ALLOW_ASLR=yes GUNGRAUN_FILTER='*::lifecycle_bind::bind'
cpu=$(awk '/Cpus_allowed_list/ {split($2,c,/[-,]/); print c[1]}' /proc/self/status)
mkdir -p "$root/results"
{
    rustc -Vv
    valgrind --version
    gungraun-runner --version
    lscpu
    sha256sum gungraun_plugin.rs fixtures/*.wasm
} > "$root/results/environment.txt"
for arm in main pr; do
    cd "$root/$arm"
    git rev-parse HEAD >> "$root/results/environment.txt"
    mkdir -p crates/wash-runtime/tests/wasm
    cp "$root"/fixtures/*.wasm crates/wash-runtime/tests/wasm/
    cp "$root/gungraun_plugin.rs" crates/wash-runtime/benches/gungraun_plugin.rs
    cargo bench --locked -p wash-runtime --features host-component-plugins --bench gungraun_plugin --no-run --message-format=json-render-diagnostics > "$RUNNER_TEMP/$arm.json"
    binary=$(jq -r 'select(.reason=="compiler-artifact" and .target.name=="gungraun_plugin" and .executable!=null)|.executable' "$RUNNER_TEMP/$arm.json")
    cp "$binary" "$RUNNER_TEMP/firstbind-$arm"
done
for round in 1 2 3 4 5; do
    if ((round % 2)); then arms=(main pr); else arms=(pr main); fi
    for arm in "${arms[@]}"; do
        cd "$root/$arm"
        export GUNGRAUN_HOME="$root/results/$arm/$round" GUNGRAUN_WORKSPACE_ROOT="$root/$arm"
        mkdir -p "$GUNGRAUN_HOME"
        taskset -c "$cpu" "$RUNNER_TEMP/firstbind-$arm" --bench | tee "$GUNGRAUN_HOME/run.log"
        test -n "$(find "$GUNGRAUN_HOME" -name 'callgrind.lifecycle_bind.bind*.out' -print -quit)"
    done
done
