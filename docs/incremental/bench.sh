#!/bin/sh
# The incremental numbers, measured rather than typed by hand.
#
# The benchmark programs are generated, not checked in. Make them first:
#
#   python3 docs/incremental/make-bench.py
#
# Usage: sh docs/incremental/bench.sh
D=${DUX:-$HOME/repos/duxlang/target/debug/duxc}
ROOT=${BENCH_ROOT:-/tmp/dux-bench}
RUNS=${RUNS:-12}

cold() {
    name=$1
    dir=$2
    cmd=$3
    out=$(hyperfine --warmup 1 --runs "$RUNS" -N "sh -c 'cd $dir && rm -rf .dux-cache && $D $cmd'" 2>&1 | grep "Wall Time")
    printf '  %-34s%s\n' "$name" "$out"
}

warm() {
    name=$1
    dir=$2
    cmd=$3
    ( cd "$dir" && $D $cmd >/dev/null 2>&1 )
    out=$(hyperfine --warmup 1 --runs "$RUNS" -N "sh -c 'cd $dir && $D $cmd'" 2>&1 | grep "Wall Time")
    printf '  %-34s%s\n' "$name" "$out"
}

mkdir -p "$ROOT"

echo "== big program: 150 packages, 9,227 declarations ($ROOT/big)"
cold "build, nothing kept" "$ROOT/big" "build main.dux --deps pkgs -o m --out-dir .dux-cache"
warm "build, machine code kept" "$ROOT/big" "build main.dux --deps pkgs -o m --out-dir .dux-cache"
cold "check, nothing remembered" "$ROOT/big" "check main.dux --deps pkgs --out-dir .dux-cache"
warm "check, nothing changed" "$ROOT/big" "check main.dux --deps pkgs --out-dir .dux-cache"
cold "twenty tests, nothing kept" "$ROOT/big" "test suite.dux --deps pkgs --out-dir .dux-cache"
warm "twenty tests, all kept" "$ROOT/big" "test suite.dux --deps pkgs --out-dir .dux-cache"

echo "== 3,002 functions, three reached ($ROOT/fat)"
cold "build, nothing kept" "$ROOT/fat" "build prog.dux -o p --out-dir .dux-cache"
warm "build, machine code kept" "$ROOT/fat" "build prog.dux -o p --out-dir .dux-cache"

echo "== hello.dux ($ROOT/hello)"
mkdir -p "$ROOT/hello"
printf 'package main\n\nfn main() {\n    println("hello, world")\n}\n' > "$ROOT/hello/hello.dux"
cold "build, nothing kept" "$ROOT/hello" "build hello.dux -o hello --out-dir .dux-cache"
warm "build, machine code kept" "$ROOT/hello" "build hello.dux -o hello --out-dir .dux-cache"
warm "run, machine code kept" "$ROOT/hello" "run hello.dux --out-dir .dux-cache"
