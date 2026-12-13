"""Gameplay troubleshooting harness: run one built title through a scenario and report where it broke.

    py scripts/play.py <scenario> [--seconds N] [--diag pipeline|render] [--env K=V] [--option k=v]
                                  [--exe game.exe] [--real-save] [--owner-input] [--label text] [--faults]
                                  [--ab-lanes]
    py scripts/play.py --list
    py scripts/play.py report <run folder>
    py scripts/play.py checkpoint <run folder>   # a known-good run's shots become the scenario's route references

(`python3 scripts/play.py ...` on Linux and macOS: the control channel is the AF_UNIX socket
$XDG_RUNTIME_DIR-or-/tmp/nxrs_ctl_<pid>, the game runs in a process group of its own that is killed by PID, and a
macOS game is the loader inside its `<name>.app`.)

Scenarios live in scripts/scenarios.toml; the game comes from the launcher library by the scenario's `title`
(or --exe). A run folder build/play/<time>-<label>/ gets run.log (the engine's log), metrics-*.csv and
frames-*.csv, NN-<name>.png screenshots, steps.jsonl (every step and control reply) and report.md/json.
report.md carries the anomaly timeline (what the engine flagged, near which shot), the route checks (a scenario's
`checks` against scripts/checkpoints.json: OFF-ROUTE marks the FPS invalid) and, with --faults, the frames the
engine captured when an anomaly or a one-frame white/black flash happened (<run>/faults).

Steps (one string each, run in order; `; S` waits S seconds after the step, `* N` repeats it):
    wait S                 sleep
    shot NAME              the game's picture at its resolution (control `fullres`); `shot window NAME` the window
    replay FILE            scripts/inputs/FILE becomes the input replay the engine is watching
    anything else          sent to the control pipe as is, the reply kept (press A, touch 640 360, threads, gfx...)

The game is killed by PID at the time limit or when no frame is presented for --stall seconds (after the
diagnostics `threads`, `gfx`, `counters`, `gaps` and a window shot). Saves: the title's save folder (`real_save`:
`<name>_data/save` in the build; on macOS the per-user folder the engine keeps it in) is copied into the run
folder and given to the game through NXOS_SAVE (a scenario's `save = "build/saves/..."` copies that folder
instead); --real-save uses the real one.
"""
import argparse
import ctypes
import json
import os
import re
import shutil
import signal
import socket
import subprocess
import sys
import threading
import time
import tomllib
from pathlib import Path

import play_events
import play_report
import play_route
import play_sim

WINDOWS = sys.platform == 'win32'
MACOS = sys.platform == 'darwin'
ROOT = Path(__file__).resolve().parents[1]
INPUTS = ROOT / 'scripts' / 'inputs'
SCENARIOS = ROOT / 'scripts' / 'scenarios.toml'
RUNS = ROOT / 'build' / 'play'


def library_path():
    """The launcher's library.json: the platform's local data folder + nxrs (the launcher's `dirs::data_local_dir`)."""
    if WINDOWS:
        return Path(os.environ.get('LOCALAPPDATA', '')) / 'nxrs' / 'library.json'
    if MACOS:
        return Path.home() / 'Library' / 'Application Support' / 'nxrs' / 'library.json'
    return Path(os.environ.get('XDG_DATA_HOME') or Path.home() / '.local' / 'share') / 'nxrs' / 'library.json'


LIBRARY = library_path()
SUCCESSOR = re.compile(r'exec: program \d+ -> program \d+ .*?: (.+?) started as process (\d+)')

if WINDOWS:
    from ctypes import wintypes

    K32 = ctypes.WinDLL('kernel32', use_last_error=True)
    K32.OpenProcess.restype = wintypes.HANDLE
    K32.OpenProcess.argtypes = (wintypes.DWORD, wintypes.BOOL, wintypes.DWORD)
    K32.GetExitCodeProcess.argtypes = (wintypes.HANDLE, ctypes.POINTER(wintypes.DWORD))
    K32.CloseHandle.argtypes = (wintypes.HANDLE,)

# (POSIX) the processes this harness started: their exit codes come from waiting on them, any other PID (a successor
# the game started) is only alive or gone
CHILDREN = {}


