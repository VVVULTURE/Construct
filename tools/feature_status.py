"""Set rows of FEATURE_STATUS.md and recount the summary.
Usage: python tools/feature_status.py ID "Status" "Note" [ID "Status" "Note" ...]"""
import re, sys
p = 'FEATURE_STATUS.md'
s = open(p, encoding='utf-8').read()
a = sys.argv[1:]
for k in range(0, len(a), 3):
    id_, status, note = a[k:k + 3]
    pat = re.compile(r'^(\| ' + re.escape(id_) + r' \|[^|]*\|[^|]*\|[^|]*\|) \*\*[^*]+\*\* \|[^\n]*\|$', re.M)
    if not pat.search(s):
        sys.exit(f'no row {id_}')
    s = pat.sub(lambda m: m.group(1) + f' **{status}** | {note} |', s)
counts = {}
for m in re.finditer(r'^\| [A-Z]+-\d+ \|.*?\*\*([^*]+)\*\*', s, re.M):
    counts[m.group(1)] = counts.get(m.group(1), 0) + 1
i = s.index('## Summary'); j = s.index('\n## ', i + 3)
s = s[:i] + '## Summary\n\n' + '\n'.join(f'* {k}: {v}' for k, v in sorted(counts.items(), key=lambda x: -x[1])) + '\n' + s[j:]
s = re.sub(r'Last updated \d{4}-\d{2}-\d{2}', 'Last updated ' + __import__('datetime').date.today().isoformat(), s)
open(p, 'w', encoding='utf-8', newline='\n').write(s)
print(counts)
