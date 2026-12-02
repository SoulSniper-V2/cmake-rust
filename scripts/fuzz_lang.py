#!/usr/bin/env python3
"""Differential fuzzing of the CMake language core in script mode.

Each case is a deterministic `cmake -P` script generated from --seed and the
case index.  Scripts exercise string(), list(), math(), conditions, loops,
functions/macros, block(), cmake_parse_arguments(), separate_arguments(), and
CMake's variable/quoting syntax.  Results are printed with message(); oracle
and candidate exit code, stdout and stderr must match byte for byte.

Usage: fuzz_lang.py --candidate <staged bin/cmake> [--seed N] [-n COUNT] [-j N]
"""
import argparse
import concurrent.futures
import json
import random
import re
import shutil
import subprocess
import tempfile
from pathlib import Path

ORACLE = "/home/arushserver/.cache/cmake-rust-validation.hSLgEZHR/kitware-reference/bin/cmake"

TEXTS = [
    "",
    "abc",
    "aBc XyZ",
    "one two three",
    " leading  trailing  ",
    "a;b;c",
    "back\\slash",
    'quote"inside',
    "dollar$brace{x}",
    "under_score-9.txt",
    "éüα",
    "line1\nline2",
    "tab\there",
    "[bracket]",
    "$<CONFIG>",
    "x$<1:y>z",
]
WORDS = [
    "alpha", "Beta", "gamma", "x y", "10", "2", "é", "", "A.txt", "b.c",
    "file10.txt", "file2.txt", "x/y/z.C", "./rel", "-1", "+3", "01", "1e2",
    "$<1:genex>", "trailing ", " leading", "a.b/c.d", "Z",
]


def bracket(text):
    """Bracket argument whose terminator cannot occur in its content."""
    eq = "="
    while f"]{eq}]" in text:
        eq += "="
    return f"[{eq}[{text}]{eq}]"


def dq(text):
    """Quoted CMake argument for text without embedded newlines."""
    text = text.replace("\n", "\\n")
    return '"' + text.replace("\\", "\\\\").replace('"', '\\"').replace("$", "\\$") + '"'


def v(name):
    return "${" + name + "}"


def emit(lines, prefix, label, names):
    shown = []
    for name in names:
        short = name[len(prefix):] if name.startswith(prefix) else name
        shown.append(f"{short}=[{v(name)}]")
    lines.append(f'message("{prefix}{label} ' + " ".join(shown) + '")')


def set_bracket(lines, name, value):
    lines.append(f"set({name} {bracket(value)})")


def list_set(var, values):
    return f"set({var} " + " ".join(bracket(item) for item in values) + ")"


