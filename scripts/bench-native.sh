#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Benchmark the native backend against the interpreter, on the machine it
# runs on, aarch64 or x86_64 Linux or macOS, or x86_64 Windows (Git Bash): maintainer-run on the
# Raspberry Pi 5 (aarch64), and on demand in CI (.github/workflows/bench.yml),
# which is where the x86_64 and macOS figures come from. Not part of scripts/check.sh. The
# results are recorded in docs/design.md ("Native backend benchmark").
#
#   scripts/bench-native.sh [runs]
#
# OSKA_BENCH_TARGET=<Rust target triple> benchmarks the oskac built for that
# target instead of the host's, for example the musl build
# (x86_64-unknown-linux-musl or aarch64-unknown-linux-musl, after `rustup
# target add`). It must be a plain triple for this machine's processor;
# anything else is refused. docs/research/
# 2026-11-musl-oskac-performance.md compares the two Linux builds this way.
#
# Builds a release oskac, then for each workload runs `oskac run
# --interpret` and the executable `oskac build` wrote, `runs` times each
# (default 5), and prints the best CPU time of each, the speedup, and the best
# wall-clock time of each. A run that fails, or prints other than the first
# run did, stops the script. The interpreter's time includes checking the
# program, as `oskac run` does; the native time is the executable alone. The
# workloads:
#
#   loop        a 5M-iteration integer loop
#   text        200k lines built by interpolation
#   bulk-text   replace and trim over 520 KB of text, 40 times: the
#               interpreter does these in Rust, so expect about 1x
#   lists       1M pushes, a pass with `for` and 1M indexed reads
#   recursion   fib(30), about 2.7M calls
#   array       an 8 x 7 x 256 matrix of polynomials (the shape of the
#               largest ML-DSA matrix, 14,336 Ints), built, read in full
#               50 times, and written 2,000 times after a copy (ADR 0071)
#   site        the site generator building the documentation site
#               (`site/build.osk`, run from the repository root)
#   store       `std.store` (specs #1043, #1072), native only, on a real
#               directory, at 1k records (OSKA_BENCH_STORE_SIZES="1000 10000" adds 10k, about 5 more minutes), for each store mode
#               (Sealed, Authenticated, Plain) and, where it applies, with
#               compression off and on: put (N puts into a new store; every
#               put signs a checkpoint, so it runs once, on
#               OSKA_BENCH_STORE_PUT_RECORDS records, default 200), batch (N
#               writes in batches of 100, batch or batch_compressed), open
#               (read a store of N records; with compression on, the store
#               was written by compressed batches and a compressed
#               snapshot), scan (one query over N live records) and snapshot
#               (one put and one snapshot or snapshot_compressed of N
#               records). The table has the per-record cost and the bytes
#               of the store's files. OSKA_BENCH_STORE_MODES="Plain" picks
#               modes.
#               OSKA_BENCH_ONLY=store runs only these, and
#               OSKA_BENCH_STORE_PHASES="put open" only those phases.
#               OSKA_BENCH_STORE_SIZES="1000 10000 100000" picks the sizes
#               (100k takes about 20 minutes, more than a CI job has) and
#               OSKA_BENCH_STORE_RUNS=3 the runs (the stores are slow to
#               build, so the default is 2, or `runs` when that is less).
#               The stores for open, scan and snapshot are built by
#               batches, not puts, so a size costs seconds, not minutes.
#               CI (.github/workflows/bench.yml) runs the script with these
#               defaults and no override, in a job limited to 30 minutes:
#               the store section is meant to take under 5 minutes on the
#               slowest runner (Windows), most of it the put rows.

set -euo pipefail

cd "$(dirname "$0")/.."

case "$(uname -sm)" in
"Linux aarch64" | "Linux x86_64" | "Darwin arm64" | "Darwin x86_64") exe="" clock='%3U %3S' ;;
# Git Bash's `time` does not see the CPU time of a native Windows process
# (it reports 0 or one 15 ms tick), so on Windows the clock is wall time.
"MINGW64_NT"*" x86_64" | "MSYS_NT"*" x86_64") exe=".exe" clock='%3R 0' ;;
*)
  echo "bench-native.sh: native executables run only on aarch64 and x86_64 Linux and macOS, and x86_64 Windows" >&2
  exit 1
  ;;
esac
if ! command -v cargo >/dev/null 2>&1 && [ -x "$HOME/.cargo/bin/cargo" ]; then
  PATH="$HOME/.cargo/bin:$PATH"
fi