def exit_code(pid):
    """None while the process runs, else its exit code (an unknown PID counts as exited, code -1)."""
    if not WINDOWS:
        if pid in CHILDREN:
            return CHILDREN[pid].poll()
        try:
            os.kill(pid, 0)
        except ProcessLookupError:
            return -1
        except PermissionError:
            return None
        return None
    h = K32.OpenProcess(0x1000, False, pid)  # PROCESS_QUERY_LIMITED_INFORMATION
    if not h:
        return -1
    try:
        code = wintypes.DWORD()
        if not K32.GetExitCodeProcess(h, ctypes.byref(code)):
            return -1
        return None if code.value == 259 else code.value  # STILL_ACTIVE
    finally:
        K32.CloseHandle(h)


def kill(pid):
    """Kill by PID with the processes it started: taskkill's tree on Windows; the process group on Linux and macOS
    (the game starts in a session of its own, so its group is the game and what it started)."""
    if WINDOWS:
        subprocess.run(['taskkill', '/PID', str(pid), '/T', '/F'], capture_output=True)
        return
    try:
        if os.getpgid(pid) == pid:
            os.killpg(pid, signal.SIGKILL)
        else:
            os.kill(pid, signal.SIGKILL)
    except (ProcessLookupError, PermissionError):
        pass
    if pid in CHILDREN:
        CHILDREN[pid].poll()  # reaped: no zombie left behind


# (POSIX) the orphan watchdog: argv harness PID, game PID. It is the harness's child, so the harness going (however:
# SIGKILL included) shows as its parent changing; then it kills the game's process group (the game alone when the
# game leads no group of its own). It ends by itself when the game does.
WATCHDOG = '''
import os, signal, sys, time
harness, game = int(sys.argv[1]), int(sys.argv[2])
while True:
    try:
        os.kill(game, 0)
    except ProcessLookupError:
        sys.exit(0)
    except PermissionError:
        pass
    if os.getppid() != harness:
        try:
            if os.getpgid(game) == game:
                os.killpg(game, signal.SIGKILL)
            else:
                os.kill(game, signal.SIGKILL)
        except (ProcessLookupError, PermissionError):
            pass
        sys.exit(0)
    time.sleep(0.2)
'''


def watchdog(pid):
    """Starts the orphan watchdog for game `pid` (POSIX): a session of its own, so a signal to the harness's group
    (Ctrl+C) leaves it to do its work."""
    return subprocess.Popen([sys.executable, '-I', '-c', WATCHDOG, str(os.getpid()), str(pid)],
                            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                            start_new_session=True, close_fds=True)


if WINDOWS:
    class _JobBasic(ctypes.Structure):
        _fields_ = [('PerProcessUserTimeLimit', ctypes.c_int64), ('PerJobUserTimeLimit', ctypes.c_int64),
                    ('LimitFlags', wintypes.DWORD), ('MinimumWorkingSetSize', ctypes.c_size_t),
                    ('MaximumWorkingSetSize', ctypes.c_size_t), ('ActiveProcessLimit', wintypes.DWORD),
                    ('Affinity', ctypes.c_size_t), ('PriorityClass', wintypes.DWORD),
                    ('SchedulingClass', wintypes.DWORD)]

    class _JobExtended(ctypes.Structure):
        _fields_ = [('BasicLimitInformation', _JobBasic), ('IoInfo', ctypes.c_uint64 * 6),
                    ('ProcessMemoryLimit', ctypes.c_size_t), ('JobMemoryLimit', ctypes.c_size_t),
                    ('PeakProcessMemoryUsed', ctypes.c_size_t), ('PeakJobMemoryUsed', ctypes.c_size_t)]

    K32.CreateJobObjectW.restype = wintypes.HANDLE
    K32.CreateJobObjectW.argtypes = (ctypes.c_void_p, wintypes.LPCWSTR)
    K32.SetInformationJobObject.argtypes = (wintypes.HANDLE, ctypes.c_int, ctypes.c_void_p, wintypes.DWORD)
    K32.AssignProcessToJobObject.argtypes = (wintypes.HANDLE, wintypes.HANDLE)


def bind_to_harness(pid):
    """Put the game (and the processes it starts) in a job that ends with this harness, however the harness ends:
    a harness that died mid-run (exit code 1, no traceback: build/play/20261202-031757-yoshi1) left the game
    running on the shared GPU. The job's handle is returned and kept open for the harness's life; the OS closes it
    when the harness process goes, which ends every process in the job (KILL_ON_JOB_CLOSE). None if it fails.
    Linux and macOS have no job object: the game's process group is killed when the harness exits normally or on
    SIGTERM/SIGHUP, and an orphan watchdog (a small process of its own) kills it when the harness disappears any
    other way (SIGKILL, a crash)."""
    if not WINDOWS:
        import atexit

        atexit.register(kill, pid)
        for s in (signal.SIGTERM, signal.SIGHUP):
            signal.signal(s, lambda *_: sys.exit(1))
        watchdog(pid)
        return pid
    job = K32.CreateJobObjectW(None, None)
    if not job:
        return None
    info = _JobExtended()
    info.BasicLimitInformation.LimitFlags = 0x2000  # JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
    h = K32.OpenProcess(0x0101, False, pid)  # PROCESS_SET_QUOTA | PROCESS_TERMINATE
    ok = bool(h) and K32.SetInformationJobObject(job, 9, ctypes.byref(info), ctypes.sizeof(info)) and \
        K32.AssignProcessToJobObject(job, h)
    if h:
        K32.CloseHandle(h)
    if not ok:
        K32.CloseHandle(job)
        return None
    return job


