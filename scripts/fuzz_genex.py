#!/usr/bin/env python3
"""Deterministic differential fuzzing of generator expression evaluation.

Each case is a small random C project with static, shared, object, interface,
imported and alias libraries plus executables spread over subdirectories.  The
targets carry random compile and link usage requirements, custom transitive
properties and artifact properties.  Several file(GENERATE) calls evaluate
randomly nested generator expressions covering logical, comparison, string,
list, path, configuration, platform, target-query and artifact expressions,
sometimes in valid target contexts and sometimes deliberately outside them.
A minority of cases contain malformed expressions, bad arities, unknown nodes,
unterminated input, missing targets, or target-property dependency cycles.

The oracle and candidate configure the same source tree in the same build path
(one after another).  Configure exit code and normalized output are compared,
followed by the complete generated build tree through treediff.py.  Failing
cases are copied under --out with a diffs.txt summary.

Usage: fuzz_genex.py --candidate <staged bin/cmake> [--seed N] [-n COUNT] [-j N] [--generator G] [--out DIR]
"""
import argparse
import concurrent.futures
import difflib
import importlib.util
import json
import random
import re
import shutil
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("treediff", HERE / "treediff.py")
treediff = importlib.util.module_from_spec(spec)
spec.loader.exec_module(treediff)


def q(text: str) -> str:
    """Quote one CMake argument while preserving intentional genex $ characters."""
    return '"' + text.replace("\\", "\\\\").replace('"', '\\"') + '"'


def cmake_bool(rng: random.Random) -> str:
    return rng.choice(["0", "1", "ON", "OFF", "TRUE", "FALSE", "NO", "YES", "x", ""])


