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
#               directory, at 1k records (OSKA_BENCH_STORE_SIZES="1000 10000"
#               adds 10k, about 5 more minutes), for each store mode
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
#
#               Spec #1045 adds, for a Sealed store with compression off (a
#               store opened on demand is Sealed, ADR 0055): grow (N puts over
#               100 keys, so the policy snapshots as the log grows) and
#               open_grown (open the store that grow left: the open time must
#               stay flat as N grows, #1087), and, for hint files (#1098),
#               open_seg and open_seg_nohint: N puts over 100 keys into
#               segments of 256 KiB with no snapshot (use N of 10000 or more,
#               or there is no closed segment), then an open on demand
#               (`read_large`) with the hint files and with them removed.
#               open_seg_k50, open_seg_k50_nohint, ... give the number of
#               keys the puts go over: a hint saves what the records of a
#               key that a later record replaced cost, so the gain follows
#               the records for each key. grow and open_grown are in the
#               default phases; open_seg is opt-in (OSKA_BENCH_STORE_PHASES).
#
#               The large stores (spec #1045, ticket #1099) are an opt-in. They
#               run unprotected (no rollback checkpoint): a put into a
#               protected store signs one with ed25519, 23 ms of CPU, so
#               a million would take hours. A store is created protected by
#               one put, and its marker is removed before the timed puts.
#               The phases above (put, batch, grow) are protected.
#               OSKA_BENCH_STORE_LARGE="1000000" runs, for each size, the
#               phases large_put (N puts over N/2 keys, so half the records
#               are dead, into a store opened on demand with no snapshot, in
#               segments of 4 MiB), large_open (an open on demand, with the
#               hint files), large_open_nohint (the same with the hint files
#               removed), large_scan (a scan of the live records that finds
#               10) and large_merge (`merge()` of the closed segments). Each
#               runs ONCE (OSKA_BENCH_STORE_LARGE_RUNS=1 is the default; a
#               merge can only run once on a store) and the put alone takes
#               about 15 minutes at 1M records on a 4-core x86_64 machine, and
#               the store takes a few hundred MB of disk: run it detached,
#               with a long timeout, never in CI. The store is built by
#               large_put and the other phases copy it. OSKA_BENCH_STORE_LARGE
#               is read apart from OSKA_BENCH_STORE_SIZES, and
#               OSKA_BENCH_ONLY=store with OSKA_BENCH_STORE_SIZES="" and
#               OSKA_BENCH_STORE_PHASES="" runs the large stores alone. Peak
#               OSKA_BENCH_STORE_INDEX="100000" runs the ordered-index
#               benchmark (ticket #1093) at each size, once, on an
#               unprotected store opened on demand: the open alone (ix_open),
#               then, inside one open, timed with the clock, the declaration
#               of `index_ordered_int`, 20 range queries of 100 records
#               through the index and 3 by a filtered `scan`, and 20 pages of
#               100 rows through `scan_ordered` and 3 by `order_by_int` with
#               `scan_page`. Takes about 6 minutes at 100,000. Use with
#               OSKA_BENCH_ONLY=store and empty OSKA_BENCH_STORE_SIZES and
#               OSKA_BENCH_STORE_PHASES.
#               memory is not printed: run an executable's open with
#               `python3 -c 'import resource,subprocess,sys;
#               subprocess.run(sys.argv[1:]);print(resource.getrusage(
#               resource.RUSAGE_CHILDREN).ru_maxrss)' <exe>` in a copy of the
#               store (the guide's "Limits" section gives the figures).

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
    # A phase that cannot run untimed first (a merge changes the store) has no
    # `expected` yet: its first run is the one the others must match.
    [ -e "$expected" ] || cp "$work/run.out" "$expected"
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
    } else if PHASE == "big_seed" {
        // One protected put creates the store (a new store needs the
        // checkpoint capability); the script then removes the marker.
        let r = store.open(read, dir, key, codec, cp, |s: store.Store<Rec>| {
            var st = s
            let _ = st.put("key 0", Rec(id: 0, tag: "seed"))
            st.len()
        })
        match r {
            Ok(n) => io.println("big_seed {n}")?
            Err(e) => io.println(e.message())?
        }
    } else if PHASE == "big" {
        let r = store.open_large_unprotected(read, dir, key, codec, |s: store.Store<Rec>| {
            var st = s
            st.snapshot_after(0, 0)
            for i in 0..N {
                let k = i % KEYS
                let _ = st.put("key {k}", Rec(id: i, tag: "record {i}"))
            }
            st.len()
        })
        match r {
            Ok(n) => io.println("big {n}")?
            Err(e) => io.println(e.message())?
        }
    } else if PHASE == "big_open" {
        match store.read_large(read, key, codec) {
            Ok(rd) => {
                let n = rd.len()
                io.println("big_open {n}")?
            }
            Err(e) => io.println(e.message())?
        }
    } else if PHASE == "big_scan" {
        match store.read_large(read, key, codec) {
            Ok(rd) => {
                match rd.scan(store.Query.all().int_ge(|r: Rec| r.id, N - 10), N + 1) {
                    Ok(rows) => {
                        let n = rows.len()
                        io.println("big_scan {n}")?
                    }
                    Err(e) => io.println(e.message())?
                }
            }
            Err(e) => io.println(e.message())?
        }
    } else if PHASE == "big_merge" {
        let r = store.open_large_unprotected(read, dir, key, codec, |s: store.Store<Rec>| {
            var st = s
            st.snapshot_after(0, 0)
            match st.merge() {
                Ok(m) => {
                    let segs = m.segments
                    let kept = m.kept
                    let dropped = m.dropped
                    let blocks = m.blocks.len()
                    "merged {segs} segments, kept {kept}, dropped {dropped}, {blocks} blocks"
                }
                Err(_) => "merge failed"
            }
        })
        match r {
            Ok(text) => io.println(text)?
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
# (`on` or `off`), and print its path. `keys` is the number of keys the puts of
# the `seg` and `big` phases go over (the phases of spec #1045; they use no
# mode and no compression, as a store opened on demand is Sealed).
store_exe() {
  local phase="$1" n="$2" mode="$3" comp="$4" keys="${5:-100}" snap=snapshot batch=batch tag
  if [ "$comp" = on ]; then
    snap=snapshot_compressed
    batch=batch_compressed
  fi
  tag="$phase-$n-$mode-$comp-k$keys"
  sed -e "s/@PHASE@/$phase/" -e "s/@N@/$n/" -e "s/@MODE@/$mode/" -e "s/@KEYS@/$keys/" \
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
  # The hint-file phases take the number of keys the puts go over as a suffix:
  # open_seg_k50, open_seg_k50_nohint (100 keys with none).
  local keys=100 base="$phase"
  case "$phase" in
  open_seg*)
    # shellcheck disable=SC2001 # the pattern keeps the digits after _k
    case "$phase" in *_k[0-9]*) keys=$(echo "$phase" | sed 's/.*_k\([0-9][0-9]*\).*/\1/') ;; esac
    base=open_seg
    case "$phase" in *_nohint) base=open_seg_nohint ;; esac
    ;;
  esac
  exe=$(store_exe "$base" "$n" "$mode" "$comp" "$keys")
  if [ "$phase" = put ] || [ "$phase" = batch ] || [ "$phase" = grow ]; then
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
    [ "$phase" = open_grown ] && prep=grow
    case "$phase" in
    open_seg*)
      # The store the puts leave is slow to build and the same for the phases
      # of one number of keys: build it once and copy it.
      local cache="$work/seg-cache-$n-k$keys"
      if [ ! -d "$cache" ]; then
        mkdir -p "$cache/data" "$cache/cp"
        (cd "$cache" && "$(store_exe seg "$n" "$mode" "$comp" "$keys")" >/dev/null 2>&1)
      fi
      rm -r "$data"
      cp -r "$cache" "$data"
      ;;
    *) (cd "$data" && "$(store_exe "$prep" "$n" "$mode" "$comp")" >/dev/null 2>&1) ;;
    esac
    cd "$data"
    # Without the hint files, the same open reads every record.
    case "$phase" in *_nohint) rm -f data/hint.* ;; esac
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
sizes="${OSKA_BENCH_STORE_SIZES-1000}"
first_size="${sizes%% *}"
for n in $sizes; do
  for mode in ${OSKA_BENCH_STORE_MODES:-Sealed Authenticated Plain}; do
    for phase in ${OSKA_BENCH_STORE_PHASES-put batch open scan snapshot grow open_grown}; do
      for comp in off on; do
        # Compression changes only a batch, a snapshot, and what `open` and
        # `scan` read after them; a `put` is one record.
        if [ "$phase" = put ] && [ "$comp" = on ]; then continue; fi
        # The phases of spec #1045 (grow, open_grown, open_seg) use a Sealed
        # store without compression: a store opened on demand is Sealed.
        case "$phase" in
        grow | open_grown | open_seg*) { [ "$mode" = Sealed ] && [ "$comp" = off ]; } || continue ;;
        esac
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

