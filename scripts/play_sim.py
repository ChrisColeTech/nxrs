"""play.py's iOS simulator mode (docs/47 P8): an `ios-sim` build (`nxrs-build build ... --target ios-sim`, or
`ios-probe --target ios-sim`) installed and launched in a booted simulator, driven like a macOS game.

    python3 scripts/play.py nsmbu --ios-sim <device name or UDID> --exe "<...>/nxrs-ios-sim/<name>/<name>.app"

What makes that possible: a simulator app is a process of this Mac. Its control socket is /tmp/nxrs_ctl_<pid> as
a macOS game's is, the paths the harness hands it (metrics, screenshots) are this Mac's, and it is ended by PID.
The engine's log comes back on the launching `simctl`'s output (`NXRS_IOS_STDERR=1`: stderr instead of
`Documents/run.log`). A variable reaches the app when it is given to `simctl` as `SIMCTL_CHILD_<NAME>`.

What it is not: the simulator's GPU cannot hold the renderer (docs/47 C2.6), so a Switch title stops at
`nvnDeviceInitialize` with the reason in the log and presents nothing; a run shows everything up to there (the
start, the files, the modules, the guest's first code, the control socket). The save is the simulator
container's own, never the Mac's: no copy is made and `--real-save` means nothing here.
"""
import re
import subprocess
import time
from pathlib import Path


def child_env(env):
    """The game's variables as `simctl launch` takes them: every NX* one as SIMCTL_CHILD_<NAME>, and the log on
    stderr. Variables of the harness's own process (PATH, HOME) are not the app's business."""
    out = {'SIMCTL_CHILD_' + k: v for k, v in env.items() if k.startswith('NX')}
    out['SIMCTL_CHILD_NXRS_IOS_STDERR'] = '1'
    return out


def pid_in(listing, bundle):
    """The app's PID in `simctl spawn <device> launchctl list` (lines `<pid> <status> <label>`, the label
    `UIKitApplication:<bundle id>[...]`); None while it is not running (`-` for the PID) or not listed."""
    for line in listing.splitlines():
        f = line.split(None, 2)
        if len(f) == 3 and f[2].startswith('UIKitApplication:%s[' % bundle) and f[0].isdigit():
            return int(f[0])
    return None


def bundle_id(app):
    """The app's CFBundleIdentifier (its Info.plist, read by plutil)."""
    r = subprocess.run(['plutil', '-extract', 'CFBundleIdentifier', 'raw', str(Path(app) / 'Info.plist')],
                       capture_output=True, text=True)
    if r.returncode != 0 or not r.stdout.strip():
        raise SystemExit('no bundle id in %s/Info.plist (%s)' % (app, r.stderr.strip()))
    return r.stdout.strip()


def check_app(app):
    """An `ios-sim` build's app folder, or the reason it is not one."""
    app = Path(app)
    if not app.is_dir() or app.suffix != '.app' or not (app / 'Info.plist').is_file():
        raise SystemExit('--ios-sim needs --exe <the simulator build\'s .app folder> (got %s)' % app)
    plist = (app / 'Info.plist').read_text(encoding='utf-8', errors='replace')
    if not re.search(r'<string>iPhoneSimulator</string>', plist):
        raise SystemExit('%s is not a simulator build (a device build runs on a device only): build with '
                         '--target ios-sim' % app)
    return app


def launch(device, app, args, env, log):
    """Installs the app and launches it with its output on `log`. Returns (the `simctl launch` process, which
    lives as long as the app; the app's own PID). The device must be booted (`xcrun simctl boot <device>`)."""
    bundle = bundle_id(app)
    r = subprocess.run(['xcrun', 'simctl', 'install', device, str(app)], capture_output=True, text=True)
    if r.returncode != 0:
        raise SystemExit('simctl install on %s failed: %s' % (device, (r.stderr or r.stdout).strip()))
    proc = subprocess.Popen(['xcrun', 'simctl', 'launch', '--console-pty', '--terminate-running-process', device,
                             bundle, *args], stdout=log, stderr=subprocess.STDOUT, env=env, start_new_session=True)
    for _ in range(100):
        listing = subprocess.run(['xcrun', 'simctl', 'spawn', device, 'launchctl', 'list'], capture_output=True,
                                 text=True).stdout
        pid = pid_in(listing, bundle)
        if pid:
            return proc, pid
        if proc.poll() is not None:
            break
        time.sleep(.2)
    raise SystemExit('%s did not start in the simulator %s (see run.log)' % (bundle, device))


