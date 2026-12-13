"""Seconds-fast checks of play.py / play_report.py (no game, no GPU): py -m unittest scripts.test_play"""
import json
import struct
import sys
import tempfile
import unittest
import zlib
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import play  # noqa: E402
import play_device  # noqa: E402
import play_events  # noqa: E402
import play_report  # noqa: E402
import play_sim  # noqa: E402
import play_route  # noqa: E402


def png(path, w, h, rgb, sub_filter=False):
    """An RGB PNG of one colour (`sub_filter`: rows written with PNG filter 1, as other encoders do)."""
    if sub_filter:
        row = bytes(rgb) + bytes(3 * (w - 1))  # Sub: every texel after the first is a zero difference
        raw = b''.join(b'\1' + row for _ in range(h))
    else:
        raw = b''.join(b'\0' + bytes(rgb) * w for _ in range(h))
    chunk = lambda t, d: struct.pack('>I', len(d)) + t + d + struct.pack('>I', zlib.crc32(t + d))
    path.write_bytes(b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', w, h, 8, 2, 0, 0, 0))
                     + chunk(b'IDAT', zlib.compress(raw)) + chunk(b'IEND', b''))


def png_box(path, w, h, bg, box=None, fg=None):
    """An RGB PNG of colour bg with the pixel box (x0, y0, x1, y1) in colour fg (a HUD element over a scene)."""
    rows = []
    for y in range(h):
        row = bytearray(bytes(bg) * w)
        if box and box[1] <= y < box[3]:
            row[3 * box[0]:3 * box[2]] = bytes(fg) * (box[2] - box[0])
        rows.append(b'\0' + bytes(row))
    chunk = lambda t, d: struct.pack('>I', len(d)) + t + d + struct.pack('>I', zlib.crc32(t + d))
    path.write_bytes(b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', w, h, 8, 2, 0, 0, 0))
                     + chunk(b'IDAT', zlib.compress(b''.join(rows))) + chunk(b'IEND', b''))


LOG = '''\
[   1.00] [vk] replay up to frame 60, per frame: 1.0 draws (0.0 skipped: no shader 0, no pipeline 0, no target 0 in all), x; dropped work 0
[   2.00] [vk] replay up to frame 120, per frame: 1.0 draws (0.0 skipped: no shader 0, no pipeline 10, no target 5 in all), x; dropped work 0
[   3.00] [vk] replay up to frame 180, per frame: 1.0 draws (0.0 skipped: no shader 0, no pipeline 20, no target 10 in all), x; dropped work 0
[   4.00] [vk] replay up to frame 240, per frame: 1.0 draws (0.0 skipped: no shader 0, no pipeline 30, no target 60 in all), x; dropped work 0
[   4.10] [vk] texture ID 7 (target 4) at frame 230: nothing is registered there: a zero stand-in is bound
[   4.20] [vk] texture pool: 1 slot(s) of an image that goes now name the zero stand-in (NXGFX_SCRUB_SLOTS=0 off)
[   4.30] [RED] a draw with no render target bound (1 colour slots, 1 with a texture, depth set): skipped
[   4.40] [vk] translate (parallel), over the last 600 frames: 3 streams; 2 segments translated again; the gate asked 9 times, 1 segments gave up; asked at
[   4.50] [vk] pools: x; CPU writes held back a frame: 0.50 MB under in-flight write-backs (1.0 syncs), 0.00 MB past the upload budget; y
[   4.60] [vk] fault capture 1: stand-in: texture ID 7 at present 241: f.png (8x8)
[   4.70] [vk] screenshot: present 241 (8x8) written to C:\\run\\01-race.png (1.0 ms)
[  20.00] [RED] lazy write-back: page 0x1000 dropped
'''