class ExprFactory:
    def __init__(self, rng: random.Random, targets: list[dict], cycle_target: str | None,
                 cycle_pair: tuple[str, str] | None):
        self.rng = rng
        self.targets = targets
        self.names = [t["name"] for t in targets]
        self.binary = [t["name"] for t in targets if t["kind"] in ("STATIC", "SHARED", "EXE", "IMPORTED")]
        self.object_targets = [t["name"] for t in targets if t["kind"] == "OBJECT"]
        self.cycle_target = cycle_target
        self.cycle_pair = cycle_pair

    def target(self, binary=False) -> str:
        pool = self.binary if binary and self.binary else self.names
        if not pool:
            return "missing_target"
        return self.rng.choice(pool + (["no_such_target"] if self.rng.random() < 0.06 else []))

    def object_target(self) -> str:
        if self.object_targets and self.rng.random() < 0.9:
            return self.rng.choice(self.object_targets)
        return self.rng.choice(self.names + ["no_such_object"])

    def atom(self) -> str:
        return self.rng.choice([
            "alpha", "Beta", "x1", "y2", "Value", "abcXYZ", "0", "1",
            "foo_bar", "A9", "z",
        ])

    def version(self) -> str:
        return self.rng.choice(["0", "1", "1.2", "1.2.3", "2.0", "10.1", "3.1.4"])

    def small_list(self) -> str:
        rng = self.rng
        items = rng.sample(["a", "b", "c", "A", "x1", "y2", "z", "a"], rng.randint(2, 5))
        if rng.random() < 0.3:
            items.append(items[0])
        return "$<SEMICOLON>".join(items)

    def path(self) -> str:
        return self.rng.choice([
            "rel/dir/file.txt",
            "rel.dir/noext",
            "/opt/pkg/include/file.h",
            "/opt/pkg/lib/libone.so.1.2",
            "../outside/name.tar.gz",
            "./dot/../file.ext",
            "${CMAKE_CURRENT_SOURCE_DIR}/inc/x.h",
        ])

    def path_list(self) -> str:
        if self.rng.random() < 0.55:
            return self.path()
        return "$<SEMICOLON>".join([self.path(), self.path()])

    def bool_expr(self, depth=0) -> str:
        rng = self.rng
        if depth >= 2:
            return rng.choice(["0", "1", "$<BOOL:1>", "$<BOOL:0>"])
        choices = [
            lambda: rng.choice(["0", "1"]),
            lambda: f"$<BOOL:{cmake_bool(rng)}>",
            lambda: f"$<NOT:{self.bool_expr(depth + 1)}>",
            lambda: f"$<AND:{self.bool_expr(depth + 1)},{self.bool_expr(depth + 1)}>",
            lambda: f"$<OR:{self.bool_expr(depth + 1)},{self.bool_expr(depth + 1)},{self.bool_expr(depth + 1)}>",
            lambda: f"$<EQUAL:{rng.randint(-1, 4)},{rng.randint(-1, 4)}>",
            lambda: f"$<STREQUAL:{self.atom()},{self.atom()}>",
            lambda: f"$<{rng.choice(['VERSION_EQUAL', 'VERSION_LESS', 'VERSION_LESS_EQUAL', 'VERSION_GREATER', 'VERSION_GREATER_EQUAL'])}:{self.version()},{self.version()}>",
            lambda: f"$<IN_LIST:{rng.choice(['a', 'b', 'q'])},{self.small_list()}>",
            lambda: f"$<CONFIG:{rng.choice(['Debug', 'Release', 'Debug,Release', 'MinSizeRel'])}>",
            lambda: f"$<PLATFORM_ID:{rng.choice(['Linux', 'Windows', 'Linux,Darwin'])}>",
            lambda: f"$<C_COMPILER_ID:{rng.choice(['GNU', 'Clang', 'GNU,Clang', 'MSVC'])}>",
            lambda: f"$<COMPILE_LANGUAGE:{rng.choice(['C', 'CXX', 'C,CXX'])}>",
            lambda: f"$<TARGET_EXISTS:{self.target()}>",
        ]
        return rng.choice(choices)()

    def target_property_expr(self) -> str:
        rng = self.rng
        props = [
            "TYPE", "NAME", "OUTPUT_NAME", "COMPILE_DEFINITIONS", "INTERFACE_COMPILE_DEFINITIONS",
            "COMPILE_OPTIONS", "INTERFACE_COMPILE_OPTIONS", "INCLUDE_DIRECTORIES",
            "INTERFACE_INCLUDE_DIRECTORIES", "LINK_LIBRARIES", "INTERFACE_LINK_LIBRARIES",
            "CUSTOM_KEYS", "INTERFACE_CUSTOM_KEYS", "CUSTOM_COMPILE_KEYS",
            "INTERFACE_CUSTOM_COMPILE_KEYS", "CUSTOM_LINK_KEYS", "INTERFACE_CUSTOM_LINK_KEYS",
            "TRANSITIVE_COMPILE_PROPERTIES", "TRANSITIVE_LINK_PROPERTIES", "C_STANDARD",
            "VERSION", "SOVERSION", "IMPORTED_LOCATION", "ALIASED_TARGET", "NO_SUCH_PROPERTY",
        ]
        prop = rng.choice(props)
        if rng.random() < 0.12:
            return f"$<TARGET_PROPERTY:{prop}>"
        return f"$<TARGET_PROPERTY:{self.target()},{prop}>"

    def artifact_expr(self) -> str:
        rng = self.rng
        nodes = [
            "TARGET_FILE", "TARGET_FILE_NAME", "TARGET_FILE_DIR", "TARGET_FILE_BASE_NAME",
            "TARGET_FILE_PREFIX", "TARGET_FILE_SUFFIX",
            "TARGET_LINKER_FILE", "TARGET_LINKER_FILE_NAME", "TARGET_LINKER_FILE_DIR",
            "TARGET_LINKER_FILE_BASE_NAME", "TARGET_LINKER_FILE_PREFIX", "TARGET_LINKER_FILE_SUFFIX",
            "TARGET_LINKER_LIBRARY_FILE", "TARGET_LINKER_LIBRARY_FILE_NAME",
            "TARGET_LINKER_IMPORT_FILE", "TARGET_LINKER_IMPORT_FILE_NAME",
            "TARGET_SONAME_FILE", "TARGET_SONAME_FILE_NAME", "TARGET_SONAME_FILE_DIR",
            "TARGET_SONAME_IMPORT_FILE", "TARGET_IMPORT_FILE", "TARGET_IMPORT_FILE_NAME",
        ]
        return f"$<{rng.choice(nodes)}:{self.target(binary=True)}>"

    def target_expr(self, depth=0) -> str:
        rng = self.rng
        choices = [
            self.target_property_expr,
            self.artifact_expr,
            lambda: f"$<TARGET_EXISTS:{self.target()}>",
            lambda: f"$<TARGET_NAME_IF_EXISTS:{self.target()}>",
            lambda: f"$<TARGET_OBJECTS:{self.object_target()}>",
            lambda: f"$<TARGET_POLICY:{rng.choice(['CMP0003', 'CMP0022', 'CMP0037', 'CMP0042', 'CMP0063', 'CMP0095'])}>",
            lambda: f"$<TARGET_GENEX_EVAL:{self.target()},$<TARGET_PROPERTY:{self.target()},CUSTOM_KEYS>>",
            lambda: f"$<GENEX_EVAL:$<TARGET_PROPERTY:{self.target()},CUSTOM_KEYS>>",
            lambda: f"$<BUILD_INTERFACE:{self.atom()}>",
            lambda: f"$<INSTALL_INTERFACE:{self.atom()}>",
            lambda: f"$<LINK_ONLY:{self.atom()}>",
            lambda: f"$<COMPILE_ONLY:{self.atom()}>",
        ]
        return rng.choice(choices)()

    def list_expr(self, depth=0) -> str:
        rng = self.rng
        lst = self.small_list()
        op = rng.choice([
            "LENGTH", "GET", "JOIN", "SUBLIST", "FIND", "APPEND", "PREPEND", "INSERT",
            "POP_BACK", "POP_FRONT", "REMOVE_DUPLICATES", "REMOVE_ITEM", "REMOVE_AT",
            "FILTER", "TRANSFORM", "REVERSE", "SORT",
        ])
        if op == "LENGTH":
            return f"$<LIST:LENGTH,{lst}>"
        if op == "GET":
            indexes = ",".join(str(rng.randint(-1, 4)) for _ in range(rng.randint(1, 2)))
            return f"$<LIST:GET,{lst},{indexes}>"
        if op == "JOIN":
            glue = rng.choice(["-", "_", "", "$<COMMA>", "::"])
            return f"$<LIST:JOIN,{lst},{glue}>"
        if op == "SUBLIST":
            return f"$<LIST:SUBLIST,{lst},{rng.randint(0, 2)},{rng.choice([-1, 0, 1, 3])}>"
        if op == "FIND":
            return f"$<LIST:FIND,{lst},{rng.choice(['a', 'b', 'q'])}>"
        if op in ("APPEND", "PREPEND"):
            items = ",".join(rng.choice(["n1", "n2", "z"]) for _ in range(rng.randint(1, 2)))
            return f"$<LIST:{op},{lst},{items}>"
        if op == "INSERT":
            return f"$<LIST:INSERT,{lst},{rng.randint(0, 3)},{rng.choice(['n1', 'z'])}>"
        if op in ("POP_BACK", "POP_FRONT", "REMOVE_DUPLICATES", "REVERSE"):
            return f"$<LIST:{op},{lst}>"
        if op == "REMOVE_ITEM":
            return f"$<LIST:REMOVE_ITEM,{lst},{rng.choice(['a', 'q', 'z'])}>"
        if op == "REMOVE_AT":
            indexes = ",".join(str(rng.randint(-1, 3)) for _ in range(rng.randint(1, 2)))
            return f"$<LIST:REMOVE_AT,{lst},{indexes}>"
        if op == "FILTER":
            return f"$<LIST:FILTER,{lst},{rng.choice(['INCLUDE', 'EXCLUDE'])},{rng.choice(['^a', 'x', '[0-9]$'])}>"
        if op == "SORT":
            options = []
            if rng.random() < 0.7:
                options.append("COMPARE:" + rng.choice(["STRING", "FILE_BASENAME", "NATURAL"]))
            if rng.random() < 0.7:
                options.append("CASE:" + rng.choice(["SENSITIVE", "INSENSITIVE"]))
            if rng.random() < 0.7:
                options.append("ORDER:" + rng.choice(["ASCENDING", "DESCENDING"]))
            suffix = "," + ",".join(options) if options else ""
            return f"$<LIST:SORT,{lst}{suffix}>"
        action = rng.choice(["TOLOWER", "TOUPPER", "STRIP", "APPEND", "PREPEND", "REPLACE"])
        pieces = [action]
        if action in ("APPEND", "PREPEND"):
            pieces.append(rng.choice(["X", "-post", "pre-"]))
        elif action == "REPLACE":
            pieces.extend([rng.choice(["a", "^x", "[0-9]"]), rng.choice(["Q", "_", "N"])])
        selector = rng.randrange(5)
        if selector == 0:
            pieces.extend(["AT", str(rng.randint(0, 2))])
        elif selector == 1:
            pieces.extend(["FOR", "0", "2"])
        elif selector == 2:
            pieces.extend(["REGEX", rng.choice(["^a", "x", "[0-9]"])])
        return f"$<LIST:TRANSFORM,{lst},{','.join(pieces)}>"

    def path_expr(self) -> str:
        rng = self.rng
        p = self.path_list()
        op = rng.choice([
            "GET_ROOT_NAME", "GET_ROOT_DIRECTORY", "GET_ROOT_PATH", "GET_FILENAME",
            "GET_EXTENSION", "GET_STEM", "GET_RELATIVE_PART", "GET_PARENT_PATH",
            "HAS_ROOT_NAME", "HAS_ROOT_DIRECTORY", "HAS_ROOT_PATH", "HAS_FILENAME",
            "HAS_EXTENSION", "HAS_STEM", "HAS_RELATIVE_PART", "HAS_PARENT_PATH",
            "IS_ABSOLUTE", "IS_RELATIVE", "IS_PREFIX", "CMAKE_PATH", "NATIVE_PATH",
            "APPEND", "REMOVE_FILENAME", "REPLACE_FILENAME", "REMOVE_EXTENSION",
            "REPLACE_EXTENSION", "NORMAL_PATH", "RELATIVE_PATH", "ABSOLUTE_PATH", "PATH_EQUAL",
        ])
        if op in ("GET_EXTENSION", "GET_STEM", "REMOVE_EXTENSION") and rng.random() < 0.5:
            return f"$<PATH:{op},LAST_ONLY,{p}>"
        if op == "REMOVE_EXTENSION":
            return f"$<PATH:REMOVE_EXTENSION,{p}>"
        if op.startswith(("GET_", "HAS_")) or op in ("IS_ABSOLUTE", "IS_RELATIVE", "CMAKE_PATH", "NATIVE_PATH", "REMOVE_FILENAME", "NORMAL_PATH"):
            if op in ("CMAKE_PATH", "NATIVE_PATH") and rng.random() < 0.4:
                return f"$<PATH:{op},NORMALIZE,{p}>"
            return f"$<PATH:{op},{p}>"
        if op == "IS_PREFIX":
            prefix = rng.choice(["/opt/pkg", "rel", "${CMAKE_CURRENT_SOURCE_DIR}"])
            normalize = ",NORMALIZE" if rng.random() < 0.4 else ""
            return f"$<PATH:IS_PREFIX{normalize},{prefix},{self.path()}>"
        if op == "APPEND":
            return f"$<PATH:APPEND,{p},{rng.choice(['child', 'leaf.txt'])}>"
        if op == "REPLACE_FILENAME":
            return f"$<PATH:REPLACE_FILENAME,{p},{rng.choice(['new.txt', 'other.bin'])}>"
        if op == "REPLACE_EXTENSION":
            last = ",LAST_ONLY" if rng.random() < 0.5 else ""
            return f"$<PATH:REPLACE_EXTENSION{last},{p},{rng.choice(['.xx', 'yy'])}>"
        if op == "RELATIVE_PATH":
            return f"$<PATH:RELATIVE_PATH,{p},{rng.choice(['/opt/pkg', 'rel', '${CMAKE_CURRENT_SOURCE_DIR}'])}>"
        if op == "ABSOLUTE_PATH":
            normalize = ",NORMALIZE" if rng.random() < 0.4 else ""
            return f"$<PATH:ABSOLUTE_PATH{normalize},{p},{rng.choice(['/opt/pkg', '/base/dir'])}>"
        return f"$<PATH_EQUAL:{self.path()},{self.path()}>"

    def string_expr(self, depth=0) -> str:
        rng = self.rng
        inner = self.atom() if depth >= 2 else self.value_expr(depth + 1)
        choices = [
            lambda: f"$<LOWER_CASE:{inner}>",
            lambda: f"$<UPPER_CASE:{inner}>",
            lambda: f"$<MAKE_C_IDENTIFIER:{inner}-{rng.choice(['x y', '9x', 'a-b'])}>",
            lambda: f"$<JOIN:{self.small_list()},{rng.choice(['-', '_', '$<COMMA>', ''])}>",
            lambda: f"$<REMOVE_DUPLICATES:{self.small_list()}>",
            lambda: f"$<FILTER:{self.small_list()},{rng.choice(['INCLUDE', 'EXCLUDE'])},{rng.choice(['^a', 'x', '[0-9]$'])}>",
            lambda: rng.choice(["$<SEMICOLON>", "$<COMMA>", "$<ANGLE-R>", "$<QUOTE>"]),
            lambda: f"$<GENEX_EVAL:$<UPPER_CASE:{self.atom()}>>",
        ]
        return rng.choice(choices)()

    def value_expr(self, depth=0) -> str:
        rng = self.rng
        if depth >= 3:
            return rng.choice([self.atom(), self.bool_expr(2), self.path()])
        choices = [
            lambda: self.atom(),
            lambda: self.bool_expr(depth),
            lambda: f"$<IF:{self.bool_expr(depth + 1)},{self.value_expr(depth + 1)},{self.value_expr(depth + 1)}>",
            lambda: f"$<{self.bool_expr(depth + 1)}:{self.value_expr(depth + 1)}>",
            lambda: self.string_expr(depth),
            lambda: self.list_expr(depth),
            lambda: self.path_expr(),
            lambda: self.target_expr(depth),
            lambda: rng.choice(["$<CONFIG>", "$<PLATFORM_ID>", "$<C_COMPILER_ID>", "$<COMPILE_LANGUAGE>"]),
        ]
        # Target and platform nodes are useful in every case but dominate if
        # weights are equal; duplicated simple entries keep output readable.
        choices.extend([lambda: self.bool_expr(depth), lambda: self.string_expr(depth)])
        return rng.choice(choices)()

    def first_kind(self, kinds: tuple[str, ...]) -> str:
        for target in self.targets:
            if target["kind"] in kinds and not target.get("alias"):
                return target["name"]
        return self.target()

    def coverage_content(self, index: int) -> str:
        """Rotating coverage of target artifact and target-query families.

        The purely random expressions exercise these nodes too, but rotating a
        few entries makes their coverage deterministic even for small -n runs.
        """
        binary = self.first_kind(("STATIC", "SHARED", "EXE"))
        shared = self.first_kind(("SHARED",))
        static = self.first_kind(("STATIC",))
        obj = self.first_kind(("OBJECT",))
        artifact_nodes = [
            ("TARGET_FILE", binary), ("TARGET_FILE_NAME", binary), ("TARGET_FILE_DIR", binary),
            ("TARGET_FILE_BASE_NAME", binary), ("TARGET_FILE_PREFIX", binary), ("TARGET_FILE_SUFFIX", binary),
            ("TARGET_LINKER_FILE", binary), ("TARGET_LINKER_FILE_NAME", binary),
            ("TARGET_LINKER_FILE_DIR", binary), ("TARGET_LINKER_FILE_BASE_NAME", binary),
            ("TARGET_LINKER_FILE_PREFIX", binary), ("TARGET_LINKER_FILE_SUFFIX", binary),
            ("TARGET_LINKER_LIBRARY_FILE", static), ("TARGET_LINKER_LIBRARY_FILE_NAME", static),
            ("TARGET_LINKER_LIBRARY_FILE_BASE_NAME", static), ("TARGET_LINKER_LIBRARY_FILE_PREFIX", static),
            ("TARGET_LINKER_LIBRARY_FILE_SUFFIX", static),
            ("TARGET_SONAME_FILE", shared), ("TARGET_SONAME_FILE_NAME", shared), ("TARGET_SONAME_FILE_DIR", shared),
        ]
        lines = []
        for k in range(4):
            node, target = artifact_nodes[(index * 4 + k) % len(artifact_nodes)]
            lines.append(f"artifact{k}=$<{node}:{target}>")
        prop = self.rng.choice([
            "CUSTOM_COMPILE_KEYS", "INTERFACE_CUSTOM_COMPILE_KEYS", "CUSTOM_LINK_KEYS",
            "INTERFACE_CUSTOM_LINK_KEYS", "INTERFACE_COMPILE_DEFINITIONS",
            "INTERFACE_INCLUDE_DIRECTORIES", "LINK_LIBRARIES", "INTERFACE_LINK_LIBRARIES",
        ])
        lines.extend([
            f"property=$<TARGET_PROPERTY:{binary},{prop}>",
            f"transitive=$<TARGET_PROPERTY:{binary},CUSTOM_LINK_KEYS>",
            f"exists=$<TARGET_EXISTS:{binary}>",
            f"name=$<TARGET_NAME_IF_EXISTS:{binary}>",
            f"objects=$<TARGET_OBJECTS:{obj}>",
            "policy=$<TARGET_POLICY:CMP0022>",
            "features=$<COMPILE_FEATURES:c_std_99>",
            f"eval=$<TARGET_GENEX_EVAL:{binary},$<TARGET_PROPERTY:{binary},CUSTOM_KEYS>>",
        ])
        return "\n".join(lines) + "\n"

    def malformed_expr(self) -> str:
        rng = self.rng
        choices = [
            lambda: f"$<NO_SUCH_GENEX_{rng.randint(0, 99)}:x>",
            lambda: "$<BOOL:1,0>",
            lambda: "$<IF:1,yes>",
            lambda: "$<EQUAL:1>",
            lambda: "$<TARGET_FILE>",
            lambda: "$<TARGET_FILE:no_such_target>",
            lambda: "$<LIST:NOT_AN_OPTION,a>",
            lambda: "$<PATH:NOT_AN_OPTION,a>",
            lambda: "$<BOOL:1",
            lambda: "$<AND:2,1>",
            lambda: "$<IN_LIST:a>",
        ]
        if self.cycle_target:
            choices.append(lambda: f"$<TARGET_PROPERTY:{self.cycle_target},CUSTOM_SELF_REF>")
        if self.cycle_pair:
            a, _ = self.cycle_pair
            choices.append(lambda: f"$<TARGET_PROPERTY:{a},CUSTOM_CYCLE_A>")
        return rng.choice(choices)()

    def content(self, malformed=False) -> str:
        rng = self.rng
        parts = []
        for i in range(rng.randint(2, 4)):
            parts.append(f"k{i}=" + self.value_expr())
        if malformed:
            parts.append("bad=" + self.malformed_expr())
        return "\n".join(parts) + "\n"