def control_path(pid):
    """The control socket of a game on Linux and macOS: front's `ctl::socket_path` ($XDG_RUNTIME_DIR when it is a
    folder, else /tmp) + nxrs_ctl_<pid>."""
    d = os.environ.get('XDG_RUNTIME_DIR')
    return Path(d if d and Path(d).is_dir() else '/tmp') / ('nxrs_ctl_%d' % pid)


def socket_exchange(path, line, timeout):
    """One command over the AF_UNIX control socket (the socket may not exist yet while the game starts)."""
    deadline = time.monotonic() + timeout
    while True:
        s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        try:
            s.settimeout(max(deadline - time.monotonic(), .1))
            s.connect(str(path))
            break
        except OSError:
            s.close()
            if time.monotonic() > deadline:
                raise
            time.sleep(.2)
    with s:
        s.sendall((line + '\n').encode())
        data = bytearray()
        while True:
            try:
                b = s.recv(65536)
            except OSError:
                break  # the server closes after its reply
            if not b:
                break
            data += b
    return data.decode('utf-8', 'replace')


def pipe(pid, line, timeout=10.0):
    """One control command (one line per connection); the reply text. TimeoutError when none comes."""
    out = {}

    def exchange():
        if not WINDOWS:
            try:
                out['reply'] = socket_exchange(control_path(pid), line, timeout)
            except OSError as e:
                out['error'] = e
            return
        try:
            name = r'\\.\pipe\nxrs_ctl_%d' % pid
            deadline = time.monotonic() + timeout
            while True:
                try:
                    f = open(name, 'r+b', buffering=0)
                    break
                except OSError:
                    if time.monotonic() > deadline:
                        raise
                    time.sleep(.2)
            with f:
                f.write((line + '\n').encode())
                data = bytearray()
                while True:
                    try:
                        b = f.read(65536)
                    except OSError:
                        break  # the server disconnects after its reply
                    if not b:
                        break
                    data += b
            out['reply'] = data.decode('utf-8', 'replace')
        except OSError as e:
            out['error'] = e

    t = threading.Thread(target=exchange, daemon=True)
    t.start()
    t.join(timeout)
    if 'reply' in out:
        return out['reply']
    if 'error' in out:
        raise out['error']
    raise TimeoutError('control pipe %d: no reply to %r in %.0f s' % (pid, line, timeout))


def expand(steps):
    """'press A ; 4 * 20' -> 20 x ('press A', 4.0)."""
    out = []
    for s in steps:
        m = re.fullmatch(r'\s*(.*?)\s*(?:;\s*([\d.]+))?\s*(?:\*\s*(\d+))?\s*', s)
        if not m or not m.group(1):
            raise ValueError('bad step %r' % s)
        out += [(m.group(1), float(m.group(2) or 0))] * int(m.group(3) or 1)
    return out


def shot_file(name):
    """A shot step's name as its file names it ('race later' -> 'race_later'; a window shot drops 'window ')."""
    if name.startswith('window '):
        name = name[7:]
    return re.sub(r'[^A-Za-z0-9]+', '_', name).strip('_')[:40]


def load_scenarios():
    with SCENARIOS.open('rb') as f:
        return tomllib.load(f)


def library_exe(title):
    games = json.loads(LIBRARY.read_text(encoding='utf-8-sig'))['games']
    hits = [g for g in games if g['title'] == title] or \
        [g for g in games if title.lower() in g['title'].lower()]
    if len(hits) != 1:
        raise SystemExit('library title %r matches %d entries: %s' % (title, len(hits), [g['title'] for g in hits]))
    g = hits[0]
    return game_exe(Path(g['buildDir']), g['outputName'])


