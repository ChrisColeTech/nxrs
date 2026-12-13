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
    errors = []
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
    args = parser.parse_args()
    with Path(__file__).with_name('scenarios.toml').open('rb') as f:
        scenario = tomllib.load(f)[args.scenario]
    result = report(args.folder, args.scenario, scenario)
    print(result['anomalies']['kinds'])
    if result['errors']:
        raise SystemExit('INVALID: ' + '; '.join(result['errors']))
    print('Inspect device-sheet.png before accepting:', result['window'])