def compile_expr(rng: random.Random, tag: str) -> str:
    return rng.choice([
        f"D_{tag}",
        f"$<$<COMPILE_LANGUAGE:C>:DC_{tag}>",
        f"$<$<AND:$<CONFIG:Debug>,$<C_COMPILER_ID:GNU>>:DDG_{tag}>",
        f"$<IF:$<BOOL:1>,DT_{tag},DF_{tag}>",
        f"$<$<OR:$<CONFIG:Release>,$<BOOL:0>>:DR_{tag}>",
    ])


def link_expr(rng: random.Random, dep: str) -> str:
    # Keep link items in contexts where the expression itself is valid.
    # Wrong-context COMPILE_LANGUAGE diagnostics are amplified by generator
    # cache invalidation phases, which is orthogonal to expression semantics.
    return rng.choice([
        dep,
        f"$<LINK_ONLY:{dep}>",
        f"$<$<CONFIG:Debug>:{dep}>",
        f"$<IF:$<BOOL:1>,{dep},>",
        f"$<$<BOOL:ON>:{dep}>",
        f"$<COMPILE_ONLY:{dep}>",
    ])


class ProjectGen:
    def __init__(self, rng: random.Random, index: int):
        self.rng = rng
        self.index = index
        self.files: dict[str, str] = {}
        self.dirs = {"": [], "sub1": [], "sub2": []}
        self.targets: list[dict] = []
        self.cycle_target = None
        self.cycle_pair = None

    def add_source(self, d: str, name: str, body: str):
        rel = f"{d}/{name}" if d else name
        self.files[rel] = body
        return name

    def target_dir_order(self, d: str) -> int:
        return {"sub1": 0, "sub2": 1, "": 2}[d]

    def create_targets(self):
        rng = self.rng
        base_kinds = ["STATIC", "SHARED", "OBJECT", "INTERFACE", "EXE", "IMPORTED"]
        extras = [rng.choice(["STATIC", "SHARED", "OBJECT", "INTERFACE", "EXE"]) for _ in range(rng.randint(0, 2))]
        kinds = base_kinds + extras
        rng.shuffle(kinds)
        # Keep at least one ordinary target in a subdirectory in every case.
        for i, kind in enumerate(kinds):
            if i == 0:
                d = "sub1"
            elif i == 1:
                d = rng.choice(["sub1", "sub2"])
            else:
                d = rng.choice(["", "", "sub1", "sub2"])
            name = f"t{i}"
            t = {"name": name, "kind": kind, "dir": d}
            self.targets.append(t)
            lines = self.dirs[d]
            if kind == "INTERFACE":
                lines.append(f"add_library({name} INTERFACE)")
            elif kind == "IMPORTED":
                imported_kind = rng.choice(["STATIC", "SHARED", "UNKNOWN"])
                lines.append(f"add_library({name} {imported_kind} IMPORTED GLOBAL)")
                loc = f"${{CMAKE_CURRENT_SOURCE_DIR}}/{name}_imported.a" if imported_kind != "SHARED" else f"${{CMAKE_CURRENT_SOURCE_DIR}}/{name}_imported.so"
                lines.append(f"set_target_properties({name} PROPERTIES IMPORTED_LOCATION {q(loc)} IMPORTED_SONAME {q('lib' + name + '.so')})")
            else:
                src = self.add_source(d, f"{name}.c", f"int {name}_f(void) {{ return {i}; }}\n" if kind != "EXE" else "int main(void) { return 0; }\n")
                if kind == "EXE":
                    lines.append(f"add_executable({name} {src})")
                else:
                    lines.append(f"add_library({name} {kind} {src})")

        # Alias a non-imported target.  The alias itself is primarily a genex
        # query input; dependency edges use real target names to keep call order simple.
        victims = [t for t in self.targets if t["kind"] != "IMPORTED"]
        victim = rng.choice(victims)
        alias = "alias0"
        command = "add_executable" if victim["kind"] == "EXE" else "add_library"
        self.dirs[victim["dir"]].append(f"{command}({alias} ALIAS {victim['name']})")
        self.targets.append({"name": alias, "kind": victim["kind"], "dir": victim["dir"], "alias": victim["name"]})

    def add_usage(self):
        rng = self.rng
        for t in self.targets:
            if t.get("alias") or t["kind"] == "IMPORTED":
                continue
            name, kind, d = t["name"], t["kind"], t["dir"]
            lines = self.dirs[d]
            scope = "INTERFACE" if kind == "INTERFACE" else rng.choice(["PUBLIC", "PRIVATE", "INTERFACE"])
            if rng.random() < 0.78:
                items = " ".join(q(compile_expr(rng, f"{name}_{k}")) for k in range(rng.randint(1, 3)))
                lines.append(f"target_compile_definitions({name} {scope} {items})")
            if rng.random() < 0.58:
                opt = rng.choice([
                    "-Wall",
                    "$<$<COMPILE_LANGUAGE:C>:-Wextra>",
                    "$<$<CONFIG:Release>:-O2>",
                    "$<IF:$<BOOL:1>,-fno-common,-Werror>",
                ])
                lines.append(f"target_compile_options({name} {scope} {q(opt)})")
            if rng.random() < 0.68:
                pool = [
                    "$<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/inc>",
                    "$<INSTALL_INTERFACE:include>",
                    "$<IF:$<BOOL:1>,${CMAKE_CURRENT_SOURCE_DIR}/inc,unused-inc>",
                ]
                if scope == "PRIVATE":
                    pool.append("inc")
                inc = rng.choice(pool)
                lines.append(f"target_include_directories({name} {scope} {q(inc)})")
            if rng.random() < 0.35:
                lines.append(f"target_compile_features({name} {scope} {rng.choice(['c_std_90', 'c_std_99', 'c_std_11'])})")
            props = []
            if kind in ("STATIC", "SHARED", "EXE") and rng.random() < 0.5:
                props.append(f"OUTPUT_NAME out_{name}")
            if kind == "SHARED" and rng.random() < 0.55:
                props.extend([f"VERSION 1.{rng.randint(0, 4)}.0", f"SOVERSION {rng.randint(1, 3)}"])
            if rng.random() < 0.25:
                props.append("POSITION_INDEPENDENT_CODE ON")
            if props:
                lines.append(f"set_target_properties({name} PROPERTIES {' '.join(props)})")

            # Custom properties are deliberately legal even when empty.  A few
            # are declared transitive so TARGET_PROPERTY must collect them over
            # LINK_LIBRARIES and INTERFACE_LINK_LIBRARIES.
            lines.append(f"set_property(TARGET {name} PROPERTY CUSTOM_KEYS {q('$<$<CONFIG:Debug>:DBG_' + name + '>' )})")
            if rng.random() < 0.8:
                lines.append(f"set_property(TARGET {name} PROPERTY CUSTOM_COMPILE_KEYS {q('cck_' + name)})")
                lines.append(f"set_property(TARGET {name} PROPERTY INTERFACE_CUSTOM_COMPILE_KEYS {q('iface_cck_' + name)})")
                lines.append(f"set_property(TARGET {name} APPEND PROPERTY TRANSITIVE_COMPILE_PROPERTIES CUSTOM_COMPILE_KEYS)")
            if rng.random() < 0.65:
                lines.append(f"set_property(TARGET {name} PROPERTY CUSTOM_LINK_KEYS {q('clk_' + name)})")
                lines.append(f"set_property(TARGET {name} PROPERTY INTERFACE_CUSTOM_LINK_KEYS {q('iface_clk_' + name)})")
                lines.append(f"set_property(TARGET {name} APPEND PROPERTY TRANSITIVE_LINK_PROPERTIES CUSTOM_LINK_KEYS)")

    def configure_order(self):
        return sorted((t for t in self.targets if not t.get("alias")),
                      key=lambda t: (self.target_dir_order(t["dir"]), int(t["name"][1:])))

    def add_links(self):
        rng = self.rng
        ordered = self.configure_order()
        positions = {t["name"]: i for i, t in enumerate(ordered)}
        for t in ordered:
            name, kind, d = t["name"], t["kind"], t["dir"]
            if kind == "OBJECT" and rng.random() < 0.35:
                continue
            before = [u for u in ordered[:positions[name]] if u["kind"] not in ("EXE", "IMPORTED")]
            if not before:
                continue
            for dep in rng.sample(before, min(len(before), rng.randint(0, 2))):
                scope = "INTERFACE" if kind == "INTERFACE" else rng.choice(["PUBLIC", "PRIVATE", "INTERFACE"])
                self.dirs[d].append(f"target_link_libraries({name} {scope} {q(link_expr(rng, dep['name']))})")
                if dep["kind"] == "OBJECT" and kind not in ("INTERFACE", "OBJECT") and rng.random() < 0.45:
                    self.dirs[d].append(f"target_sources({name} PRIVATE {q('$<TARGET_OBJECTS:' + dep['name'] + '>')})")

    def add_cycles(self):
        rng = self.rng
        real = [t for t in self.targets if not t.get("alias")]
        if rng.random() < 0.35 and real:
            victim = rng.choice(real)
            self.cycle_target = victim["name"]
            expr = f"$<TARGET_PROPERTY:{victim['name']},CUSTOM_SELF_REF>"
            self.dirs[victim["dir"]].append(f"set_property(TARGET {victim['name']} PROPERTY CUSTOM_SELF_REF {q(expr)})")
        if rng.random() < 0.25 and len(real) >= 2:
            a, b = rng.sample(real, 2)
            self.cycle_pair = (a["name"], b["name"])
            expr_a = f"$<TARGET_PROPERTY:{b['name']},CUSTOM_CYCLE_B>"
            expr_b = f"$<TARGET_PROPERTY:{a['name']},CUSTOM_CYCLE_A>"
            self.dirs[a["dir"]].append(f"set_property(TARGET {a['name']} PROPERTY CUSTOM_CYCLE_A {q(expr_a)})")
            self.dirs[b["dir"]].append(f"set_property(TARGET {b['name']} PROPERTY CUSTOM_CYCLE_B {q(expr_b)})")

    def add_file_generate(self):
        rng = self.rng
        factory = ExprFactory(rng, self.targets, self.cycle_target, self.cycle_pair)
        count = rng.randint(5, 8)
        # Keep most cases fully valid so generated file contents are compared.
        # When a case does exercise a malformed expression, isolate it to one
        # evaluation file because generation stops early after a fatal error
        # in that directory.
        malformed_index = rng.randrange(1, count) if rng.random() < 0.35 else -1
        for j in range(count):
            # Most calls live in the root after all targets exist.  Some live
            # in subdirectories and use a local target to exercise directory-relative
            # output paths and evaluation-file ordering.
            d = "" if j == 0 else rng.choice(["", "", "", "sub1", "sub2"])
            local = [t for t in self.targets if t["dir"] == d and not t.get("alias")]
            use_target = bool(local if d else self.targets) and rng.random() < 0.78
            target = rng.choice((local if d else self.targets))["name"] if use_target else None
            content = factory.content(malformed=j == malformed_index)
            if j == 0:
                # The coverage file always has a binary head target so
                # TARGET_POLICY, COMPILE_FEATURES and one-argument
                # TARGET_PROPERTY forms have a well-defined context.
                target = factory.first_kind(("STATIC", "SHARED", "EXE"))
                content = factory.coverage_content(self.index)
            cfg_in_name = rng.random() < 0.9
            output = f"gxout/fz{self.index}_{j}" + ("-$<CONFIG>" if cfg_in_name else "") + ".txt"
            pieces = [f"OUTPUT {q(output)}", f"CONTENT {q(content)}"]
            if rng.random() < 0.55:
                pieces.append(f"CONDITION {q(factory.bool_expr())}")
            if target:
                pieces.append(f"TARGET {target}")
            self.dirs[d].append("file(GENERATE " + " ".join(pieces) + ")")

    def generate(self):
        self.create_targets()
        self.add_usage()
        self.add_links()
        self.add_cycles()
        self.add_file_generate()

        head = "cmake_minimum_required(VERSION 4.1)\n"
        if self.rng.random() < 0.7:
            head += f"set(CMAKE_BUILD_TYPE {self.rng.choice(['Debug', 'Release', 'RelWithDebInfo'])})\n"
        head += "project(fzgenex C)\nadd_subdirectory(sub1)\nadd_subdirectory(sub2)\n"
        self.files["CMakeLists.txt"] = head + "\n".join(self.dirs[""]) + "\n"
        for d in ("sub1", "sub2"):
            self.files[f"{d}/CMakeLists.txt"] = "\n".join(self.dirs[d]) + "\n"
            self.files[f"{d}/inc/x.h"] = "#define X 1\n"
        self.files["inc/x.h"] = "#define X 1\n"
        return self.files