def game_exe(build_dir, name):
    """A built game's executable: `<name>.exe` on Windows, the loader inside `<name>.app` on macOS (the engine's
    `.app` output, `Contents/MacOS/<name>`), `<name>` on Linux."""
    if WINDOWS:
        return build_dir / (name + '.exe')
    if MACOS:
        return build_dir / (name + '.app') / 'Contents' / 'MacOS' / name
    return build_dir / name


def program_id(data):
    """The program id (16 lowercase hex digits) in a data folder's exefs/main.npdm (META: the ACI0 offset at 0x70;
    ACI0: the id at +0x10), None without one: the engine's `savehome::program_id`."""
    try:
        npdm = (Path(data) / 'exefs' / 'main.npdm').read_bytes()
    except OSError:
        return None
    if npdm[:4] != b'META' or len(npdm) < 0x74:
        return None
    aci = int.from_bytes(npdm[0x70:0x74], 'little')
    if npdm[aci:aci + 4] != b'ACI0' or len(npdm) < aci + 0x18:
        return None
    pid = int.from_bytes(npdm[aci + 0x10:aci + 0x18], 'little')
    return '%016x' % pid if pid else None


def has_files(folder):
    """Whether a folder holds a file at any depth (a missing folder holds none)."""
    return any(p.is_file() for p in Path(folder).rglob('*')) if Path(folder).is_dir() else False


def real_save(exe, env=None, macos=MACOS):
    """The title's real save folder, to copy for a run (never to run on): `<data>/save` in the build, except on
    macOS, where the engine keeps it per user (SAVE-HOME; os `savehome`): `<home>/games/<program id>/save`, <home>
    being NXRS_DATA_DIR, else ~/Library/Application Support/nxrs. A save still inside the build (one the engine has
    not moved out yet) is the real one while that folder holds no file, as it is for the engine."""
    env = os.environ if env is None else env
    exe = Path(exe)
    data = exe.parent / (exe.stem + '_data')
    in_build = data / 'save'
    if not macos:
        return in_build
    root = (env.get('NXRS_DATA_DIR') or '').strip()
    if not root and env.get('HOME'):
        root = str(Path(env['HOME']) / 'Library' / 'Application Support' / 'nxrs')
    pid = program_id(data)
    if not root or not pid:
        return in_build
    home = Path(root) / 'games' / pid / 'save'
    return in_build if has_files(in_build) and not has_files(home) else home


def copy_save(real, folder):
    """A run's own save: a copy of `real` in the run folder (an empty folder when there is none); the run gets it
    as NXOS_SAVE, so the real one is never written and the engine moves no save."""
    save = Path(folder) / 'save'
    if Path(real).is_dir():
        shutil.copytree(real, save)
    else:
        save.mkdir()
    return save


