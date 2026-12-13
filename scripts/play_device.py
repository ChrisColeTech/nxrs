"""Report a copied iOS test route: python3 -B scripts/play_device.py nsmbu <title-folder>.

Read only the frame file and captures logged by this launch. Old runs in the
same app container can have the same capture names. Inspect the sheet before
accepting any timing; these are guest presents, not display callbacks.
"""
import argparse
import csv
import json
import math
import re
import statistics
import tomllib
from pathlib import Path

import play_events
import play_report
import play_route
import play_sheet


def summary(samples):
    v = sorted(samples)
    return dict(mean=round(statistics.mean(v), 3), max=v[-1],
                **{'p%d' % q: v[math.ceil(q * len(v) / 100) - 1] for q in (50, 95, 99)})


def audio(log, lo, hi):
    """Only whole 400-append periods between in-course snapshots.

    Source, queue and device are independent clocks. A producer can be
    starving while callbacks are perfectly regular and dry stays zero.
    """
    snapshots = []
    for line in log.splitlines():
        match = re.match(r'\[os\s+([\d.]+)\] audren cadence: present (\d+) appended (\d+) ', line)
        if not match or not lo <= int(match[2]) <= hi:
            continue
        fields = {k: int(v) for k, v in re.findall(r'\b(\w+) (\d+)\b(?!\.)', line)}
        snapshots.append((float(match[1]), fields))
    if len(snapshots) < 2:
        return None
    start, first = snapshots[0]
    end, last = snapshots[-1]
    elapsed = end - start
    if elapsed <= 0 or any(tb <= ta or b['present'] < a['present'] or b['appended'] - a['appended'] != 400
                           for (ta, a), (tb, b) in zip(snapshots, snapshots[1:])):
        return dict(error='discontinuous playback periods')
    counters = ('appended', 'source', 'taken', 'played', 'slowed', 'dry', 'callbacks',
                'device_us', 'callback_us', 'over_budget', 'late_arrivals', 'timestamp_gaps')
    independent = 'discarded' in first
    if independent:
        counters += ('discarded',)
    phases = ('prime_frames', 'dry_frames', 'recovery_frames')
    if any(key in v for _, v in snapshots for key in phases):
        counters += phases
    device = ('device_frames', 'route_starts')
    has_device = any(key in v for _, v in snapshots for key in (*device, 'device_hz'))
    if has_device:
        counters += device
    for _, v in snapshots:
        if (any(key not in v for key in (*counters, 'queued', 'empty')) or
                ('discarded' in v) != independent or
                v['source'] != v['taken'] + v['queued'] + v.get('discarded', 0)):
            return dict(error='incomplete or inconsistent playback snapshot')
        if has_device and (not v.get('device_hz') or not v['route_starts'] or
                           v['route_starts'] != first['route_starts'] or v['device_hz'] != first['device_hz']):
            return dict(error='missing or changed output route')
    if any(b[k] < a[k] for (_, a), (_, b) in zip(snapshots, snapshots[1:]) for k in counters):
        return dict(error='playback counters reset')
    delta = {key: last[key] - first[key] for key in counters}
    if delta['source'] != 240 * delta['appended'] or delta['slowed'] > delta['played']:
        return dict(error='inconsistent renderer block or playback count')
    if has_device:
        hz = first['device_hz']
        if (not delta['callbacks'] or not delta['device_frames'] or
                abs(delta['device_us'] * hz - delta['device_frames'] * 1_000_000) > hz):
            return dict(error='inconsistent output duration or missing callbacks')
    return dict(seconds=[start, end], presents=[first['present'], last['present']],
                device_hz=first.get('device_hz'),
                consumption='read cursor' if independent else 'derived from queue',
                blocks_per_second=round(delta['appended'] / elapsed, 3),
                source_per_second=round(delta['source'] / elapsed, 2),
                taken_per_second=round(delta['taken'] / elapsed, 2),
                queued=[first['queued'], last['queued']],
                empty=sum(v['empty'] for _, v in snapshots[1:]), delta=delta)


def window(rows, lo, hi):
    # The first shot marks the start; its preceding interval is outside.
    data = [r for r in rows if lo <= int(r['#present']) <= hi]
    if hi <= lo or [int(r['#present']) for r in data] != list(range(lo, hi + 1)):
        raise ValueError('missing, duplicated or reversed frame boundaries')
    start, end = (float(data[i]['guest_s']) for i in (0, -1))
    dt = [float(r['frame_ms']) for r in data[1:]]
    if end <= start or abs(sum(dt) - 1000 * (end - start)) > .2 + .0005 * len(dt):
        raise ValueError('intervals do not reconcile with the frame clock')
    keys = ('frame_ms', 'gpu_ms', 'replay_ms', 'prep_ms', 'descriptor_ms', 'acquire_wait_ms', 'draws')
    return dict(presents=[lo, hi], seconds=[start, end], intervals=len(dt),
                present_hz=round(len(dt) / (end - start), 3),
                over_33=sum(x > 1000 / 30 for x in dt),
                skipped=sum(int(r['draws_skipped']) for r in data[1:]),
                **{k: summary(float(r[k]) for r in data[1:]) for k in keys})