def make_case(seed: int, index: int) -> dict[str, str]:
    rng = random.Random(f"genex:{seed}:{index}")
    return ProjectGen(rng, index).generate()


def materialize(src: Path, files: dict[str, str]):
    for rel, text in files.items():
        path = src / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)


def run_side(cmake: Path, src: Path, root: Path, generator: str):
    build = root / "b"
    log = root / "b.log"
    rc = treediff.configure(cmake, src, build, [], log, generator, treediff.FILEAPI_QUERIES)
    norm = treediff.normalizer(build, cmake)
    out = norm(log.read_bytes()).replace(str(src).encode(), b"<SRC>")
    out = re.sub(rb"done \(\d+\.\d+s\)", b"done (<T>s)", out)
    tree = treediff.gather(build, norm)
    return rc, out, tree


def printable(data: bytes) -> bool:
    if b"\0" in data:
        return False
    try:
        data.decode("utf-8")
        return True
    except UnicodeDecodeError:
        return False


def output_diff(oracle: bytes, candidate: bytes) -> str:
    if printable(oracle) and printable(candidate):
        return "\n".join(difflib.unified_diff(
            oracle.decode(errors="replace").splitlines(),
            candidate.decode(errors="replace").splitlines(),
            "oracle", "candidate", n=2, lineterm=""))
    return f"binary configure output lengths {len(oracle)} != {len(candidate)}"


