"""Mac multi-program save isolation and read-only legacy baseline.

Run snapshot once before any run. Never restore by mirroring the snapshot: it
contains player state, not a copy of the game. Verify all original paths after
the sandboxed run, including files intentionally excluded from the backup.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import sys
import unicodedata


def inventory(root):
    """Don't follow links or skip inaccessible state, including empty folders."""
    entries = {}

    def walk(path):
        attr = path.lstat()
        key = str(path.relative_to(root))
        row = dict(mode=attr.st_mode)
        if stat.S_ISREG(attr.st_mode):
            with path.open('rb') as src:
                row.update(bytes=attr.st_size, sha256=hashlib.file_digest(src, 'sha256').hexdigest())
        elif stat.S_ISDIR(attr.st_mode):
            names = set()
            for child in path.iterdir():
                name = unicodedata.normalize('NFD', child.name).casefold()
                if name in names:
                    raise ValueError(f'ambiguous name: {child}')
                names.add(name)
                walk(child)
        else:
            raise ValueError(f'link or special file: {path}')
        entries[key] = row

    try:
        root.lstat()
    except FileNotFoundError:
        return {}
    walk(root)
    return entries


def copy_checked(src, dest):
    before = inventory(src)
    if not before:
        raise FileNotFoundError(src)
    dest.parent.mkdir(parents=True, exist_ok=True)
    if src.is_dir():
        shutil.copytree(src, dest, symlinks=True)
    else:
        with dest.open('xb') as out, src.open('rb') as inp:
            shutil.copyfileobj(inp, out)
        shutil.copystat(src, dest)
    if inventory(dest) != before:
        raise ValueError(f'backup differs: {src} -> {dest}')


def managed_homes(exe, env, identify):
    """Derive the homes for ordinary play.py runs without a W0 snapshot."""
    exe = Path(exe)
    resources = exe.parent.parent / 'Resources'
    path = resources / 'programs.json'
    if not os.path.lexists(path):
        return None
    manifest = json.loads(path.read_text(encoding='utf-8'))
    base = int(manifest['application'], 16)
    name = manifest['name']
    if manifest['format'] != 1 or not base or base & 8191 or Path(name).name != name or not name:
        raise ValueError('invalid managed application')
    ids, loaders = [], []
    for row in manifest['programs']:
        index = row['index']
        stem = name if index == 0 else f'{name}_p{index}'
        data = resources / (stem + '_data')
        pid = f'{base+index:016x}'
        if not 0 <= index <= 255 or (ids and pid <= ids[-1]) or (not ids and index != 0):
            raise ValueError('invalid program order')
        if row['loader'] != stem or row['id'] != pid or identify(data) != pid:
            raise ValueError('program identity mismatch')
        if (data / 'generation').read_text() != manifest['generation']:
            raise ValueError('mixed generations')
        ids.append(pid)
        loaders.append(stem)
    if exe.name not in loaders:
        raise ValueError('unknown managed loader')
    home = env.get('NXRS_DATA_DIR') or Path.home() / 'Library/Application Support/nxrs'
    return dict(home=str(home), ids=ids)


def isolated_home(snapshot, run, env):
    """Only copies of each program's own save; preserve absent and empty saves."""
    root = run / 'home'
    root.mkdir()
    if snapshot.get('managed'):
        for pid in snapshot['ids']:
            for part in ['games', 'Caches']:
                src = Path(snapshot['home']) / part / pid
                if inventory(src):
                    copy_checked(src, root / part / pid)
        env.pop('NXOS_SAVE', None)
        env['NXRS_DATA_DIR'] = str(root.resolve())
        return root
    for pid in snapshot['ids']:
        src = Path(snapshot['home']) / 'games' / pid / 'save'
        dest = root / 'games' / pid / 'save'
        if inventory(src):
            copy_checked(src, dest)
        else:
            dest.mkdir(parents=True)
    env.pop('NXOS_SAVE', None)
    env['NXRS_DATA_DIR'] = str(root.resolve())
    return root


