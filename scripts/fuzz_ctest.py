#!/usr/bin/env python3
"""Differential fuzzing of CTest test selection, properties and execution.

Each case is a random compiler-free project.  Tests run `${CMAKE_COMMAND} -E`
or small `cmake -P` scripts, carry a random mixture of test properties, and
are spread over the root directory and subdirectories.  Oracle and candidate
run the same random sequence of ctest invocations against byte-identical build
trees at the same path; exit codes, normalized streams and files created under
the build tree (notably Testing/Temporary/LastTest*.log and
LastTestsFailed*.log) are compared with ctestdiff.py's normalization.

Usage: fuzz_ctest.py --candidate <target/release/ctest> [--seed N] [-n COUNT] [-j N] [--out DIR]
"""
import argparse
import concurrent.futures
import difflib
import importlib.util
import json
import os
import random
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
spec = importlib.util.spec_from_file_location("ctestdiff", HERE / "ctestdiff.py")
ctestdiff = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ctestdiff)

FAST = "fast"
SLOW = "slow"


def cmake_quote(text):
    return '"' + text.replace('\\', '\\\\').replace('"', '\\"').replace(';', '\\;') + '"'


def bracket(text):
    eq = "="
    while f"]{eq}]" in text:
        eq += "="
    return f"[{eq}[{text}]{eq}]"


def script_string(text):
    return text.replace('\\', '\\\\').replace('"', '\\"').replace('\n', '\\n')


def write_script(lines):
    return "\n".join(lines) + "\n"


def out_script(text, code):
    lines = []
    if text:
        lines.append(f'file(WRITE /dev/stdout "{script_string(text)}")')
    lines.append(f"cmake_language(EXIT {code})")
    return write_script(lines)


def sleep_script(text, delay, code=0):
    lines = [
        'execute_process(COMMAND "${CMAKE_COMMAND}" -E sleep '
        f'{delay} RESULT_VARIABLE sleep_result)',
    ]
    if text:
        lines.append(f'file(WRITE /dev/stdout "{script_string(text)}")')
    lines.append(f"cmake_language(EXIT {code})")
    return write_script(lines)


def counter_script(text, pass_attempt, fail_after=False):
    """Script failing before pass_attempt, or passing before it when inverted."""
    comparison = "GREATER_EQUAL" if not fail_after else "LESS"
    code_zero = 0 if not fail_after else 1
    code_one = 1 if not fail_after else 0
    return write_script([
        'get_filename_component(state_dir "${CMAKE_CURRENT_LIST_FILE}" PATH)',
        'set(state_file "${state_dir}/counter-state.txt")',
        'set(attempt 0)',
        'if(EXISTS "${state_file}")',
        '  file(READ "${state_file}" attempt)',
        'endif()',
        'math(EXPR attempt "${attempt}+1")',
        'file(WRITE "${state_file}" "${attempt}")',
        f'file(WRITE /dev/stdout "{script_string(text)} attempt ${{attempt}}\\n")',
        f'if(attempt {comparison} {pass_attempt})',
        f'  cmake_language(EXIT {code_zero})',
        'else()',
        f'  cmake_language(EXIT {code_one})',
        'endif()',
    ])


def resource_writer_script(path_var):
    # The path is supplied indirectly so the generated script remains valid if
    # a saved case is configured at a different location.
    return write_script([
        'get_filename_component(script_dir "${CMAKE_CURRENT_LIST_FILE}" PATH)',
        f'set(output "${{script_dir}}/{path_var}")',
        'file(WRITE "${output}" "{\n"',
        '  "  \\\"version\\\": {\\\"major\\\": 1, \\\"minor\\\": 0},\n"',
        '  "  \\\"local\\\": [{\\\"gpu\\\": [{\\\"id\\\": \\\"g0\\\", \\\"slots\\\": 2}, {\\\"id\\\": \\\"g1\\\", \\\"slots\\\": 2}], \\\"board\\\": [{\\\"id\\\": \\\"b0\\\"}]}]\n"',
        '  "}\n")',
        'file(WRITE /dev/stdout "resource spec ready\\n")',
        'cmake_language(EXIT 0)',
    ])


