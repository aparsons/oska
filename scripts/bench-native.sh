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
#   site        the site generator building the documentation site
#               (`site/build.osk`, run from the repository root)
#   store       `std.store` (spec #1043), native only, on a real directory,
#               at 1k and 10k records: put (N puts into a new store),
#               open (read a store of N records), scan (one query over N
#               live records), snapshot (one put and one snapshot of N
#               records), grow (N puts over 100 keys, so the policy
#               snapshots as the log grows) and open_grown (open the store
#               that grow left: the open time must stay flat as N grows,
#               #1087), and, for hint files (#1098), open_seg and
#               open_seg_nohint: N puts over 100 keys into segments of
#               256 KiB with no snapshot (use N of 10000 or more, or
#               there is no closed segment), then an open on demand
#               (`read_large`) with the hint files and with them removed.
#               open_seg_k50, open_seg_k50_nohint, ... give the number of
#               keys the puts go over: a hint saves what the records of a
#               key that a later record replaced cost, so the gain follows
#               the records for each key.
#               The table has the per-record cost.
#               OSKA_BENCH_ONLY=store runs only these, and
#               OSKA_BENCH_STORE_PHASES="put open" only those phases.
#               OSKA_BENCH_STORE_SIZES="1000 10000 100000" picks the sizes
#               (100k takes about 20 minutes, more than a CI job has) and
#               OSKA_BENCH_STORE_RUNS=3 the runs (the stores are slow to
#               build, so the default is 3, or `runs` when that is less).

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
  (cd "$work" && for name in loop text bulk-text lists recursion; do bench "$name" "$name.osk"; done)
  "$oskac" check site/build.osk >site/authority.txt || true
  "$oskac" doc --format=json >site/api.json
  bench site site/build.osk
fi

# The store workloads (spec #1043). Native only: the interpreter would take
# minutes at 100k records, and the figure that matters is what a program
# built with `oskac build` costs. One program, one phase per build.
cat >"$work/store.osk" <<'EOF'
use std.ed25519
use std.json
use std.store

const PHASE: String = "@PHASE@"
const N: Int = @N@
const KEYS: Int = @KEYS@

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
            return Ok(())
        }
    }
    if PHASE == "put" {
        let r = store.open(read, dir, key, codec, cp, |s: store.Store<Rec>| {
            var st = s
            for i in 0..N {
                let _ = st.put("key {i}", Rec(id: i, tag: "record {i}"))
            }
            st.len()
        })
        match r {
            Ok(n) => io.println("put {n}")?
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
    } else if PHASE == "grow" {
        let r = store.open(read, dir, key, codec, cp, |s: store.Store<Rec>| {
            var st = s
            for i in 0..N {
                let k = i % 100
                let _ = st.put("key {k}", Rec(id: i, tag: "record {i}"))
            }
            st.len()
        })
        match r {
            Ok(n) => io.println("grow {n}")?
            Err(e) => io.println(e.message())?
        }
    } else if PHASE == "seg" || PHASE == "seg_hint" {
        let r = store.open_large(read, dir, key, codec, cp, |s: store.Store<Rec>| {
            var st = s
            st.snapshot_after(0, 0)
            st.segment_after(262144)
            for i in 0..N {
                let k = i % KEYS
                let _ = st.put("key {k}", Rec(id: i, tag: "record {i}"))
            }
            st.len()
        })
        match r {
            Ok(n) => io.println("seg {n}")?
            Err(e) => io.println(e.message())?
        }
    } else if PHASE == "open_seg" || PHASE == "open_seg_nohint" {
        match store.read_large_protected(read, key, codec, cp) {
            Ok(rd) => {
                let n = rd.len()
                io.println("open_seg {n}")?
            }
            Err(e) => io.println(e.message())?
        }
    } else if PHASE == "open_grown" {
        match store.read_protected(read, key, codec, cp) {
            Ok(rd) => {
                let n = rd.len()
                io.println("open_grown {n}")?
            }
            Err(e) => io.println(e.message())?
        }
    } else if PHASE == "scan" {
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
    } else {
        let r = store.open(read, dir, key, codec, cp, |s: store.Store<Rec>| {
            var st = s
            let _ = st.put("bench", Rec(id: 0, tag: "bench"))
            st.snapshot()
        })
        match r {
            Ok(_) => io.println("snapshot")?
            Err(e) => io.println(e.message())?
        }
    }
    Ok(())
}
EOF

