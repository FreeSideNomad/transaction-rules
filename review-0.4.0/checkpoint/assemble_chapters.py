from pathlib import Path
import re
from urllib.parse import urlsplit

root = Path(__file__).resolve().parents[1]
chapters = {
    'FINANCIAL_CORRECTNESS': ('FIN', 'CAL'),
    'ARCHITECTURE': ('ARCH',),
    'API_DESIGN': ('API',),
    'PRODUCT_CAPABILITIES': ('PROD',),
    'PRODUCTION_READINESS': ('LIVE', 'STATE'),
    'PERFORMANCE': ('PERF',),
    'TESTING': ('TEST',),
    'COMPETITIVE_ANALYSIS': ('COMP',),
}
titles = {
    'FINANCIAL_CORRECTNESS': 'Financial correctness',
    'ARCHITECTURE': 'Architecture',
    'API_DESIGN': 'Public API and developer experience',
    'PRODUCT_CAPABILITIES': 'Product capabilities',
    'PRODUCTION_READINESS': 'Production readiness',
    'PERFORMANCE': 'Performance and scalability',
    'TESTING': 'Testing and release verification',
    'COMPETITIVE_ANALYSIS': 'Competitive analysis and scope',
}
assignment_titles = {
    'FIN': 'Amounts and payment solving',
    'CAL': 'Dates, calendar integration and posting order',
    'LIVE': 'Live execution, day-end and back-valuation',
    'STATE': 'Persistence, compatibility and recovery',
}

def relocate_link(match, package):
    href = match[2]
    if not href or href.startswith(('#', '/')) or urlsplit(href).scheme:
        return match[0]
    prefix = f'work/{package}/'
    return f'{match[1]}{prefix}{href})'

def chapter_body(package, is_combined):
    data = (root / 'work' / package / 'REPORT.md').read_text()
    data = re.sub(r'^# .*\n+', '', data, count=1)
    data = re.sub(r'(\]\()([^\n)]+)\)', lambda m: relocate_link(m, package), data)
    if is_combined:
        data = re.sub(r'^(#{2,5})( +)', r'\1#\2', data, flags=re.M)
        data = f'## {assignment_titles[package]}\n\n' + data
    return data.strip()

for file, packages in chapters.items():
    if not all((root / 'work' / p / 'REPORT.md').is_file() for p in packages):
        continue
    front = f'# {titles[file]}\n\n'
    note = root / 'verification' / 'coordinator' / f'{file}.md'
    if note.is_file():
        front += note.read_text().strip() + '\n\n'
    evidence = ' · '.join(f'[{p} evidence](work/{p}/REPORT.md)' for p in packages)
    front += f'{evidence} · [Canonical findings](FINDINGS.md)\n\n'
    body = '\n\n'.join(chapter_body(package, len(packages) > 1) for package in packages)
    (root / f'{file}.md').write_text(front + body + '\n')