class Project:
    def __init__(self, seed, index):
        self.rng = random.Random(f"{seed}:{index}")
        self.multi_config = self.rng.random() < 0.28
        self.dirs = [""]
        if self.rng.random() < 0.75:
            self.dirs.append("suba")
        if self.rng.random() < 0.38:
            self.dirs.append("nested/subb")
        self.lines = {d: [] for d in self.dirs}
        self.tests = []
        self.labels = ["red", "blue", "even", "odd", "subdir", "root"]
        self.state_pass = []
        self.state_fail = []
        self.timeout_tests = []
        self.generated_resources = False
        self.make_tests()
        self.make_files()

    def add_test(self, directory, name, command, script=None, props=None, kind=FAST):
        lines = self.lines[directory]
        if script is not None:
            script_name = f"{name}.cmake"
            lines.append(
                f'file(WRITE "${{CMAKE_CURRENT_BINARY_DIR}}/{script_name}" {bracket(script)})')
            command = ['"${CMAKE_COMMAND}"', "-P", f'"${{CMAKE_CURRENT_BINARY_DIR}}/{script_name}"']
        lines.append(f'add_test(NAME {cmake_quote(name)} COMMAND {" ".join(command)})')
        props = list(props or [])
        labels = []
        if self.rng.random() < 0.86:
            labels.append("even" if len(self.tests) % 2 == 0 else "odd")
            labels.append("subdir" if directory else "root")
            if self.rng.random() < 0.45:
                labels.append(self.rng.choice(["red", "blue"]))
            if kind == SLOW:
                labels.append("slow")
            props.append(("LABELS", ";".join(labels)))
        if self.multi_config and self.rng.random() < 0.18:
            props.append(("CONFIGURATIONS", self.rng.choice(["Debug", "Release"])))
        if props:
            flat = " ".join(f"{key} {cmake_quote(value)}" for key, value in props)
            lines.append(f"set_tests_properties({cmake_quote(name)} PROPERTIES {flat})")
        test = {
            "name": name,
            "dir": directory,
            "labels": labels,
            "kind": kind,
            "props": props,
        }
        self.tests.append(test)
        return test

    def random_properties(self, i, text, code, kind):
        rng = self.rng
        props = []
        token = "".join(c for c in text if c.isalnum())[:8] or "output"
        if rng.random() < 0.24:
            props.append(("WILL_FAIL", rng.choice(["TRUE", "YES", "ON"])))
        if rng.random() < 0.30:
            if rng.random() < 0.62:
                regex = rng.choice([token, f"^{token}", f"{token}.*", "out[a-z0-9]+"])
            else:
                regex = rng.choice(["absent-needle", "^$", "zzz[0-9]"])
            if rng.random() < 0.25:
                regex += ";" + rng.choice(["alternate", token[:4] or "x"])
            props.append(("PASS_REGULAR_EXPRESSION", regex))
        if rng.random() < 0.24:
            regex = token if rng.random() < 0.48 else rng.choice(["absent-needle", "forbid+den"])
            props.append(("FAIL_REGULAR_EXPRESSION", regex))
        if rng.random() < 0.15:
            regex = token if rng.random() < 0.40 else rng.choice(["unavailable", "skip-me", "absent-needle"])
            props.append(("SKIP_REGULAR_EXPRESSION", regex))
        if rng.random() < 0.14:
            props.append(("SKIP_RETURN_CODE", str(rng.choice([code, 77, 3, 0]))))
        if rng.random() < 0.08:
            props.append(("DISABLED", rng.choice(["TRUE", "ON"])))
        if rng.random() < 0.48:
            props.append(("COST", str(rng.choice([0, 1, 2, 5, 10, 25, 50]))))
        if rng.random() < 0.28:
            props.append(("PROCESSORS", str(rng.randint(1, 3))))
        if rng.random() < 0.15:
            props.append(("RUN_SERIAL", "TRUE"))
        if rng.random() < 0.17:
            props.append(("RESOURCE_LOCK", rng.choice(["locka", "lockb", "locka;lockextra"])))
        if rng.random() < 0.43:
            env = [f"FZ_A{i}=alpha", f"FZ_B{i}=value with spaces"]
            if rng.random() < 0.35:
                env.append(f"FZ_EMPTY{i}=")
            props.append(("ENVIRONMENT", ";".join(env)))
        if rng.random() < 0.24:
            mods = [
                f"FZ_A{i}=set:replaced",
                f"FZ_B{i}=string_append:-suffix",
                f"FZ_C{i}=reset:",
            ]
            rng.shuffle(mods)
            props.append(("ENVIRONMENT_MODIFICATION", ";".join(mods[:rng.randint(1, 3)])))
        if rng.random() < 0.34:
            missing = rng.random() < 0.12
            work = "missing-work" if missing else "work"
            props.append(("WORKING_DIRECTORY", f"${{CMAKE_CURRENT_BINARY_DIR}}/{work}"))
        if rng.random() < 0.24:
            if rng.random() < 0.18:
                required = "absent-marker"
            elif rng.random() < 0.50:
                required = "marker.txt"
            else:
                required = "${CMAKE_CURRENT_BINARY_DIR}/marker.txt"
            props.append(("REQUIRED_FILES", required))
        if kind == SLOW:
            if rng.random() < 0.78:
                props.append(("TIMEOUT", rng.choice(["0.02", "0.05"])))
            else:
                props.append(("TIMEOUT", "30"))
        elif rng.random() < 0.22:
            # Only large values here: a short timeout around process startup
            # would be a race rather than a deterministic semantic test.
            props.append(("TIMEOUT", rng.choice(["10", "30"])))
        return props

    def make_tests(self):
        rng = self.rng
        count = rng.randint(5, 10)
        for i in range(count):
            directory = rng.choice(self.dirs + [""])
            word = rng.choice(["alpha", "beta", "gamma", "xml<tag>&", "two words"])
            text = f"out{i} {word} {rng.randint(10, 99)}\\n"
            code = rng.choice([0, 0, 0, 1, 2, 3, 7, 77])
            name = f"t{i}-{word.split()[0].replace('<', '').replace('>', '').replace('&', 'x')}"
            kind = FAST
            command = None
            script = None
            choice = rng.random()
            if choice < 0.22:
                command = ['"${CMAKE_COMMAND}"', "-E", rng.choice(["echo", "echo_append"]), cmake_quote(text.rstrip("\\n"))]
                if self.multi_config and choice < 0.11:
                    command.append(cmake_quote("config-$<CONFIG>"))
                code = 0
            elif choice < 0.30:
                command = ['"${CMAKE_COMMAND}"', "-E", rng.choice(["true", "false"])]
                text = ""
                code = 0 if command[-1] == "true" else 1
            elif choice < 0.40 and i >= 2:
                kind = SLOW
                script = sleep_script(text, rng.choice(["0.20", "0.35"]), code if rng.random() < 0.25 else 0)
                self.timeout_tests.append(name)
            elif choice < 0.50 and i >= 2:
                pass_attempt = rng.randint(2, 3)
                script = counter_script(f"retry{i} ", pass_attempt, fail_after=False)
                self.state_pass.append(name)
                code = 1
            elif choice < 0.56 and i >= 3:
                pass_attempt = rng.randint(2, 3)
                script = counter_script(f"decay{i} ", pass_attempt, fail_after=True)
                self.state_fail.append(name)
                code = 0
            else:
                script = out_script(text, code)
            props = self.random_properties(i, text.replace("\\n", ""), code, kind)
            # Dependencies are acyclic by construction: they only point backwards.
            earlier = [t["name"] for t in self.tests]
            if earlier and rng.random() < 0.28:
                deps = rng.sample(earlier, min(len(earlier), rng.randint(1, 2)))
                props.append(("DEPENDS", ";".join(deps)))
            self.add_test(directory, name, command or [], script, props, kind)

        self.add_fixture_graph()
        if rng.random() < 0.18 and len(self.tests) >= 5:
            self.add_generated_resources()

    def add_fixture_graph(self):
        rng = self.rng
        if rng.random() >= 0.58 or len(self.tests) < 4:
            return
        # Attach fixture roles to distinct existing tests.  Setup tests are
        # usually successful; a minority deliberately fails so dependent tests
        # exercise the not-run path deterministically.
        for fixture_index in range(rng.randint(1, 2)):
            chosen = rng.sample(self.tests, min(len(self.tests), 4))
            setup, cleanup, consumer = chosen[0], chosen[1], chosen[2]
            fixture = f"fx{fixture_index}"
            for test, key in ((setup, "FIXTURES_SETUP"), (cleanup, "FIXTURES_CLEANUP"),
                              (consumer, "FIXTURES_REQUIRED")):
                test["props"].append((key, fixture))
                # Re-emitting properties is not possible after the initial
                # set_tests_properties call in the simple line generator, so
                # mutate the already emitted line in place below.
            if len(chosen) > 3 and rng.random() < 0.45:
                chosen[3]["props"].append(("FIXTURES_REQUIRED", fixture))
        # Props appended above are folded into CMake lines by rewriting all
        # test property statements at the end of generation; see make_files.

    def add_generated_resources(self):
        rng = self.rng
        candidates = [t for t in self.tests if not any(p[0] == "DISABLED" for p in t["props"])]
        if len(candidates) < 3:
            return
        setup, consumers = candidates[0], candidates[1:3]
        fixture = "generated-resources"
        setup["props"].append(("FIXTURES_SETUP", fixture))
        setup["props"].append(("GENERATED_RESOURCE_SPEC_FILE", "${CMAKE_CURRENT_BINARY_DIR}/generated-resources.json"))
        for test in consumers:
            test["props"].append(("FIXTURES_REQUIRED", fixture))
            test["props"].append(("RESOURCE_GROUPS", rng.choice(["gpu:1", "gpu:2", "board:1", "2,gpu:1;board:1"])))
        self.generated_resources = True

    def rewrite_property_lines(self):
        # Fixture roles are assigned after tests are emitted.  Replace each
        # original set_tests_properties line with the final property map.
        for test in self.tests:
            if not test["props"]:
                continue
            flat = " ".join(f"{key} {cmake_quote(value)}" for key, value in test["props"])
            replacement = f"set_tests_properties({cmake_quote(test['name'])} PROPERTIES {flat})"
            lines = self.lines[test["dir"]]
            for index, line in enumerate(lines):
                if line.startswith(f"set_tests_properties({cmake_quote(test['name'])} PROPERTIES "):
                    lines[index] = replacement
                    break
            else:
                lines.append(replacement)

    def make_files(self):
        rng = self.rng
        # Add fixture lines appended after generation and ensure deterministic
        # auxiliary files used by WORKING_DIRECTORY/REQUIRED_FILES exist.
        self.rewrite_property_lines()
        custom = []
        if rng.random() < 0.48:
            if rng.random() < 0.30 and self.tests:
                ignored = rng.choice(self.tests)["name"]
                custom.append(f"set(CTEST_CUSTOM_TESTS_IGNORE {cmake_quote(ignored)})")
            if rng.random() < 0.38:
                custom.append('set(CTEST_CUSTOM_PRE_TEST "/bin/echo custom-pre-test")')
            if rng.random() < 0.38:
                custom.append('set(CTEST_CUSTOM_POST_TEST "/bin/echo custom-post-test")')
            if rng.random() < 0.30:
                custom.append(f"set(CTEST_CUSTOM_MAXIMUM_PASSED_TEST_OUTPUT_SIZE {rng.choice([8, 20, 40])})")
            if rng.random() < 0.30:
                custom.append(f"set(CTEST_CUSTOM_MAXIMUM_FAILED_TEST_OUTPUT_SIZE {rng.choice([8, 24, 48])})")
            if rng.random() < 0.28:
                custom.append("set(CTEST_CUSTOM_TEST_OUTPUT_TRUNCATION "
                              f"{rng.choice(['head', 'middle', 'tail'])})")

        root = [
            "cmake_minimum_required(VERSION 4.1)",
            "project(FuzzCtest NONE)",
            "enable_testing()",
            'file(MAKE_DIRECTORY "${CMAKE_CURRENT_BINARY_DIR}/work")',
            'file(WRITE "${CMAKE_CURRENT_BINARY_DIR}/marker.txt" "marker\\n")',
            'file(WRITE "${CMAKE_CURRENT_BINARY_DIR}/work/marker.txt" "marker\\n")',
        ]
        for directory in self.dirs[1:]:
            root.append(f"add_subdirectory({directory})")
        root.extend(self.lines[""])
        if custom:
            root.append(f"file(WRITE \"${{CMAKE_BINARY_DIR}}/CTestCustom.cmake\" {bracket(chr(10).join(custom) + chr(10))})")
        files = {"CMakeLists.txt": "\n".join(root) + "\n"}
        for directory in self.dirs[1:]:
            lines = [
                'file(MAKE_DIRECTORY "${CMAKE_CURRENT_BINARY_DIR}/work")',
                'file(WRITE "${CMAKE_CURRENT_BINARY_DIR}/marker.txt" "marker\\n")',
                'file(WRITE "${CMAKE_CURRENT_BINARY_DIR}/work/marker.txt" "marker\\n")',
                *self.lines[directory],
            ]
            files[f"{directory}/CMakeLists.txt"] = "\n".join(lines) + "\n"
        if self.generated_resources:
            # Replace the first test's command with a tiny script that creates
            # the dynamic resource spec.  The test properties are already in
            # place; only its script line needs to be appended before add_test.
            setup = self.tests[0]
            script = resource_writer_script("generated-resources.json")
            lines = self.lines[setup["dir"]]
            add_line = next(line for line in lines if line.startswith(f"add_test(NAME {cmake_quote(setup['name'])}"))
            script_name = f"{setup['name']}-resources.cmake"
            insert = lines.index(add_line)
            lines[insert:insert + 1] = [
                f'file(WRITE "${{CMAKE_CURRENT_BINARY_DIR}}/{script_name}" {bracket(script)})',
                f'add_test(NAME {cmake_quote(setup["name"])} COMMAND "${{CMAKE_COMMAND}}" -P "${{CMAKE_CURRENT_BINARY_DIR}}/{script_name}")',
            ]
            # Rebuild the directory file because lines were mutated after the
            # initial file map construction above.
            if setup["dir"]:
                dlines = [
                    'file(MAKE_DIRECTORY "${CMAKE_CURRENT_BINARY_DIR}/work")',
                    'file(WRITE "${CMAKE_CURRENT_BINARY_DIR}/marker.txt" "marker\\n")',
                    'file(WRITE "${CMAKE_CURRENT_BINARY_DIR}/work/marker.txt" "marker\\n")',
                    *lines,
                ]
                files[f"{setup['dir']}/CMakeLists.txt"] = "\n".join(dlines) + "\n"
            else:
                root = [
                    "cmake_minimum_required(VERSION 4.1)",
                    "project(FuzzCtest NONE)",
                    "enable_testing()",
                    'file(MAKE_DIRECTORY "${CMAKE_CURRENT_BINARY_DIR}/work")',
                    'file(WRITE "${CMAKE_CURRENT_BINARY_DIR}/marker.txt" "marker\\n")',
                    'file(WRITE "${CMAKE_CURRENT_BINARY_DIR}/work/marker.txt" "marker\\n")',
                ]
                for directory in self.dirs[1:]:
                    root.append(f"add_subdirectory({directory})")
                root.extend(lines)
                if custom:
                    root.append(f"file(WRITE \"${{CMAKE_BINARY_DIR}}/CTestCustom.cmake\" {bracket(chr(10).join(custom) + chr(10))})")
                files["CMakeLists.txt"] = "\n".join(root) + "\n"
        self.files = files