runs="${1:-5}"
root="$(pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

if [ -n "${OSKA_BENCH_TARGET:-}" ]; then
  # A plain target triple only: no path, no `.json` target spec, nothing
  # that could leave target/.
  if ! [[ "$OSKA_BENCH_TARGET" =~ ^[a-z0-9_]+(-[a-z0-9_]+){2,3}$ ]]; then
    echo "bench-native.sh: OSKA_BENCH_TARGET must be a Rust target triple such as x86_64-unknown-linux-musl, not '$OSKA_BENCH_TARGET'" >&2
    exit 1
  fi
  # The build must run here, so its processor must be this machine's.
  host_arch="$(uname -m)"
  [ "$host_arch" = arm64 ] && host_arch=aarch64
  if [ "${OSKA_BENCH_TARGET%%-*}" != "$host_arch" ]; then
    echo "bench-native.sh: OSKA_BENCH_TARGET=$OSKA_BENCH_TARGET is for ${OSKA_BENCH_TARGET%%-*}, but this machine is $host_arch: its oskac cannot run here" >&2
    exit 1
  fi
  cargo build --profile dist --quiet -p oskac --target "$OSKA_BENCH_TARGET"
  oskac="$root/target/$OSKA_BENCH_TARGET/dist/oskac$exe"
else
  cargo build --profile dist --quiet -p oskac
  oskac="$root/target/dist/oskac$exe"
fi

cat >"$work/loop.osk" <<'EOF'
fn main(io: Stdout) -> Result<(), IoError> {
    var total = 0
    var i = 0
    while i < 5000000 {
        total = total + i % 7
        i = i + 1
    }
    io.println("{total}")
}
EOF

cat >"$work/text.osk" <<'EOF'
fn main(io: Stdout) -> Result<(), IoError> {
    var total = 0
    for i in 0..200000 {
        let double = i * 2
        let line = "item {i}: {double}"
        total = total + line.len()
    }
    io.println("{total}")
}
EOF

cat >"$work/bulk-text.osk" <<'EOF'
fn main(io: Stdout) -> Result<(), IoError> {
    let text = "  the quick brown fox jumps over the lazy dog  ".repeat(11000)
    var total = 0
    for i in 0..40 {
        let changed = text.replace("fox", "cat").trim()
        total = total + changed.byte_len()
    }
    io.println("{total}")
}
EOF

cat >"$work/lists.osk" <<'EOF'
fn main(io: Stdout) -> Result<(), IoError> {
    var items: List<Int> = List.new()
    for i in 0..1000000 {
        items.push(i % 1000)
    }
    var total = 0
    for item in items {
        total = total + item
    }
    var i = 0
    while i < 1000000 {
        total = total + items.at((i * 7) % 1000000)
        i = i + 1
    }
    io.println("{total}")
}
EOF

cat >"$work/array.osk" <<'EOF'
fn poly(seed: Int) -> Result<Array<Int, 256>, ArrayLengthError> {
    var xs: List<Int> = []
    for i in 0..256 {
        xs.push(seed * 1000 + i)
    }
    Array.from_list(xs)
}

fn row(r: Int) -> Result<Array<Array<Int, 256>, 7>, ArrayLengthError> {
    var ps: List<Array<Int, 256>> = []
    for c in 0..7 {
        ps.push(poly(r * 10 + c)?)
    }
    Array.from_list(ps)
}

fn matrix() -> Result<Array<Array<Array<Int, 256>, 7>, 8>, ArrayLengthError> {
    var rows: List<Array<Array<Int, 256>, 7>> = []
    for r in 0..8 {
        rows.push(row(r)?)
    }
    Array.from_list(rows)
}

fn main(io: Stdout) -> Result<(), IoError> {
    match matrix() {
        Ok(m) => {
            var total = 0
            for pass in 0..50 {
                for r in 0..8 {
                    for c in 0..7 {
                        for i in 0..256 {
                            total = total + m.at(r).at(c).at(i) + pass
                        }
                    }
                }
            }
            var a = m
            for k in 0..2000 {
                var inner = a.at(k % 8)
                var p = inner.at(k % 7)
                p.set(k % 256, k)
                inner.set(k % 7, p)
                a.set(k % 8, inner)
            }
            total = total + a.at(7).at(6).at(255) + m.at(7).at(6).at(255)
            io.println("{total}")
        }
        Err(_) => io.println("error")
    }
}
EOF

cat >"$work/recursion.osk" <<'EOF'
fn fib(n: Int) -> Int {
    if n < 2 {
        return n
    }
    fib(n - 1) + fib(n - 2)
}