class Events(unittest.TestCase):
    def test_kinds_times_and_screenshot_present(self):
        ev, shots = play_events.parse(LOG.splitlines())
        ev = [e for e in ev if e[2]]  # quiet periods (count 0) are kept for the steady rates
        kinds = [e[1] for e in ev]
        self.assertEqual(kinds, ['skip-no-pipeline', 'skip-no-target', 'skip-no-pipeline', 'skip-no-target',
                                 'skip-no-pipeline', 'skip-no-target', 'stand-in', 'no-target', 'gate',
                                 'held-back-frame', 'capture', 'red'])
        stand_in = ev[6]
        self.assertEqual((stand_in[0], stand_in[3]), (4.1, 230))
        self.assertIn('(target 4 = 2D array)', stand_in[4])
        self.assertEqual(ev[8][2], 3)  # gave up + translated again
        self.assertEqual(ev[9][2], 512)  # KB held back
        self.assertEqual(shots, {'01-race.png': (4.7, 241)})

    def test_steady_skips_are_background_and_spikes_are_near(self):
        ev, _ = play_events.parse(LOG.splitlines())
        s = play_events.summary(ev, (3.5, 10))
        self.assertEqual((s['skip-no-target']['total'], s['skip-no-target']['in_window']), (60, 50))
        self.assertEqual((s['skip-no-target']['steady'], s['skip-no-target']['peak']), (5, 50))
        saved = play_events.NEAR_BEFORE
        play_events.NEAR_BEFORE = 1.0  # the shot's second only: the log's first periods have no baseline yet
        self.addCleanup(setattr, play_events, 'NEAR_BEFORE', saved)
        near = dict((k, n) for k, n, _ in play_events.near(ev, 4.7))
        # the steady 10 pipelines a period are background; the 50-draw no-target spike is news
        self.assertNotIn('skip-no-pipeline', near)
        self.assertEqual((near['skip-no-target'], near['stand-in'], near['no-target']), (50, 1, 1))
        self.assertNotIn('red', near)

    def test_object_resolution_counters_are_periodic(self):
        # docs/46 F3: the engine's per-frame object-resolution line, its totals turned into per-period counts
        log = ('[   1.00] [vk] object resolution up to frame 60, per frame: 1.0 draws with no render target, 0.5 '
               'record misses, 2.0 TextureCompare misses, 0.0 other proc misses, 1.0 ambiguous descriptor matches '
               '(60 / 30 / 120 / 0 / 60 in all)\n'
               '[   2.00] [vk] object resolution up to frame 120, per frame: 1.0 draws with no render target, 0.0 '
               'record misses, 2.0 TextureCompare misses, 0.0 other proc misses, 0.0 ambiguous descriptor matches '
               '(120 / 30 / 240 / 0 / 60 in all)\n')
        ev, _ = play_events.parse(log.splitlines())
        got = {(e[0], e[1]): e[2] for e in ev}
        self.assertEqual(got[(1.0, 'no-target-draws')], 60)
        self.assertEqual(got[(2.0, 'no-target-draws')], 60)
        self.assertEqual(got[(2.0, 'record-miss')], 0)
        self.assertEqual(got[(2.0, 'compare-miss')], 120)
        self.assertEqual(got[(2.0, 'desc-ambiguous')], 0)
        s = play_events.summary(ev, None)
        self.assertEqual(s['compare-miss']['total'], 240)
        self.assertNotIn('proc-miss', s)  # never moved: quiet periods only


LOG3DS = '''\
[front    1.00] 3ds totals up to frame 60: gap answers 4, interpreted blocks 0, guest faults 0, draws missing a stage 10 (in all)
[front    1.50] 3ds gap: cecd:u: the service is not served (a fault word: abort)
[front    2.00] 3ds totals up to frame 120: gap answers 9, interpreted blocks 3, guest faults 0, draws missing a stage 40 (in all)
[front    2.10] 3ds guest fault: 2 new, 2 in all (last at 0x1234)
[front    2.20] 3ds screenshot: present 125 (400x480) written to C:\\run\\02-title.png
[front    2.25] 3ds fault captures to C:\\run\\faults (NXGFX_FAULT_SHOTS)
[front    2.30] 3ds fault capture 1: 3ds gap: cecd:u at present 126: C:\\run\\faults\\fault-01-p126.png (400x480)
'''


class Events3ds(unittest.TestCase):
    def test_3ds_feed_kinds_and_screenshot(self):
        ev, shots = play_events.parse(LOG3DS.splitlines())
        got = [(e[0], e[1], e[2]) for e in ev]
        self.assertEqual(got, [(1.5, 'gap', 1), (2.0, 'gap-answers', 5), (2.0, 'interp', 3),
                               (2.0, 'missing-stage', 30), (2.1, 'fault', 1), (2.3, 'capture', 1)])
        self.assertEqual(shots, {'02-title.png': (2.2, 125)})
        s = play_events.summary(ev, (0, 10))
        self.assertEqual((s['missing-stage']['total'], s['gap']['total']), (30, 1))


class AB(unittest.TestCase):
    def test_serial_and_lanes_side_by_side(self):
        with tempfile.TemporaryDirectory() as d:
            runs = [Path(d) / 's', Path(d) / 'l']
            for f, n in zip(runs, (0, 7)):
                f.mkdir()
                kinds = {'gate': dict(total=n, in_window=n)} if n else {}
                (f / 'report.json').write_text(json.dumps(dict(
                    outcome='completed', off_route=[], metrics=dict(fps_mean=30.0),
                    anomalies=dict(kinds=kinds), route=[dict(shot='01-a.png', hist=0.05 * (n > 0))])))
            text = play.ab_report('t', runs)
            self.assertIn('| gate (run / window) | - | 7 / 7 |', text)
            self.assertIn('| route `01-a.png` | 0.0 | 0.05 |', text)
            self.assertTrue((runs[1] / 'ab.md').exists())