# Build the store program for one phase and size, and print its path.
store_exe() {
  local phase="$1" n="$2" keys="${3:-100}"
  local name="store-$phase-$n-k$keys"
  sed -e "s/@PHASE@/$phase/" -e "s/@N@/$n/" -e "s/@KEYS@/$keys/" "$work/store.osk" >"$work/$name.osk"
  "$oskac" build "$work/$name.osk" -o "$work/$name.exe" >&2
  echo "$work/$name.exe"
}

# One timed `put` run: the program in a directory of its own, with an empty
# `data` inside it, so every run starts from no store.
fresh_put() {
  local dir
  dir=$(mktemp -d "$work/put.XXXXXX")
  mkdir "$dir/data" "$dir/cp"
  (cd "$dir" && "$1")
  rm -r "$dir"
}

# Time the store phase `phase` at `n` records: print "cpu wall" in ms of the
# best of `store_runs` runs. The store for `open`, `scan` and `snapshot` is
# built first, untimed, in `$work/store-data/data`.
store_phase() {
  local phase="$1" n="$2" exe
  # The hint-file phases take the number of keys the puts go over as a suffix:
  # open_seg_k50, open_seg_k50_nohint (100 keys with none).
  local keys=100 base="$phase"
  case "$phase" in
  open_seg*)
    case "$phase" in *_k[0-9]*) keys=$(echo "$phase" | sed 's/.*_k\([0-9][0-9]*\).*/\1/') ;; esac
    base=open_seg
    case "$phase" in *_nohint) base=open_seg_nohint ;; esac
    ;;
  esac
  exe=$(store_exe "$base" "$n" "$keys")
  if [ "$phase" = put ] || [ "$phase" = grow ]; then
    fresh_put "$exe" >"$work/store.expected" 2>&1
    runs="$store_runs" best "$work/store.expected" "store put $n" fresh_put "$exe"
  else
    local data="$work/store-data"
    mkdir -p "$data/data" "$data/cp"
    local build=put
    [ "$phase" = open_grown ] && build=grow
    case "$phase" in
    open_seg*)
      # The store the puts leave is slow to build and the same for the phases
      # of one number of keys: build it once and copy it.
      local cache="$work/seg-cache-$n-k$keys"
      if [ ! -d "$cache" ]; then
        mkdir -p "$cache/data" "$cache/cp"
        (cd "$cache" && "$(store_exe seg "$n" "$keys")" >/dev/null 2>&1)
      fi
      rm -r "$data"
      cp -r "$cache" "$data"
      ;;
    *) (cd "$data" && "$(store_exe "$build" "$n")" >/dev/null 2>&1) ;;
    esac
    cd "$data"
    # Without the hint files, the same open reads every record.
    case "$phase" in *_nohint) rm -f data/hint.* ;; esac
    "$exe" >"$work/store.expected" 2>&1
    runs="$store_runs" best "$work/store.expected" "store $phase $n" "$exe"
    cd "$work"
    rm -r "$data"
  fi
}

store_runs="${OSKA_BENCH_STORE_RUNS:-3}"
[ "$store_runs" -gt "$runs" ] && store_runs="$runs"
echo
echo "std.store, native, best CPU time of $store_runs runs (spec #1043):"
echo
echo "| Workload | Records | CPU time | Wall time | CPU per record |"
echo "| -------- | ------: | -------: | --------: | -------------: |"
for n in ${OSKA_BENCH_STORE_SIZES:-1000 10000}; do
  for phase in ${OSKA_BENCH_STORE_PHASES:-put open scan snapshot grow open_grown}; do
    result=$(store_phase "$phase" "$n")
    awk -v p="$phase" -v n="$n" -v c="${result% *}" -v w="${result#* }" \
      'BEGIN { printf "| %-8s | %7d | %5d ms | %6d ms | %11.1f us |\n", p, n, c, w, c * 1000 / n }'
  done
done