# The large stores (ticket #1099): an opt-in, see the header. The store that
# large_put builds is kept in `big-cache-N` for the phases after it.
large_phase() {
  local phase="$1" n="$2" keys=$(($2 / 2)) cache base exe data
  [ "$keys" -lt 1 ] && keys=1
  cache="$work/big-cache-$n"
  data="$work/store-data"
  case "$phase" in
  large_put)
    rm -rf "$cache"
    mkdir -p "$cache/data" "$cache/cp"
    exe=$(store_exe big "$n" Sealed off "$keys")
    # A put into a protected store signs a checkpoint, about 23 ms of CPU
    # (ed25519), so a million puts would take hours. The store is created
    # protected with one untimed put, its marker is removed, and the N puts
    # that are timed run on it unprotected (no checkpoint, so no rollback
    # protection: the log, its hash chain and the seals are the same).
    (cd "$cache" && "$(store_exe big_seed "$n" Sealed off "$keys")" >/dev/null 2>&1)
    rm -f "$cache/data/protected"
    rm -f "$work/store.expected"
    # shellcheck disable=SC2329 # `best` calls it by name
    large_build() { (cd "$cache" && "$exe"); }
    runs=1 best "$work/store.expected" "store large_put $n" large_build
    ;;
  *)
    case "$phase" in
    large_open | large_open_nohint) base=big_open ;;
    large_scan) base=big_scan ;;
    large_merge) base=big_merge ;;
    esac
    exe=$(store_exe "$base" "$n" Sealed off "$keys")
    rm -rf "$data"
    cp -r "$cache" "$data"
    # Without the hint files, the same open reads every record.
    [ "$phase" = large_open_nohint ] && rm -f "$data"/data/hint.*
    rm -f "$work/store.expected"
    # Run once, from the store: the first run is the one timed, because a
    # merge changes the store.
    (cd "$data" && runs=1 best "$work/store.expected" "store $phase $n" "$exe")
    rm -rf "$data"
    ;;
  esac
}