fn main(io: Stdout) -> Result<(), IoError> {
    let n = fib(30)
    io.println("{n}")
}
EOF

# The best CPU time (user plus system) and the best wall-clock time, both in
# milliseconds, of `runs` runs of the command, in the current directory,
# printed as "cpu wall". CPU time is the headline figure: a Pi doing other
# work, or writing to its SD card, stretches the wall clock of a short run
# several times over. On Windows the CPU figure is wall-clock time too (see
# `clock` above). Every timed run must exit 0 and print what the first,
# untimed run printed (`expected`, a file); anything else stops the script,
# so a run that failed fast can never be recorded as a win.
best() {
  local expected="$1" label="$2" best_cpu="" best_wall="" cpu wall status
  shift 2
  local TIMEFORMAT="$clock %3R"
  for _ in $(seq "$runs"); do
    status=0
    { time "$@" >"$work/run.out" 2>&1; } 2>"$work/run.time" || status=$?
    if [ "$status" -ne 0 ]; then
      echo "bench-native.sh: $label: a timed run exited with status $status" >&2
      exit 1
    fi
    if ! cmp -s "$expected" "$work/run.out"; then
      echo "bench-native.sh: $label: a timed run printed different output" >&2
      diff "$expected" "$work/run.out" | head -5 >&2 || true
      exit 1
    fi
    read -r cpu wall < <(awk '{ printf "%d %d\n", ($1 + $2) * 1000, $3 * 1000 }' "$work/run.time")
    if [ -z "${cpu:-}" ] || [ -z "${wall:-}" ]; then
      echo "bench-native.sh: $label: could not read the time of a run" >&2
      exit 1
    fi
    if [ -z "$best_cpu" ] || [ "$cpu" -lt "$best_cpu" ]; then
      best_cpu=$cpu
    fi
    if [ -z "$best_wall" ] || [ "$wall" -lt "$best_wall" ]; then
      best_wall=$wall
    fi
  done
  echo "$best_cpu $best_wall"
}

# Benchmark the program `file`, from the current directory.
bench() {
  local name="$1" file="$2" exe="$work/$1.exe" interpreted native
  "$oskac" build "$file" -o "$exe"
  # Both backends must agree before their times mean anything, and the
  # first output is the one every timed run must match.
  "$oskac" run --interpret "$file" >"$work/$name.expected" 2>&1
  if ! "$exe" >"$work/$name.native" 2>&1 || ! cmp -s "$work/$name.expected" "$work/$name.native"; then
    echo "bench-native.sh: $name: the backends' output differs or a backend failed" >&2
    exit 1
  fi
  interpreted=$(best "$work/$name.expected" "$name (interpreter)" "$oskac" run --interpret "$file")
  native=$(best "$work/$name.expected" "$name (native)" "$exe")
  awk -v n="$name" -v i="${interpreted% *}" -v iw="${interpreted#* }" -v e="${native% *}" -v ew="${native#* }" \
    'BEGIN { printf "| %-10s | %7d ms | %6d ms | %6.1fx | %7d ms | %6d ms |\n", n, i, e, i / (e > 0 ? e : 1), iw, ew }'
}

# Stop if the oskac under test cannot even print its version.
version="$("$oskac" --version)"
version="$(echo "$version" | cut -d' ' -f2)"
measure="CPU time"
[ "$exe" = ".exe" ] && measure="wall-clock time"
echo "oskac $version${OSKA_BENCH_TARGET:+ ($OSKA_BENCH_TARGET)}, best $measure of $runs runs, $(uname -m)"
echo
if [ "${OSKA_BENCH_ONLY:-}" != store ]; then
  echo "| Workload   | Interpreter | Native |  Speedup | Interp. wall | Native wall |"
  echo "| ---------- | ----------: | -----: | -------: | -----------: | ----------: |"
  (cd "$work" && for name in loop text bulk-text lists recursion array; do bench "$name" "$name.osk"; done)
  "$oskac" check site/build.osk >site/authority.txt || true
  "$oskac" doc --format=json >site/api.json
  bench site site/build.osk
fi

# The store workloads (spec #1043, store modes #1109). Native only: the
# interpreter would take minutes at 100k records, and the figure that matters
# is what a program built with `oskac build` costs. One program, one phase,
# mode and compression setting per build.
cat >"$work/store.osk" <<'EOF'
use std.ed25519
use std.json
use std.store

