#!/usr/bin/env python3
"""Compare an official cmake-only RunCMake report against the reviewed case ledger."""
import argparse
import difflib
import hashlib
import json
from pathlib import Path

BASE = Path(__file__).resolve().parents[2] / "compatibility/linux-ninja-cases.json"


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def ledger(report):
    require(report["kind"] == "official" and report["audit"] and report["repetitions"] >= 2,
            "Expected an audited, repeated official report")
    suites = {}
    for name, suite in sorted(report["suites"].items()):
        status = suite["status"]
        if status == "out_of_scope_standalone_tool":
            suites[name] = {"excluded": suite["reason"]}
            continue
        for side in ("oracle", "candidate"):
            runs = suite["runs"][side]
            require(len(runs) == report["repetitions"], f"{name} missing {side} runs")
            for run in runs:
                audit = run["audit"]
                require(audit["valid"] and not run["exit_code"] and not run["unmatched_result_lines"],
                        f"{name} invalid {side} run")
                require(audit["subject_execs"] or not suite["cases"], f"{name} missing {side} execution")
        if not suite["cases"]:
            suites[name] = {"no_verdict": status}
            continue
        require(status == "pass", f"{name} suite status {status}")
        cases = {}
        for key, case in sorted(suite["cases"].items()):
            if case["status"] == "out_of_scope_standalone_tool":
                cases[key] = case["reason"]
                continue
            require(case["status"] == "pass", f"{name} {key} {case['status']}")
            for side in ("oracle", "candidate"):
                require(len(case[side]) == report["repetitions"] and
                        all(c and c["result"] == "pass" and [c["name"], c["occurrence"]] == json.loads(key)
                            for c in case[side]), f"{name} {key} invalid {side} verdicts")
            cases[key] = "pass"
        suites[name] = {"cases": cases}
    return {"oracle_commit": report["oracle"]["commit"],
            "generators": sorted(report["scored_generators"]), "suites": suites}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path)
    parser.add_argument("--snapshot", type=Path, help="write a new file for review, never overwrite")
    args = parser.parse_args()
    data = args.report.read_bytes()
    report = json.loads(data)
    result = ledger(report)
    digest = hashlib.sha256(data).hexdigest()
    print(report["workspace_head"], report["candidate"]["sha256"], digest)
    if args.snapshot:
        with args.snapshot.open("x") as f:
            json.dump({"workspace_head": report["workspace_head"], "report_sha256": digest,
                       "oracle_sha256": report["oracle"]["sha256"],
                       "candidate_sha256": report["candidate"]["sha256"], "ledger": result}, f, indent=2)
            f.write("\n")
        return
    expected = json.loads(BASE.read_text())["ledger"]
    if expected != result:
        def lines(value):
            return json.dumps(value, indent=2, sort_keys=True).splitlines()
        print("\n".join(difflib.unified_diff(lines(expected), lines(result), "baseline", "actual", lineterm="")))
        raise SystemExit("RunCMake inventory or verdicts changed")
    print("All suite and case identities, exclusions and repeated verdicts match")


if __name__ == "__main__":
    main()