# ---------------------------------------------------------------- a game folder in a host (docs/48 N5)
#
#     python3 scripts/play.py <scenario> --ios-sim <device> --host <host .app> --folder <name>.nxrsgame
#
# The host is the reference host (`nxrs-build ios-host --target ios-sim`: NxrsHost.app) or the mobile launcher's
# simulator build (NxrsMobile.app, a debug build: it takes a games folder by path only there). Either one reads
# the folder's code into its own storage and starts the folder's engine inside itself; the engine's control
# socket, metrics and screenshots are then this Mac's, as for a simulator app of a title.

def check_host(app):
    """A host's simulator app folder, or the reason it is not one. (A host built by Xcode has a binary
    Info.plist: read through plutil.)"""
    app = Path(app)
    if not app.is_dir() or app.suffix != '.app' or not (app / 'Info.plist').is_file():
        raise SystemExit('--host needs a host\'s simulator .app folder (got %s)' % app)
    r = subprocess.run(['plutil', '-convert', 'xml1', '-o', '-', str(app / 'Info.plist')], capture_output=True,
                       text=True)
    if 'iPhoneSimulator' not in r.stdout:
        raise SystemExit('%s is not a simulator build: a host for a device runs on a device only' % app)
    return app


def game_of(folder):
    """(title id, name) of a simulator game folder, from its game.json, or the reason it cannot be run here."""
    import json
    folder = Path(folder)
    try:
        game = json.loads((folder / 'game.json').read_text(encoding='utf-8'))
    except (OSError, ValueError) as e:
        raise SystemExit('--folder needs a game folder (<name>.nxrsgame with a game.json): %s (%s)' % (folder, e))
    if game.get('platform') != 'ios-sim':
        raise SystemExit('%s was built for %s: the simulator runs only a folder built with --target ios-sim '
                         '--ios-layout folder' % (folder, game.get('platform')))
    return str(game.get('titleId', '')), str(game.get('name', ''))


def host_args(bundle, folder, env):
    """A host's launch arguments for one game folder. The reference host (`<prefix>.host`) is told the folder and
    the game's switches (the NX* variables, and the log on stderr so it comes back on simctl's output); the
    mobile launcher is told the folder's parent as its games folder and the game to play, and the same switches."""
    folder = Path(folder).absolute()  # a host takes a path that is not absolute from its own Documents
    switches = ';'.join('%s=%s' % kv for kv in sorted(env.items()) if kv[0].startswith('NX') and ';' not in kv[1])
    switches = ';'.join(s for s in (switches, 'NXRS_IOS_STDERR=1') if s)
    if bundle.endswith('.host'):
        return ['-folder', str(folder), '-env', switches]
    title_id, name = game_of(folder)
    return ['-gamesFolder', str(folder.parent), '-play', '%s.%s' % (title_id, name), '-switches', switches,
            '-freshLibrary', '1']


def hosted_files(device, bundle, title_id):
    """Where a host keeps a game's own files in the simulator: `<container>/Documents/games/<title id>` (run.log,
    the settings file, the save); None when the container cannot be found."""
    r = subprocess.run(['xcrun', 'simctl', 'get_app_container', device, bundle, 'data'], capture_output=True,
                       text=True)
    return Path(r.stdout.strip()) / 'Documents' / 'games' / title_id if r.returncode == 0 and r.stdout.strip() else None