def check(args, index: int):
    files = make_case(args.seed, index)
    root = Path(tempfile.mkdtemp(prefix=f"fg{index}-", dir=args.work))
    try:
        src = root / "src"
        materialize(src, files)
        results = []
        for cmake, side in ((Path(args.oracle), "oracle"), (Path(args.candidate), "candidate")):
            results.append(run_side(cmake, src, root, args.generator))
            (root / "b").rename(root / side)
            (root / "b.log").rename(root / f"{side}.log")
        oracle, candidate = results
        if oracle == candidate:
            return None

        diffs = []
        detail = []
        if oracle[0] != candidate[0]:
            diffs.append(f"rc {oracle[0]} != {candidate[0]}")
        if oracle[1] != candidate[1]:
            diffs.append("configure output")
            detail.append(output_diff(oracle[1], candidate[1]))
        tree_diffs = []
        for rel in sorted(set(oracle[2]) | set(candidate[2])):
            if oracle[2].get(rel) != candidate[2].get(rel):
                tree_diffs.append(rel)
        diffs.extend(tree_diffs)
        for rel in tree_diffs[:12]:
            detail.extend(treediff.describe_diff(rel, oracle[2].get(rel), candidate[2].get(rel)))

        keep = Path(args.out) / f"case-{args.seed}-{index}"
        shutil.rmtree(keep, ignore_errors=True)
        shutil.copytree(root, keep, symlinks=True)
        (keep / "diffs.txt").write_text("\n".join(diffs) + "\n\n" + "\n".join(detail) + "\n")
        (keep / "case.cmake").write_text(files["CMakeLists.txt"])
        return f"{keep}: {', '.join(diffs[:5])}"
    finally:
        shutil.rmtree(root, ignore_errors=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--candidate", required=True)
    parser.add_argument("--oracle", default=str(treediff.ORACLE))
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("-n", type=int, default=100)
    parser.add_argument("-j", type=int, default=4)
    parser.add_argument("--out", default="fuzz-genex-out")
    parser.add_argument("--generator", default="Ninja")
    parser.add_argument("--work", help="parent directory for temporary case directories")
    args = parser.parse_args()
    Path(args.out).mkdir(parents=True, exist_ok=True)
    if args.work:
        Path(args.work).mkdir(parents=True, exist_ok=True)
    args.work = tempfile.mkdtemp(prefix="fuzz-genex-", dir=args.work)
    with concurrent.futures.ThreadPoolExecutor(args.j) as pool:
        fails = [f for f in pool.map(lambda i: check(args, i), range(args.n)) if f]
    shutil.rmtree(args.work, ignore_errors=True)
    print(json.dumps({"seed": args.seed, "generator": args.generator, "cases": args.n,
                      "failures": len(fails), "examples": fails[:12]}, indent=1))
    return 1 if fails else 0


if __name__ == "__main__":
    raise SystemExit(main())