def state_paths(output):
    """Existing nested layout. Fail rather than guess about interrupted migrations."""
    name = output.name
    mac = output / (name + '.app') / 'Contents/MacOS'
    for suffix in ['.app.old', '.app.tmp']:
        if os.path.lexists(output / (name + suffix)):
            raise ValueError('resolve interrupted build before baseline')
    for stem, parent in [(name, mac), (name + '_p1', mac / (name + '_p1.app') / 'Contents/MacOS')]:
        data = parent / (stem + '_data')
        if os.path.lexists(data / 'save'):
            raise ValueError('in-build save: inspect before migration')
        for path in data.iterdir():
            if path.name not in ('exefs', 'romfs', 'romfs.source', 'control.nacp',
                                 'icon_AmericanEnglish.dat', 'shaders'):
                yield path
        for path in (parent / (stem + '.ini'), parent / 'mods', output / 'mods'):
            if path.exists():
                yield path


def snapshot(output, home, backup):
    ids = ['01005ea01c0fc000', '01005ea01c0fc001']
    trees = [output, *(home / 'games' / pid for pid in ids)]
    if any(backup.is_relative_to(p) for p in trees):
        raise ValueError('backup inside protected state')
    backup.mkdir(mode=0o700, parents=True)
    records = {str(p): inventory(p) for p in trees}
    for path in set(state_paths(output)):
        copy_checked(path, backup / 'legacy' / path.relative_to(output))
    for path in trees[1:]:
        if records[str(path)]:
            copy_checked(path, backup / 'homes' / path.name)
    info = dict(output=str(output), home=str(home), ids=ids, records=records)
    (backup / 'inventory.json').write_text(json.dumps(info, sort_keys=True), encoding='utf-8')
    return info


def verify(info):
    for path, before in info['records'].items():
        after = inventory(Path(path))
        if after != before:
            diff = sorted(k for k in after.keys() | before.keys() if after.get(k) != before.get(k))
            raise ValueError(f'protected tree changed: {path}: {diff[:10]}')
        print(path, len(after), 'entries,', sum(r.get('bytes', 0) for r in after.values()), 'bytes')


def audit_generation(output, manifest, records):
    """Compare the signed selection against actual objects, code and resources."""
    generation = manifest['generation']
    app = output / (output.name + '.app')
    resources = app / 'Contents/Resources'
    mac = app / 'Contents/MacOS'
    if manifest['name'] != output.name or manifest['format'] != 1:
        raise ValueError('wrong active application')

    def check(path, digest):
        if records[str(path.relative_to(output))]['sha256'] != digest:
            raise ValueError(f'fingerprint mismatch: {path}')

    expected = set()
    for row in manifest['programs']:
        stem = output.name + (f"_p{row['index']}" if row['index'] else '')
        expected.update([stem, stem + '_code.dylib'])
        if row['loader'] != stem or row['code'] != stem + '_code.dylib' or row['data'] != stem + '_data':
            raise ValueError('unexpected code or resource name')
        if Path(row['cache']).name != row['cache'] or not row['cache'].startswith(stem + '_build'):
            raise ValueError('unexpected cache family')
        cache = output / '.nxrs' / generation / row['cache']
        data = resources / row['data']
        for key, name in [('link', 'nxrs.link.json'), ('layout', 'gen/layout.json'),
                          ('objects', 'objects.json'), ('resources', 'resources.json'),
                          ('source', 'romfs.source')]:
            check(cache / name, row[key])
        for name, digest in json.loads((cache / 'objects.json').read_text()):
            check(cache / 'obj' / name, digest)
        files = json.loads((cache / 'resources.json').read_text())
        for name, digest in files:
            check(data / name, digest)
        if (data / 'generation').read_text() != generation:
            raise ValueError('stale resource generation')
        if any((data / n).exists() for n in ['save', 'romfs.source', 'pipeline-cache.bin', 'astc_bc7.pack']):
            raise ValueError('private state inside app')
        shaders = (data / 'shaders/manifest.tsv').read_text().splitlines()
        keys = {s.split('\t', 1)[0] for s in shaders if '\t' in s and not s.startswith(('#', 'key\t'))}
        if not keys:
            raise ValueError('empty shader manifest')
        for key in keys:
            for ext in ['.json', '.spv']:
                if not (data / 'shaders/spv' / (key + ext)).is_file():
                    raise ValueError(f'incomplete shader record: {key}')
        print(stem, len(files), 'resources,', len(keys), 'shader keys,', row['main'])
    if set(p.name for p in mac.iterdir()) != expected or any(app.rglob('*.app')):
        raise ValueError('unexpected code or nested app')