class Route(unittest.TestCase):
    def setUp(self):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        self.f = Path(d.name)
        self.saved = play_route.CHECKPOINTS
        play_route.CHECKPOINTS = self.f / 'checkpoints.json'
        self.addCleanup(setattr, play_route, 'CHECKPOINTS', self.saved)

    def test_filtered_and_plain_rows_decode_the_same(self):
        png(self.f / 'a.png', 40, 4, (200, 30, 90))
        png(self.f / 'b.png', 40, 4, (200, 30, 90), sub_filter=True)
        self.assertEqual(play_route.decode(self.f / 'a.png')[3], play_route.decode(self.f / 'b.png')[3])
        self.assertEqual(play_route.distance(play_route.signature(self.f / 'a.png'),
                                             play_route.signature(self.f / 'b.png')), (0.0, 0.0))

    def test_reference_then_off_route_report(self):
        good, bad = self.f / 'good', self.f / 'bad'
        for run, colour in ((good, (40, 160, 40)), (bad, (90, 60, 30))):
            run.mkdir()
            png(run / '01-house.png', 64, 36, colour)
            png(run / '02-other.png', 64, 36, colour)
        self.assertEqual(play_route.record(good, 't', {'house': 'in the house'}), ['house'])
        self.assertFalse(play_route.check(good, 't', {'house': 'x'}, [good / '01-house.png'])[0]['off'])
        (bad / 'run.json').write_text(json.dumps(dict(scenario='t', exe='g.exe', window=[1, 3], fps=60,
                                                      checks={'house': 'in the house'})))
        (bad / 'metrics-1.csv').write_text('#seconds,frames,fps,cpu_percent,private_mb,xmon\n2.0,60,60,1,5,0\n')
        (bad / 'result.json').write_text(json.dumps(dict(outcome='completed', exit_code=0)))
        saved = play_report.sheets
        play_report.sheets = lambda folder, shots: []  # no PowerShell: the sheet has its own test
        self.addCleanup(setattr, play_report, 'sheets', saved)
        text = play_report.write(bad)
        self.assertIn('# t: completed - OFF-ROUTE', text)
        self.assertIn('**INVALID (off route)** FPS', text)
        self.assertEqual(json.loads((bad / 'report.json').read_text())['off_route'], ['01-house.png'])

    def test_a_routed_scenario_is_held_to_its_routes_references(self):
        # `route = "t"`: t-fps drives t's route with extra control steps; its checks and references are t's
        scenarios = {'t': dict(steps=['wait 1'], checks={'house': 'in the house'}),
                     't-fps': dict(steps=['wait 1', 'fps 30'], route='t')}
        self.assertEqual(play.with_route(scenarios, 't-fps')['checks'], {'house': 'in the house'})
        self.assertEqual(play.with_route(scenarios, 't'), scenarios['t'])
        self.assertNotIn('checks', scenarios['t-fps'], 'the table itself is not changed')
        for bad in (dict(steps=[], route='nowhere'), dict(steps=[], route='t-fps'),
                    dict(steps=[], route='t', checks={'house': 'its own'})):
            with self.assertRaises(SystemExit):
                play.with_route(dict(scenarios, x=bad), 'x')
        with self.assertRaises(SystemExit):  # its references are t's: a run of it is never the reference
            (self.f / 'run.json').write_text(json.dumps(dict(scenario='t-fps')))
            play.checkpoint(self.f, scenarios)
        # the report of a t-fps run compares its shots with t's references
        good, run = self.f / 'good', self.f / 'run'
        for folder, colour in ((good, (40, 160, 40)), (run, (90, 60, 30))):
            folder.mkdir()
            png(folder / '01-house.png', 64, 36, colour)
        play_route.record(good, 't', {'house': 'in the house'})
        meta = dict(scenario='t-fps', route='t', exe='g.exe', window=[1, 3], fps=60, checks={'house': 'in the house'})
        self.assertEqual(play_report.route_scenario(meta), 't')
        self.assertEqual(play_report.route_scenario(dict(scenario='t')), 't')
        (run / 'run.json').write_text(json.dumps(meta))
        (run / 'metrics-1.csv').write_text('#seconds,frames,fps,cpu_percent,private_mb,xmon\n2.0,60,60,1,5,0\n')
        (run / 'result.json').write_text(json.dumps(dict(outcome='completed', exit_code=0)))
        saved = play_report.sheets
        play_report.sheets = lambda folder, shots: []
        self.addCleanup(setattr, play_report, 'sheets', saved)
        self.assertIn('# t-fps: completed - OFF-ROUTE', play_report.write(run))
        png(run / '01-house.png', 64, 36, (40, 160, 40))
        self.assertNotIn('OFF-ROUTE', play_report.write(run).splitlines()[0])

    def test_region_check_follows_the_hud_not_the_scene(self):
        # a 100x50 frame; the HUD region is the box [0.1, 0.1, 0.3, 0.5] = pixels (10, 5)-(30, 25)
        check = {'race': {'about': 'in the race', 'regions': {'hud': [0.1, 0.1, 0.3, 0.5, 0.6]}}}
        hud, white = (10, 5, 30, 25), (250, 250, 250)
        runs = {n: self.f / n for n in ('ref', 'elsewhere', 'bleed', 'menu')}
        for r in runs.values():
            r.mkdir()
        png_box(runs['ref'] / '05-race.png', 100, 50, (40, 160, 40), hud, white)  # green track
        png_box(runs['elsewhere'] / '05-race.png', 100, 50, (200, 120, 60), hud, white)  # sand: another spot
        png_box(runs['bleed'] / '05-race.png', 100, 50, (200, 120, 60), (10, 5, 30, 20), white)  # 3/4 of the HUD
        png_box(runs['menu'] / '05-race.png', 100, 50, (200, 120, 60))  # no HUD at all
        self.assertEqual(play_route.record(runs['ref'], 't', check), ['race'])
        got = {n: play_route.check(r, 't', check, [r / '05-race.png'])[0] for n, r in runs.items()}
        self.assertEqual(got['elsewhere']['regions'], {'hud': (1.0, 0.6)})
        self.assertFalse(got['elsewhere']['off'])
        # the whole-frame histogram would call the other spot off route
        sig = play_route.signature(runs['elsewhere'] / '05-race.png')
        self.assertGreater(play_route.distance(sig, play_route.load()['t']['race'])[0], play_route.OFF_ROUTE_HIST)
        self.assertFalse(got['bleed']['off'])
        self.assertEqual(got['bleed']['regions']['hud'][0], 0.67)
        self.assertTrue(got['menu']['off'])
        self.assertEqual(play_route.describe(got['menu']), 'hud 0.0 (min 0.6)')

    def test_region_check_needs_a_reference_with_regions(self):
        png_box(self.f / '05-race.png', 100, 50, (40, 160, 40))
        play_route.record(self.f, 't', {'race': 'whole frame'})
        got = play_route.check(self.f, 't', {'race': {'about': 'x', 'regions': 'kart-hud'}}, [self.f / '05-race.png'])
        self.assertIsNone(got[0]['off'])
        self.assertIn('record it again', got[0]['why'])

    def test_bad_region_specs_are_refused(self):
        with self.assertRaises(ValueError):
            play_route.spec({'regions': 'no-such-set'})
        with self.assertRaises(ValueError):
            play_route.spec({'regions': {'hud': [0.5, 0.1, 0.3, 0.5, 0.6]}})  # x1 before x0