const PHASE: String = "@PHASE@"
const N: Int = @N@
const BATCH: Int = 100

struct Rec { id: Int, tag: Untrusted<String> }

fn to_value(r: Rec) -> json.Value {
    json.Value.Object([
        json.Member(key: "id", value: json.Value.Number(json.Number.from_int(r.id))),
        json.Member(key: "tag", value: json.Value.Text(r.tag)),
    ])
}

fn from_value(v: json.Value) -> Option<Rec> {
    let id = v.int("id")?
    let tag = v.text("tag")?
    Some(Rec(id: id, tag: tag))
}

fn capability(fs: Fs) -> Option<store.CheckpointCapability> {
    let seed = Secret.new(Bytes.from_hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60").unwrap_or(Bytes.new()))
    let signer = ed25519.SigningKey.from_seed(seed)?
    Some(store.CheckpointCapability.new(fs.read_only().restrict_to("cp"), fs.write_only().restrict_to("cp"), signer))
}

fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {
    let read = fs.read_only().restrict_to("data")
    let dir = fs.write_only().restrict_to("data")
    let key = Secret.new("bench key".to_bytes())
    let codec = store.Codec.new(to_value, from_value)
    let cp = match capability(fs) {
        Some(c) => c
        None => {
            io.println("no signing key")?
            return Ok(())
        }
    }
    if PHASE == "put" || PHASE == "batch" || PHASE == "pack" || PHASE == "snapshot" {
        let r = store.open_with_mode(read, dir, key, codec, cp, store.StoreMode.@MODE@, |s: store.Store<Rec>| {
            var st = s
            if PHASE == "put" {
                for i in 0..N {
                    let _ = st.put("key {i}", Rec(id: i, tag: "record {i}"))
                }
            } else if PHASE == "snapshot" {
                let _ = st.put("bench", Rec(id: 0, tag: "bench"))
                let _ = st.@SNAPSHOT@()
            } else {
                var i = 0
                while i < N {
                    var writes = []
                    for j in 0..BATCH {
                        let id = i + j
                        writes.push(store.Write.put("key {id}", Rec(id: id, tag: "record {id}")))
                    }
                    let _ = st.@BATCH@(writes)
                    i = i + BATCH
                }
                if PHASE == "pack" {
                    let _ = st.snapshot_compressed()
                }
            }
            st.len()
        })
        match r {
            Ok(n) => io.println("{PHASE} {n}")?
            Err(e) => io.println(e.message())?
        }
    } else if PHASE == "open" {
        match store.read_protected(read, key, codec, cp) {
            Ok(rd) => {
                let n = rd.len()
                io.println("open {n}")?
            }
            Err(e) => io.println(e.message())?
        }
    } else {
        match store.read_protected(read, key, codec, cp) {
            Ok(rd) => {
                match rd.scan(store.Query.all().int_ge(|r: Rec| r.id, 0), N + 1) {
                    Ok(rows) => {
                        let n = rows.len()
                        io.println("scan {n}")?
                    }
                    Err(e) => io.println(e.message())?
                }
            }
            Err(e) => io.println(e.message())?
        }
    }
    Ok(())
}
EOF

# Build the store program for one phase, size, mode and compression setting
# (`on` or `off`), and print its path.
store_exe() {
  local phase="$1" n="$2" mode="$3" comp="$4" snap=snapshot batch=batch tag
  if [ "$comp" = on ]; then
    snap=snapshot_compressed
    batch=batch_compressed
  fi
  tag="$phase-$n-$mode-$comp"
  sed -e "s/@PHASE@/$phase/" -e "s/@N@/$n/" -e "s/@MODE@/$mode/" \
    -e "s/@SNAPSHOT@/$snap/" -e "s/@BATCH@/$batch/" "$work/store.osk" >"$work/store-$tag.osk"
  "$oskac" build "$work/store-$tag.osk" -o "$work/store-$tag.exe" >&2
  echo "$work/store-$tag.exe"
}

# One timed run from no store: the program in a directory of its own, with an
# empty `data` and `cp` inside it, so every run starts fresh.
fresh_put() {
  local dir
  dir=$(mktemp -d "$work/put.XXXXXX")
  mkdir "$dir/data" "$dir/cp"
  (cd "$dir" && "$1")
  rm -r "$dir"
}

# One timed snapshot run: the program on a copy of the store in `$2`, because
# every run adds a record.
snapshot_copy() {
  local dir
  dir=$(mktemp -d "$work/snap.XXXXXX")
  cp -r "$2/data" "$2/cp" "$dir"
  (cd "$dir" && "$1")
  rm -r "$dir"
}

# The bytes of the store's files in the current directory's `data`.
data_bytes() {
  cat data/* 2>/dev/null | wc -c
}

# Time the store phase `phase` at `n` records, in `mode`, with compression
# `comp`: print "cpu wall bytes", the best of `store_runs` runs in ms, and the
# bytes of the store after the phase. The store for `open`, `scan` and
# `snapshot` is built first, untimed, in `$work/store-data`: by `batch` (a
# `put` per record would sign a checkpoint per record, about 20 ms), or, when
# compression is on, by `pack` (compressed batches, then a compressed
# snapshot), so `open` and `scan` read what compression wrote.
store_phase() {
  local phase="$1" n="$2" mode="$3" comp="$4" exe prep=batch bytes times dir
  exe=$(store_exe "$phase" "$n" "$mode" "$comp")
  if [ "$phase" = put ] || [ "$phase" = batch ]; then
    fresh_put "$exe" >"$work/store.expected" 2>&1
    dir=$(mktemp -d "$work/size.XXXXXX")
    mkdir "$dir/data" "$dir/cp"
    (cd "$dir" && "$exe" >/dev/null 2>&1)
    bytes=$(cd "$dir" && data_bytes)
    rm -r "$dir"
    times=$(runs="$store_runs" best "$work/store.expected" "store $phase $n $mode $comp" fresh_put "$exe")
  else
    local data="$work/store-data"
    mkdir -p "$data/data" "$data/cp"
    if [ "$comp" = on ]; then prep=pack; fi
    (cd "$data" && "$(store_exe "$prep" "$n" "$mode" "$comp")" >/dev/null 2>&1)
    cd "$data"
    if [ "$phase" = snapshot ]; then
      # Each run adds a record and a snapshot: run it on a copy.
      snapshot_copy "$exe" "$data" >"$work/store.expected" 2>&1
      times=$(runs="$store_runs" best "$work/store.expected" "store $phase $n $mode $comp" snapshot_copy "$exe" "$data")
      (cd "$data" && "$exe" >/dev/null 2>&1)
    else
      "$exe" >"$work/store.expected" 2>&1
      times=$(runs="$store_runs" best "$work/store.expected" "store $phase $n $mode $comp" "$exe")
    fi
    bytes=$(data_bytes)
    cd "$work"
    rm -r "$data"
  fi
  echo "$times $bytes"
}

store_runs="${OSKA_BENCH_STORE_RUNS:-2}"
[ "$store_runs" -gt "$runs" ] && store_runs="$runs"
echo
echo "std.store, native, best CPU time of $store_runs runs (spec #1043, store modes #1109):"
echo "batch and pack use batches of 100 writes; Compress on means batch_compressed and snapshot_compressed."
echo
echo "| Mode          | Compress | Workload | Records | CPU time | Wall time | CPU per record | Bytes on disk |"
echo "| ------------- | -------- | -------- | ------: | -------: | --------: | -------------: | ------------: |"
sizes="${OSKA_BENCH_STORE_SIZES:-1000}"
first_size="${sizes%% *}"
for n in $sizes; do
  for mode in ${OSKA_BENCH_STORE_MODES:-Sealed Authenticated Plain}; do
    for phase in ${OSKA_BENCH_STORE_PHASES:-put batch open scan snapshot}; do
      for comp in off on; do
        # Compression changes only a batch, a snapshot, and what `open` and
        # `scan` read after them; a `put` is one record.
        if [ "$phase" = put ] && [ "$comp" = on ]; then continue; fi
        # Every `put` signs a checkpoint, about 20 ms natively (more on a
        # slow runner), so `put` runs once, at OSKA_BENCH_STORE_PUT_RECORDS
        # records (default 200), not at each size.
        count="$n"
        if [ "$phase" = put ]; then
          [ "$n" = "$first_size" ] || continue
          count="${OSKA_BENCH_STORE_PUT_RECORDS:-200}"
        fi
        result=$(store_phase "$phase" "$count" "$mode" "$comp")
        read -r cpu wall bytes <<<"$result"
        awk -v m="$mode" -v k="$comp" -v p="$phase" -v n="$count" -v c="$cpu" -v w="$wall" -v b="$bytes" \
          'BEGIN { printf "| %-13s | %-8s | %-8s | %7d | %5d ms | %6d ms | %11.1f us | %13d |\n", m, k, p, n, c, w, c * 1000 / n, b }'
      done
    done
  done
done