def regex_for_name(name):
    return "^" + name.replace("+", "\\+").replace(".", "\\.") + "$"


def make_invocation(rng, project, step):
    tests = project.tests
    args = []
    dry = False
    exact = None
    impossible = False
    # Selection predicates.  Keep regexes simple and valid, but include empty
    # matches and label conjunction/disjunction behaviour.
    roll = rng.random()
    if roll < 0.22:
        exact = rng.choice(tests)["name"]
        args += ["-R", regex_for_name(exact)]
    elif roll < 0.58:
        token = rng.choice(["^t[0-3]", "alpha", "beta", "gamma", "^t", "xml"])
        args += ["-R", token]
    elif roll < 0.68:
        impossible = True
        args += ["-R", "no-such-test-zz"]
    if rng.random() < 0.32:
        args += ["-E", rng.choice(["0", "^t0", "alpha", "beta", "no-such"])]
    if rng.random() < 0.40:
        args += ["-L", rng.choice(["red", "blue", "even", "odd", "root", "subdir", "missing-label"])]
        if rng.random() < 0.18:
            args += ["-L", rng.choice(["even", "odd", "root", "subdir"])]
    if rng.random() < 0.30:
        args += ["-LE", rng.choice(["red", "blue", "even", "odd", "root", "subdir", "missing-label"])]
        if rng.random() < 0.12:
            args += ["-LE", rng.choice(["slow", "root"])]
    if rng.random() < 0.26:
        args += ["-I", rng.choice(["1,,1", "2,4,1", ",,2", "1,,2,1,3", "3,1,1", ",,3,2,4"])]
    if rng.random() < 0.15:
        args += ["-U", str(rng.randint(0, 2))]

    mode = rng.random()
    if mode < 0.22:
        args.insert(0, "-N")
        dry = True
    elif mode < 0.42:
        args.insert(0, "--show-only=json-v1")
        dry = True

    # Parallel execution order is inherently completion-order dependent.  Use
    # -j2 only for dry-run modes; otherwise make serial execution explicit.
    if dry and rng.random() < 0.30:
        args += ["-j", "2"]
    elif rng.random() < 0.62:
        args += ["-j", "1"]

    if rng.random() < 0.32:
        args.append("--output-on-failure")
    verbose = rng.random()
    if verbose < 0.14:
        args.append("-V")
    elif verbose < 0.19:
        args.append("-VV")
    if rng.random() < 0.16:
        args.append("--print-labels")
    if rng.random() < 0.13:
        args += ["--timeout", rng.choice(["10", "30"])]
    if rng.random() < 0.14:
        args.append("--stop-on-failure")
    if project.multi_config and rng.random() < 0.76:
        args += ["-C", rng.choice(["Debug", "Release"])]
    elif not project.multi_config and rng.random() < 0.08:
        args += ["-C", rng.choice(["Debug", "Release"])]
    if impossible and rng.random() < 0.70:
        args.append(f"--no-tests={rng.choice(['error', 'ignore'])}")
    if "-N" in args and rng.random() < 0.12:
        args += ["--schedule-random", "--schedule-random-seed", str(rng.randint(1, 999))]

    # Repetition is tied to a suitable exact test where possible.  In dry mode
    # CTest validates but does not execute it, which is still useful coverage.
    if rng.random() < 0.20:
        choices = []
        if project.state_pass:
            choices.append(("until-pass:3", rng.choice(project.state_pass)))
        if project.state_fail:
            choices.append(("until-fail:3", rng.choice(project.state_fail)))
        if project.timeout_tests:
            choices.append(("after-timeout:2", rng.choice(project.timeout_tests)))
        if choices:
            repeat, name = rng.choice(choices)
            args = [arg for pair in zip(args, args[1:]) for arg in pair] if False else args
            args += ["--repeat", repeat]
            # Replace or add an exact include filter so repeats do not spend
            # time on every random test in the project.
            if "-R" in args:
                args[args.index("-R") + 1] = regex_for_name(name)
            else:
                args += ["-R", regex_for_name(name)]
    return args