class Steps(unittest.TestCase):
    def test_long_wait_uses_actual_frame_progress_and_short_settle_stays_timed(self):
        from unittest.mock import Mock
        with tempfile.TemporaryDirectory() as d:
            run = play.Run(Path(d), None, [], 10, 10, present_waits=True)
            self.addCleanup(run.events.close)
            run.done = Mock()
            run.done.wait.return_value = False
            run.ctl = Mock(side_effect=[None, 'frame 21\n', 'frame 260\n', 'frame 261\n'])
            self.assertFalse(run.settle(4))
            self.assertEqual(run.ctl.call_count, 4)
            self.assertFalse(run.settle(.2))
            run.done.wait.assert_called_with(.2)
            self.assertEqual(json.loads((Path(d) / 'steps.jsonl').read_text())['wait_for_frame'], 261)

    def test_wait_and_repeat(self):
        self.assertEqual(play.expand(['press A ; 4 * 3', 'shot boot', 'wait 2']),
                         [('press A', 4.0)] * 3 + [('shot boot', 0.0), ('wait 2', 0.0)])
        with self.assertRaises(ValueError):
            play.expand(['  '])

    def test_every_scenario_parses_and_names_real_inputs(self):
        for name, sc in play.load_scenarios().items():
            with self.subTest(name):
                self.assertTrue(sc['title'] and sc['seconds'] > 0)
                for step, _ in play.expand(sc['steps']):
                    if step.startswith('replay '):
                        self.assertTrue((play.INPUTS / step[7:]).is_file(), step)
                lo, hi = sc['window']
                self.assertLess(lo, hi)
                self.assertLessEqual(hi, sc['seconds'])
                # route checks name shots the steps take (as play.py names their files)
                shots = {play.shot_file(step[5:]) for step, _ in play.expand(sc['steps']) if step.startswith('shot ')}
                self.assertLessEqual(set(sc.get('checks', {})), shots)
                for value in sc.get('checks', {}).values():
                    play_route.spec(value)  # every check is a valid whole-frame or region check