def check_displaced(before, after, bundle, generation):
    """Only the active app moves. Older rollback and cache paths stay pinned."""
    for path, value in before.items():
        parts = Path(path).parts
        if parts and parts[0] == bundle.name:
            path = str(Path('.nxrs', generation, 'rollback', *parts[1:]))
        if after.get(path) != value:
            raise ValueError(f'displaced inventory mismatch: {path}')


def managed_snapshot(pre, home, backup):
    """Freeze a publication against its immediate predecessor, including W0."""
    output = Path(pre['output'])
    bundle = output / (output.name + '.app')
    manifest = json.loads((bundle / 'Contents/Resources/programs.json').read_text())
    generation = manifest['generation']
    if len(generation) != 32 or not all(c in '0123456789abcdef' for c in generation):
        raise ValueError('invalid generation')
    if [row['id'] for row in manifest['programs']] != pre['ids']:
        raise ValueError('unexpected program set')
    subprocess.run(['codesign', '--verify', '--deep', '--strict', str(bundle)], check=True)
    before = pre['records'][str(output)]
    after = inventory(output)
    audit_generation(output, manifest, after)
    check_displaced(before, after, bundle, generation)
    records = {str(output): after}
    original_root = pre.get('original', pre['home'])
    for pid in pre['ids']:
        original = Path(original_root) / 'games' / pid
        records[str(original)] = inventory(original)
        if records[str(original)] != pre['records'][str(original)]:
            raise ValueError(f'original changed: {original}')
        for part in ['games', 'Caches']:
            source = home / part / pid
            records[str(source)] = inventory(source)
            if pre.get('managed') and records[str(source)] != pre['records'][str(source)]:
                raise ValueError(f'migrated state changed: {source}')
    info = dict(output=str(output), home=str(home), ids=pre['ids'], records=records,
                managed=generation, original=original_root)
    backup.mkdir(mode=0o700, parents=True)
    (backup / 'inventory.json').write_text(json.dumps(info, sort_keys=True), encoding='utf-8')
    return info


def sandbox(output, home):
    return ['/usr/bin/sandbox-exec', '-D', f'OUTPUT={output}', '-D', f'HOME_ROOT={home}',
            '-p', '(version 1)(allow default)(deny file-write* (subpath (param "OUTPUT"))'
            ' (subpath (param "HOME_ROOT")))']


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('action', choices=['snapshot', 'managed', 'verify', 'shadow-mac', 'sonic-mac'])
    parser.add_argument('backup', type=Path)
    parser.add_argument('--output', type=Path)
    parser.add_argument('--pre', type=Path)
    a = parser.parse_args()
    if a.action == 'snapshot':
        home = Path(os.environ.get('NXRS_DATA_DIR') or Path.home() / 'Library/Application Support/nxrs')
        info = snapshot(a.output.resolve(strict=True), home.resolve(), a.backup.resolve())
    elif a.action == 'managed':
        pre = json.loads((a.pre / 'inventory.json').read_text(encoding='utf-8'))
        info = managed_snapshot(pre, Path(os.environ['NXRS_DATA_DIR']).resolve(strict=True), a.backup.resolve())
    else:
        info = json.loads((a.backup / 'inventory.json').read_text(encoding='utf-8'))
    verify(info)
    if a.action in ('snapshot', 'managed', 'verify'):
        return
    output = Path(info['output'])
    exe = output / (output.name + '.app') / 'Contents/MacOS' / output.name
    env = dict(os.environ, NXRS_TEST_PROGRAM_SAVES=str(a.backup.resolve()))
    for key in ('NXOS_SAVE', 'NXRS_DATA', 'NXOS_DATA', 'NXRT_EXEFS', 'NXRS_INI',
                'NXGFX_SHADERS', 'NXGFX_CACHE', 'NXRS_CACHE_DIR'):
        env.pop(key, None)
    try:
        label = 'sxsg-after-' if info.get('managed') else 'sxsg-base-'
        subprocess.run([*sandbox(output, info.get('original', info['home'])), sys.executable, '-B',
                        str(Path(__file__).with_name('play.py')), a.action, '--exe', str(exe),
                        '--env', 'NXGFX_GPU=0', '--diag', 'render', '--label', label + a.action],
                       env=env, check=True)
    finally:
        verify(info)


if __name__ == '__main__':
    main()
