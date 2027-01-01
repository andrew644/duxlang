#!/usr/bin/env python3
"""Write the benchmark programs the incremental numbers are quoted from.

They are generated rather than checked in: they are tens of thousands of lines
of nothing but shape, and the shape is the point. Usage:

    python3 docs/incremental/make-bench.py [where]     # default /tmp/dux-bench
"""

import os
import sys

ROOT = sys.argv[1] if len(sys.argv) > 1 else "/tmp/dux-bench"

PACKAGES = 150
EACH = 60
TESTS = 20
PAIRS = 1500


def write(where, name, text):
    os.makedirs(where, exist_ok=True)
    with open(os.path.join(where, name), "w") as handle:
        handle.write(text)


def big():
    """150 packages of 60 functions each, one import per package, 150 reached."""
    home = os.path.join(ROOT, "big")
    for p in range(PACKAGES):
        body = [f"package p{p:03d}.measure\n"]
        for k in range(EACH):
            body.append(
                f"\nfn f{p:03d}_{k}(n: i64) -> i64 {{\n"
                f"    x := n + {k}\n"
                f"    y := x * 2\n"
                f"    return y - {k}\n"
                "}\n"
            )
        write(os.path.join(home, "pkgs", f"p{p:03d}"), "measure.dux", "".join(body))

    imports = "".join(f"import p{p:03d}.measure as m{p:03d}\n" for p in range(PACKAGES))
    main = "package main\n\n" + imports + "\nfn main() {\n"
    for p in range(PACKAGES):
        main += f'    println("{{}}", m{p:03d}.f{p:03d}_0({p}))\n'
    main += "}\n"
    write(home, "main.dux", main)

    suite = "package main\n\n" + imports
    for t in range(TESTS):
        suite += f"\n#[test]\nfn check_{t}() {{\n"
        for p in range(PACKAGES):
            if (p + t) % 20 == 0:
                suite += f"    assert_always(m{p:03d}.f{p:03d}_0({p}) >= {p})\n"
        suite += "}\n"
    write(home, "suite.dux", suite)


def fat():
    """3,002 functions in one file, three of them reached by a call."""
    home = os.path.join(ROOT, "fat")
    body = [
        "package main\n",
        "\nfn helper(n: i64) -> i64 {\n    return bump(n)\n}\n",
        "\nfn bump(n: i64) -> i64 {\n    return n + 1\n}\n",
    ]
    for k in range(PAIRS):
        body.append(f"\nfn f{k}(n: i64) -> i64 {{\n    return g{k}(n)\n}}\n")
        body.append(f"\nfn g{k}(n: i64) -> i64 {{\n    return f{k}(n + 1)\n}}\n")
    for t in range(TESTS):
        body.append(
            f"\n#[test]\nfn t{t}() {{\n    assert_always(helper({t}) == {t + 1})\n}}\n"
        )
    body.append('\nfn main() {\n    println("{}", helper(1))\n}\n')
    write(home, "prog.dux", "".join(body))


big()
fat()
for name in ("big", "fat", "hello"):
    os.makedirs(os.path.join(ROOT, name), exist_ok=True)
write(
    os.path.join(ROOT, "hello"),
    "hello.dux",
    'package main\n\nfn main() {\n    println("hello, world")\n}\n',
)
print(f"wrote {ROOT}/big, {ROOT}/fat and {ROOT}/hello")