def input_errors(log, route):
    """Check application of the scheduled digital inputs, including releases."""
    errors = []
    saves = re.findall(r'fs: save: -> (.+)', log)
    if not saves or any(not re.search(r'/tmp/nxrs-route-\d+/user1(?: |$)', path) for path in saves):
        errors.append('missing or non-isolated test save')
    if re.search(r'NXRS_KEYS: (?:\d+ steps|[\d.]+ press)', log):
        errors.append('concurrent time-based input')
    buttons = 'A B X Y LS RS L R ZL ZR Plus Minus Left Up Right Down'.lower().split()
    expected = []
    for step in route.split(','):
        at, action, *hold = step.split(':')
        if hold:
            mask = 0
            for key in action.lower().split('+'):
                if key not in buttons:
                    return errors + ['unsupported digital route key: ' + key]
                mask |= 1 << buttons.index(key)
            expected.extend([(int(at), mask), (int(at) + int(hold[0]), 0)])
    actual = re.findall(r'test route: present (\d+) \(target (\d+)\) Pad\((\d+), \[0, 0, 0, 0\]\)', log)
    if [(int(target), int(mask)) for _, target, mask in actual] != sorted(expected):
        errors.append('missing, extra or mismatched pad event')
    if any(not 0 <= int(now) - int(target) <= 1 for now, target, _ in actual):
        errors.append('pad outside target tolerance')
    return errors


def report(folder, name, scenario):
    cfg = scenario['device']
    log = (folder / 'run.log').read_text(encoding='utf-8', errors='replace')
    _, logged = play_events.parse(log.splitlines())
    names = {'route-%d.png' % at: key for key, at in cfg['checks'].items()}
    targets = [s.split(':')[0] for s in cfg['route'].split(',') if s.endswith(':shot')]
    expected = ['route-%s.png' % n for n in targets]
    shots = [(folder / 'captures' / k, logged[k][0]) for k in expected
             if k in logged and (folder / 'captures' / k).is_file()]
    checks = play_route.check(folder, name, scenario['checks'], [p for p, _ in shots], names)
    result = dict(checks=checks, shots={k: logged[k] for k in expected if k in logged})
    if shots:
        items = [(p, f'{p.stem} @{t:.2f}s') for p, t in shots]
        play_sheet.sheet(folder / 'device-sheet.png', items, 3, 400)
    errors = input_errors(log, cfg['route'])
    if 'exit: device test route completed' not in log:
        errors.append('route did not complete')
    if len(shots) != len(expected):
        errors.append('missing capture')
    if any(abs(logged[k][1] - int(n)) > 2 for k, n in zip(expected, targets) if k in logged):
        errors.append('capture outside target tolerance')
    if len(checks) != len(names) or any(r['off'] is not False for r in checks):
        errors.append('missing reference, unreadable or off route')
    frames = re.findall(r'metrics: .*?, (frames-\d+\.csv) each frame', log)
    if len(frames) != 1:
        errors.append('missing or ambiguous frame log')
    if not errors:
        bounds = [logged['route-%d.png' % cfg['checks'][key]][1] for key in cfg['window']]
        try:
            with (folder / frames[0]).open(newline='', encoding='utf-8') as f:
                result['window'] = window(csv.DictReader(f), *bounds)
            result['audio'] = audio(log, *bounds)
            if result['audio'] and 'error' in result['audio']:
                errors.append(result['audio']['error'])
        except (OSError, KeyError, ValueError) as e:
            errors.append(str(e))
    result['errors'] = errors
    result['anomalies'] = play_report.anomalies(folder, result.get('window', {}).get('seconds'), shots)
    (folder / 'device-report.json').write_text(json.dumps(result, indent=1), encoding='utf-8')
    return result


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('scenario')
    parser.add_argument('folder', type=Path)
    parser.add_argument('--route', default='device', help='scenario table containing the launched device route')
    args = parser.parse_args()
    with Path(__file__).with_name('scenarios.toml').open('rb') as f:
        scenario = tomllib.load(f)[args.scenario]
    result = report(args.folder, args.scenario, dict(scenario, device=scenario[args.route]))
    print(result['anomalies']['kinds'])
    if result['errors']:
        raise SystemExit('INVALID: ' + '; '.join(result['errors']))
    print('Inspect device-sheet.png before accepting:', result['window'])
    print('Playback periods:', result['audio'])
