#!/usr/bin/env python3
"""Check a completed verify-linux-builds.sh workspace against the paired run."""
import argparse
import hashlib
import json
from pathlib import Path
import re

from build_audit import audit, check_idle


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('workspace', type=Path)
    parser.add_argument('--candidate-sha256', required=True)
    args = parser.parse_args()
    work = args.workspace.resolve()
    baseline = Path(__file__).resolve().parents[2] / 'compatibility/linux-paired-build.json'
    ref = json.loads(baseline.read_text())
    lines = (work / 'run.log').read_text().splitlines()
    require(lines[:2] == [ref['llvm_commit'], ref['kitware_commit']], 'source pins differ')
    candidate = work / 'rust/bin/cmake'
    record = dict(workspace_head=lines[2], candidate_sha256=args.candidate_sha256,
                  paired_record_sha256=digest(baseline), traces={}, artifacts={})
    for binary, expected in [(candidate, args.candidate_sha256),
                             (work / 'oracle/bin/cmake', ref['oracle_sha256']),
                             (work / 'rust/bin/ctest', ref['ctest_sha256'])]:
        require(digest(binary) == expected and f'{expected}  {binary}' in lines,
                f'{binary}: staged or logged digest differs')
    for name in ('run.log', 'runner.sh', 'continue.sh', 'build-results.log'):
        if (work / name).exists():
            record['artifacts'][name] = digest(work / name)
    for project in ('llvm', 'kitware'):
        root = work / project
        expected = ref[project]
        record[project + '_args'] = (root / 'args.txt').read_text().strip()
        comparison = json.loads((root / 'comparison.json').read_text())
        require(comparison == expected['comparison'] and not comparison['differences'],
                f'{project}: generated files differ')
        graph = json.loads((root / 'graph.json').read_text())
        require(graph.keys() == expected['graph'].keys(), f'{project}: graph fields differ')
        for key, pair in graph.items():
            require(pair['candidate'] == pair['oracle'] and pair['match']
                    and pair['candidate']['count'] == expected['graph'][key]['oracle']['count'],
                    f'{project}: {key} mismatch')
        check_idle(root / 'c/rebuild.log')
        rebuild = root / 'c/rebuild.trace'
        if rebuild.exists() or 'build_audit.py' in (work / 'runner.sh').read_text():
            key = str(rebuild.relative_to(work))
            record['traces'][key] = audit(rebuild, candidate, idle=True)
            record['artifacts'][key] = digest(rebuild)
        for name in ['args.txt', 'comparison.json', 'graph.json', *expected['artifacts']]:
            if name.startswith('o/'):
                continue
            path = root / name
            key = str(path.relative_to(work))
            if name.endswith('.trace'):
                record['traces'][key] = audit(path, candidate)
            record['artifacts'][key] = digest(path)
    for project, log, summary in [('llvm', 'check-clang.log', 'lit-counts.txt'),
                                  ('kitware', 'ctest.log', 'ctest-counts.txt')]:
        root = work / project / 'c'
        counts = (root / summary).read_text().splitlines()
        require(counts == ref[project][summary] and
                '\n'.join(counts) in (root / log).read_text(), f'{project}: outcomes differ')
        record['artifacts'][f'{project}/c/{summary}'] = digest(root / summary)
    names = work / 'kitware/c/test-names.txt'
    require(digest(names) == ref['kitware']['test-names.txt'], 'CTest inventory differs')
    inventory = re.findall(r'^ +Test +#(\d+): (.+)$', names.read_text(), re.M)
    passed = re.findall(r'^ *\d+/\d+ Test +#(\d+): (.+?) \.+ +Passed +',
                        (names.parent / 'ctest.log').read_text(), re.M)
    require(inventory and sorted(passed) == sorted(inventory),
            'CTest pass lines differ from the ordered inventory')
    record['ctest_passes'] = len(passed)
    record['artifacts']['kitware/c/test-names.txt'] = digest(names)
    print(json.dumps(record, indent=2))


if __name__ == '__main__':
    main()
