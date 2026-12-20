#!/usr/bin/env bash
set -euo pipefail

DIR="$( cd "$( dirname "${BASH_SOURCE[0]}" )" >/dev/null 2>&1 && pwd )"
cd "$DIR"

mkdir -p core

# Build libsimlin as WASM and stage it into core/ under $out_name.
#
# Two artifacts are produced (see the build_wasm calls below):
#   - libsimlin.wasm          full build; loaded by Node (wasm.node.ts). The
#                             server's PNG model previews need png_render.
#   - libsimlin-browser.wasm  --no-default-features build; imported by
#                             wasm.browser.ts and bundled into the SPA. The
#                             png_render stack (resvg + text shaping + an
#                             embedded font) is ~17% of the optimized binary
#                             and nothing in the browser calls it.
#
# Each artifact builds in its own target directory, named after it and nested
# under the workspace's. The two are the same crate with different feature
# sets, and cargo gives a cdylib target no per-feature-set hash in its output
# name or its fingerprint (dynamic libraries keep stable file names), so in a
# shared directory each build evicts the other's and cargo relinks simlin on
# every run of this script, changed tree or not. Under the shipping profile
# that relink is the whole-program optimization, ~50 s per artifact on a
# 16-core desktop; the separate directories make an unchanged tree a no-op
# and cost one extra copy of the browser build's dependency closure (bitcode
# only, under LTO) on a clean build. Nesting them keeps both inside whatever
# `cargo clean` and the CI caches cover.
#
# The workspace target directory is RESOLVED, not assumed: `CARGO_TARGET_DIR`
# and a cargo config's `build.target-dir` both move it, and a hardcoded
# `../../target` turns that into a `cp: cannot stat` below -- which reads as a
# broken wasm build rather than as a path mismatch.
TARGET_DIR="$("$DIR/../../scripts/cargo-target-dir.sh")"

# Gate builds and shipping builds. DISABLE_WASM_OPT=1 marks a gate build
# (scripts/pre-commit and the PR lanes in .github/workflows/ci.yaml): it skips
# the wasm-opt pass in build_wasm AND selects the `wasm-gate` cargo profile
# (opt-level 3, no LTO, parallel codegen) over the shipping `wasm-release`
# profile (fat LTO, codegen-units 1). The workspace Cargo.toml carries the
# measured trade-off. One knob for both halves, because they answer the same
# question -- is this artifact going to ship? -- and a gate that answered no
# for wasm-opt but yes for the cargo profile would pay ~100 s per artifact for
# a blob nobody runs for performance. A missing wasm-opt does NOT select the
# gate profile: that only downgrades the staged blob's mode stamp, and the
# profile decision stays an explicit one.
if [ "1" = "${DISABLE_WASM_OPT-0}" ]; then
  WASM_PROFILE=wasm-gate
else
  WASM_PROFILE=wasm-release
fi

# The stack in the module's own memory, where Rust has what a function takes the
# address of; the linker's default is 1 MB. The deepest equation that the parsers
# let through (`DEEPEST` in simlin-compiler's and simlin-base's) takes up to 2 MB
# of it, in the bytecode compiler. One that overflows it traps, and then nothing
# in the module can be relied on. The browser has a second stack, for the rest of
# each frame, which nothing here can set: that is what the limits are for.
WASM_STACK=$((4 * 1024 * 1024))

# Generated code for runs goes into the module's own function table, so its host
# has to be given that and to be able to make it longer
# (src/libsimlin/src/generated.rs).
OPEN_TABLE=(-C link-arg=--export-table -C link-arg=--growable-table)