large_sizes="${OSKA_BENCH_STORE_LARGE:-}"
if [ -n "$large_sizes" ]; then
  echo
  echo "std.store on demand, native, large stores, one run each (spec #1045, ticket #1099):"
  echo
  echo "| Workload | Records | CPU time | Wall time | CPU per record |"
  echo "| -------- | ------: | -------: | --------: | -------------: |"
  for n in $large_sizes; do
    for phase in large_put large_open large_open_nohint large_scan large_merge; do
      result=$(large_phase "$phase" "$n")
      awk -v p="$phase" -v n="$n" -v c="${result% *}" -v w="${result#* }" \
        'BEGIN { printf "| %-16s | %7d | %5d ms | %6d ms | %11.1f us |\n", p, n, c, w, c * 1000 / n }'
    done
    rm -rf "$work/big-cache-$n"
  done
fi

# The ordered-index workload (ticket #1093): a second, small program, because
# the one above is near the size `oskac build` can compile. It opens the
# unprotected store of N records that `big` builds (KEYS = N, so every record
# is live and has id = its number) as a writer, since only a writer can
# declare an index, and times inside that one open, with the clock: the
# declaration of `index_ordered_int`, then 20 range queries of 100 records
# through `scan_range_int` and 3 by a `scan` with a filter, then 20 pages of
# 100 rows through `scan_ordered` and 3 by `order_by_int` with `scan_page`
# (which reads and sorts every record). It prints the total milliseconds and
# the rows of each, so the script reports the mean of a query and the number
# of queries after which the declaration pays for itself. The open's own time
# is `ix_open`, the same program with no loop, run beside it.
cat >"$work/storeix.osk" <<'EOF'
use std.json
use std.store

const PHASE: String = "@PHASE@"
const N: Int = @N@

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

fn range_idx(st: store.Store<Rec>, lo: Int, reps: Int) -> Int {
    var rows = 0
    for _ in 0..reps {
        rows = match st.scan_range_int("id", lo, lo + 99, store.Query.all(), N + 1) {
            Ok(r) => r.len()
            Err(_) => -1
        }
    }
    rows
}