class Run:
    def __init__(self, folder, exe, steps, seconds, stall, present_waits=False):
        self.folder, self.exe, self.steps = folder, exe, steps
        self.present_waits = present_waits
        self.seconds, self.stall = seconds, stall
        self.pid = self.root = None
        self.log_at = 0
        self.done = threading.Event()
        self.lock = threading.Lock()
        self.events = (folder / 'steps.jsonl').open('a', encoding='utf-8')
        self.t0 = time.monotonic()
        self.steps_done = 0
        self.shots = 0
        self.step_error = None

    def note(self, **kv):
        kv['t'] = round(time.monotonic() - self.t0, 1)
        with self.lock:
            self.events.write(json.dumps(kv) + '\n')
            self.events.flush()

    def ctl(self, line, timeout=10.0, quiet=False):
        try:
            reply = pipe(self.pid, line, timeout)
        except (OSError, TimeoutError) as e:
            if not quiet:
                self.note(ctl=line, error=str(e))
            return None
        if not quiet:
            self.note(ctl=line, reply=reply.strip()[:4000])
        return reply

    def shot(self, name, command='fullres'):
        self.shots += 1
        path = self.folder / ('%02d-%s.png' % (self.shots, shot_file(name)))
        self.ctl('%s %s' % (command, path), timeout=20)
        for _ in range(100):  # fullres is taken at the next present
            if path.exists() and path.stat().st_size > 8 and path.read_bytes()[-8:-4] == b'IEND':
                return
            if self.done.wait(.1):
                return
        self.note(shot=path.name, error='no picture within 10 s (no present?)')

    def follow(self):
        """Switch to a successor process the game started (the control pipe is per process)."""
        try:
            with (self.folder / 'run.log').open('rb') as f:
                f.seek(self.log_at)
                text = f.read().decode('utf-8', 'replace')
        except OSError:
            return
        self.log_at += len(text.encode('utf-8', 'replace'))
        for m in SUCCESSOR.finditer(text):
            self.pid = int(m.group(2))
            self.note(successor=m.group(1).strip(), pid=self.pid)

    def settle(self, seconds):
        """Long scenario waits at 60 game frames/s. Keep actual presses on the wall clock."""
        if not self.present_waits or seconds < 4:
            return self.done.wait(seconds)
        goal = None
        while not self.done.wait(.05):
            status = self.ctl('status', timeout=1, quiet=True) or ''
            match = re.search(r'^frame (\d+)', status, re.M)
            if match:
                now = int(match.group(1))
                if goal is None:
                    goal = now + round(seconds * 60)
                    self.note(wait_for_frame=goal)
                if now >= goal:
                    return False
        return True

    def run_steps(self):
        try:
            for i, (step, settle) in enumerate(self.steps):
                if self.done.is_set():
                    return
                word, _, rest = step.partition(' ')
                self.note(step=i + 1, of=len(self.steps), action=step)
                if word == 'wait':
                    settle += float(rest)
                elif word == 'shot':
                    window = rest.startswith('window ')
                    self.shot(rest[7:] if window else rest, 'shot' if window else 'fullres')
                elif word == 'replay':
                    shutil.copyfile(INPUTS / rest, self.folder / 'replay.txt')
                else:
                    self.ctl(step)
                self.steps_done = i + 1
                if self.settle(settle):
                    return
        except Exception as e:  # a broken step ends the scenario, never the watchdog
            self.step_error = '%s: %s' % (type(e).__name__, e)
            self.note(error=self.step_error)

    def watch(self, proc):
        """The outcome: completed, exited, hung or timed out."""
        steps = threading.Thread(target=self.run_steps, daemon=True)
        steps.start()
        frames, moved = -1, time.monotonic()
        while True:
            time.sleep(2)
            self.follow()
            code = exit_code(self.pid)
            if code is not None:
                if self.pid == self.root or exit_code(proc.pid) is not None:
                    return 'exited', code
                continue  # a successor ended; the log names its own successor next
            elapsed = time.monotonic() - self.t0
            if not steps.is_alive():
                self.ctl('quit')
                for _ in range(10):
                    time.sleep(1)
                    code = exit_code(self.pid)
                    if code is not None:
                        return 'completed', code
                return 'completed (quit ignored, killed)', None
            if elapsed > self.seconds:
                self.diagnose('time limit')
                return 'timed out', None
            status = self.ctl('status', timeout=5, quiet=True) or ''
            m = re.search(r'^frame (\d+)', status, re.M)
            if m:
                n = int(m.group(1))
                if n != frames:
                    frames, moved = n, time.monotonic()
            # like the engine's own stall watch: only once something was presented (boot may compile for long)
            if frames > 0 and time.monotonic() - moved > self.stall:
                self.diagnose('no frame presented for %d s' % self.stall)
                return 'hung', None

    def diagnose(self, why):
        self.note(diagnose=why)
        for command in ('threads', 'gfx', 'counters', 'gaps'):
            self.ctl(command, timeout=10)
        self.shot('diagnose', 'shot')


