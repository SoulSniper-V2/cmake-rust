"""Extract named lit results from a completed, test-only Ninja rerun."""
from pathlib import Path
import sys

from build_audit import audit

out = Path(sys.argv[1]).resolve()
# check-clang is already built. A test-only rerun should invoke no cmake.
audit(out / 'check.trace', Path(sys.argv[2]), idle=True)
log = (out / 'check.log').read_text()
counts = (out.parent / 'lit-counts.txt').read_text().splitlines()
if '\n'.join(counts) not in log:
    sys.exit('lit totals changed')
lines = log.splitlines()
rows = []
for summary in counts[1:]:
    label, rest = summary.split(':', 1)
    count = int(rest.split()[0])
    start = lines.index(f'{label.strip()} Tests ({count}):') + 1
    names = lines[start:start + count]
    if (len(names) != count or lines[start + count].strip() or
            any(not name.startswith('  ') or not name.strip() or '\t' in name for name in names)):
        sys.exit(f'Incomplete group {label}')
    rows.extend((name[2:], label.strip()) for name in names)
if len(rows) != int(counts[0].split(':')[1]):
    sys.exit('Inventory size differs from discovered total')
if len({name for name, _ in rows}) != len(rows):
    sys.exit('Duplicate lit test name')
results = ''.join(f'{name}\t{code}\n' for name, code in sorted(rows))
print(len(rows), 'results,', len(set(name for name, _ in rows)), 'unique names')
inventory = out / 'results.tsv'
if inventory.exists():
    if inventory.read_bytes() != results.encode():
        sys.exit('Saved inventory disagrees with lit log')
else:
    inventory.write_bytes(results.encode())
