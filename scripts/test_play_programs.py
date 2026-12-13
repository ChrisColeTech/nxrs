import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from scripts import play_programs as programs


class ProgramSaves(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name).resolve()
        self.home = self.base / 'root'
        self.output = self.base / 'Game With Spaces'
        self.output.mkdir()

    def test_distinct_homes_replace_inherited_override_without_touching_real_save(self):
        info = dict(home=str(self.home), ids=['a', 'b', 'c'])
        for pid in ['a', 'b']:
            folder = self.home / 'games' / pid / 'save'
            folder.mkdir(parents=True)
            (folder / 'same').write_text(pid)
        env = dict(NXOS_SAVE='original', NXRS_DATA_DIR='wrong')
        root = programs.isolated_home(info, self.base, env)
        self.assertEqual(env, dict(NXRS_DATA_DIR=str(root)))
        self.assertTrue((root / 'games/c/save').is_dir())
        (root / 'games/a/save/same').write_text('test')
        self.assertEqual((root / 'games/b/save/same').read_text(), 'b')
        self.assertEqual((self.home / 'games/a/save/same').read_text(), 'a')

    def test_displacement_requires_both_rollback_generations_and_old_cache(self):
        before = {'Game.app/bin': 1, '.nxrs/old/rollback/bin': 2, '.nxrs/old/obj': 3}
        after = {**before, 'Game.app/bin': 4, '.nxrs/new/rollback/bin': 1}
        programs.check_displaced(before, after, Path('Game.app'), 'new')
        for path in after:
            if path.startswith('.nxrs/'):
                with self.assertRaisesRegex(ValueError, 'displaced'):
                    programs.check_displaced(before, {**after, path: 0}, Path('Game.app'), 'new')

    def test_no_links_or_overwrites(self):
        dest = self.base / 'copy'
        (self.output / 'file').write_bytes(b'x')
        programs.copy_checked(self.output, dest)
        with self.assertRaises(FileExistsError):
            programs.copy_checked(self.output, dest)
        (self.output / 'link').symlink_to(dest)
        with self.assertRaises(ValueError):
            programs.inventory(self.output)

    def test_managed_pair_preserves_migrated_state_and_absent_successor_save(self):
        info = dict(home=str(self.home), ids=['a', 'b'], managed='generation')
        files = ['games/a/save/user1/system/systemdata', 'games/b/program.ini', 'Caches/b/v1/astc.idx']
        for name in files:
            path = self.home / name
            path.parent.mkdir(parents=True)
            path.write_text(name)
        env = dict(NXOS_SAVE='wrong')
        run = programs.isolated_home(info, self.base, env)
        self.assertFalse((run / 'games/b/save').exists())
        self.assertEqual(env, dict(NXRS_DATA_DIR=str(run)))
        for name in files:
            self.assertEqual((run / name).read_text(), name)
            (run / name).write_text('changed')
            self.assertEqual((self.home / name).read_text(), name)

    def test_ordinary_mac_play_uses_both_npdm_homes_and_rejects_mixed_resources(self):
        resources = self.output / 'Contents/Resources'
        loader = self.output / 'Contents/MacOS/Game'
        rows, ids = [], {}
        for i, stem in [(0, 'Game'), (2, 'Game_p2')]:
            data = resources / (stem + '_data')
            data.mkdir(parents=True)
            (data / 'generation').write_text('new')
            ids[data] = f'{0x2000+i:016x}'
            rows.append(dict(index=i, id=ids[data], loader=stem))
        manifest = dict(application='2000', generation='new', name='Game', format=1, programs=rows)
        (resources / 'programs.json').write_text(json.dumps(manifest))
        info = programs.managed_homes(loader, dict(NXRS_DATA_DIR=str(self.home)), ids.get)
        self.assertEqual(info, dict(home=str(self.home), ids=list(ids.values())))
        (resources / 'Game_p2_data/generation').write_text('old')
        with self.assertRaises(ValueError):
            programs.managed_homes(loader, {}, ids.get)

    def test_generation_audit_invalidates_a_changed_external_object(self):
        name = self.output.name
        app = self.output / (name + '.app') / 'Contents'
        mac = app / 'MacOS'
        data = app / 'Resources' / (name + '_data')
        gen = 'a' * 32
        cache = self.output / '.nxrs' / gen / (name + '_build')
        mac.mkdir(parents=True)
        (mac / name).touch()
        (mac / (name + '_code.dylib')).touch()
        (data / 'shaders/spv').mkdir(parents=True)
        (data / 'generation').write_text(gen)
        (data / 'shaders/manifest.tsv').write_text('0123456789abcdef\tvertex\n')
        for ext in ['json', 'spv']:
            (data / 'shaders/spv' / ('0123456789abcdef.' + ext)).touch()
        (cache / 'gen').mkdir(parents=True)
        (cache / 'obj').mkdir()
        obj = cache / 'obj/main.o'
        obj.write_bytes(b'original')
        (cache / 'objects.json').write_text(json.dumps([['main.o', programs.inventory(obj)['.']['sha256']]]))
        (cache / 'resources.json').write_text('[]')
        row = dict(index=0, loader=name, code=name + '_code.dylib', data=data.name,
                   cache=cache.name, main='aa')
        for key, path in [('link', 'nxrs.link.json'), ('layout', 'gen/layout.json'),
                          ('objects', 'objects.json'), ('resources', 'resources.json'),
                          ('source', 'romfs.source')]:
            (cache / path).touch()
            row[key] = programs.inventory(cache / path)['.']['sha256']
        m = dict(generation=gen, name=name, format=1, programs=[row])
        programs.audit_generation(self.output, m, programs.inventory(self.output))
        obj.write_bytes(b'changed')
        with self.assertRaisesRegex(ValueError, 'main.o'):
            programs.audit_generation(self.output, m, programs.inventory(self.output))

    @unittest.skipUnless(sys.platform == 'darwin', 'macOS Seatbelt')
    def test_legacy_child_cannot_mutate_home_or_bundle(self):
        self.home.mkdir()
        target = self.home / 'settings'
        target.write_bytes(b'original')
        run = self.base / 'run'
        proc = subprocess.run([*programs.sandbox(self.output, self.home), '/bin/sh', '-c',
                               'touch "$1"; /bin/sh -c \'rm "$1"\' sh "$2"; touch "$3"',
                               'sh', self.output / 'writer', target, run], capture_output=True)
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertTrue(run.exists())
        self.assertFalse((self.output / 'writer').exists())
        self.assertEqual(target.read_bytes(), b'original')