def gen_string_misc(rng, p):
    lines = []
    kind = rng.randrange(18)
    a = rng.choice(TEXTS)
    b = rng.choice(TEXTS)
    out = p + "out"
    if kind == 0:  # FIND
        set_bracket(lines, p + "in", a)
        set_bracket(lines, p + "sub", rng.choice([a[: max(1, len(a)//2)], b, "", "x"]))
        rev = " REVERSE" if rng.random() < 0.45 else ""
        lines.append(f"string(FIND \"{v(p+'in')}\" \"{v(p+'sub')}\" {out}{rev})")
    elif kind == 1:  # REPLACE
        set_bracket(lines, p + "in", a)
        set_bracket(lines, p + "pat", rng.choice(["a", "", ";", "\\", "x", "é"]))
        set_bracket(lines, p + "rep", rng.choice(["", "X", "a;b", "\\1", "é"]))
        lines.append(f"string(REPLACE \"{v(p+'pat')}\" \"{v(p+'rep')}\" {out} \"{v(p+'in')}\" {dq(b)})")
    elif kind == 2:  # SUBSTRING
        text = rng.choice(["abcdefgh", "x", "", "ébcdef"])
        start = rng.randint(0, max(0, len(text) - 1)) if text else 0
        length = rng.choice([-1, 0, 1, max(1, len(text) - start), len(text) + 4])
        lines.append(f"string(SUBSTRING {bracket(text)} {start} {length} {out})")
    elif kind == 3:  # LENGTH
        lines.append(f"string(LENGTH {bracket(a)} {out})")
    elif kind == 4:  # STRIP
        lines.append(f"string(STRIP {bracket('  \t' + a + '  ') } {out})")
    elif kind == 5:  # case conversion
        op = rng.choice(["TOUPPER", "TOLOWER"])
        lines.append(f"string({op} {bracket(a)} {out})")
    elif kind == 6:  # APPEND/PREPEND
        op = rng.choice(["APPEND", "PREPEND"])
        set_bracket(lines, out, rng.choice(["", "start", "a;b"]))
        lines.append(f"string({op} {out} {bracket(a)} {bracket(b)} {dq('tail')})")
    elif kind == 7:  # CONCAT
        lines.append(f"string(CONCAT {out} {bracket(a)} {bracket(b)} {dq('z')})")
    elif kind == 8:  # JOIN
        glue = rng.choice(["", ",", ";", "|x|"])
        lines.append(f"string(JOIN {bracket(glue)} {out} {bracket(a)} {bracket(b)} {bracket('c')})")
    elif kind == 9:  # REPEAT
        count = rng.randint(0, 6)
        lines.append(f"string(REPEAT {bracket(rng.choice(['ab', '', 'é;']))} {count} {out})")
    elif kind == 10:  # COMPARE
        op = rng.choice(["EQUAL", "NOTEQUAL", "LESS", "GREATER", "LESS_EQUAL", "GREATER_EQUAL"])
        lines.append(f"string(COMPARE {op} {bracket(a)} {bracket(b)} {out})")
    elif kind == 11:  # HEX
        lines.append(f"string(HEX {bracket(a)} {out})")
    elif kind == 12:  # ASCII
        count = rng.randint(1, 5)
        values = [str(rng.randint(1, 255)) for _ in range(count)]
        lines.append(f"string(ASCII {' '.join(values)} {out})")
    elif kind == 13:  # MAKE_C_IDENTIFIER
        lines.append(f"string(MAKE_C_IDENTIFIER {bracket(a)} {out})")
    elif kind == 14:  # GENEX_STRIP
        text = rng.choice(["$<CONFIG>", "$<1:a;b>", "x$<0:y>z", "$<$<1:x>:y>", "plain"])
        lines.append(f"string(GENEX_STRIP {bracket(text)} {out})")
    elif kind == 15:  # hashes
        op = rng.choice(["MD5", "SHA1", "SHA224", "SHA256", "SHA384", "SHA512", "SHA3_224", "SHA3_256", "SHA3_384", "SHA3_512"])
        lines.append(f"string({op} {out} {bracket(a)})")
    elif kind == 16:  # deterministic UUID
        ns = rng.choice([
            "6ba7b810-9dad-11d1-80b4-00c04fd430c8",
            "6ba7b811-9dad-11d1-80b4-00c04fd430c8",
            "00000000-0000-0000-0000-000000000000",
        ])
        typ = rng.choice(["MD5", "SHA1"])
        upper = " UPPER" if rng.random() < 0.5 else ""
        lines.append(f"string(UUID {out} NAMESPACE {ns} NAME {bracket(a)} TYPE {typ}{upper})")
    else:  # TIMESTAMP, deterministic through fixed SOURCE_DATE_EPOCH and TZ
        fmt = rng.choice([
            "%Y-%m-%dT%H:%M:%SZ",
            "%Y%j%H%M%S",
            "%a %b %d %H:%M:%S %Y",
            "%s",
            "%Y-%m-%d %H:%M:%S %z",
        ])
        lines.append(f"string(TIMESTAMP {out} {dq(fmt)} UTC)")
    emit(lines, p, "string", [out])
    return lines


def gen_string_configure(rng, p):
    lines = []
    set_bracket(lines, p + "name", rng.choice(["VALUE", "", "OFF", "a;b", 'quote"']))
    set_bracket(lines, p + "other", rng.choice(["yes", "0", "a b"]))
    template = (
        "#cmakedefine " + p + "name\n"
        "#cmakedefine01 " + p + "other\n"
        "at=@" + p + "name@ dollar=${" + p + "name} quote=\" end\n"
        "second @ONLY@ line"
    )
    opts = []
    if rng.random() < 0.75:
        opts.append("@ONLY")
    if rng.random() < 0.55:
        opts.append("ESCAPE_QUOTES")
    lines.append(f"string(CONFIGURE {bracket(template)} {p}out {' '.join(opts)})")
    emit(lines, p, "configure", [p + "out"])
    return lines


def gen_string_random(rng, p):
    lines = []
    seed = rng.randint(0, 2**31 - 1)
    outs = []
    # The first call always reseeds libc rand(); later calls either continue
    # the deterministic sequence or explicitly reseed it again.
    for n in range(rng.randint(2, 4)):
        length = rng.randint(1, 24)
        alphabet = rng.choice(["abc", "0123456789abcdef", "ab;cd", "xyzXYZ_", ""])
        seed_opt = f" RANDOM_SEED {seed + n}" if n == 0 or rng.random() < 0.35 else ""
        out = f"{p}out{n}"
        lines.append(f"string(RANDOM LENGTH {length} ALPHABET {bracket(alphabet)}{seed_opt} {out})")
        outs.append(out)
    emit(lines, p, "random", outs)
    return lines


def random_json_scalar(rng):
    choice = rng.randrange(7)
    if choice == 0:
        return None
    if choice == 1:
        return rng.choice([True, False])
    if choice == 2:
        return rng.choice([0, -1, 2, 9223372036854775807, -9223372036854775808,
                           9223372036854775808, -9223372036854775809])
    if choice == 3:
        return rng.choice([0.0, -0.0, 2.5, -1.25e-3, 1.0e30, 1e-30])
    if choice == 4:
        return rng.choice(["", "text", "a b", "éα", "quote\"", "slash\\", "line\nfeed"])
    if choice == 5:
        return [random_json_scalar(rng) for _ in range(rng.randint(0, 3))]
    return {"k": random_json_scalar(rng)}


def gen_json(rng, p):
    obj = {
        "key": random_json_scalar(rng),
        "arr": [random_json_scalar(rng) for _ in range(4)],
        "obj": {"nested": random_json_scalar(rng), "x": [0, random_json_scalar(rng)]},
        "empty": [],
        "num": rng.choice([0, 2.5, -7, 1e20, 9007199254740993]),
    }
    text = json.dumps(obj, ensure_ascii=False, separators=(",", ":"))
    if rng.random() < 0.25:
        text = " \n" + text + "\t"
    lines = [f"set({p}json {bracket(text)})"]
    kind = rng.randrange(8)
    out, err = p + "out", p + "err"
    j = '"' + v(p + "json") + '"'
    if kind == 0:
        path = rng.choice(["key", "arr 0", "arr 3", "obj nested", "obj x 1", "missing", "arr 9"])
        lines.append(f"string(JSON {out} ERROR_VARIABLE {err} GET {j} {path})")
    elif kind == 1:
        path = rng.choice(["", "key", "arr", "arr 2", "obj", "obj x", "missing"])
        suffix = (" " + path) if path else ""
        lines.append(f"string(JSON {out} ERROR_VARIABLE {err} TYPE {j}{suffix})")
    elif kind == 2:
        index = rng.randint(0, 5)
        lines.append(f"string(JSON {out} ERROR_VARIABLE {err} MEMBER {j} {index})")
    elif kind == 3:
        path = rng.choice(["", "arr", "obj", "obj x", "empty", "key", "missing"])
        suffix = (" " + path) if path else ""
        lines.append(f"string(JSON {out} ERROR_VARIABLE {err} LENGTH {j}{suffix})")
    elif kind == 4:
        key = rng.choice(["newkey", "obj nested", "arr 1", "arr 9", "obj x 1"])
        value = json.dumps(random_json_scalar(rng), ensure_ascii=False, separators=(",", ":"))
        lines.append(f"string(JSON {out} ERROR_VARIABLE {err} SET {j} {key} {bracket(value)})")
    elif kind == 5:
        path = rng.choice(["key", "arr 1", "obj nested", "obj x 0", "missing", "empty"])
        lines.append(f"string(JSON {out} ERROR_VARIABLE {err} REMOVE {j} {path})")
    elif kind == 6:
        other = json.dumps(obj, ensure_ascii=False, separators=(",", ":"), sort_keys=True)
        same = rng.random() < 0.5
        rhs = text if same else rng.choice([other, "1", "notjson", text.replace("1,", "2,", 1)])
        lines.append(f"string(JSON {out} ERROR_VARIABLE {err} EQUAL {j} {bracket(rhs)})")
    else:
        bad = rng.choice(["notjson", "{", '{"a":}', '[1,]', "", '"unterminated',
                          '{"a":1,}', '[true false]', '01', '1e9999'])
        lines.append(f"string(JSON {out} ERROR_VARIABLE {err} GET {bracket(bad)} key)")
    emit(lines, p, "json", [out, err])
    return lines


def gen_list(rng, p):
    lines = []
    base = rng.sample(WORDS, k=len(WORDS))[: rng.randint(4, 8)]
    # Keep one duplicate often enough for REMOVE_DUPLICATES and FIND.
    if rng.random() < 0.65:
        base.append(base[0] if base else "alpha")
    var = p + "lst"
    out = p + "out"
    for sub in range(rng.randint(1, 3)):
        lines.append(list_set(var, base))
        op = rng.choice([
            "LENGTH", "GET", "JOIN", "SUBLIST", "FIND", "APPEND", "PREPEND", "INSERT",
            "REMOVE_ITEM", "REMOVE_AT", "REMOVE_DUPLICATES", "FILTER", "SORT",
            "TRANSFORM", "REVERSE", "POP_FRONT", "POP_BACK",
        ])
        n = len(base)
        extra = []
        if op == "LENGTH":
            lines.append(f"list(LENGTH {var} {out})")
        elif op == "GET":
            indexes = [rng.choice([0, 1, -1, n - 1])]
            if rng.random() < 0.35 and n > 1:
                indexes.append(rng.choice([0, -1]))
            lines.append(f"list(GET {var} {' '.join(str(i) for i in indexes)} {out})")
        elif op == "JOIN":
            lines.append(f"list(JOIN {var} {bracket(rng.choice(['', ',', ';', '--']))} {out})")
        elif op == "SUBLIST":
            start = rng.randint(0, max(0, n - 1))
            length = rng.choice([0, 1, n - start, n + 3, -1])
            if length == -1:
                length = n  # keep normal cases non-fatal; negative lengths are fatal tails
            lines.append(f"list(SUBLIST {var} {start} {length} {out})")
        elif op == "FIND":
            lines.append(f"list(FIND {var} {bracket(rng.choice(base + ['missing']))} {out})")
        elif op in ("APPEND", "PREPEND"):
            vals = " ".join(bracket(x) for x in rng.sample(WORDS, rng.randint(1, 3)))
            lines.append(f"list({op} {var} {vals})")
        elif op == "INSERT":
            index = rng.choice([0, 1, n, -1])
            lines.append(f"list(INSERT {var} {index} {bracket(rng.choice(WORDS))})")
        elif op == "REMOVE_ITEM":
            lines.append(f"list(REMOVE_ITEM {var} {bracket(rng.choice(base + ['missing']))})")
        elif op == "REMOVE_AT":
            count = rng.randint(1, min(2, n))
            indexes = sorted(rng.sample(range(n), count), reverse=True)
            if rng.random() < 0.35:
                indexes[0] = -1
            lines.append(f"list(REMOVE_AT {var} {' '.join(map(str, indexes))})")
        elif op == "REMOVE_DUPLICATES":
            lines.append(f"list(REMOVE_DUPLICATES {var})")
        elif op == "FILTER":
            mode = rng.choice(["INCLUDE", "EXCLUDE"])
            regex = rng.choice(["a", "^[A-Z]", "[0-9]+", "txt$", "é", ""])
            lines.append(f"list(FILTER {var} {mode} REGEX {bracket(regex)})")
        elif op == "SORT":
            compare = rng.choice(["STRING", "FILE_BASENAME", "NATURAL"])
            case = rng.choice(["SENSITIVE", "INSENSITIVE"])
            order = rng.choice(["ASCENDING", "DESCENDING"])
            lines.append(f"list(SORT {var} COMPARE {compare} CASE {case} ORDER {order})")
        elif op == "TRANSFORM":
            action = rng.choice(["TOUPPER", "TOLOWER", "STRIP", "GENEX_STRIP", "APPEND", "PREPEND", "REPLACE"])
            if action in ("APPEND", "PREPEND"):
                action_text = action + " " + bracket(rng.choice(["X", ";", ""]))
            elif action == "REPLACE":
                action_text = "REPLACE " + bracket(rng.choice(["a(.)", "[0-9]", ""])) + " " + bracket(rng.choice(["X\\1", "", "é"]))
            else:
                action_text = action
            selector_kind = rng.randrange(4)
            if selector_kind == 0:
                selector = ""
            elif selector_kind == 1:
                selector = f" AT {rng.choice([0, 1, -1])}"
            elif selector_kind == 2:
                selector = f" FOR 0 {max(0, n - 1)} {rng.choice([1, 2])}"
            else:
                selector = " REGEX " + bracket(rng.choice(["a", "[0-9]", ""]))
            output = f" OUTPUT_VARIABLE {out}" if rng.random() < 0.35 else ""
            lines.append(f"list(TRANSFORM {var} {action_text}{selector}{output})")
        elif op == "REVERSE":
            lines.append(f"list(REVERSE {var})")
        else:
            count = rng.randint(1, min(2, n))
            outs = " ".join(f"{p}pop{i}" for i in range(count))
            extra = [f"{p}pop{i}" for i in range(count)]
            lines.append(f"list({op} {var} {outs})")
        emit(lines, p, f"list{sub}{op.lower()}", [var, out] + extra)
    return lines


def gen_math_expr(rng, depth=0):
    number = rng.choice([
        "0", "1", "2", "3", "7", "10", "-4", "0x10", "0Xff", "-0x10",
        "9223372036854775807", "-9223372036854775807", "2147483648",
        "0x7fffffffffffffff", "010", "0009",
    ])
    if depth >= 3 or rng.random() < 0.38:
        return number
    op = rng.choice(["+", "-", "*", "/", "%", "|", "&", "^", "<<", ">>"])
    left = gen_math_expr(rng, depth + 1)
    if op in ("/", "%"):
        right = rng.choice(["1", "2", "3", "7", "0x10", "-5"])
    elif op in ("<<", ">>"):
        right = str(rng.choice([0, 1, 2, 7, 8, 31, 32, 63, 64, 65, -1]))
    else:
        right = gen_math_expr(rng, depth + 1)
    expr = f"{left} {op} {right}"
    if rng.random() < 0.45:
        expr = "(" + expr + ")"
    if rng.random() < 0.18:
        expr = rng.choice(["-", "+", "~"]) + expr
    return expr


def gen_math(rng, p):
    lines = []
    if rng.random() < 0.16:
        # Trailing junk is lexed as a dev warning, not a hard parse error.
        expr = rng.choice(["1z", "2 @", "7<", "0x10q", "(5)zz"])
    else:
        expr = gen_math_expr(rng)
    fmt = ""
    if rng.random() < 0.35:
        fmt = " OUTPUT_FORMAT " + rng.choice(["DECIMAL", "HEXADECIMAL"])
    lines.append(f"math(EXPR {p}out {dq(expr)}{fmt})")
    emit(lines, p, "math", [p + "out"])
    return lines


NUMERIC_OPS = ["LESS", "GREATER", "EQUAL", "LESS_EQUAL", "GREATER_EQUAL"]
STRING_OPS = ["STRLESS", "STRGREATER", "STREQUAL", "STRLESS_EQUAL", "STRGREATER_EQUAL"]
VERSION_OPS = ["VERSION_LESS", "VERSION_GREATER", "VERSION_EQUAL", "VERSION_LESS_EQUAL", "VERSION_GREATER_EQUAL"]


def gen_condition_atom(rng, p):
    kind = rng.randrange(21)
    if kind == 0:
        return f"{rng.randint(0, 10)} {rng.choice(NUMERIC_OPS)} {rng.randint(0, 10)}"
    if kind == 1:
        return f"{dq(rng.choice(['abc', 'a10', 'z', '']))} {rng.choice(STRING_OPS)} {dq(rng.choice(['abc', 'a2', 'z', '']))}"
    if kind == 2:
        return f"{rng.choice(['1.2', '1.10.0', '2', '1.2.3.4'])} {rng.choice(VERSION_OPS)} {rng.choice(['1.2', '1.10', '2.0', '1.2.3'])}"
    if kind == 3:
        return rng.choice([p + "true", p + "false", p + "name", p + "empty", "undefined_fz"])
    if kind == 4:
        return dq(rng.choice(["", "0", "1", "yes", "no", "false", "true", "x"]))
    if kind == 5:
        return rng.choice(["COMMAND message", "COMMAND fz_no_such_command"])
    if kind == 6:
        return "POLICY CMP0054"
    if kind == 7:
        return rng.choice(["TARGET fz_no_target", "TEST fz_no_test"])
    if kind == 8:
        return rng.choice(["EXISTS case.cmake", "EXISTS fz-missing", "IS_DIRECTORY .", "IS_DIRECTORY case.cmake", "IS_SYMLINK case.cmake"])
    if kind == 9:
        return rng.choice(["IS_ABSOLUTE /", "IS_ABSOLUTE rel/path", "IS_READABLE case.cmake", "IS_WRITABLE .", "IS_EXECUTABLE /bin/sh", "case.cmake IS_NEWER_THAN case.cmake", "/bin/sh IS_NEWER_THAN /bin/sh"])
    if kind == 10:
        return "DEFINED " + rng.choice([p + "true", p + "missing", "CACHE{" + p + "cache}", "ENV{FZLANG_ENV}", "ENV{FZLANG_MISSING}"])
    if kind == 11:
        return rng.choice(["alpha", "missing"]) + " IN_LIST " + p + "list"
    if kind == 12:
        return dq(rng.choice(["abc123", "zzz", ""])) + " MATCHES " + dq(rng.choice(["^abc", "[0-9]+$", "^$"]))
    if kind == 13:
        return p + "name " + rng.choice(STRING_OPS) + " " + dq("value")
    if kind == 14:
        return dq(p + "name") + " STREQUAL " + dq(p + "name")
    if kind == 15:
        return rng.choice(["1", "0", "YES", "NO", "TRUE", "FALSE", "ON", "OFF"])
    if kind == 16:
        return f"{p}num LESS_EQUAL {p}num"
    if kind == 17:
        return f"NOT DEFINED {p}missing"
    if kind == 18:
        return f"DEFINED {p}cache"
    if kind == 19:
        return rng.choice(["alpha IN_LIST " + p + "list", "Beta IN_LIST " + p + "list"])
    lhs = rng.choice(["a/b", "a//b", "a/./b", "./a/b", "a/b/", "/a/b", "/a//b", "", ".", ".."])
    rhs = rng.choice(["a/b", "a//b", "a/./b", "./a/b", "a/b/", "/a/b", "/a//b", "", ".", ".."])
    return dq(lhs) + " PATH_EQUAL " + dq(rhs)


def gen_condition(rng, p, depth=0):
    if depth >= 2 or rng.random() < 0.46:
        return gen_condition_atom(rng, p)
    left = gen_condition(rng, p, depth + 1)
    right = gen_condition(rng, p, depth + 1)
    op = rng.choice(["AND", "OR"])
    expr = f"({left}) {op} ({right})"
    if rng.random() < 0.22:
        expr = "NOT (" + expr + ")"
    return expr


def gen_flat_condition(rng, p):
    parts = []
    for _ in range(rng.randint(2, 4)):
        atom = gen_condition_atom(rng, p)
        if atom.startswith("NOT "):
            atom = "(" + atom + ")"
        if rng.random() < 0.2:
            atom = "NOT (" + atom + ")"
        parts.append(atom)
    text = parts[0]
    for atom in parts[1:]:
        text += " " + rng.choice(["AND", "OR"]) + " " + atom
    return text


def gen_if(rng, p):
    lines = [
        f"set({p}true 1)",
        f"set({p}false 0)",
        f"set({p}empty)",
        f"set({p}name value)",
        f"set({p}num {rng.randint(-3, 9)})",
        f"set({p}list alpha Beta x)",
        f"set({p}cache cache-value CACHE STRING \"fuzz cache\" FORCE)",
        "cmake_policy(SET CMP0054 NEW)",
        f"cmake_policy(GET CMP0054 {p}pol)",
    ]
    cond = gen_flat_condition(rng, p) if rng.random() < 0.35 else gen_condition(rng, p)
    cond2 = gen_flat_condition(rng, p) if rng.random() < 0.25 else gen_condition(rng, p)
    lines += [
        f"if({cond})",
        f"  set({p}out yes)",
        f"elseif({cond2})",
        f"  set({p}out elseif)",
        "else()",
        f"  set({p}out no)",
        "endif()",
    ]
    emit(lines, p, "if", [p + "out", p + "pol"])
    return lines


def gen_while(rng, p):
    lines = [
        f"set({p}n 0)",
        f"set({p}acc)",
        f"set({p}true 1)",
        f"set({p}false 0)",
        f"set({p}empty)",
        f"set({p}name value)",
        f"set({p}num {rng.randint(-3, 9)})",
        f"set({p}list alpha Beta x)",
        f"set({p}cache cache-value CACHE STRING \"fuzz cache\" FORCE)",
    ]
    limit = rng.randint(1, 3)
    extra = gen_condition(rng, p, 1)
    lines.append(f"while(({p}n LESS {limit}) AND ({extra}))")
    lines += [
        f"  string(APPEND {p}acc x)",
        f"  math(EXPR {p}n \"${{{p}n}} + 1\")",
        "endwhile()",
    ]
    emit(lines, p, "while", [p + "n", p + "acc"])
    return lines


def gen_foreach(rng, p):
    lines = []
    kind = rng.randrange(4)
    var = p + "x"
    if kind == 0:
        form = rng.randrange(4)
        if form == 0:
            args = str(rng.randint(0, 5))
        elif form == 1:
            start = rng.randint(-2, 2)
            stop = start + rng.randint(0, 5)
            args = f"{start} {stop}"
        elif form == 2:
            start = rng.randint(-2, 2)
            stop = start + rng.randint(0, 6)
            args = f"{start} {stop} {rng.choice([1, 2, 3])}"
        else:
            start = rng.randint(0, 5)
            stop = start - rng.randint(0, 5)
            args = f"{start} {stop} {rng.choice([-1, -2, -3])}"
        lines.append(f"foreach({var} RANGE {args})")
        lines.append(f"  message(\"{p}range x=[{v(var)}]\")")
        lines.append("endforeach()")
    elif kind == 1:
        lines.append(list_set(p + "l1", rng.sample(WORDS, 3)))
        lines.append(list_set(p + "l2", rng.sample(WORDS, 2)))
        items = " ".join(bracket(x) for x in rng.sample(WORDS, rng.randint(1, 3)))
        lines.append(f"foreach({var} IN LISTS {p}l1 {p}l2 ITEMS {items})")
        lines.append(f"  message(\"{p}in x=[{v(var)}]\")")
        lines.append("endforeach()")
    elif kind == 2:
        lines.append(list_set(p + "za", rng.sample(WORDS, rng.randint(1, 4))))
        lines.append(list_set(p + "zb", rng.sample(WORDS, rng.randint(1, 4))))
        lines.append(f"foreach({p}x {p}y IN ZIP_LISTS {p}za {p}zb)")
        lines.append(f"  message(\"{p}zip x=[{v(p+'x')}] y=[{v(p+'y')}]\")")
        lines.append("endforeach()")
    else:
        lines.append(list_set(p + "l1", rng.sample(WORDS, 2)))
        lines.append(f"foreach({var} IN LISTS {p}l1)")
        lines.append(f"  foreach({p}inner RANGE 0 {rng.randint(0, 2)})")
        lines.append(f"    message(\"{p}nested x=[{v(var)}] inner=[{v(p+'inner')}]\")")
        lines.append("  endforeach()")
        lines.append("endforeach()")
    emit(lines, p, "foreachdone", [])
    return lines


def gen_function_macro(rng, p):
    lines = []
    fname, mname = p + "fn", p + "ma"
    lines += [
        f"function({fname} first second)",
        f"  message(\"{p}fn argc=[${{ARGC}}] argv=[${{ARGV}}] argv0=[${{ARGV0}}] argv1=[${{ARGV1}}] argv2=[${{ARGV2}}] argv3=[${{ARGV3}}] argv4=[${{ARGV4}}] argn=[${{ARGN}}] first=[${{first}}] second=[${{second}}]\")",
        f"  set({p}local local-value)",
        f"  set({p}up up-value PARENT_SCOPE)",
        f"  set({p}prop1 one)",
        f"  set({p}prop2 two)",
        f"  return(PROPAGATE {p}prop1 {p}prop2)",
        "endfunction()",
        f"set({p}prop1 outer)",
        f"set({p}semi a;b)",
        f"{fname}(one \"two words\" \"\" extra)",
        f"message(\"{p}afterfn up=[{v(p+'up')}] prop1=[{v(p+'prop1')}] prop2=[{v(p+'prop2')}] local=[{v(p+'local')}]\")",
        f"{fname} x ${{ {p}semi }}",
    ]
    # The unquoted list expansion above intentionally changes the argument count.
    lines[-1] = f"{fname}(x ${{{p}semi}})"
    if rng.random() < 0.5:
        lines.append(f"{fname}(onlyone two)")
    lines += [
        f"macro({mname} first)",
        f"  message(\"{p}ma argc=[${{ARGC}}] argv=[${{ARGV}}] argv0=[${{ARGV0}}] argv1=[${{ARGV1}}] argn=[${{ARGN}}] first=[${{first}}]\")",
        f"  set({p}mvar macro-value)",
        "endmacro()",
        f"set({p}mvar outer)",
        f"{mname}(m1)",
        f"message(\"{p}afterma mvar=[{v(p+'mvar')}]\")",
    ]
    return lines


def gen_block(rng, p):
    lines = [
        f"set({p}outer before)",
        f"set({p}prop unset)",
        rng.choice(["block()", "block(SCOPE_FOR VARIABLES)", "block(SCOPE_FOR POLICIES)"]),
        f"  set({p}outer inner)",
        f"  set({p}inner scoped)",
        "endblock()",
    ]
    emit(lines, p, "block", [p + "outer", p + "inner"])
    lines += [
        f"block(PROPAGATE {p}prop)",
        f"  set({p}prop propagated)",
        "endblock()",
    ]
    emit(lines, p, "blockprop", [p + "prop"])
    if rng.random() < 0.45:
        lines += [
            f"block(PROPAGATE {p}outerprop)",
            f"  set({p}outerprop first)",
            f"  block(PROPAGATE {p}innerprop)",
            f"    set({p}innerprop second)",
            f"    set({p}outerprop innermost)",
            "  endblock()",
            "endblock()",
        ]
        emit(lines, p, "blocknested", [p + "outerprop", p + "innerprop"])
    if rng.random() < 0.18:
        lines += [
            "block(SCOPE_FOR POLICIES)",
            "  cmake_policy(SET CMP0140 OLD)",
            f"  cmake_policy(GET CMP0140 {p}polin)",
            "endblock()",
            f"cmake_policy(GET CMP0140 {p}polout)",
        ]
        emit(lines, p, "blockpolicy", [p + "polin", p + "polout"])
    return lines


def gen_parse_arguments(rng, p):
    lines = []
    # Classic form in directory/script scope.
    one_value = rng.choice(["onev", "\"\"", "\"two words\"", "0"])
    legacy_args = ["OPT", "ONE", one_value, "MULTI", "m1", rng.choice(["m2", "\"\"", "three words"])]
    if rng.random() < 0.4:
        legacy_args += ["TWO"]
    if rng.random() < 0.35:
        legacy_args += ["unparsed", "tail"]
    legacy_options = "OPT;FLAG;ONE" if rng.random() < 0.14 else "OPT;FLAG"
    lines.append(f"cmake_parse_arguments({p}lp \"{legacy_options}\" \"ONE;TWO\" \"MULTI;MANY\" {' '.join(legacy_args)})")
    emit(lines, p, "legacycpa", [
        p + "lp_OPT", p + "lp_FLAG", p + "lp_ONE", p + "lp_TWO", p + "lp_MULTI", p + "lp_MANY",
        p + "lp_UNPARSED_ARGUMENTS", p + "lp_KEYWORDS_MISSING_VALUES",
    ])
    fname = p + "parsefn"
    parse_start = rng.choice([0, 0, 1])
    call_args = (["skipped"] if parse_start else []) + ["OPT", "ONE", rng.choice(["first", "", "two words"]), "MULTI", "m1", rng.choice(["m2", "", "three words"])]
    if rng.random() < 0.45:
        call_args += ["TWO"]
    if rng.random() < 0.35:
        call_args += ["MANY"]
    if rng.random() < 0.5:
        call_args += ["rest", "more"]
    call = " ".join(bracket(x) if " " in x or x == "" else x for x in call_args)
    pa_options = "OPT;FLAG;ONE" if rng.random() < 0.12 else "OPT;FLAG"
    lines += [
        f"function({fname})",
        f"  cmake_parse_arguments(PARSE_ARGV {parse_start} {p}pa \"{pa_options}\" \"ONE;TWO\" \"MULTI;MANY\")",
        f"  message(\"{p}parseargv opt=[{v(p+'pa_OPT')}] flag=[{v(p+'pa_FLAG')}] one=[{v(p+'pa_ONE')}] two=[{v(p+'pa_TWO')}] multi=[{v(p+'pa_MULTI')}] many=[{v(p+'pa_MANY')}] unparsed=[{v(p+'pa_UNPARSED_ARGUMENTS')}] missing=[{v(p+'pa_KEYWORDS_MISSING_VALUES')}]\")",
        "endfunction()",
        f"{fname}({call})",
    ]
    return lines


def gen_command_line(rng):
    atoms = ["abc", "x y", "", "é", "a\\b", 'q"z', "semi;x", " ", "tab\there", "-x", "--long=value"]
    pieces = []
    for _ in range(rng.randint(1, 6)):
        atom = rng.choice(atoms)
        style = rng.randrange(6)
        if style == 0:
            piece = atom.replace(" ", "\\ ")
        elif style == 1:
            piece = "'" + atom + "'"
        elif style == 2:
            piece = '"' + atom.replace('"', '\\"') + '"'
        elif style == 3:
            piece = atom
        elif style == 4:
            piece = "pre'" + atom + "'post"
        else:
            piece = "pre\"" + atom.replace('"', '\\"') + "\"post"
        pieces.append(piece)
    sep = rng.choice([" ", "  ", "\t", " \t "])
    text = sep.join(pieces)
    if rng.random() < 0.08:
        text += rng.choice([" 'unterminated", " \"unterminated", "\\"])
    return text


def gen_separate_arguments(rng, p):
    mode = rng.choice(["UNIX_COMMAND", "WINDOWS_COMMAND", "NATIVE_COMMAND"])
    text = gen_command_line(rng)
    lines = [f"separate_arguments({p}out {mode} {bracket(text)})"]
    emit(lines, p, "separgs", [p + "out"])
    if rng.random() < 0.55:
        prog = rng.choice(["echo hi there", "echo 'a b'", "echo \"x y\" z", "no_such_fz_prog a"])
        sep = " SEPARATE_ARGS" if rng.random() < 0.5 else ""
        lines.append(f"separate_arguments({p}prog {mode} PROGRAM{sep} {bracket(prog)})")
        emit(lines, p, "sepprog", [p + "prog"])
    return lines


def gen_variables(rng, p):
    lines = []
    lines += [
        "#[[ bracket comment with ${unexpanded} and ; separators ]]",
        "#[==[ deeper bracket comment ]==]",
        f"set({p}key tail)",
        f"set(tail nested-value)",
        f"set({p}key1 {p}key2)",
        f"set({p}key2 {p}key3)",
        f"set({p}key3 deep-value)",
        f"set({p}part name)",
        f"set({p}name direct)",
        f"set({p}cache cache-value CACHE STRING \"fuzz cache\" FORCE)",
        f"set({p}semi a;b)",
        f"set({p}esc a\\;b)",
        f"set({p}sp {bracket('value with spaces')})",
        f"message(\"{p}nested nested=[${{${{{p}key}}}}] direct=[{v(p+'name')}] cache=[$CACHE{{{p}cache}}] env=[$ENV{{FZLANG_ENV}}]\")",
        'message("' + p + 'deep=[' + '${${${' + p + 'key1}}}' + ']")',
        f"fz_count(\"${{{p}semi}}\")",
        f"fz_count(${{{p}semi}})",
        f"fz_count(\"${{{p}esc}}\")",
        f"fz_count(${{{p}esc}})",
        'message("' + p + 'bracket" ' + bracket('literal ${notexpanded} and \\ backslash') + ')',
        f"message(\"{p}escapes semi=[a\\;b] nl=[x\\ny] quote=[\\\"] slash=[\\\\] tab=[\\t] end\")",
    ]
    # Variable names can themselves be constructed through expansion.
    lines += [
        f"set({p}constructed_${{ {p}part }} value-through-name)",
    ]
    lines[-1] = f"set({p}constructed_${{{p}part}} value-through-name)"
    lines.append(f"message(\"{p}constructed [${{{p}constructed_name}}]\")")
    return lines


def gen_fatal_tail(rng, p):
    """One usually-fatal erroneous command, placed at the end of a case."""
    kind = rng.randrange(15)
    if kind == 0:
        return [f"string(SUBSTRING abc 99 1 {p}bad)"]
    if kind == 1:
        return [f"set({p}l a b)", f"list(GET {p}l 99 {p}bad)"]
    if kind == 2:
        return [f"set({p}l a b)", f"list(SUBLIST {p}l -1 1 {p}bad)"]
    if kind == 3:
        return [f"math(EXPR {p}bad {dq(rng.choice(['1 / 0', '1 % 0', '1 +', '*(2', '999999999999999999999999']))})"]
    if kind == 4:
        return [f"foreach({p}x RANGE {rng.choice(['0 2 0', 'x y z', '1 2 3 4'])})", "endforeach()"]
    if kind == 5:
        return [f"string(JSON {p}bad GET {bracket(rng.choice(['notjson', '{', '[1,]']))} key)"]
    if kind == 6:
        return ["cmake_policy(SET CMP0054 OLD)", "if(x STREQUAL \"x\")", "message(\"old\")", "endif()"]
    if kind == 7:
        return [f"list({rng.choice(['BOGUS', 'GET', 'SUBLIST'])} {p}l)"]
    if kind == 8:
        return [f"string({rng.choice(['BOGUS', 'ASCII 256', 'REPEAT abc -1'])} {p}bad)"]
    if kind == 9:
        return ["if(1 AND)", "endif()"]
    if kind == 10:
        return [f"set({p}l a b)", f"list(TRANSFORM {p}l TOUPPER AT 99)"]
    if kind == 11:
        return [rng.choice([
            f"math(EXPR {p}bad)",
            f"math(EXPR {p}bad \"1\" OUTPUT_FORMAT OCTAL)",
            f"string(LENGTH abc)",
            f"string(COMPARE EQUAL a)",
        ])]
    if kind == 12:
        return [rng.choice([
            f"separate_arguments({p}bad UNIX_COMMAND \"a\" \"b\")",
            f"separate_arguments({p}bad PROGRAM x)",
            f"separate_arguments({p}bad UNIX_COMMAND SEPARATE_ARGS x)",
        ])]
    if kind == 13:
        return [f"function({p}badpa)", f"  cmake_parse_arguments(PARSE_ARGV x {p}pa \"\" \"\" \"\")", "endfunction()", f"{p}badpa()"]
    return ["block(SCOPE_FOR VARIABLES POLICIES)", "endblock()"]


GENERATORS = [
    gen_string_misc,
    gen_string_configure,
    gen_string_random,
    gen_json,
    gen_list,
    gen_math,
    gen_if,
    gen_while,
    gen_foreach,
    gen_function_macro,
    gen_block,
    gen_parse_arguments,
    gen_separate_arguments,
    gen_variables,
]


def make_case(seed, index):
    rng = random.Random(f"lang:{seed}:{index}")
    lines = [
        "cmake_minimum_required(VERSION 4.1)",
        "function(fz_count)",
        '  message("argc=[${ARGC}] argv0=[${ARGV0}] argv1=[${ARGV1}] argv2=[${ARGV2}] argv3=[${ARGV3}] argn=[${ARGN}]")',
        "endfunction()",
    ]
    # Every case gets a broad but deterministic mixture.  The first eight
    # topics are shuffled so line numbers and interaction order vary too.
    count = rng.randint(6, 9)
    topics = rng.sample(GENERATORS, count)
    for n, generator in enumerate(topics):
        lines.extend(generator(rng, f"s{n}_"))
    if rng.random() < 0.18:
        lines.extend(gen_fatal_tail(rng, f"s{len(topics)}_"))
        return "\n".join(lines) + "\n"
    lines.append('message("case-end")')
    return "\n".join(lines) + "\n"


def run(cmake, work):
    env = {
        "PATH": "/usr/bin:/bin",
        "HOME": str(work),
        "LANG": "C",
        "LC_ALL": "C",
        "TZ": "UTC",
        "PWD": str(work),
        "SOURCE_DATE_EPOCH": "1234567890",
        "FZLANG_ENV": "Env Value",
    }
    proc = subprocess.run([cmake, "-P", "case.cmake"], cwd=work, env=env,
                          capture_output=True, timeout=60)

    def norm(data):
        data = data.replace(str(work).encode(), b"<W>")
        return re.sub(rb"\.tmp[0-9a-f]{5}\b", b".tmp<R>", data)

    return proc.returncode, norm(proc.stdout), norm(proc.stderr)


def check(args, index):
    text = make_case(args.seed, index)
    root = Path(tempfile.mkdtemp(prefix="fl-", dir=args.work))
    try:
        work = root / "w"
        work.mkdir()
        script = work / "case.cmake"
        script.write_bytes(text.encode("utf-8", "surrogateescape"))
        oracle = run(args.oracle, work)
        candidate = run(args.candidate, work)
        if oracle == candidate:
            return None
        keep = Path(args.out) / f"case-{args.seed}-{index}"
        keep.mkdir(parents=True, exist_ok=True)
        (keep / "case.cmake").write_bytes(text.encode("utf-8", "surrogateescape"))
        for name, result in (("oracle", oracle), ("candidate", candidate)):
            (keep / f"{name}.out").write_bytes(result[1])
            (keep / f"{name}.err").write_bytes(result[2])
            (keep / f"{name}.rc").write_text(str(result[0]))
        return str(keep)
    finally:
        shutil.rmtree(root, ignore_errors=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--candidate", required=True)
    parser.add_argument("--oracle", default=ORACLE)
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("-n", type=int, default=500)
    parser.add_argument("-j", type=int, default=4)
    parser.add_argument("--out", default="fuzz-lang-out")
    args = parser.parse_args()
    Path(args.out).mkdir(parents=True, exist_ok=True)
    args.work = tempfile.mkdtemp(prefix="fuzz-lang-", dir=Path(args.out).resolve().parent)
    with concurrent.futures.ThreadPoolExecutor(args.j) as pool:
        fails = [f for f in pool.map(lambda i: check(args, i), range(args.n)) if f]
    shutil.rmtree(args.work, ignore_errors=True)
    print(json.dumps({"seed": args.seed, "cases": args.n, "failures": len(fails),
                      "examples": fails[:10]}, indent=1))
    return 1 if fails else 0


if __name__ == "__main__":
    raise SystemExit(main())
