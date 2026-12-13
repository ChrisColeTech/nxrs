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


def isolated_home(snapshot, run, env):
    """Only copies of each program's own save; preserve absent and empty saves."""
    root = run / 'home'
    root.mkdir()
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


def sandbox(output, home):
    return ['/usr/bin/sandbox-exec', '-D', f'OUTPUT={output}', '-D', f'HOME_ROOT={home}',
            '-p', '(version 1)(allow default)(deny file-write* (subpath (param "OUTPUT"))'
            ' (subpath (param "HOME_ROOT")))']


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('action', choices=['snapshot', 'verify', 'shadow-mac', 'sonic-mac'])
    parser.add_argument('backup', type=Path)
    parser.add_argument('--output', type=Path)
    a = parser.parse_args()
    if a.action == 'snapshot':
        home = Path(os.environ.get('NXRS_DATA_DIR') or Path.home() / 'Library/Application Support/nxrs')
        info = snapshot(a.output.resolve(strict=True), home.resolve(), a.backup.resolve())
    else:
        info = json.loads((a.backup / 'inventory.json').read_text(encoding='utf-8'))
    verify(info)
    if a.action in ('snapshot', 'verify'):
        return
    output = Path(info['output'])
    exe = output / (output.name + '.app') / 'Contents/MacOS' / output.name
    env = dict(os.environ, NXRS_TEST_PROGRAM_SAVES=str(a.backup.resolve()))
    for key in ('NXOS_SAVE', 'NXRS_DATA', 'NXOS_DATA', 'NXRT_EXEFS', 'NXRS_INI',
                'NXGFX_SHADERS', 'NXGFX_CACHE', 'NXRS_CACHE_DIR'):
        env.pop(key, None)
    try:
        subprocess.run([*sandbox(output, info['home']), sys.executable, '-B',
                        str(Path(__file__).with_name('play.py')), a.action, '--exe', str(exe),
                        '--env', 'NXGFX_GPU=0', '--diag', 'render', '--label', 'sxsg-base-' + a.action],
                       env=env, check=True)
    finally:
        verify(info)


if __name__ == '__main__':
    main()
