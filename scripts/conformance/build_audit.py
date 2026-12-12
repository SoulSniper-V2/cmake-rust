"""Validate Linux build traces produced by strace -f -e trace=execve,execveat."""
import ast
from pathlib import Path
import re
import sys


def audit(path, candidate, *, idle=False):
    pending = {}
    count = 0
    successful = 0
    invocation = re.compile(rb'execve(?:at\([^,]+, |\()("(?:[^"\\]|\\.)*"),')
    with path.open('rb') as stream:
        for line in stream:
            parts = line.split(None, 1)
            if len(parts) != 2:
                continue
            pid, call = parts
            if call.startswith(b'<... execve'):
                if pid not in pending:
                    raise SystemExit(f'{path}: orphaned exec return for {pid!r}')
                call = pending.pop(pid) + call.partition(b' resumed>')[2]
            if not call.startswith((b'execve(', b'execveat(')):
                continue
            if call.rstrip().endswith(b' <unfinished ...>'):
                pending[pid] = call.rstrip().removesuffix(b' <unfinished ...>')
                continue
            if not call.rstrip().endswith(b'= 0'):
                continue
            successful += 1
            match = invocation.match(call)
            if not match:
                raise SystemExit(f'{path}: unparsed successful exec for {pid!r}')
            executable = ast.literal_eval('b' + match[1].decode('ascii'))
            if not executable:
                raise SystemExit(f'{path}: unresolved descriptor exec for {pid!r}')
            if executable.split(b'/')[-1] == b'cmake':
                if executable != bytes(candidate):
                    raise SystemExit(f'{path}: unexpected {executable!r}')
                count += 1
    if pending or not successful or (idle and count) or (not idle and not count):
        raise SystemExit(f'{path}: incomplete trace or unexpected cmake count {count}, idle={idle}')
    return count


def check_idle(log):
    if log.read_text().splitlines() != [
        f"ninja: Entering directory `{log.parent}/build'",
        "ninja: no work to do.",
    ]:
        raise SystemExit(f'{log}: expected only the Ninja directory banner and no work')


if __name__ == '__main__':
    log = Path(sys.argv[1])
    idle = log.name == 'rebuild'
    print('Successful cmake executions:', audit(log.with_suffix('.trace'), Path(sys.argv[2]), idle=idle))
    if idle:
        check_idle(log.with_suffix('.log'))