class Device(unittest.TestCase):
    def test_input_requires_isolation_and_complete_timed_pad_sequence(self):
        route = '5:shot,10:Right+A:8,20:end'
        log = ('fs: save: -> /app/tmp/nxrs-route-42/user1 (transactional save)\n'
               'test route: present 11 (target 10) Pad(16385, [0, 0, 0, 0])\n'
               'test route: present 18 (target 18) Pad(0, [0, 0, 0, 0])\n')
        self.assertEqual(play_device.input_errors(log, route), [])
        for bad in (log.replace('tmp/nxrs-route-42', 'Documents/save'),
                    log + 'controllers: NXRS_KEYS: 155 steps in 3 parts',
                    log.replace('present 18', 'present 20'),
                    log.replace('16385', '16384'), log.rsplit('test route:', 1)[0]):
            self.assertTrue(play_device.input_errors(bad, route))

    def test_loading_variant_preserves_course_inputs_and_shots(self):
        import tomllib
        with Path(__file__).with_name('scenarios.toml').open('rb') as f:
            scenario = tomllib.load(f)['nsmbu']

        def course(cfg):
            start = cfg['checks']['course']
            return [(int(at) - start, action) for step in cfg['route'].split(',')
                    for at, action in [step.split(':', 1)] if int(at) >= start]

        for variant in ('device_load', 'device_menu'):
            self.assertEqual(course(scenario['device']), course(scenario[variant]))

    def test_only_whole_playback_periods_count_and_missing_period_invalidates(self):
        def row(n):
            return (f'[os {n * 2.5}] audren cadence: present {n * 100} appended {n * 400} '
                    f'(last 400: FIFO 0, empty {n}), source {n * 96000} taken {n * 95000} '
                    f'queued {n * 1000} played {n * 120000} slowed 0 dry 0 callbacks 10 '
                    f'device_us {n * 2500000} callback_us 500 over_budget 0 late_arrivals 0 timestamp_gaps 0\n')
        a = play_device.audio(''.join(row(n) for n in range(5)), 99, 399)
        self.assertEqual(a['blocks_per_second'], 160)
        self.assertEqual(a['taken_per_second'], 38000)
        self.assertEqual(a['queued'], [1000, 3000])
        self.assertEqual(a['empty'], 5)
        self.assertEqual(a['delta']['played'], 240000)
        self.assertEqual(a['consumption'], 'derived from queue')
        start = row(1).replace('played ', 'discarded 0 played ')
        end = row(2).replace('played ', 'discarded 100 played ').replace('taken 190000', 'taken 189900')
        counted = play_device.audio(start + end, 0, 400)
        self.assertEqual(counted['consumption'], 'read cursor')
        self.assertEqual(counted['delta']['discarded'], 100)
        self.assertEqual(counted['delta']['taken'], 94900)
        phases = start.replace('played ', 'prime_frames 256 dry_frames 0 recovery_frames 0 played ')
        resumed = end.replace('played ', 'prime_frames 256 dry_frames 72 recovery_frames 72 played ')
        self.assertEqual(play_device.audio(phases + resumed, 0, 400)['delta']['dry_frames'], 72)
        self.assertIn('error', play_device.audio(start + resumed, 0, 400))
        short = end.replace('source 192000', 'source 191999').replace('taken 189900', 'taken 189899')
        self.assertIn('error', play_device.audio(start + short, 0, 400))
        def device_row(row, frames, callbacks):
            return (row.replace('callbacks 10', f'callbacks {callbacks}').rstrip() +
                    f' device_frames {frames} route_starts 1 device_hz 44100\n')
        first = device_row(phases, 110250, 200)
        last = device_row(resumed, 220500, 401)
        self.assertEqual(play_device.audio(first + last, 0, 400)['device_hz'], 44100)
        for bad in (last.replace('route_starts 1', 'route_starts 2'),
                    last.replace('44100', '48000'), last.replace('220500', '220499'),
                    last.replace('callbacks 401', 'callbacks 200'), resumed):
            self.assertIn('error', play_device.audio(first + bad, 0, 400))
        self.assertIn('error', play_device.audio(start + end.replace('189900', '190000'), 0, 400))
        self.assertIn('error', play_device.audio(start + row(2), 0, 400))
        self.assertIn('error', play_device.audio(row(1) + row(3), 0, 400))
        self.assertIn('error', play_device.audio(row(1) + row(2).replace('[os 5.0]', '[os 2.4]') + row(3), 0, 400))
        self.assertIn('error', play_device.audio(row(1) + row(2).replace('present 200', 'present 99'), 0, 400))
        self.assertIsNone(play_device.audio(row(1), 0, 400))

    def test_present_boundaries_exclude_prior_interval_and_reject_gaps(self):
        data = [dict({'#present': p}, guest_s=t, frame_ms=dt, gpu_ms=3, replay_ms=1,
                     prep_ms=1, descriptor_ms=1, acquire_wait_ms=0, draws=30, draws_skipped=0)
                for p, t, dt in [(100, 1, 999), (101, 1.01, 10), (102, 1.05, 40)]]
        window = play_device.window(data, 100, 102)
        self.assertEqual((window['present_hz'], window['frame_ms']['max'], window['over_33']), (40, 40, 1))
        for bad in [data[1:], data[::2], data + data[-1:], data[::-1]]:
            with self.assertRaises(ValueError):
                play_device.window(bad, 100, 102)
        data[2]['guest_s'] = 1.2
        with self.assertRaises(ValueError):
            play_device.window(data, 100, 102)

    def test_old_capture_without_current_shot_log_is_not_a_window(self):
        with tempfile.TemporaryDirectory() as d:
            folder = Path(d)
            (folder / 'captures').mkdir()
            png(folder / 'captures/route-10.png', 16, 16, [255, 0, 0])
            (folder / 'run.log').write_text('exit: device test route completed\n')
            sc = dict(checks={'course': 'course'}, device=dict(route='10:shot,11:end', checks={'course': 10}))
            result = play_device.report(folder, 't', sc)
            self.assertIn('missing capture', result['errors'])
            self.assertNotIn('window', result)