def start(a, sc, name):
    sim = getattr(a, 'ios_sim', None)
    host = getattr(a, 'host', None)
    if host or getattr(a, 'folder', None):
        # a game folder in a host (play_sim.py): the host's .app is what is launched, the folder what it runs
        if not (sim and host and a.folder):
            raise SystemExit('--host and --folder go together, with --ios-sim <device>')
        exe = play_sim.check_host(host)
        play_sim.game_of(a.folder)
    elif sim:
        # an iOS simulator build (play_sim.py): its .app folder, installed and launched in that simulator
        if not a.exe:
            raise SystemExit('--ios-sim needs --exe <the simulator build\'s .app folder>')
        exe = play_sim.check_app(a.exe)
    else:
        exe = Path(a.exe) if a.exe else library_exe(sc['title'])
        if not exe.is_file():
            raise SystemExit('no game executable at %s (build it first)' % exe)
    stamp = time.strftime('%Y%m%d-%H%M%S')
    folder = RUNS / ('%s-%s' % (stamp, a.label or name))
    folder.mkdir(parents=True)
    env = dict(os.environ, NXRS_METRICS=str(folder), NXRS_INPUT_REPLAY=str(folder / 'replay.txt'),
               NXRS_CONTROLLER_BACKGROUND='1', NXRS_KEEP_FOCUS='1', NXRS_NO_ACTIVATE='1',
               NXOS_SWKBD='auto')  # nobody types in a scripted run: the keyboard answers its default at once
    if not a.owner_input:
        # only the pipe and the replay drive the game: no controller opened, the window's keys and mouse dropped
        env['NXRS_TEST_RUN'] = '1'
    if a.diag in ('pipeline', 'render'):
        env.update(NXGFX_PIPE_LOG='1', NXGFX_WAIT_DIAG='1')
    if a.diag == 'render':
        env['NXGFX_PROFILE'] = '1'
    if a.faults:
        # fault-triggered captures: the presented frame (and the one before) at every anomaly / image-check trip
        (folder / 'faults').mkdir()
        env['NXGFX_FAULT_SHOTS'] = str(folder / 'faults')
    program_backup = env.pop('NXRS_TEST_PROGRAM_SAVES', None) if MACOS and not sim else None
    managed = None
    if MACOS and not sim and not program_backup and not a.real_save and not sc.get('save'):
        import play_programs
        managed = play_programs.managed_homes(exe, env, program_id)
    if sim:
        save_from = 'the simulator container\'s own save (no copy: it is never the Mac\'s)'
    elif program_backup or managed:
        if a.real_save or sc.get('save'):
            raise SystemExit('program saves require an isolated run without a scenario save')
    elif not a.real_save:
        # a scenario's `save` (a folder under the repo, e.g. build/saves/...) starts from that save instead
        real = ROOT / sc['save'] if sc.get('save') else real_save(exe)
        if sc.get('save') and not real.is_dir():
            raise SystemExit('no save at %s (scenario %s)' % (real, name))
        env['NXOS_SAVE'] = str(copy_save(real, folder))
        save_from = str(real)
    env.update(dict(kv.split('=', 1) for kv in [*sc.get('env', []), *a.env]))
    if program_backup or managed:
        import play_programs
        snapshot = managed or json.loads((Path(program_backup) / 'inventory.json').read_text(encoding='utf-8'))
        save_from = str(play_programs.isolated_home(snapshot, folder, env))
    args = ['--fullscreen=0', '--metrics=1'] + ['--' + o for o in [*sc.get('options', []), *a.option]]
    seconds = a.seconds or sc['seconds']
    meta = dict(scenario=name, exe=str(exe), args=args, seconds=seconds, stall=a.stall,
                window=sc.get('window'), fps=sc.get('fps', 60), diag=a.diag, real_save=a.real_save,
                env={k: v for k, v in env.items() if k.startswith('NX')},
                steps=sc['steps'], checks=sc.get('checks', {}), started=stamp)
    if sc.get('route'):
        meta['route'] = sc['route']  # the scenario whose references this run's shots are held to
    if sim:
        meta['ios_sim'] = sim
    if host:
        # the host takes the folder and the game's variables as launch arguments; the engine has no command line
        args = play_sim.host_args(play_sim.bundle_id(exe), a.folder, {k: v for k, v in env.items() if k.startswith('NX')})
        meta.update(host=str(exe), folder=str(a.folder), args=args)
    if sim or not a.real_save:
        meta['save_from'] = save_from  # the folder this run's save is a copy of
    (folder / 'run.json').write_text(json.dumps(meta, indent=1), encoding='utf-8')
    print(folder, flush=True)
    run = Run(folder, exe, expand(sc['steps']), seconds, a.stall, getattr(a, 'present_waits', False))
    with (folder / 'run.log').open('wb') as log:
        # Linux / macOS: a session (and process group) of its own, so `kill` ends the game with what it started
        if sim:
            # `simctl launch` lives as long as the app and carries its output; the app itself is a process of this
            # Mac with a PID of its own, which the control socket and the kill go by
            proc, app_pid = play_sim.launch(sim, exe, args, dict(os.environ, **play_sim.child_env(env)), log)
        else:
            proc = subprocess.Popen([str(exe), *args], stdout=log, stderr=subprocess.STDOUT, cwd=exe.parent,
                                    env=env, start_new_session=not WINDOWS)
            app_pid = proc.pid
    CHILDREN[proc.pid] = proc
    run.pid = run.root = app_pid
    run.job = bind_to_harness(app_pid)  # kept open until this process ends: the game cannot outlive the harness
    run.note(started=str(exe), pid=app_pid, bound_to_harness=run.job is not None)
    try:
        outcome, code = run.watch(proc)
    except KeyboardInterrupt:
        outcome, code = 'interrupted', None
    finally:
        run.done.set()
        # Ask before killing: a process killed while pipelines compile has them recorded as compiler crashes
        # (`pipeline-crashed.bin`) and their draws skipped from then on.
        if exit_code(run.pid) is None:
            run.ctl('quit', timeout=5)
            for _ in range(20):
                if exit_code(run.pid) is not None:
                    break
                time.sleep(.5)
        for pid in {run.pid, proc.pid}:
            if exit_code(pid) is None:
                kill(pid)
    run.note(outcome=outcome, code=code)
    result = dict(outcome=outcome, exit_code=code, seconds=round(time.monotonic() - run.t0, 1),
                  steps_done=run.steps_done, steps=len(run.steps), step_error=run.step_error)
    (folder / 'result.json').write_text(json.dumps(result, indent=1), encoding='utf-8')
    if host:
        # what the host and the engine wrote in the simulator's container, kept beside the run
        files = play_sim.hosted_files(sim, play_sim.bundle_id(exe), play_sim.game_of(a.folder)[0])
        for src, name in ((files / 'run.log', 'hosted-run.log'), (files.parent.parent / 'host.log', 'host.log')) if files else ():
            if src.is_file():
                shutil.copyfile(src, folder / name)
    if run.present_waits:
        meta['present_waits'] = True
        meta['window'] = None  # the scenario's launch-time window is no longer meaningful
        if a.shot_window:
            _, actual = play_events.from_log(folder / 'run.log')
            by_name = {play_route.shot_name(k): t for k, (t, _) in actual.items()}
            lo, hi = (by_name.get(k) for k in a.shot_window)
            if lo is not None and hi is not None and lo < hi:
                meta['window'] = [lo, hi]
            else:
                result['window_error'] = 'missing shot window'
                (folder / 'result.json').write_text(json.dumps(result, indent=1), encoding='utf-8')
        (folder / 'run.json').write_text(json.dumps(meta, indent=1), encoding='utf-8')
    print(play_report.write(folder))
    return folder