def make_case(seed, index):
    project = Project(seed, index)
    rng = random.Random(f"{seed}:{index}:invocations")
    steps = [make_invocation(rng, project, 0)]
    if rng.random() < 0.28:
        # First create a LastTestsFailed log, then exercise the rerun path.
        # This turns a dry-run invocation into an execution; never keep a
        # parallel level whose completion-order output would be unstable.
        steps[0] = [arg for arg in steps[0] if not arg.startswith("--show-only")]
        if "-N" in steps[0]:
            steps[0].remove("-N")
        while "-j" in steps[0]:
            at = steps[0].index("-j")
            steps[0][at:at + 2] = []
        while "--schedule-random" in steps[0]:
            at = steps[0].index("--schedule-random")
            del steps[0][at]
        while "--schedule-random-seed" in steps[0]:
            at = steps[0].index("--schedule-random-seed")
            steps[0][at:at + 2] = []
        steps[0] += ["-j", "1"]
        steps.append(["--rerun-failed"])
    elif rng.random() < 0.18:
        steps.append(make_invocation(rng, project, 1))
    return project.files, project, steps


def configure_case(oracle_cmake, src, build, multi_config, env):
    generator = "Ninja Multi-Config" if multi_config else "Ninja"
    command = [str(oracle_cmake), "-S", str(src), "-B", str(build), "-G", generator]
    proc = subprocess.run(command, check=False, capture_output=True, env=env, timeout=30)
    if proc.returncode != 0:
        raise RuntimeError(
            "oracle configure failed:\n" + proc.stdout.decode(errors="replace")
            + proc.stderr.decode(errors="replace"))
    return proc