class Report(unittest.TestCase):
    def setUp(self):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        self.f = Path(d.name)
        (self.f / 'run.json').write_text(json.dumps(dict(scenario='t', exe='g.exe', window=[2, 4], fps=60)))

    def test_empty_course_window_never_reports_intro(self):
        (self.f / 'metrics-1.csv').write_text(
            '#seconds,frames,fps,cpu_percent,private_mb\n1.0,60,60,100,500\n')
        self.assertNotIn('fps_mean', play_report.metrics(self.f, [2, 4]))

    def test_metrics_log_and_failure(self):
        (self.f / 'metrics-1.csv').write_text(
            '#seconds,frames,fps,cpu_percent,private_mb,xmon,draws_skipped,wait_sync\n'
            '1.0,10,10,100,500,0,0,3\n3.0,70,60,100,600,0,2,1\n4.0,100,30,100,700,0,1,0\n')
        (self.f / 'run.log').write_text(
            '[   1.00] [RED] lazy write-back: page 0x1000 dropped\n'
            '[   2.00] [RED] lazy write-back: page 0x2000 dropped\n'
            '[   3.00] [vk] pacing: 30.00 FPS | p95 40.00 p99 90.00 max 120.00 ms | >16.67 1\n'
            '[   4.00] [vk] VK_ERROR_DEVICE_LOST at submit\n')
        (self.f / 'result.json').write_text(json.dumps(dict(outcome='exited', exit_code=71, seconds=5,
                                                            steps_done=1, steps=3)))
        text = play_report.write(self.f)
        r = json.loads((self.f / 'report.json').read_text())
        self.assertEqual(r['exit_meaning'], 'GPU device lost (exit 71)')
        self.assertEqual(r['metrics']['fps_mean'], 45.0)
        self.assertEqual((r["metrics"]["memory_mb_start"], r["metrics"]["memory_mb_end"]), (600, 700))
        self.assertEqual(r['metrics']['counters_of_note'], {'draws_skipped': 3})
        self.assertEqual((r['log']['red_kinds'], r['log']['red_lines']), (1, 2))
        self.assertEqual(r['log']['pacing_worst']['max_ms'], 120.0)
        self.assertIn('DEVICE_LOST', ' '.join(r['log']['fault_lines']))
        self.assertIn('log_tail', r['log'])
        self.assertIn('# t: exited', text)

    def test_contact_sheet_holds_every_screenshot(self):
        for i, colour in enumerate([(255, 0, 0), (0, 0, 255)], 1):
            png(self.f / ('%02d-shot.png' % i), 64, 36, colour)
        (self.f / 'steps.jsonl').write_text(json.dumps(dict(t=12.0, ctl='fullres %s' % (self.f / '01-shot.png'))) + '\n')
        (self.f / 'result.json').write_text(json.dumps(dict(outcome='completed', exit_code=0)))
        play_report.write(self.f)
        r = json.loads((self.f / 'report.json').read_text())
        self.assertEqual(r['sheets'], ['sheet-1.png'])
        self.assertEqual(r['screenshots'], ['01-shot.png', '02-shot.png'])
        head = (self.f / 'sheet-1.png').read_bytes()[:24]
        self.assertEqual(struct.unpack('>II', head[16:24]), (2 * play_report.CELL_W, 270 + 26))


class Harness(unittest.TestCase):
    def test_a_game_ends_with_a_killed_harness(self):
        # a stand-in harness binds a stand-in game to itself, then is killed the hard way (no finally, no cleanup)
        import subprocess, time
        code = ('import subprocess, sys, time; sys.path.insert(0, %r); import play; '
                'g = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(60)"]); '
                'job = play.bind_to_harness(g.pid); print(g.pid, job is not None, flush=True); time.sleep(60)'
                % str(Path(play.__file__).parent))
        harness = subprocess.Popen([sys.executable, '-c', code], stdout=subprocess.PIPE, text=True)
        pid, bound = harness.stdout.readline().split()
        self.assertEqual(bound, 'True')
        self.assertIsNone(play.exit_code(int(pid)))
        harness.kill()  # TerminateProcess of the harness alone (taskkill /T would take the game's tree too)
        harness.wait(10)
        for _ in range(50):
            if play.exit_code(int(pid)) is not None:
                break
            time.sleep(.1)
        self.assertIsNotNone(play.exit_code(int(pid)), 'the game outlived its harness')