def ab_lanes(a, sc, name):
    """The scenario twice, translation in one piece (NXGFX_TRANSLATE_THREADS=0) then the default lanes, and ab.md
    in the second run's folder: anomaly counts, route distances and FPS side by side."""
    runs = []
    for label, env in (('serial', ['NXGFX_TRANSLATE_THREADS=0']), ('lanes', [])):
        b = argparse.Namespace(**vars(a))
        b.env = [*a.env, *env]
        b.label = '%s-%s' % (a.label or name, label)
        runs.append(start(b, sc, name))
    print(ab_report(name, runs))


def ab_report(name, runs):
    """ab.md in the second run's folder (serial run first); its text."""
    reps = [json.loads((f / 'report.json').read_text(encoding='utf-8')) for f in runs]
    kinds = [r['anomalies']['kinds'] for r in reps]
    md = ['# %s: serial vs lanes' % name, '', '- serial (NXGFX_TRANSLATE_THREADS=0): `%s`' % runs[0].name,
          '- lanes (default): `%s`' % runs[1].name, '',
          '| | serial | lanes |', '|---|---|---|',
          '| outcome | %s | %s |' % tuple(r['outcome'] for r in reps),
          '| off route | %s | %s |' % tuple(', '.join(r['off_route']) or '-' for r in reps),
          '| FPS mean (window) | %s | %s |' % tuple(r['metrics'].get('fps_mean') for r in reps)]
    for k in play_events.KIND_ORDER:
        if k in kinds[0] or k in kinds[1]:
            md.append('| %s (run / window) | %s | %s |' % (k, *('%d / %d' % (x[k]['total'], x[k]['in_window'])
                                                                if k in x else '-' for x in kinds)))
    dist = [{c['shot']: play_route.describe(c) for c in r['route']} for r in reps]
    for shot in sorted(set(dist[0]) | set(dist[1])):
        md.append('| route `%s` | %s | %s |' % (shot, dist[0].get(shot, '-'), dist[1].get(shot, '-')))
    (runs[1] / 'ab.md').write_text('\n'.join(md) + '\n', encoding='utf-8')
    return '\n'.join(md)


def with_route(scenarios, name):
    """The scenario `name`, held to another's route when it says `route = "<scenario>"`: the same route driven with
    extra control steps (nsmbu-fps: nsmbu with the frame rate switched on the way). Its checks are that scenario's
    and its shots are compared with that scenario's references; it keeps none of its own."""
    sc = dict(scenarios[name])
    route = sc.get('route')
    if route:
        if route not in scenarios or scenarios[route].get('route'):
            raise SystemExit('scenario %s: route = "%s" names no scenario with a route of its own' % (name, route))
        if sc.get('checks'):
            raise SystemExit('scenario %s: checks belong to its route scenario %s' % (name, route))
        sc['checks'] = scenarios[route].get('checks', {})
    return sc