def collect_new_files(build, snapshot, root):
    values = {}
    for path in sorted(build.rglob("*")):
        if not path.is_file():
            continue
        relative = path.relative_to(build)
        if (snapshot / relative).exists():
            continue
        values[str(relative)] = ctestdiff.normalize(
            path.read_bytes(), root, path, inflate_compressed=False)
    return values


def run_case(case_args, index):
    files, project, steps = make_case(case_args.seed, index)
    root = Path(tempfile.mkdtemp(prefix="fzc-", dir=case_args.work))
    try:
        src = root / "src"
        for relative, text in files.items():
            path = src / relative
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text)
        env = {
            "PATH": "/usr/bin:/bin",
            "HOME": str(root),
            "LANG": "C",
            "LC_ALL": "C",
            "TZ": "UTC",
            "CMAKE_RUST_DATA_ROOT": ctestdiff.DATA_ROOT,
        }
        build = root / "build"
        try:
            configure_case(case_args.oracle_cmake, src, build, project.multi_config, env)
        except Exception as exc:
            keep = Path(case_args.out) / f"case-{case_args.seed}-{index}-configure"
            shutil.rmtree(keep, ignore_errors=True)
            shutil.copytree(root, keep, symlinks=True)
            (keep / "configure-error.txt").write_text(str(exc))
            return f"{keep}: generated project did not configure"
        snapshot = root / "snapshot"
        shutil.copytree(build, snapshot)
        results = []
        invocation_records = []
        for side in (case_args.oracle, case_args.candidate):
            result = {}
            records = []
            for number, flags in enumerate(steps):
                proc = subprocess.run([str(side), *flags], cwd=build, env=env,
                                      capture_output=True, timeout=35)
                result[(number, "exit")] = proc.returncode
                for key, data in (("stdout", proc.stdout), ("stderr", proc.stderr)):
                    result[(number, key)] = ctestdiff.normalize(
                        data, root, Path(key), inflate_compressed=False)
                for relative, data in collect_new_files(build, snapshot, root).items():
                    result[(number, relative)] = data
                records.append({
                    "argv": [str(side), *flags],
                    "exit": proc.returncode,
                    "stdout": result[(number, "stdout")],
                    "stderr": result[(number, "stderr")],
                })
            results.append(result)
            invocation_records.append(records)
            shutil.rmtree(build)
            shutil.copytree(snapshot, build)
        oracle, candidate = results
        if oracle == candidate:
            return None

        diffs = []
        for key in sorted(oracle.keys() | candidate.keys()):
            if oracle.get(key) == candidate.get(key):
                continue
            if key[1] == "exit":
                diffs.append(f"step{key[0]} exit {oracle.get(key)} != {candidate.get(key)}")
            elif key[1] in ("stdout", "stderr"):
                diffs.append(f"step{key[0]} {key[1]}")
            else:
                diffs.append(f"step{key[0]} file {key[1]}")
        keep = Path(case_args.out) / f"case-{case_args.seed}-{index}"
        shutil.rmtree(keep, ignore_errors=True)
        shutil.copytree(root, keep, symlinks=True)
        (keep / "commands.txt").write_text(
            "\n".join(" ".join(flags) for flags in steps) + "\n")
        (keep / "diffs.txt").write_text("\n".join(diffs) + "\n")
        for side_name, records in zip(("oracle", "candidate"), invocation_records):
            for number, record in enumerate(records):
                (keep / f"{side_name}-step{number}.exit").write_text(str(record["exit"]) + "\n")
                for stream in ("stdout", "stderr"):
                    data = record[stream]
                    if isinstance(data, bytes):
                        (keep / f"{side_name}-step{number}.{stream}").write_bytes(data)
        for key in sorted(oracle.keys() | candidate.keys()):
            a, b = oracle.get(key), candidate.get(key)
            if a == b:
                continue
            if key[1] in ("stdout", "stderr"):
                stem = f"step{key[0]}-{key[1]}"
            elif key[1] == "exit":
                continue
            else:
                safe = str(key[1]).replace("/", "__")
                stem = f"step{key[0]}-file-{safe}"
                for side_name, value in (("oracle", a), ("candidate", b)):
                    target = keep / f"{side_name}-{stem}"
                    if isinstance(value, bytes):
                        target.write_bytes(value)
                    elif value is not None:
                        target.write_text(str(value))
            if isinstance(a, bytes) and isinstance(b, bytes):
                patch = "".join(difflib.unified_diff(
                    a.decode(errors="replace").splitlines(True),
                    b.decode(errors="replace").splitlines(True),
                    "oracle", "candidate"))
                (keep / f"{stem}.diff").write_text(patch)
        return f"{keep}: {', '.join(diffs[:5])}"
    finally:
        shutil.rmtree(root, ignore_errors=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--candidate", required=True, type=Path)
    parser.add_argument("--oracle", type=Path, default=ctestdiff.ORACLE.with_name("ctest"))
    parser.add_argument("--oracle-cmake", type=Path, default=None)
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("-n", type=int, default=100)
    parser.add_argument("-j", type=int, default=4)
    parser.add_argument("--out", default="fuzz-ctest-out")
    args = parser.parse_args()
    if args.oracle_cmake is None:
        args.oracle_cmake = args.oracle.with_name("cmake")
    args.oracle = args.oracle.resolve(strict=True)
    args.candidate = args.candidate.resolve(strict=True)
    args.oracle_cmake = args.oracle_cmake.resolve(strict=True)
    Path(args.out).mkdir(parents=True, exist_ok=True)
    args.work = tempfile.mkdtemp(prefix="fuzz-ctest-")
    with concurrent.futures.ThreadPoolExecutor(args.j) as pool:
        fails = [failure for failure in pool.map(lambda i: run_case(args, i), range(args.n)) if failure]
    shutil.rmtree(args.work, ignore_errors=True)
    print(json.dumps({"seed": args.seed, "cases": args.n, "failures": len(fails),
                      "examples": fails[:12]}, indent=1))
    return 1 if fails else 0


if __name__ == "__main__":
    raise SystemExit(main())