build_wasm() {
  local out_name="$1"
  shift
  local target_dir="$TARGET_DIR/${out_name%.wasm}"
  local wasm_src="$target_dir/wasm32-unknown-unknown/$WASM_PROFILE/simlin.wasm"
  echo "Building $out_name for wasm32-unknown-unknown ($WASM_PROFILE profile)..."
  # `cargo rustc --crate-type cdylib`, deliberately not `cargo build`. The
  # simlin crate lists three crate types (staticlib, rlib, cdylib) for its
  # native consumers, and cargo passes `-C lto` to rustc only when every crate
  # type it is producing can be link-time optimized -- an rlib cannot -- so a
  # plain `cargo build` silently drops the profile's `lto = true` for this
  # target: rustc then sees each crate on its own, and the
  # `#[global_allocator]` shims stay out of line at every allocation site
  # instead of being inlined and specialized per call site. Restricting the
  # build to the one crate type the bundle needs is what makes cargo pass
  # `-C lto` (`cargo rustc ... -v` shows it; the workspace Cargo.toml's
  # `[profile.wasm-release]` carries the measured effect). Cargo still uplifts
  # the output to $wasm_src, so the staging and cache logic below is
  # unaffected, and the invocation is idempotent: it no-ops when nothing has
  # changed.
  cargo rustc -p simlin --lib --profile "$WASM_PROFILE" --target wasm32-unknown-unknown --crate-type cdylib \
    --target-dir "$target_dir" "$@" -- -C "link-arg=-zstack-size=$WASM_STACK" "${OPEN_TABLE[@]}"

  # Whether this invocation will optimize. Decided BEFORE the cache check
  # because it is part of the cache key -- see below.
  local want_mode="opt"
  if ! command -v wasm-opt &> /dev/null || [ "1" = "${DISABLE_WASM_OPT-0}" ]; then
    want_mode="raw"
  fi
  local have_mode=""
  [ -f "core/$out_name.mode" ] && have_mode="$(cat "core/$out_name.mode")"

  # Copy WASM only if the staged artifact is stale (avoids re-running wasm-opt
  # and invalidating downstream TypeScript builds when Rust source is
  # unchanged). Staleness has TWO inputs, and both are in the key:
  #
  #   1. the raw cargo output changed -- compared against a stashed copy of the
  #      pre-optimization WASM, because wasm-opt transforms core/$out_name
  #      in-place and it therefore differs from the cargo output even when
  #      nothing changed; and
  #   2. the staged artifact was produced in the OTHER mode.
  #
  # Without (2) the key described the input but not the artifact, and a
  # DISABLE_WASM_OPT=1 build (`scripts/pre-commit`) staged an unoptimized blob
  # whose .raw then satisfied the next optimizing build's check -- so a
  # subsequent `pnpm build` on an unchanged tree kept the unoptimized blob and
  # never ran wasm-opt again. Both deploy scripts happen to `pnpm clean` first,
  # which deletes core/ and hid this; nothing about the cache made it safe.
  #
  # The profile is not a third input because (1) already covers it: the two
  # profiles produce different cargo output, so switching between a gate and
  # a shipping build always fails the `cmp` below.
  if [ ! -f "core/$out_name" ] \
      || [ "$have_mode" != "$want_mode" ] \
      || ! cmp -s "$wasm_src" "core/$out_name.raw"; then
    # Invalidate the stamp BEFORE restaging, not merely write it after.
    #
    # Writing it last protects a FIRST build: an abort leaves no stamp, so the
    # next run redoes the work. It does NOT protect an update, because a valid
    # stamp from the previous build is still on disk. If wasm-opt then fails or
    # is interrupted after the copies below, `.raw` already matches the new
    # cargo output while the staged blob is raw -- and the surviving `opt`
    # stamp makes the next run early-out, treat the raw blob as optimized, and
    # exit 0. That is the wrong answer the stamp exists to prevent, arriving
    # through the update path, and it also defeats verify-deploy-build.sh's
    # REQUIRE_WASM_OPT check, which reads this stamp.
    #
    # Removing it here makes the whole window self-invalidating: no stamp means
    # indeterminate, and indeterminate means rebuild.
    rm -f "core/$out_name.mode"

    # Blob before `.raw`, deliberately. If the second copy fails, `.raw` still
    # holds the PREVIOUS output, so the `cmp` above fails next run and the work
    # is redone. Reversed, a failure between the two would leave a `.raw`
    # describing the new source beside a blob built from the old one -- which
    # `cmp` cannot detect, since it only ever compares `.raw` to cargo.
    cp "$wasm_src" "core/$out_name"
    cp "$wasm_src" "core/$out_name.raw"

    if [ "$want_mode" = "opt" ]; then
      echo "Running wasm-opt on $out_name..."
      wasm-opt "core/$out_name" -o "core/$out_name-opt" -O3 \
        --enable-mutable-globals \
        --enable-bulk-memory \
        --enable-bulk-memory-opt \
        --enable-nontrapping-float-to-int
      mv "core/$out_name-opt" "core/$out_name"
    else
      echo "Skipping wasm-opt (not installed or disabled)"
    fi

    # Written LAST, and only now that the artifact matches it. Paired with the
    # `rm -f` above this makes the stamp transactional: it exists only while it
    # is true of what is on disk.
    printf '%s\n' "$want_mode" > "core/$out_name.mode"
  fi
}

# Prefix every line of a build's output with the artifact it belongs to: the
# two builds below run concurrently and would otherwise interleave their cargo
# output indistinguishably. A read loop rather than `sed -u`, which macOS's
# sed does not have.
prefix_lines() {
  local tag="$1"
  local line
  while IFS= read -r line; do
    printf '[%s] %s\n' "$tag" "$line"
  done
}

# The two artifacts build concurrently. They share nothing on disk (each has
# its own target directory and its own core/<name>* files), and under the
# shipping profile each build spends most of its time on one thread, so
# running them one after the other left the machine mostly idle for the
# length of a second build. Each pipeline runs in a subshell so that its exit
# status is the pipeline's under pipefail, and BOTH are waited for before
# failing: a broken build never leaves the other one running unnoticed, and
# the failure names every artifact that did not build.
( build_wasm libsimlin.wasm 2>&1 | prefix_lines libsimlin.wasm ) &
PID_FULL=$!
( build_wasm libsimlin-browser.wasm --no-default-features 2>&1 | prefix_lines libsimlin-browser.wasm ) &
PID_BROWSER=$!

FAILED=""
wait "$PID_FULL" || FAILED="$FAILED libsimlin.wasm"
wait "$PID_BROWSER" || FAILED="$FAILED libsimlin-browser.wasm"
if [ -n "$FAILED" ]; then
  echo "error: wasm build failed for:$FAILED" >&2
  exit 1
fi

# Clean stale outputs (deleted/renamed sources leave orphan .js/.d.ts files).
# tsbuildinfo must also be removed so tsc knows to recompile into the empty dirs.
rm -rf lib lib.browser tsconfig.tsbuildinfo tsconfig.browser.tsbuildinfo

echo "Compiling TypeScript..."
pnpm run tsc
pnpm run tsc -p tsconfig.browser.json

echo "Build complete!"