def checkpoint(folder, scenarios):
    """A known-good run's declared shots become its scenario's route references (scripts/checkpoints.json)."""
    folder = Path(folder)
    name = json.loads((folder / 'run.json').read_text(encoding='utf-8'))['scenario']
    if scenarios.get(name, {}).get('route'):
        raise SystemExit('scenario %s is held to the references of %s: checkpoint a run of that scenario'
                         % (name, scenarios[name]['route']))
    checks = scenarios.get(name, {}).get('checks', {})
    if not checks:
        raise SystemExit('scenario %s declares no checks (scenarios.toml `checks = { shot = "what it shows" }`)' % name)
    stored = play_route.record(folder, name, checks)
    missing = sorted(set(checks) - set(stored))
    print('%s: references from %s for %s%s' % (name, folder.name, ', '.join(stored) or 'nothing',
                                               '; no shot for %s' % ', '.join(missing) if missing else ''))


def main():
    if len(sys.argv) > 2 and sys.argv[1] == 'report':
        print(play_report.write(Path(sys.argv[2])))
        return
    scenarios = load_scenarios()
    if len(sys.argv) > 2 and sys.argv[1] == 'checkpoint':
        checkpoint(sys.argv[2], scenarios)
        return
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('scenario', nargs='?', choices=sorted(scenarios))
    ap.add_argument('--list', action='store_true')
    ap.add_argument('--exe')
    ap.add_argument('--present-waits', action='store_true',
                    help='time waits of 4 s or longer by guest presents at 60 per scenario second')
    ap.add_argument('--shot-window', nargs=2, metavar=('FIRST', 'LAST'),
                    help='with --present-waits, measure between two named screenshot presents')
    ap.add_argument('--seconds', type=int, help='time limit (default: the scenario\'s)')
    ap.add_argument('--stall', type=int, default=30, help='seconds without a presented frame that count as hung')
    ap.add_argument('--diag', choices=['none', 'pipeline', 'render'], default='none',
                    help='pipeline: compile/wait logging; render: also CPU profiling')
    ap.add_argument('--env', action='append', default=[], help='NAME=VALUE for the game')
    ap.add_argument('--option', action='append', default=[], help='key=value ini option for this run')
    ap.add_argument('--real-save', action='store_true', help='use the title\'s real save folder')
    ap.add_argument('--owner-input', action='store_true',
                    help='a run the owner asked to play: pads, keyboard and mouse are read (by default a run is a '
                         'test run, NXRS_TEST_RUN=1: only the pipe and the replay drive the game)')
    ap.add_argument('--faults', action='store_true',
                    help='fault-triggered captures into <run>/faults (NXGFX_FAULT_SHOTS): the presented frame and '
                         'the one before at every engine anomaly or one-frame white/black flash')
    ap.add_argument('--ab-lanes', action='store_true',
                    help='run twice, NXGFX_TRANSLATE_THREADS=0 then the default lanes; ab.md compares anomaly '
                         'counts, route checks and FPS')
    ap.add_argument('--ios-sim', metavar='DEVICE',
                    help='macOS: run an iOS simulator build (--exe its .app folder) in that booted simulator, by '
                         'name or UDID (play_sim.py); a Switch title stops at the renderer\'s device check there')
    ap.add_argument('--host', metavar='APP',
                    help='with --ios-sim and --folder: the host that runs a game folder, as its simulator .app: the '
                         'reference host (nxrs-build ios-host --target ios-sim) or the mobile launcher\'s debug build')
    ap.add_argument('--folder', metavar='FOLDER',
                    help='with --ios-sim and --host: the game folder (<name>.nxrsgame, built with --target ios-sim '
                         '--ios-layout folder) the host runs')
    ap.add_argument('--label')
    a = ap.parse_args()
    if a.shot_window and not a.present_waits:
        ap.error('--shot-window requires --present-waits')
    if a.list or not a.scenario:
        for name, sc in sorted(scenarios.items()):
            print('%-14s %-38s %4d s  %s' % (name, sc['title'], sc['seconds'], sc.get('about', '')))
        return
    if a.ab_lanes:
        ab_lanes(a, with_route(scenarios, a.scenario), a.scenario)
    else:
        start(a, with_route(scenarios, a.scenario), a.scenario)


if __name__ == '__main__':
    main()