class Saves(unittest.TestCase):
    """Which folder a run's save is a copy of (SAVE-HOME: on macOS the engine keeps the save per user)."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.d = Path(self.tmp.name)
        self.exe = self.d / 'build' / 'Game.app' / 'Contents' / 'MacOS' / 'Game'
        self.data = self.exe.parent / 'Game_data'
        (self.data / 'exefs').mkdir(parents=True)
        # main.npdm: META, the ACI0 offset at 0x70, the program id at ACI0 + 0x10
        npdm = bytearray(0x80)
        npdm[:4] = b'META'
        npdm[0x70:0x74] = struct.pack('<I', 0x80)
        (self.data / 'exefs' / 'main.npdm').write_bytes(
            bytes(npdm) + b'ACI0' + bytes(12) + struct.pack('<Q', 0x0100EA80032EA000))
        self.env = {'NXRS_DATA_DIR': str(self.d / 'home'), 'HOME': str(self.d / 'user')}
        self.home = self.d / 'home' / 'games' / '0100ea80032ea000' / 'save'

    def tearDown(self):
        self.tmp.cleanup()

    def save(self, folder, text):
        (folder / 'user1').mkdir(parents=True)
        (folder / 'user1' / 'progress').write_text(text)

    def test_the_program_id_is_the_npdms(self):
        self.assertEqual(play.program_id(self.data), '0100ea80032ea000')
        self.assertIsNone(play.program_id(self.d / 'none_data'))
        (self.data / 'exefs' / 'main.npdm').write_bytes(b'METAshort')
        self.assertIsNone(play.program_id(self.data))

    def test_windows_and_linux_copy_the_builds_save(self):
        self.save(self.home, 'home')
        self.assertEqual(play.real_save(self.exe, self.env, macos=False), self.data / 'save')

    def test_macos_copies_the_per_user_save(self):
        # nothing anywhere: the per-user place (a run then starts from an empty save)
        self.assertEqual(play.real_save(self.exe, self.env, macos=True), self.home)
        # a save only in the build (the engine has not moved it out yet): that one, as the engine would use it
        self.save(self.data / 'save', 'build')
        self.assertEqual(play.real_save(self.exe, self.env, macos=True), self.data / 'save')
        # folders without a file in the per-user place do not count
        (self.home / 'user1').mkdir(parents=True)
        self.assertEqual(play.real_save(self.exe, self.env, macos=True), self.data / 'save')
        # both: the per-user one, the one the engine plays on
        (self.home / 'user1' / 'progress').write_text('home')
        self.assertEqual(play.real_save(self.exe, self.env, macos=True), self.home)

    def test_macos_default_home_and_no_id(self):
        env = {'HOME': str(self.d / 'user')}
        self.assertEqual(play.real_save(self.exe, env, macos=True),
                         self.d / 'user' / 'Library' / 'Application Support' / 'nxrs' / 'games' / '0100ea80032ea000'
                         / 'save')
        self.assertEqual(play.real_save(self.exe, {}, macos=True), self.data / 'save')  # no home at all
        (self.data / 'exefs' / 'main.npdm').unlink()
        self.assertEqual(play.real_save(self.exe, self.env, macos=True), self.data / 'save')  # no program id

    def test_a_run_gets_a_copy_and_the_real_save_is_not_written(self):
        self.save(self.home, 'real progress')
        run = self.d / 'run'
        run.mkdir()
        mine = play.copy_save(play.real_save(self.exe, self.env, macos=True), run)
        self.assertEqual(mine, run / 'save')
        self.assertEqual((mine / 'user1' / 'progress').read_text(), 'real progress')
        (mine / 'user1' / 'progress').write_text('what the run did')
        (mine / 'user1' / 'new').write_text('x')
        self.assertEqual((self.home / 'user1' / 'progress').read_text(), 'real progress')
        self.assertEqual([p.name for p in (self.home / 'user1').iterdir()], ['progress'])
        # no real save at all: the run starts on an empty folder of its own
        other = self.d / 'run2'
        other.mkdir()
        self.assertEqual(list(play.copy_save(self.d / 'nowhere', other).iterdir()), [])


class IosSimulator(unittest.TestCase):
    """play_sim.py: the pieces of the simulator mode that need no simulator."""

    def test_the_games_variables_go_to_simctl_as_child_variables(self):
        env = {'NXRS_METRICS': '/run', 'NXGFX_BC': 'decode', 'NXOS_SWKBD': 'auto', 'PATH': '/usr/bin', 'HOME': '/h'}
        self.assertEqual(play_sim.child_env(env), {
            'SIMCTL_CHILD_NXRS_METRICS': '/run', 'SIMCTL_CHILD_NXGFX_BC': 'decode',
            'SIMCTL_CHILD_NXOS_SWKBD': 'auto',
            'SIMCTL_CHILD_NXRS_IOS_STDERR': '1',  # the log comes back on simctl's output
        })

    def test_the_apps_pid_is_read_from_the_simulators_launchctl_list(self):
        listing = ('PID\tStatus\tLabel\n'
                   '-\t0\tcom.apple.springboard.services\n'
                   '97530\t0\tUIKitApplication:com.nxrs.probe[14b5][rb-legacy]\n'
                   '-\t0\tUIKitApplication:com.nxrs.t0100ea80032ea000[aa11][rb-legacy]\n'
                   '412\t0\tUIKitApplication:com.nxrs.probe2[1][rb-legacy]\n')
        self.assertEqual(play_sim.pid_in(listing, 'com.nxrs.probe'), 97530)
        self.assertEqual(play_sim.pid_in(listing, 'com.nxrs.probe2'), 412)
        self.assertIsNone(play_sim.pid_in(listing, 'com.nxrs.t0100ea80032ea000'))  # listed, not running
        self.assertIsNone(play_sim.pid_in(listing, 'com.nxrs.other'))
        self.assertIsNone(play_sim.pid_in('', 'com.nxrs.probe'))

    def test_only_a_simulator_builds_app_folder_is_taken(self):
        with tempfile.TemporaryDirectory() as d:
            d = Path(d)
            plist = ('<plist><dict><key>CFBundleSupportedPlatforms</key><array><string>%s</string></array>'
                     '</dict></plist>')
            sim = d / 'Game.app'
            sim.mkdir()
            (sim / 'Info.plist').write_text(plist % 'iPhoneSimulator')
            self.assertEqual(play_sim.check_app(sim), sim)
            dev = d / 'Device.app'
            dev.mkdir()
            (dev / 'Info.plist').write_text(plist % 'iPhoneOS')
            with self.assertRaises(SystemExit) as e:
                play_sim.check_app(dev)
            self.assertIn('--target ios-sim', str(e.exception))
            for bad in (d / 'missing.app', d, sim / 'Info.plist'):
                with self.assertRaises(SystemExit):
                    play_sim.check_app(bad)

    def test_a_host_is_told_the_folder_and_the_games_switches_in_its_own_way(self):
        with tempfile.TemporaryDirectory() as d:
            folder = Path(d) / 'lib' / 'Game.nxrsgame'
            folder.mkdir(parents=True)
            game = {'format': 1, 'interface': 1, 'titleId': '0100ea80032ea000', 'name': 'Game', 'platform': 'ios-sim'}
            (folder / 'game.json').write_text(json.dumps(game))
            self.assertEqual(play_sim.game_of(folder), ('0100ea80032ea000', 'Game'))
            env = {'NXRS_METRICS': '/run', 'NXOS_SWKBD': 'auto', 'PATH': '/usr/bin', 'NXRS_BAD': 'a;b'}
            # the reference host: the folder itself, the NX* variables as switches, the log on stderr
            self.assertEqual(play_sim.host_args('com.nxrs.host', folder, env),
                             ['-folder', str(folder), '-env', 'NXOS_SWKBD=auto;NXRS_METRICS=/run;NXRS_IOS_STDERR=1'])
            self.assertEqual(play_sim.host_args('org.me.host', folder, {})[3], 'NXRS_IOS_STDERR=1')
            # the mobile launcher: the folder's parent as the games folder, and the game to play by its id
            args = play_sim.host_args('com.example.nxrs.mobile', folder, env)
            self.assertEqual(args[:4], ['-gamesFolder', str(folder.parent), '-play', '0100ea80032ea000.Game'])
            self.assertEqual(args[4:6], ['-switches', 'NXOS_SWKBD=auto;NXRS_METRICS=/run;NXRS_IOS_STDERR=1'])
            # a device folder, and something that is no folder, are refused with the reason
            game['platform'] = 'ios'
            (folder / 'game.json').write_text(json.dumps(game))
            with self.assertRaises(SystemExit) as e:
                play_sim.game_of(folder)
            self.assertIn('--target ios-sim --ios-layout folder', str(e.exception))
            with self.assertRaises(SystemExit):
                play_sim.game_of(Path(d) / 'nothing')

    def test_only_a_simulator_host_is_taken(self):
        with tempfile.TemporaryDirectory() as d:
            d = Path(d)
            plist = ('<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>'
                     '<key>CFBundleSupportedPlatforms</key><array><string>%s</string></array></dict></plist>')
            sim = d / 'NxrsHost.app'
            sim.mkdir()
            (sim / 'Info.plist').write_text(plist % 'iPhoneSimulator')
            self.assertEqual(play_sim.check_host(sim), sim)
            dev = d / 'Device.app'
            dev.mkdir()
            (dev / 'Info.plist').write_text(plist % 'iPhoneOS')
            with self.assertRaises(SystemExit):
                play_sim.check_host(dev)
            with self.assertRaises(SystemExit):
                play_sim.check_host(d / 'missing.app')


if __name__ == '__main__':
    unittest.main()
