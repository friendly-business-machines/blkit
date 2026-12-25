"""Check the built user site, fragment targets and copyable source blocks."""
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import unquote, urljoin, urlsplit
import json
import re
import sys
import tempfile
import unittest


class Page(HTMLParser):
    def __init__(self, path):
        super().__init__()
        self.ids = set()
        self.links = []
        self.code = []
        self.in_code = False
        self.feed(path.read_text())

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if 'id' in attrs:
            self.ids.add(attrs['id'])
        if tag == 'a' and 'href' in attrs:
            self.links.append(attrs['href'])
        if tag == 'code':
            self.in_code = True
            self.code.append('')

    def handle_data(self, data):
        if self.in_code:
            self.code[-1] += data

    def handle_endtag(self, tag):
        if tag == 'code':
            self.in_code = False


def guide_problems(source):
    page = source.read_text()
    required = ['## Policy', '## Trace', '## Run', '## Check your results',
                '## Change', '## Troubleshoot', '```toml', '```bl', '```sh', '```json']
    errors = [f'{source} missing {part}' for part in required if part not in page]
    if not errors:
        data = json.loads(page.split('```json\n', 1)[1].split('```', 1)[0])
        if len(data['cases']) < 4 or not any(c.get('invalid') for c in data['cases']):
            errors.append(f'{source} missing boundary or invalid input cases')
        for case in [*data['cases'], data['exercise']]:
            if 'input' not in case or ('result' not in case and not case.get('invalid')):
                errors.append(f'{source} incomplete input or outcome')
    return errors


def check(site, docs):
    errors = []
    pages = {'/' + p.relative_to(site).as_posix(): Page(p)
             for p in site.rglob('*.html')}
    if '/index.html' not in pages:
        errors.append('Missing built home page')
    for path, page in pages.items():
        if path == '/404.html':
            continue
        for link in page.links:
            url = urlsplit(urljoin(path, link))
            if url.scheme or url.netloc:
                continue
            target = unquote(url.path)
            if target.endswith('/'):
                target += 'index.html'
            if target not in pages:
                if not (site / target.lstrip('/')).is_file():
                    errors.append(f'{path} links to missing {target}')
            elif url.fragment and unquote(url.fragment) not in pages[target].ids:
                errors.append(f'{path} links to missing {target}#{url.fragment}')
    for source in docs.rglob('*.md'):
        if source.parent.name == 'examples' and source.name != 'index.md':
            errors.extend(guide_problems(source))
        relative = source.relative_to(docs).with_suffix('')
        target = '/' + (relative if source.stem == 'index' else relative / 'index').as_posix() + '.html'
        if target not in pages:
            errors.append(f'{source} missing from site')
            continue
        for code in re.findall(r'^```[^\n]*\n(.*?)^```', source.read_text(), re.M | re.S):
            if code.strip() not in [c.strip() for c in pages[target].code]:
                errors.append(f'{source} changed code block {code[:50]!r}')
    return errors


class SiteTests(unittest.TestCase):
    def test_incomplete_guide(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / 'example.md'
            path.write_text('# Guide')
            self.assertTrue(any('missing ```bl' in x for x in guide_problems(path)))

    def test_broken_link_and_anchor(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            index = root / 'index.html'
            index.write_text('<a href="lost/">link</a><a href="#lost">fragment</a>')
            self.assertEqual(len(check(root, root)), 2)
            index.write_text('<a id="ok" href="#ok">fragment</a>')
            self.assertEqual(check(root, root), [])


if __name__ == '__main__':
    if '--test' in sys.argv:
        unittest.main(argv=sys.argv[:1])
    else:
        problems = check(Path('site'), Path('docs/users'))
        if problems:
            sys.exit('\n'.join(problems))