fn range_scan(st: store.Store<Rec>, lo: Int, reps: Int) -> Int {
    var rows = 0
    for _ in 0..reps {
        rows = match st.scan(store.Query.all().int_ge(|r: Rec| r.id, lo).int_le(|r: Rec| r.id, lo + 99), N + 1) {
            Ok(r) => r.len()
            Err(_) => -1
        }
    }
    rows
}

fn page_idx(st: store.Store<Rec>, reps: Int) -> Int {
    var rows = 0
    for _ in 0..reps {
        rows = match st.scan_ordered("id", store.Query.all(), N + 1, 100, false, None) {
            Ok(p) => p.rows.len()
            Err(_) => -1
        }
    }
    rows
}

fn page_scan(st: store.Store<Rec>, reps: Int) -> Int {
    var rows = 0
    for _ in 0..reps {
        rows = match st.scan_page(store.Query.all().order_by_int(|r: Rec| r.id, false), N + 1, 100, None) {
            Ok(p) => p.rows.len()
            Err(_) => -1
        }
    }
    rows
}

fn timed(s: store.Store<Rec>, clock: Clock) -> String {
    var st = s
    let lo = N / 2
    let t0 = clock.now_millis()
    st.index_ordered_int("id", |r: Rec| r.id)
    let t1 = clock.now_millis()
    let a = range_idx(st, lo, 20)
    let t2 = clock.now_millis()
    let b = range_scan(st, lo, 3)
    let t3 = clock.now_millis()
    let c = page_idx(st, 20)
    let t4 = clock.now_millis()
    let d = page_scan(st, 3)
    let t5 = clock.now_millis()
    let decl = t1 - t0
    let ri = t2 - t1
    let rs = t3 - t2
    let pi = t4 - t3
    let ps = t5 - t4
    "declare {decl} ms\nrange_idx x20 {ri} ms rows {a}\nrange_scan x3 {rs} ms rows {b}\npage_idx x20 {pi} ms rows {c}\npage_scan x3 {ps} ms rows {d}"
}

fn main(io: Stdout, fs: Fs, clock: Clock) -> Result<(), IoError> {
    let read = fs.read_only().restrict_to("data")
    let dir = fs.write_only().restrict_to("data")
    let key = Secret.new("bench key".to_bytes())
    let codec = store.Codec.new(to_value, from_value)
    let r = store.open_large_unprotected(read, dir, key, codec, |s: store.Store<Rec>| {
        var st = s
        st.snapshot_after(0, 0)
        if PHASE == "ix_open" {
            let n = st.len()
            "open {n}"
        } else {
            timed(st, clock)
        }
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }
    Ok(())
}
EOF

# The index workload at `n` records: build the store once (unprotected, as the
# large stores are), time the open alone (ix_open), then run the timed program
# once on a copy and print its own figures.
index_phases() {
  local n="$1" phase data="$work/store-data"
  local cache="$work/ix-cache-$n"
  rm -rf "$cache"
  mkdir -p "$cache/data" "$cache/cp"
  (cd "$cache" && "$(store_exe big_seed "$n" Sealed off "$n")" >/dev/null 2>&1)
  rm -f "$cache/data/protected"
  (cd "$cache" && "$(store_exe big "$n" Sealed off "$n")" >/dev/null 2>&1)
  for phase in ix_open ix; do
    sed -e "s/@PHASE@/$phase/" -e "s/@N@/$n/" "$work/storeix.osk" >"$work/$phase.osk"
    "$oskac" build "$work/$phase.osk" -o "$work/$phase.exe" >&2
    rm -rf "$data"
    cp -r "$cache" "$data"
    if [ "$phase" = ix_open ]; then
      rm -f "$work/store.expected"
      result=$(cd "$data" && runs=1 best "$work/store.expected" "store $phase $n" "$work/$phase.exe")
      echo "ix_open: ${result% *} ms CPU, ${result#* } ms wall, $n records"
    else
      # The output is the times, so it is not compared between runs.
      (cd "$data" && "$work/$phase.exe")
    fi
  done
  rm -rf "$data" "$cache"
}

index_sizes="${OSKA_BENCH_STORE_INDEX:-}"
if [ -n "$index_sizes" ]; then
  echo
  echo "std.store ordered index, native, unprotected store opened on demand, timed inside one open, one run (ticket #1093):"
  echo
  for n in $index_sizes; do
    index_phases "$n"
  done
fi
