# Muse handoff — muse-pc-bridge

## What this is

A small Python (stdlib-only) agent the owner runs on his Windows PC so
Muse can do full-shell work on the PC over Tailscale, plus a thin
CLI client Muse uses from the VM. Full shell access with a mandatory
audit log is the owner's explicit decision (2026-11-04) — see
`docs/DESIGN.md` for the threat model.

## State (2026-11-04): v0 foundation built, VM-verified, NOT yet installed

**Version:** agent `0.1.0`. Branch: `muse-pc-bridge/foundation`.

### Implemented

- `agent/bridge_agent.py` — ThreadingHTTPServer agent:
  - `--init` writes `config.json` with a `secrets.token_urlsafe(32)`
    token, printed once; refuses to overwrite an existing config.
  - Bearer-token auth on every `/v1/*` route, compared with
    `hmac.compare_digest`; 401 JSON on failure. Token never logged.
  - Endpoints: `GET /v1/status`, `POST /v1/exec` (powershell via
    pwsh-or-powershell / cmd / posix; timeout with process kill;
    per-stream truncation at `max_output_bytes`), `GET /v1/file/list`,
    `GET /v1/file/get` (16 MiB cap → 413), `POST /v1/file/put`.
  - File paths confined to `allowed_file_root`: absolute paths,
    Windows drive-letter paths, and `..` escapes rejected with 400.
  - Audit: JSONL, one entry per request including `auth_failed`,
    plus `server_start`/`server_stop`; lock-guarded; a failed audit
    write warns on stderr instead of crashing the server.
  - Loud stderr warning if `host` is `0.0.0.0`/`::`.
  - Ctrl+C shuts down cleanly with a `server_stop` audit line.
- `client/bridge_client.py` — `status`, `exec`, `list`, `get`, `put`
  subcommands; base URL/token from flags or `MUSE_PC_BRIDGE_URL` /
  `MUSE_PC_BRIDGE_TOKEN`; verifies sha256 on get/put; non-zero exit
  on HTTP errors with the error body printed.
- `scripts/start-bridge.cmd` — visible console = running indicator +
  kill switch. `scripts/install-autostart.ps1` — OPTIONAL logon task
  that opens the same visible console.
- `config.example.json`, `.gitignore` (config.json, logs/,
  bridge-files/ are never committed).

### Verified (Muse's Linux VM, Python 3.12.3, 2026-11-04)

- `python3 -m unittest discover -s tests -v` → **10 tests, OK**
  (auth 401s, status fields, exec echo/exit-code/timeout, put→get
  round-trip with sha256, list, path-escape rejection with no file
  created outside the root, audit contents + token-absence).
- Manual smoke: `--init` generated config + 43-char token; a live
  agent on 127.0.0.1:8765 served the client CLI for status, put,
  list, get, and exec; the audit log recorded the requests and did
  not contain the token.

### NOT verified (owner-PC only — do not claim otherwise)

- Windows execution: PowerShell/cmd shells, `start-bridge.cmd`
  console behavior, NTFS path handling.
- Binding to a real Tailscale `100.x` address and reachability from
  the VM over the tailnet; Windows Firewall behavior.
- The autostart task on the owner's machine.
- The test suite passing under Windows Python (it is written to, via
  per-platform shell selection, but has not run there yet).

## Decisions on record

- **Full shell, no allowlist** — owner, 2026-11-04. Do not quietly
  reintroduce restrictions; changes to this posture need the owner.
- **Audit log is non-negotiable** — every request, including auth
  failures and lifecycle events.
- **Tailnet-only binding** by configuration; wildcard bind warns.
- **Visible console run model** in v0 — no Windows service — so the
  running state and kill switch are obvious.
- Stdlib only; no third-party dependencies anywhere in the project.

## Next steps

1. Owner installs on the PC per `docs/INSTALL_WINDOWS.md` (includes
   running the suite on Windows and a local client check), then hands
   Muse the tailnet IP + port + token out-of-band.
2. Muse verifies `status` from the VM over the tailnet and records
   the result here.
3. First real task through the bridge; review the PC-side audit log
   with the owner afterward.
4. **v1 plan recorded** in `docs/V1_PLAN.md` (2026-11-04, owner's
   direction): async jobs, native screenshot + host input, service
   form + self-update, chunked files with server-side hashes, a real
   client library. It supersedes this earlier v0.2 sketch; an approval
   mode is an explicit non-goal in the plan (owner's full-access
   decision stands).

## State update (2026-11-04, later the same day)

- Installed on the owner's PC at `D:\shiny-dollop\projects\muse-pc-bridge`
  via the delegated install handoff; that install reported the suite
  passing 10/10 under Windows Python.
- Tailnet link verified firsthand by Muse from the VM: an
  unauthenticated request returns 401; authenticated status, exec,
  and a file put/list/get round trip (SHA-256 verified) all passed.
- The bridge then carried a full day of production work on the PC
  (packaged-app validation, Gradle and Godot runs, a QEMU guest
  update cycle). The friction observed that day is the evidence base
  for `docs/V1_PLAN.md`. Connection details (IP, token) stay
  out-of-band per the hard rules — never in this repo.

## State update (2026-11-04 night): v1 built, VM-verified, NOT yet staged on the PC

**Version:** agent `1.0.0`. Built overnight per `docs/V1_PLAN.md` in
five slice commits on `muse-pc-bridge/foundation` (draft PR #27):
S1 `1347b9a` (jobs/processes/sessions core), S2 `488bc29` (eyes/
hands), S3 `db4947c` (supervisor + self-update), S4 `b91d0b6`
(files/client), S5 `6440762` (hardening tests), plus this docs pass.
Every push verified via ls-remote. The live PC agent is untouched
and still runs v0.1.0.

### What v1 adds (all in the S1–S5 commits above)

- **Jobs:** `POST /v1/exec` submits a job (202 + job id); polling
  with byte offsets; cancel; `wait_s` keeps the v0 inline shape.
  Client disconnects can no longer lose work. Detached processes
  with log files + a persisted registry. Interactive sessions (PTY
  on POSIX, pipes on Windows — stdlib has no ConPTY).
- **Eyes/hands (Windows):** screenshot captured in-agent via ctypes
  GDI + a pure-Python PNG encoder (no script-based capture pattern
  anywhere — see DESIGN.md); SendInput host input; clipboard;
  UI Automation through the bundled fixed `agent/helpers/uia.ps1`.
  Off Windows these return 501 and list in `platform_limited`.
- **Lifecycle:** `agent/supervisor.py` (visible console, crash
  restart with backoff, supervisor-status.json) and self-update:
  the agent stages bundles (`agent/bridge_update.py`, SHA-256 +
  manifest verified, zip-slip guarded); the supervisor applies at a
  restart boundary with backup, health-checks, and **rolls back
  automatically** on failure. `scripts/bridge-service.ps1` manages
  a per-user logon task for the supervised form — owner-run only;
  **nothing was installed on the PC during this build**.
- **Files/client:** chunked resumable uploads (persisted under
  `state/`), ranged downloads, server-side SHA-256, tree/mkdir/
  move/delete, configurable multi-root file config. The client is
  now a real library (`BridgeClient`) with the v0 CLI preserved.
- **§5 audit changes (owner approved the plan as a whole; listed
  here distinctly for review):** (1) size-based audit rotation
  (`audit_max_bytes` 10 MiB, `audit_keep` 5; 0 disables); (2) new
  `job_finish` audit events carrying job_id, exit code, byte totals,
  and stdout/stderr SHA-256s; (3) job-related request entries may
  carry `job_id` / `output_sha256` fields; (4) new
  `GET /v1/audit/tail` endpoint; (5) auth-failure rate limiting —
  blocked attempts still audited as `auth_failed` with
  `"rate_limited": true`, correct-token requests from a blocked IP
  still succeed. No entries were dropped, reordered, or redacted;
  every `/v1/*` request is still audited.

### Verified (Muse's Linux VM, 2026-11-04 night)

- `python3 -m unittest discover -s tests` → **57 tests, OK
  (1 skip: the Windows-only real-capture test)** — 10 v0 + 47 v1
  across jobs/platform/lifecycle/files/hardening suites.
- Client CLI smoke against a local v1 agent: status, exec, put,
  get, jobs, hash, audit-tail, update-status all exit 0, hashes
  verified.

### NOT verified — PC staging still pending, and why

The overnight build session could reach the live bridge through
the tunnel (an unauthenticated request returned 401 as expected)
but the live token was **not present in the build session's
environment**, so no authenticated staging run happened. Nothing
was deployed to the PC; the live checkout, its config, and the
running v0.1 agent were not touched. Staging procedure, ready to
run from a session that has the token:

1. Copy the v1 `agent/` + `client/` files through the live bridge
   into `D:\bridge-work\bridge-v1-stage\` (never the live checkout).
2. In the staging dir on the PC, create a staging config (host =
   the PC's tailnet IP, **port 8766**, its own staging token kept
   only in the staging dir, file root + state + audit under the
   staging dir) and start the v1 agent detached.
3. Through the tunnel against 8766: status/capabilities; job
   submit/poll/cancel + submit-now-fetch-later; detached process
   spawn/kill; **real screenshot** (verify PNG magic + dimensions
   + SHA-256); hash endpoint; chunked round-trip of a multi-MB
   file via the new client library with SHA-256 verification;
   input limited to cursor query/zero-distance move; UIA window
   enumeration (+ a Notepad tree read, then close Notepad);
   clipboard set-then-restore.
4. Kill the staging agent, confirm 8766 is closed and 8765 still
   healthy, leave the staging files in place, record results here.

Also still unverified anywhere: the v1 suite under Windows Python,
the supervisor/service scripts on Windows, a staged self-update
apply cycle on the PC, and the plan's elapsed-time exit criteria
(reboot survival, a week unattended).

### Cutover (owner, when ready — see INSTALL_WINDOWS.md upgrade path)

The first cutover cannot use v1 self-update (v0.1 has no staging
endpoint): stop the v0 console, update the checkout, run the suite
on Windows, restart — via `scripts\start-bridge.cmd` (same as v0)
or the new supervised form. Installing the supervised logon task
(`scripts\bridge-service.ps1 -Action install`) may prompt for UAC —
that step is the owner's to run. A `v1.0.0` tag is prepared but NOT
applied; the owner applies it after cutover:

```
git tag -a v1.0.0 -m "muse-pc-bridge v1.0.0" <v1-tip-commit>
git push origin v1.0.0
```

## State update (2026-11-04 night, later): screenshot PNG defect — found by PC staging, fixed, VM-verified

The first PC staging run of v1 (second instance on port 8766) found
a defect the VM suite could not: `GET /v1/screenshot?format=png`
returned HTTP 500 with `{"error": "internal error: argument 1:
OverflowError: int too long to convert"}`, while `format=bmp` on the
same staging agent returned 200 with a real 1536x864 capture and a
correct SHA-256.

**Root cause** (`agent/bridge_agent.py`: `capture_screen`, plus
`_monitor_rects`): the ctypes GDI capture declared
`restype = ctypes.c_void_p` for the handle-returning calls — so
handles came back as full pointer-sized Python ints — but never
declared `argtypes` for any user32/gdi32 function. With undeclared
signatures, ctypes passes Python ints through the platform C long
conversion, which is 32-bit on Windows; any HDC/HBITMAP handle
value above INT_MAX then raises exactly the observed error at
argument 1 (a handle in every capture-path call). Both formats
share `capture_screen`, so the PNG/BMP difference in staging was
which requests happened to draw a high handle value, not the
encoders: the pure-Python `encode_png`/`bgra_to_rgba` path was
verified innocent by round-tripping 1536x864 and 3840x2160
synthetic frames on the VM (structure + per-chunk CRC +
pixel-exact decode), and the pre-existing encoder tests only ever
used tiny images.

**Fix:** `_declare_capture_signatures()` in `bridge_agent.py`
declares argtypes + restype for all ten user32/gdi32 functions the
capture path calls (every handle slot `c_void_p`) and runs at the
top of `capture_screen`; `_monitor_rects` likewise declares
`EnumDisplayMonitors`, and its callback's LPARAM parameter is now
`c_void_p` (was `c_double`). No other behavior change.

**Regression coverage** (`tests/test_v1_platform.py`, 12 → 14):
`test_png_roundtrip_real_capture_size` runs the full
BGRA→RGBA→PNG path at 1536x864 and decodes it end to end;
`test_capture_signatures_declared` pins the declared signature
table using stand-in function objects (the capture itself remains
Windows-only). The signature test was confirmed to error against
the pre-fix agent code.

**Verification state:** full suite on Muse's Linux VM after the
fix: **59 tests, OK (1 skip)** — the skip remains the Windows-only
real-capture test. That is a VM result only. **Live Windows
re-verification of `format=png` is PENDING** the staging session's
re-run on the PC; BMP was verified live on Windows by that session
(200, 1536x864, SHA-256 correct). Noted for a future pass, not
touched by this fix: the same undeclared-signature pattern exists
in the jobs process-exit helper (`OpenProcess` /
`GetExitCodeProcess` near the top of `bridge_agent.py`).

## State update (2026-11-04 night, later still): same signature defect class fixed in pid_alive + clipboard

The future pass noted above has now happened. The whole Windows
ctypes surface of the agent was audited for the undeclared-
signature class (a pointer-sized handle or size value crossing a
ctypes call without declared `argtypes`/`restype`):

**Fixed — `pid_alive` (jobs/process liveness, core path):**
`OpenProcess` had no declared `restype` (HANDLE truncated to the
default `c_int`) and `GetExitCodeProcess` / `CloseHandle` had no
`argtypes`, so the handle was passed on through the 32-bit Windows
C long conversion — the identical latent failure to the screenshot
one: intermittent `OverflowError: int too long to convert`
whenever the OS handed out a handle above INT_MAX.
`_declare_process_signatures()` now declares all three
(`OpenProcess`, `GetExitCodeProcess`, `CloseHandle`; handle slots
`c_void_p`) and runs at the top of `pid_alive`'s Windows branch.

**Fixed — clipboard path (`clipboard_get` / `clipboard_set`):**
the handle-returning calls already declared `c_void_p` restypes,
but nothing declared `argtypes`, so the HGLOBAL was passed on to
`GlobalLock` / `GlobalUnlock` / `GlobalFree` /
`SetClipboardData` through the same 32-bit conversion, and
`GlobalAlloc`'s size parameter is `SIZE_T` (pointer-sized), not
the assumed 32-bit long. `_declare_clipboard_signatures()` now
declares the full table (OpenClipboard, CloseClipboard,
EmptyClipboard, GetClipboardData, SetClipboardData, GlobalAlloc,
GlobalLock, GlobalUnlock, GlobalFree), replacing the ad-hoc
per-function restype lines.

**Inspected, not in the class, no change:** the capture path
(fully declared by the screenshot fix); `SendInput` (arguments
are small ints plus a ctypes INPUT array passed by reference;
return is a UINT count); `GetSystemMetrics` (int in, int out);
`GetCursorPos` (takes a `byref` POINT, returns BOOL).
`agent/supervisor.py` and `agent/bridge_update.py` use no ctypes
at all — so the self-update / rollback path contains no instance
of this defect class.

**Regression coverage** (`tests/test_v1_platform.py`, 14 → 16):
`ProcessSignatureTests.test_process_signatures_declared` and
`ClipboardSignatureTests.test_clipboard_signatures_declared` pin
the two new declared tables with stand-in function objects, in
the same style as `CaptureSignatureTests`. Both were confirmed
to fail (errors=2) against the pre-fix agent code and pass with
the fix.

**Verification state:** full suite on Muse's Linux VM: before
59 tests OK (1 skip), after **61 tests, OK (1 skip)** — the skip
remains the Windows-only real-capture test. That is a VM result
only. **Live Windows verification of these two paths is PENDING**
and rides on the parent session's staging re-run on the PC (the
jobs-liveness and clipboard endpoints exercised against the
staging instance), alongside the still-pending `format=png`
re-verification.

### State update — 2026-11-04 night, final: PC staging verification COMPLETE

The parent session (the one holding the live bridge token) ran the
staging procedure from this handoff against tip `232b6d3`: the v1
agent was deployed to `D:\bridge-work\bridge-v1-stage`, port 8766,
with its own staging config and token. Verified live on Windows
(AthenZ971): `/v1/status` reports version 1.0.0 with the full
capability list; job submit → poll → done with correct output, and
job cancel → killed; `file/put` plus the server-side SHA-256
endpoint agree with the local hash; a chunked upload (200,000 B in
64 KiB chunks) completed with a matching final hash; the audit
tail shows `job_finish` events carrying output hashes; UIA
`windows` enumeration returned real window data; clipboard GET
returned 200 on the newly declared signature path; BMP capture
returned a real 1536x864 frame; and, after the two signature
fixes, `format=png` returned 200 with a valid PNG — the frame
shows the staging agent's own console banner ("muse-pc-bridge
1.0.0 listening"). Capture-resolution note: 1536x864 is the
DPI-scaled logical desktop size (the host display is 3840x2160 at
250% scaling); the agent is not DPI-aware yet.

The staging agent was then stopped (port 8766 closed) and the
transfer artifacts removed; the live v0.1 agent was never touched
and reported healthy afterwards. Still NOT verified anywhere: the
suite under Windows Python, the supervised service form, and
self-update apply on the PC — those ride on the owner's cutover
checklist (see the overnight report in `docs/V1_PLAN.md` terms:
staging first, then the manual first cutover, UAC step owner-only).

### State update — 2026-11-05 morning: first Windows Python suite run found 2 defects; both fixed on this branch

The cutover attempt ran the suite under Windows Python on the PC
(Windows 11, Python 3.14.2, checkout pulled to tip `bc48202`; the
running live agent is still v0.1, loaded in memory — it was not
stopped). Result: **61 tests, FAILED (failures=1, errors=1,
skipped=4)** in 37.7s. The 4 skips are the expected
platform-conditional ones (`test_{screenshot,input,clipboard,uia}_501_off_windows`
in `tests/test_v1_platform.py`); the Windows-only real-capture
test ran and passed. Everything else passed, including jobs,
files, the self-update rollback cycle, and hardening. The
cutover paused at this gate — the suite must be green on Windows
before the live agent is stopped. Two defects:

**Defect 1 — product bug: pipe-pump output starvation**
(FAIL `test_v1_jobs.JobsTestCase.test_session_roundtrip`).
`Session._pump_pipe` did `self.proc.stdout.read(65536)`;
`Job._pump` used the same `stream.read(65536)` pattern.
`BufferedReader.read(n)` blocks until *n* bytes arrive or EOF.
A job's exit eventually EOFs, but an interactive session's shell
never does — its output (a few hundred bytes) starved
indefinitely. Confirmed live over the API against a staging
agent on Windows: both powershell and cmd sessions returned
empty output forever. POSIX never saw it because sessions there
use the PTY path (`os.read` returns what is available). **Fix:**
both pumps now read through a shared `_read_available()` helper
in `agent/bridge_agent.py` that uses `read1()` — a single raw
read returning whatever is available — so partial output lands
in the buffer promptly. The PTY pump is unchanged. Jobs gain
the same fix: early output is now visible via the API while a
job is still running, as the v1 incremental-output design
intends.

**Defect 2 — test harness only** (ERROR `tearDownClass
(JobsTestCase)`): `PermissionError: [WinError 32]` deleting
`state/processes/<id>.err.log` during temp-dir cleanup — a
detached process the tests spawned still held its log files
open, and Windows refuses to delete open files (POSIX allows
it, so the VM never saw it). **Fix (tests only, no agent change
— holding log handles for live tracked processes is by
design):** `tearDownClass` now kills any spawned detached
processes through the API and waits until none report alive
before cleanup, and the cleanup itself retries briefly on
`PermissionError`.

**Regression coverage** (`tests/test_v1_jobs.py`, 12 → 14):
`PipePumpRegressionTests.test_session_pipe_output_streams_while_shell_alive`
forces the pipe path (IS_WINDOWS patched, echo child as the
shell) and asserts output reaches the buffer while the child is
still alive — **confirmed to fail against the pre-fix agent**
(fix stashed: buffer empty, the Windows symptom) and to pass
with the fix. `JobsTestCase.test_job_output_visible_while_job_still_running`
asserts a job's first line is visible via the API while its
state is still `running`.

**Verification state:** full suite on Muse's Linux VM after
the fix: **63 tests, OK (1 skip)** — the skip remains the
Windows-only real-capture test. That is a VM result only.
**Windows re-verification is PENDING**: the parent session will
re-pull the PC checkout and re-run the suite under Windows
Python before the cutover resumes. The Windows suite is NOT
claimed green. Also still unverified: the supervised service
form and self-update apply on the PC.

### State update — 2026-11-05 morning, final: CUTOVER COMPLETE, v1.0.0 LIVE

The owner approved the staging-assisted cutover (staging instance
babysits while the live agent is swapped) and was present for it.

- **Windows suite GREEN**: after the pump/teardown fixes
  (`14970e4`), the PC checkout was re-pulled and the full suite
  run under Windows Python: **63 tests, OK (skipped=4)** — the
  four skips are the off-Windows 501 assertions, skipped by
  construction on Windows. One flake is on record: the jobs
  `tearDownClass` error (WinError 32 on a detached-process log)
  appeared in two full-suite runs and in neither the isolated
  module run nor the green full run — a Windows handle-release
  race in test cleanup, not product behavior; the teardown retry
  window was widened (40 × 0.5 s) in the same commit as this note.
- **One more defect found by the cutover itself**:
  `scripts/bridge-service.ps1` install failed on its first-ever
  Windows run — the local `$action` variable collided with the
  `$Action` parameter (PowerShell names are case-insensitive) and
  tripped the parameter's ValidateSet. Fixed at `d0f787b`
  (renamed to `$taskAction`); install then succeeded.
- **Cutover sequence as executed**: staging agent (8766)
  verified up → v0.1 agent (pid 36060) and its launcher console
  stopped through staging → service install (registered the
  per-user logon task "Muse PC Bridge (supervised)"; **no UAC
  prompt was required**) → `-Action start` → supervisor running,
  agent pid 40472, port 8765 listening.
- **Live verification against the production install** (owner's
  real token, port 8765): `/v1/status` reports **1.0.0** with 18
  capabilities; a job ran to done; an interactive **PowerShell
  session round-tripped** (`echo` marker returned — the pump fix
  proven end-to-end); a native **PNG screenshot** returned a
  valid 1536x864 frame. The staging agent was then stopped (8766
  closed) and the live agent re-confirmed healthy.
- The `v1.0.0` tag is applied at the tip containing this note.
- Still unverified (unchanged, honestly): self-update *apply*
  on the PC (nothing has been staged/applied through it yet) and
  the plan's elapsed-time criteria (reboot survival, a week
  unattended) — those are now running in production and will be
  proven by time, not by claim.

## 2026-11-05 afternoon — avatar-display supervisor form (owner's request)

The owner asked for the bridge's display to be Muse's avatar in a
floating window, animated by what the bridge is doing, instead of
the console window. Built as a third supervisor form beside the
console forms (nothing replaced):

- `agent/supervisor_gui.py` — the same `Supervisor` core hosted by
  a tkinter floating window (always-on-top, draggable, ✕ and
  right-click "Stop bridge"). Closing/stopping the window stops
  supervisor + agent: the kill-switch semantics are unchanged, and
  the window is the visible indicator (no hidden mode). Stdlib
  only (tkinter ships with Python). Launched console-free via
  `scripts/start-bridge-gui.cmd` (pyw/pythonw; supervisor prints
  go to `state/supervisor-gui.log`).
- `agent/display_state.py` — pure mapping from real signals
  (supervisor-status.json, agent /v1/status, update status) to
  idle / working / session / connecting / celebrate / alert.
  Nothing is faked: the avatar reflects bridge activity only.
- The window also publishes its current state to
  `state/display-state.json` on every change — a read-only local
  hook other apps on the PC (e.g. the owner's desktop pet) can
  observe. No token material, no new network surface, no new
  inputs to the bridge.
- Assets: `agent/assets/avatar/*.gif`, one loop per state,
  rendered from the avatar's own state-variant videos. They MUST
  stay full-frame GIFs (see below).

**Verification (owner's PC, temporary instance, port 8768,
production untouched throughout — uptime continuous):** the full
live state sequence was observed via display-state.json and
PrintWindow captures — idle → working (job running) → session
(session open) → connecting (sampled in an agent-kill restart
gap) → idle; supervisor restarts work under the GUI form; the
kill switch (WM_CLOSE) stopped everything and, after the fix
below, `supervisor-status.json` ends at "stopped". Temp instance
and all staged files were removed afterward. VM suite: 80 tests
OK (1 skip), including 17 new display tests.

**Defects the PC run found (all fixed, regression-noted):**
1. Window placed off-screen: geometry was computed before the
   first animation frame set the window's real size. The window
   now stays withdrawn until the first frame is applied, then
   places itself bottom-right.
2. Tk does not composite GIF difference frames: ffmpeg's default
   GIF output rendered as a speckled ghost after frame 0. Assets
   regenerated with `-gifflags -offsetting-transdiff` (full
   frames), 192-color palette, bayer dithering. Do not
   re-encode them with default GIF settings.
3. Synchronous GIF loading froze the window before it could
   appear (Tk re-scans the file per -index frame). Loading is now
   lazy and chunked; playback cycles frames as they arrive.
4. A window-close stop left `supervisor-status.json` stale at
   "running" (the process exited before the supervisor thread's
   final write). `main()` now joins the supervisor thread briefly
   at shutdown so the file records "stopped".

**Observation:** the agent's full-screen screenshot does not show
the avatar window (the capturing agent process is DPI-virtualized;
the GUI is per-monitor DPI-aware). The window's rendering was
proven by Win32 rect + `PrintWindow` + state files instead. A
human at the PC sees the window normally.

**Production switch (2026-11-05 evening, owner's go):** the
console production was stopped and its logon task disabled (kept,
disabled, as the rollback path). One hard lesson: the stop was
issued through a throwaway monitor instance on port 8768, and
`bridge-service.ps1 -Action stop` kills bridge python processes
broadly — it took the monitor down with production, leaving no
remote channel until the owner started the GUI form by hand at
the PC. Never run a service stop through a sibling instance
without reading its process-matching scope first. The owner then
launched `start-bridge-gui.cmd` himself; a new logon task
**"Muse PC Bridge (avatar)"** (enabled, Ready) now autostarts
the GUI form, and the avatar window + live `display-state.json`
were verified on production after the switch. The celebrate/alert
states remain unit-tested only (never driven live).

## 2026-11-05 evening — transparent avatar (owner's request)

The owner asked for the floating window's background to be
transparent. Two halves:

- **Assets regenerated with the backdrop keyed out.** The source
  videos sit the character on a near-white backdrop. Keying =
  pixels similar to the backdrop AND connected to the frame
  border (flood/labelling), plus 1 px of foreground erosion to
  strip the bright fringe — connectedness is what protects the
  pale skin and the black dress (neither touches the border as a
  similar-coloured region). Full frames, 320×320, 10 fps, one
  shared 255-colour palette per GIF + palette index 255 as the
  transparent colour; per-frame transparency runs 42–66%. The
  full-frame rule from the 2026-11-05 defect list still applies.
- **Window colour-key:** `supervisor_gui.py` sets Tk's
  `-transparentcolor` to a magenta key (`KEY = "#ff00ff"`, absent
  from the art) on the root and every label, so on Windows only
  the character and the status line are visible and clicks pass
  through the transparent parts. If the attribute is unsupported,
  the window falls back to the original dark box. The alert flash
  no longer repaints the whole window background (that would
  defeat the keying) — it flashes the status strip only; the
  alert GIF's red border is unchanged.

VM suite: **81 tests OK (1 skip)** — the new test is byte-level
(every GIF must declare a transparent colour in a Graphic Control
Extension). **PC verification (same evening):** production
checkout pulled; the GUI form was restarted via its own kill
switch (a detached restarter posted WM_CLOSE, waited for the
port to close, then started the "Muse PC Bridge (avatar)" task —
no sibling-instance stop this time). A screen grab of the new
window's region shows the working animation composited straight
over the desktop wallpaper/taskbar: no backdrop box, no key
colour, status line and ✕ floating over the desktop. The
owner's desktop pet, running at the same time, kept polling the
state file throughout.

## 2026-11-08 — Codex PR #27 findings fixed (branch `codex-fixes/pc-bridge`)

Codex reviewed the merged v1 PR (#27) and left four findings; the
owner directed fixing all of them. Each was verified against the
code first (all four real), reproduced by a regression test that
failed pre-fix, then fixed minimally:

1. **P1 — update staging path traversal** (`agent/bridge_update.py`):
   `stage_update()` joined the caller-supplied `version` onto the
   staging root and `rmtree()`d the result before any bundle
   verification; an absolute or `..` version deleted an arbitrary
   directory. Fix: `_validate_version()` requires a single safe
   path component, plus a resolved-containment check, before
   anything is removed.
2. **P2 — client job polling skipped output**
   (`client/bridge_client.py`): `job_wait()` advanced its offsets
   to the stream totals (`stdout_bytes`), but one response carries
   at most 256 KiB — a 600,000-byte job returned only 262,144
   bytes. Fix: request an explicit slice size, advance offsets
   only past bytes actually returned, and drain a finished job
   before returning.
3. **P1 — file/tree followed symlinks out of the root**
   (`agent/bridge_agent.py`): the recursion applied no containment
   check to descendants. Fix: each child is resolved and checked
   against the file root; escapes are skipped (never listed or
   followed), inside-root links still work — per AGENTS.md §10.
4. **P1 — supervisor stop bypassed the audited shutdown**
   (`agent/supervisor.py`, `agent/bridge_agent.py`): a normal stop
   terminated the agent, so the audit log kept `server_start`
   with no `server_stop`. Fix: the agent routes SIGTERM (POSIX)
   and SIGBREAK (Windows) through the same shutdown path as
   Ctrl+C, so `main()`'s finally writes `server_stop`; the
   supervisor sends CTRL_BREAK_EVENT on Windows (child now spawns
   in its own process group) and keeps forced termination as the
   fallback after the grace timeout.

**Verified (Muse's Linux VM, 2026-11-08):** full suite
**88 tests, OK (1 skip)** — the skip is the pre-existing
Windows-only real-capture test. The POSIX graceful-stop path is
proven end-to-end with the real agent (direct SIGTERM and via
`Supervisor._stop_child()`).

**NOT verified:** the Windows CTRL_BREAK_EVENT graceful stop
(needs the owner's PC), and no deployment was made — the
production bridge on the PC still runs the pre-fix v1.0.0 build.
Deploying this branch is a separate owner-directed step.

## 2026-11-08 — v1.1 features built (branch `muse-pc-bridge/v1-1-features`), VM-verified, NOT deployed

The owner directed the bridge v1.1 wish list ("Build them in
then", 2026-11-08) and barred PC testing that day — so this was
built entirely on the VM: **no PC contact, no deployment, no task
installed**. Agent version is now `1.1.0`.

**What was built** (one commit per feature on top of main
`822083c`, which already carried the PR #46 fixes):

1. **UAC consent detection + signal** (`bd22931`). A `UacMonitor`
   in the agent polls `consent.exe` presence via a Toolhelp32
   snapshot (ctypes signatures declared per the house discipline).
   Surfaces: `/v1/status` gains `uac_prompt: {active, since}`;
   audit events `uac_prompt_shown` / `uac_prompt_cleared`
   (presence/duration only — never credential content); the
   display mapping sends an active prompt to the avatar's alert
   art with the distinct label "Approval needed at PC". Poll
   interval is config `uac_poll_interval_s` (default 2.0). The
   probe is a no-op (False) off Windows and on any probe failure.
2. **Boot-surviving core** (`e32561a`). `supervisor.py --headless`
   is the core form (pythonw, prints to
   `state/supervisor-core.log`), started at boot by the new
   "Muse PC Bridge (core)" SYSTEM task (`scripts/bridge-core.ps1`
   + `start-bridge-core.cmd`) — bridge up before/without logon.
   The supervisor (all forms) now publishes `display-state.json`
   itself; the avatar window no longer writes it. The GUI probes
   first and **attaches display-only** when a core answers (with a
   short retry only while a core reports a transient state — the
   logon/boot race); its menu then reads "Close avatar (bridge
   keeps running)". A non-bridge answer on the port refuses
   startup. No core → the historical own-supervisor form.
   Rollback = uninstall the boot task, return to a logon form;
   config/token/state/audit are shared and untouched.
3. **Wake-on-LAN** (`3b22829`). `POST /v1/wol {mac, broadcast?,
   port?}` sends the 102-byte magic packet from the PC (token +
   audit, `wol` capability), client `wol()` + CLI. Standalone
   `scripts/wol-send.py` covers waking the bridge PC itself, with
   the honest prerequisite in its docstring: some other always-on
   LAN device must send the packet — a sleeping PC runs no agent.
4. **Detached GUI launch** (`262c73e`). `POST /v1/processes` with
   `{"gui": true, "executable", "args"}` spawns the executable
   directly — the tracked pid is the app, not a shell wrapper that
   exits on handoff (the Milky Way Godot defect). Windows spawn
   also requests breakaway-from-job, retrying without it when
   refused. Records persist/report `"gui"`. Client `process_spawn`
   gains `gui/executable/args`; CLI gains `spawn-gui`.

**Verified (Muse's Linux VM, 2026-11-08):** baseline before the
work **88 tests, OK (skipped=1)**; after, **full suite 132 tests,
OK (skipped=3)**. The two new skips are the WoL live-delivery
tests: this VM's sandbox refuses ALL outbound UDP (EPERM on a
plain loopback send, verified separately), so they skip with the
reason stated and run where UDP is permitted; the WoL route is
otherwise proven end-to-end with the sender stubbed and the
packet bytes proven exactly.

**NOT verified — PC-verification pending** (activation/checklist
in `docs/INSTALL_WINDOWS.md`, list in `docs/TEST_PLAN.md`): the
consent.exe probe against a real UAC prompt; a real GUI app
spawned via gui mode; a magic packet waking a real machine (both
directions); the boot task firing as SYSTEM, the agent answering
before logon, and the avatar attaching on the real desktop.
Deploying 1.1.0 and activating the boot core are separate
owner-approved steps — do not treat this branch landing as either.

---

**Script encoding fix (2026-11-08, later):** the owner's first
interactive run of `bridge-core.ps1 -Action install` failed to
parse on the PC -- Windows PowerShell 5.1 reads BOM-less `.ps1`
files as ANSI, and the UTF-8 em dashes in the scripts decoded to
bytes including a stray `"`, cascading into "Missing closing
'}'" parse errors. All 8 shipped `.ps1`/`.cmd` files carried em
dashes (21 total); all replaced with `--`, files now byte-pure
ASCII. `tests/test_script_encoding.py` guards this (fails on the
pre-fix files, passes now). Suite: **149 tests, OK (skipped=3)**
on the VM. **Owner-PC proof (same day, via the live bridge,
parse-only, non-elevated):** the PC checkout pulled the fix
(`c7b93bd` -> `c6c816c`, fast-forward) and Windows PowerShell's
own parser (`Parser::ParseFile`) reported **0 parse errors** for
each of `bridge-core.ps1`, `bridge-service.ps1`,
`install-autostart.ps1`, and `agent/helpers/uia.ps1`; a byte scan
on the PC confirmed **0 non-ASCII bytes** in all 8 shipped
scripts (`.ps1` + `.cmd`). Production was not restarted. The
install itself remains the owner's interactive run.

---

**Codex PR #47 re-review fixes + owner-PC suite (2026-11-08,
later still):** the owner ran the install interactively — the
"Muse PC Bridge (core)" boot task is now REGISTERED on the PC
(State=Ready, confirmed from the owner's elevated shell; the
agent's UAC monitor caught the consent prompt live, audit pair
`uac_prompt_shown`/`uac_prompt_cleared` present). Codex's
re-review of the broker fix round left two findings; both were
verified real and fixed. (P1, commit `7664444`) The agent and
the session helper append to ONE audit log through separate
`BridgeCore` instances whose threading locks cannot coordinate
rotation, so both could rotate from the same stale size and
discard retained entries: `audit()` now wraps rotate+append in
a per-path shared threading lock plus an OS file lock on a
sidecar (`audit.jsonl.lock`), degrading to the previous unlocked
behaviour with a warning if the lock cannot be taken (never a
crash, never a dropped entry; no content or policy change).
(P2, same commit) Brokered GUI spawns lived only in the helper's
registry while `GET /v1/processes` and the `/v1/status` counts
read only the local one; both now merge the helper's records
(tagged `via: session-helper`), degrading to local-only when no
helper answers. Regression tests were demonstrated failing
pre-fix (the audit race lost primed entries 6/6 on the VM in its
first form; the brokered spawn was absent from the main listing).
**VM suite: 153 tests, OK (skipped=3).** Owner-PC verification
ran as bridge jobs (production 1.1.0, avatar form, stayed up;
checkout pulled by fast-forward each time): at `7664444` and
again at `73f53ab` the PC suite ran 153 with ONE failure — the
new audit race test losing a retained archive. That failure was
traced to the TEST's byte accounting, not the lock: Windows text
mode writes CRLF, so a line occupies `len+2` bytes on disk while
the core accounts `len(line)+1`, and the test's arithmetic cap
made the second append rotate legitimately on Windows. (The
`73f53ab` commit message's attribution of the first failure to
msvcrt same-process lock semantics is NOT established — the
accounting bug fully explains both runs; `f4d0306` corrects the
record. The shared lock from `73f53ab` stays as hardening.) At
`f4d0306` — cap derived from measured on-disk sizes, interleave
forced structurally (pre-fix agent on the VM now fails 3/3 with
exactly the predicted loss) — the **owner-PC suite is fully
green: 153 tests, OK (skipped=8), Python 3.14.2**. What remains
unproven is unchanged in kind: the file-lock layer under the
real two-process split (the suites co-host the cores in one
process) and the boot-topology switch itself. The switch is
staged, not performed: the core task is installed and Ready;
production still runs the avatar form, executing the code loaded
at its last start (the `c7b93bd` deployment); the checkout has
since been pulled to `f4d0306`, which takes effect only when the
agent restarts — at the switch.
The choreographed switch (owner clicks the avatar's close =
audited stop; owner runs `bridge-core.ps1 -Action start` in the
elevated shell; verify the core on 8765; start the avatar task
to attach + register the helper; verify display-state freshness
and brokered desktop routes) is a separate owner-accompanied
step — see `docs/TEST_PLAN.md` for the verification split.

---

**Codex PR #47 second re-review fixes (2026-11-08, evening):**
Codex's review of the re-review fix round left two more
findings; both verified real against `dfc6227` and fixed, with
regression tests written first and demonstrated failing pre-fix.
(P2, commit `206e2f7`) `_status_obj()` merged helper-owned
processes through the listing's 5 s fetch synchronously, so a
helper that stays registered and heartbeating but stops
answering HTTP stalled `/v1/status` for 5 s — past the avatar
readers' 1.5 s and the supervisor health check's 3 s, whose
failure after an update triggers rollback of a healthy update.
The regression stub (accepts connections, never answers,
heartbeat keeps the registration fresh) measured status at
**5.01 s pre-fix**. The status path now uses its own bounded
merge (`_helper_processes_for_status`): a fresh-enough
last-known merge (2 s) is served with no network call, a failed
fetch backs off 1 s rather than stalling every poll, and a cold
fetch is bounded at 0.75 s; the plain listing keeps its 5 s
budget and refreshes the cache, and the merge when the helper
answers is unchanged. (P2, commit `6fbdd3d`) Opening the avatar
launcher twice started two session helpers whose heartbeats
overwrote the one `session-helper.json` while their process
registries diverged, so brokered processes 404'd or vanished
depending on whose heartbeat landed last. `SessionHelper.start()`
now claims an OS exclusive lock on
`state/session-helper-owner.lock` BEFORE loading anything, held
until `stop()` and released by process death (no stale-lock
janitor); a second start raises `HelperOwnershipError`. The GUI
attach path (`supervisor_gui.start_attach_helper`) applies the
agent's own liveness test first: a live registration is reused
and no second helper starts; a stale one never blocks. **VM
suite: 160 tests, OK (skipped=3). Owner-PC suite (checkout
fast-forwarded to `6fbdd3d` as a bridge job; production NOT
restarted — uptime continuous through pull and run; Windows,
Python 3.14.2): 160 tests, OK (skipped=8).** The switch
choreography above remains valid unchanged against the new
code: no step's mechanics changed — the status checks the
verification leans on are now deadline-safe even with a hung
helper, and at the attach step the stopped avatar's helper has
released its ownership with the window (so the re-opened avatar
starts a fresh helper), while a somehow-still-live helper would
now be reused instead of fought over. The checkout is staged at
`6fbdd3d` for the re-issued switch; production still executes
its previously loaded code until then.

---

**Shell-resolution fix (2026-11-08, night — defect found at the
boot-core activation; the switch itself COMPLETED earlier this
evening and production is now the session-0 core):** the
activation verification found one defect live against the core:
every `powershell` job (the default shell) failed at spawn with
`[WinError 1920] The file cannot be accessed by the system`,
while `cmd` jobs worked and the full System32 path to
powershell.exe invoked through cmd worked. Root cause, verified
in `agent/bridge_agent.py`: `build_command`/`shell_argv`
resolved the executable by bare-name `shutil.which()` over the
process PATH, which in the boot-task environment returns the
per-user WindowsApps execution alias — a reparse stub inside
the interactive user's profile that SYSTEM cannot execute. cmd
survived only because it was passed bare and CreateProcess
search order found System32\cmd.exe. Fix (commit `6855539`):
`resolve_shell_exe()` with a pure injectable Windows seam —
PATH hits are vetted (absolute; never under WindowsApps, a
user profile, or per-user AppData) and the fixed System32
locations are preferred and fallen back to; a real pwsh
install keeps its preference, so user-session behaviour is
unchanged in effect; `run_uia`'s lookup routes through the
same resolver. New regression file
`tests/test_v1_shell_resolution.py` (13 tests) pins the seam
contract with injected env/which/exists — the SYSTEM context
cannot be reproduced in the suite — and its `build_command`
cases fail behaviourally pre-fix (argv[0] was the alias
verbatim). **VM suite: 173 tests, OK (skipped=3). Owner-PC:
checkout fast-forwarded to `6855539` as cmd jobs through the
core (git needed a per-invocation `-c safe.directory` — the
core is SYSTEM, the checkout is the owner's); production NOT
restarted (status uptime 547 s → 952 s continuous). The new
file passes standalone on the PC: 13 tests, OK (skipped=1).
The full PC suite in the new topology: 173 tests, FAILED
(19 failures, 1 error, 8 skips) — every failure sits in the
desktop/session class because the suite's own test agents now
boot in session 0 and desktop routes answer the honest 501
(gui_spawn 7F/2E, session_broker 6F, platform screenshot/input
3F, status_helper_timeout 2F, helper_ownership 1F), plus one
UAC status-transition failure (deterministic 2/2 here, green
in every interactive-session run; mechanism not pinned down in
this pass, recorded in TEST_PLAN). None touches shell
resolution.** Live proof of the fix — a PowerShell job
succeeding under the core — awaits the core restarting onto
the new code (owner's step, e.g. at the next reboot via the
boot task); the running core still executes its pre-fix code,
so until then powershell jobs keep failing with WinError 1920
and cmd / full-path jobs are the working route. PR #47 stays
open and unmerged.

## 2026-11-13 — v1.2 spec written (branch `muse-pc-bridge/v1-2-spec`), PLANNED, nothing built

The owner specced v1.2 on a voice call: (1) **UAC pre-flight
surfacing** — assess a submission for likely UAC prompts before it
runs (static heuristics + the v1.1 consent detection), with an
opt-in `require_no_uac` refusal; (2) **audit read access** —
`GET /v1/audit` over the agent's own configured log file only,
token-authed, paged; (3) **resident queue runner** — a thread in the
existing core draining a file-backed queue of hash-pinned,
pre-approved jobs while Muse is disconnected; strictly sequential;
`PAUSED` file as a local kill switch (and the way owner pause orders
take effect); default UAC policy `skip-if-likely` so no job ever
stalls the queue waiting for a click; restart recovery fails —
never silently re-runs — an interrupted job.

Full design, API shapes, invariants, and the required test list:
`docs/V1_2_SPEC.md` (§0 restates the standing invariants: stdlib
only, token never logged, audit non-negotiable, UAC stays the
owner's click). Build order: audit read → UAC pre-flight → queue
runner, on a future `muse-pc-bridge/v1-2` branch. **State: spec
only — no code, no tests, nothing deployed; production runs v1.1.**

## 2026-11-13 evening — v1.2 BUILT (branch `muse-pc-bridge/v1-2`), VM-verified, NOT deployed

The owner authorized the build the same evening, explicitly
VM-only while the PC is paused for gaming: **no PC contact of any
kind — no deployment, no restart, no live-bridge test.** Agent
version is now `1.2.0`. One commit per spec item, in the §5 build
order:

1. **Audit read (§2)** — `GET /v1/audit?since=&limit=`: entries
   at/after a unix timestamp, oldest first, from the agent's own
   configured audit file only (there is no path parameter — the
   read cannot be aimed elsewhere; escape attempts are tested).
   Limit defaults to 200, hard cap 1000; `next_since` paging is
   lossless (cursor = last ts + 0.5 ms; a page never splits a
   same-millisecond group). Reads are audited by the normal
   request entry. `/v1/audit/tail` untouched. Client:
   `BridgeClient.audit()` + CLI `audit` (one JSON object per
   line, auto-paging).
   **Token-invariant enforcement found necessary by the §2
   regression:** seeding the token into a command DID write it
   into the audit log via command summaries (demonstrated on the
   VM against the pre-fix code). `BridgeCore.audit()` now scrubs
   the exact configured token value from every line at write
   time. The command executes verbatim; only the audit copy is
   masked (`***`). No entries are dropped, reordered, or
   otherwise redacted — this enforces the §0/§2 invariant rather
   than weakening the log. (Flagged for the owner's review: if he
   wants command summaries byte-verbatim even when they contain
   the token, this is the one-line place to revisit.)
2. **UAC pre-flight (§1)** — `uac_static_assessment()` covers
   every spec family; `assess_uac()` adds live `consent_pending`
   from the v1.1 monitor. `POST /v1/exec` responses (202 and
   waited-200) carry `uac: {likely, reasons, consent_pending}`,
   assessed before execution; `require_no_uac: true` + likely →
   `409 {error: "uac_likely", uac: {...}}` with NO job created
   (test counts jobs before/after). One false positive found and
   fixed in development (`dism` matching inside `dism-notes`).
3. **Resident queue runner (§3)** — `agent/queue_runner.py`, a
   thread started by `create_server` for the main agent only (the
   session helper shares the state dir but never runs one; no new
   service/task/autostart). Store at `<state_dir>/queue/` —
   `state_dir` IS the state root, so there is no state/state
   nesting. Schema, hash-pinning (recomputed immediately before
   execution; mismatch → `failed/script_hash_mismatch`, never
   executes), sequential execution through the existing job
   executor, PAUSED checked before every job (API toggles the
   same file the owner can drop by hand; direct file changes are
   observed and audited), `skip-if-likely` default, mid-run
   consent → `waiting_uac` mark → `uac_timeout` after
   `queue_uac_grace_s` (new config key, default 120), consent
   never clicked, `on_failure` stop (halts until resume) vs
   continue, restart recovery `running/` → `failed/
   core_restarted` (never re-run), and a full audit trail
   (queue_submitted/started/finished/failed/waiting_uac/paused/
   resumed/cancelled, each carrying the queue job id). FIFO
   detail: `submitted_at` is whole seconds per the spec schema,
   so same-second submissions order by job-file write order
   (mtime), not by random id — found by a flaky-test investigation
   during the build. API: POST/GET/DELETE `/v1/queue[/<id>]`,
   POST `/v1/queue/pause|resume`; a `require_no_uac` refusal on
   submit stores nothing (verified byte-identical store). Client
   methods + CLI (`queue`, `queue-exec`, `queue-cancel`,
   `queue-pause`, `queue-resume`).

**Verified (Muse's Linux VM, 2026-11-13):** full suite
**234 tests, OK (skipped=3)** — 173 v1.1 baseline + 12 audit +
29 UAC + 20 queue. Per-item focused runs green during
development; the queue file repeated 3x after the FIFO fix.

**NOT verified / not done:** everything Windows (PowerShell/cmd
queue jobs, classifier vs real installer lines, waiting_uac
against a real prompt, the runner under the SYSTEM core, NTFS
store behavior); no PC contact was made at all. **Production
still runs v1.1.** Remaining gates, unchanged from the spec:
Windows smoke on the PC (non-elevated), then the production
switch — both owner-gated.

## 2026-11-14 evening — v1.2 Windows smoke fixed and PRODUCTION SWITCHED to 1.2.0

The owner lifted the PC pause and directed the fix + switch.
The first deployment attempt's smoke (run in the production
checkout) had failed **234 tests, 4 failures + 1 error** — all
in the queue tests (jobs never reaching done/ inside the tests'
waits) plus a `GuiSpawnTests.tearDownClass` WinError 32. This
pass diagnosed in a clean worktree (`D:\bridge-work\v12diag`)
with an instrumented runner trace; three Windows-only defects,
each reproduced firsthand (details in `docs/TEST_PLAN.md`,
"v1.2 verification — 2026-11-14"):

1. cmd commands in subprocess list form are mangled by
   `list2cmdline` quoting + cmd `/c` parsing — any quoted
   argument/redirect target exits 1 unexecuted. This also means
   **v1.1 production fails any cmd exec containing quotes**; the
   fix (`popen_target`, verbatim command-line string for cmd on
   Windows) repairs that in 1.2.0.
2. `kill_tree` killed only the shell on Windows; surviving
   children held the job's pipes and stalled completion ~10 s.
   Now `taskkill /T /F` + a 1 s bounded pipe drain.
3. Queue record moves lost file-sharing races against readers
   and stranded stale record copies; writes/moves now retry
   `PermissionError`.

Also fixed: `UacMonitor.check_once` sampled its probe outside
the state lock (stale-sample race — the mechanism behind the
previously unpinned UAC status-transition failures in
session-0 runs) and the GuiSpawn teardown now waits for killed
processes to exit before cleanup.

**Fix commits:** `f69fa8f` (the three defects + teardown),
`7fa13fa` (UacMonitor atomicity). **Verification: VM suite 234
OK (skipped=3); owner-PC Windows smoke 234 OK (skipped=9),
Python 3.14.2, run detached in the diag worktree.**

**The switch:** checkout `D:\shiny-dollop` moved to
`muse-pc-bridge/v1-2` @ `7fa13fa`, then both supervised agents
were restarted onto the new code (each supervisor respawned its
agent within seconds of the old one's termination). Topology
note, verified live that evening: **two** full agents share
port 8765 via duplicate binds — the session-0 SYSTEM core
("Muse PC Bridge (core)" task, Running) and the session-1
avatar supervisor's agent — and requests land on either; both
had to be (and were) restarted. Post-switch verification:
`/v1/status` reports **1.2.0** from both, `GET /v1/audit`
answers with paged entries, `GET /v1/queue` answers (runner
live, counts zero), the audit log records `server_start` for
1.2.0, `update_status` reports `current_version: 1.2.0`, and
the avatar's display-state is publishing (idle after the
switch). **Rollback:** the v1.1 branch
(`muse-pc-bridge/v1-1-features` @ `6855539`) is intact —
checkout + the same two restarts returns production to 1.1.0.

**Still unverified:** `waiting_uac` against a genuine consent
prompt; queue restart recovery across a real reboot; the UAC
classifier against real installer command lines; the formal
reboot-survival test remains separately held for the owner to
name (not performed).

## Update (2026-11-21): v1.2.1 — no console popups (BUILT, VM-verified, NOT deployed)

**Owner request, verbatim intent:** "create an update on the
bridge that makes console windows not pop up when you're doing
work unless it is supposed to be visible" — reported from the
comic-panel work, where every bridge command flashed a terminal
over his game; the popups were the only effect of the work he
could feel.

**Root cause:** production runs under pythonw (headless core +
GUI/avatar supervisor), so neither supervisor nor agent has a
console. Windows creates a brand-new console window for any
console child of a console-less process — one popup per job,
session, `taskkill`, and UIA helper invocation.

**Change (branch `muse-pc-bridge/v1-2`, agent `1.2.1`):**

- `agent/bridge_agent.py`: new `hidden_spawn_kwargs(visible)` /
  `spawn_kwargs(visible)` helpers returning
  `{"creationflags": CREATE_NO_WINDOW}` on Windows unless
  `visible`. Applied at: `Job._run` (exec + queue executor —
  the popup source), `Session` (always hidden; sessions are
  pipe-driven), `spawn_detached` (shell spawns; GUI spawns
  untouched, breakaway retry keeps the flag), `kill_tree` /
  `kill_pid_tree` (`taskkill`), and the UIA helper run.
  Payloads for exec/jobs/processes accept `"visible": true`
  (literal true only) to opt a spawn back into a console.
  The flag emission also requires `os.name == "nt"` so the
  suite's simulated-Windows paths on POSIX never hand a
  Windows-only flag to a POSIX Popen.
- `agent/supervisor.py`: `_start_child` adds
  `CREATE_NO_WINDOW` to the agent child's flags only when the
  supervisor itself has no console (`_has_console()` via
  `GetConsoleWindow`). The console service form is byte-for-byte
  unchanged in behaviour — its shared console is the kill
  switch and `CTRL_BREAK_EVENT` needs it.
- `client/bridge_client.py`: `visible=` parameter on
  `exec_submit`, `exec_run`, and `process_spawn`.
- `tests/test_v1_2_1_no_window.py`: 8 tests — kwargs shape on
  POSIX and under a simulated Windows branch, the Job visible
  flag (literal-true only), supervisor POSIX spawn shape and
  console probe, and end-to-end exec/process runs with and
  without `visible` against a hermetic agent.

**Verification: VM suite 242 tests OK (skipped=3)** — the
234-test v1.2 baseline plus the 8 new ones; the 3 skips are
the pre-existing environment ones. One mid-development failure
was the simulated-Windows session test handing `creationflags`
to a POSIX Popen; fixed by the `os.name` guard above.

**NOT verified / not done:** Windows behaviour is unproven
until the PC smoke: no console flash during real bridge work,
`"gui": true` launches still opening their windows,
`"visible": true` exec showing a console, the console service
form unchanged. **Production still runs 1.2.0** — the switch
(checkout + both supervised agents restarted, as on
2026-11-14) is a separate step, to be run when the owner
names the moment (he was mid-game and mid-comic-run when the
update was built).

## Update (2026-11-21, later): v1.2.1 DEPLOYED to production

The owner said "Switch now" (he was in-game; the popups were
the thing being fixed). Deployment used the bridge's own
self-update rather than a checkout move: a release bundle
(`bridge-release.json` + the three changed files, sha256
`cbfd4307…`) was uploaded to the file root and staged via
`POST /v1/update/stage`; both agent processes were then
killed so each supervisor hit its restart boundary. The core
supervisor's log records `update_applied` then
`update_healthy` for 1.2.1; the GUI supervisor applied the
same staged update (shared state dir) and its agent came back
reporting `1.2.1`. All three previous files are backed up
under the state dir, so the update system's rollback remains
available; the PC checkout still sits at the 1.2.0 commit —
the installed files, not git, are the live record of this
switch.

**Owner-PC verification (all 2026-11-21, after the switch):**

- `/v1/status` reports `1.2.1` (both agents restarted: core
  pid 56448, GUI-session agent pid 58412).
- A job pinned to the interactive session (the job writes
  its own session id to a file first — agent routing is
  nondeterministic between the two agents) created **no new
  top-level window** (UIA window diff against baseline), and
  a mid-job screenshot showed the owner's fullscreen game
  with no console over it.
- A `"gui": true` Notepad spawn opened a real window
  ("Untitled - Notepad", nonzero handle); the test instance
  was closed afterwards. Note: Windows 11's packaged Notepad
  hands off from the launched stub to a singleton app
  process, so the tracked pid exiting does not mean the
  window closed — check for a `notepad` process with a
  window handle when cleaning up.
- An exec with `"visible": true` in the interactive session
  produced a **new console window** (UIA diff: a
  CASCADIA_HOSTING_WINDOW_CLASS window named for
  powershell.exe) that closed when the job ended.
- Detached `process_spawn` with `shell: "powershell"` was
  observed during the switch to exit 0 without running its
  command (empty logs, no side effects), while the same
  spawn through `shell: "cmd"` worked. Not diagnosed — the
  switch routed around it (kill jobs via exec). Flagged here
  for a future look; jobs/sessions/GUI spawns are unaffected.

## Update (2026-11-24): durable job runner release — BUILT, VM-verified, NOT deployed

**Branch:** `muse-pc-bridge/durable-job-runner`, from the
v1.2.1 tip (`992bf0a`). **Production still runs 1.2.1; the PC
was not touched.** The owner directed this after the Wrong
House comic queue's VM-side driver died in a runtime restart:
one general facility in the bridge for every long PC job
(comic queue first, then LoRA training, the 1,600-stills
harvester, Underreach GPU stages) — plus, folded in at his
word, presence, session spawn + raise-window, the boot
beacon, and Project Mode. Full design: `docs/JOB_RUNNER.md`.

### What was built

- **`agent/job_runner.py`** — the durable runner. Generic
  manifest jobs (name, workdir, ordered stages as argv lists
  or shell strings, optional per-stage timeout/retries,
  `gpu: true`, `rerun: true`); NO per-stage time cap (the
  900 s bridge cap is routed around by living outside the
  agent). Runs as its own supervised process
  (`RunnerSupervisor`, mirroring supervisor.py: worker child,
  backoff, status JSON) so jobs survive agent restarts and VM
  restarts. Atomic per-stage checkpoints under
  `<state_dir>/jobs/state/`; on worker start, interrupted jobs
  resume from `next_stage` — completed stages never re-run,
  an orphaned stage pid is killed first (`orphan_killed`).
  **Control is file-based on purpose** (no HTTP routes):
  submit = drop a manifest in `jobs/queue/`, status = read the
  state JSON (or `--status`), pause-all = `jobs/PAUSED`
  (kills the running tree promptly, job returns to queued,
  never failed), stop = `jobs/stop/<id>`. Rationale: submission
  must work while the agent is down — the failure this fixes —
  and the existing file/exec API already drives it. Invalid
  manifests become failed records (`.rejected`); duplicate ids
  never clobber (`.duplicate`). `gpu: true` jobs wait
  checkpointed (`waiting_for_gpu`, `gpu_wait`/`gpu_clear`
  events) on `presence.gpu_contention()` — never failed for
  waiting. Lifecycle events append to `jobs/events.jsonl`;
  the runner never sees the bridge token.
- **`agent/presence.py`** — one presence implementation, two
  callers (endpoint + runner yield). `GET /v1/presence`
  (desktop route, brokered): input idle seconds, foreground
  window/app, gaming + game list, GPU via nvidia-smi.
  `detect_games` is pure: anchored full-name matches;
  **launchers (steam.exe, steamwebhelper.exe, battle.net.exe,
  agent.exe, epic helpers, leagueclient…) never count**.
  Idle/foreground are Windows-only ctypes probes with declared
  signatures; off Windows they return null + a note, never a
  fabrication. This retires the staged `gab16r_preflight.ps1`
  idle hack.
- **Session spawn + proof of life** (`bridge_agent.py`):
  `POST /v1/processes` accepts `"session": "interactive"`
  (brokered to the helper like `gui: true` — retires the
  scheduled-task GUI workaround) and `proof_delay_s` (default
  3 in session mode): the 201 response carries
  `proof: {alive, exit_code, ok}` measured after the delay, so
  a spawn that died instantly is reported in the response
  itself. Validation happens before spawning.
  **The 2026-11-21 powershell no-run incident (flagged in the
  v1.2.1 entry above) — diagnosis:** prime suspect is
  list-form argv joining mangling the `-Command` argument
  (subprocess list2cmdline quoting), so PowerShell parsed a
  different string than submitted and exited 0. `popen_target`
  (f69fa8f) gave cmd the verbatim-string form for this class
  of reason; powershell never got it. **Suspect, not proven.**
  Mitigation shipped, scoped to session mode only so existing
  spawn paths are byte-identical: on Windows, a session-mode
  powershell string command uses the verbatim command line.
  Proof of life makes any recurrence visible immediately.
- **`agent/window_raise.py`** — `POST /v1/window/raise`
  (desktop route): raise ONE window by pid or title substring.
  Hard rule from the 2026-11-12 incident: no other window is
  ever minimized/moved/resized — only the target is touched
  (SW_RESTORE on the target alone if iconic,
  SetForegroundWindow verified by read-back, fallback
  SetWindowPos HWND_TOP with NOMOVE|NOSIZE). Foreground-lock
  refusal is reported as `foreground: false`, never worked
  around. Selection (`pick_window`) is pure; off Windows the
  route is 501.
- **`agent/boot_beacon.py`** — `<state_dir>/boot-log.jsonl` +
  `boot-beacon.json`: supervisor, agent, and helper append a
  start line carrying the machine boot time (Windows:
  GetTickCount64 derivation; POSIX: /proc/stat btime; unknown
  → `fresh_boot: null`, never guessed). Fresh boot = boot time
  changed by >30 s vs the last record (tolerance for the
  Windows derivation's clock drift). The runner appends
  `jobs_resumed` after recovery, so "what was mid-flight at
  shutdown and got resumed" is answerable from the state dir.
  All hooks are try/except-guarded.
- **`agent/project_mode.py`** — Project Mode. `GET
  /v1/project-mode`, `POST …/engage`, `POST …/disengage`
  (desktop routes). Engage records EXACTLY what it changed in
  `<state_dir>/project-mode.json` and disengage restores
  precisely that: power plan (previous GUID recorded, High
  Performance set), Lively closed gracefully, close-list
  processes closed gracefully, OneDrive quit (sync pauses),
  WSearch stopped. Close list defaults are conservative —
  launcher background helpers only (`steamwebhelper.exe`,
  `epicwebhelper.exe`); config `project_mode_close_list` is
  the owner's to curate. **Graceful only, never force-kill**
  (a survivor is reported, not killed); nothing unlisted is
  touched. **Elevation honesty:** WSearch stop needs admin —
  under the bridge's usual contexts the step records
  `skipped: needs elevation` and the toggle still succeeds;
  every step's outcome is in the response, the state file,
  and `project-mode-events.jsonl` (plus the bridge audit log
  for API toggles). No silent partial success. While engaged,
  `ProjectModeMonitor` (started by the main agent) watches
  presence: a game launch or fresh owner input (idle dropping
  between polls, after a 15 s settle window) auto-disengages.
  The runner auto-engages before `gpu: true` jobs only behind
  `job_project_mode_auto`, **default OFF**, and disengages
  only its own engagements.
- `agent/session_helper.py` whitelist + `agent/supervisor.py`
  beacon hook + `config.example.json` keys
  (`job_runner_poll_s`, `job_gpu_poll_s`,
  `job_gpu_util_threshold`, `job_project_mode_auto`,
  `project_mode_close_list`, `project_mode_watch_s`).

### Verified (Muse's Linux VM, Python 3.12.3, 2026-11-24)

- `python3 -m unittest discover -s tests` → **301 tests, OK
  (skipped=3)** — the 242-test v1.2.1 baseline plus 59 new:
  `test_job_runner.py` (10, incl. a real worker subprocess
  SIGKILLed mid-stage-2 and resumed — stage 1 marker count 1,
  stage 2 count 2, orphan_killed + resume events),
  `test_presence.py` (15), `test_boot_beacon.py` (6),
  `test_window_raise.py` (7), `test_project_mode.py` (12,
  FakeOps seam), `test_v1_3_bridge_additions.py` (9, real HTTP
  incl. proof-of-life alive/dead and the Project Mode routes).

### NOT verified / deploy TODOs (owner-PC only)

Everything Windows: full suite under Windows Python;
presence ctypes probes against the real desktop; session-1
spawn behaviour + whether the verbatim form fixes the
powershell no-run; the raise against real windows incl.
foreground-lock; Project Mode's powercfg/WM_CLOSE/service
steps and keyboard/game auto-disengage; and a **real reboot
mid-job** — the deploy smoke list is in `docs/JOB_RUNNER.md`.
Until those run, this release is *implemented and VM-tested*,
not *installed*, and no consumer has been moved onto the
runner.

### Follow-up (same day): pre-existing SIGTERM audit race found — widening removed, root fix NOT in this release

Running this release's suite repeatedly exposed an
intermittent failure in the pre-existing
`test_v1_lifecycle.GracefulShutdownTests` (present on the
branch, absent standalone, ~1 in 3 full-suite runs). Root
cause, proven with a probe that stops a freshly started agent
the moment `server_start` appears in its audit log: if SIGTERM
lands after `log_start()` but before `main()` installs the
SIGTERM handler (installation happens after `create_server`
returns), the agent dies by the signal's **default action**
(exit −15) and the audit log keeps `server_start` with no
`server_stop` — against the audit rule. **The race pre-exists
on v1.2.1** (probe: 3/12 default-kills on the production tip);
this release's first cut widened the window with first-time
imports after `log_start` (7/12). Fix applied here, scoped to
the widening only: the new modules' imports and the boot
beacon now run BEFORE `log_start()` in `create_server`, and
the probe now stops cleanly 12/12 (GracefulShutdownTests
10/10 standalone; full suite green twice consecutively).
**The underlying window still exists** (the v1.2 queue runner
also starts inside it). The root fix — install the signal
handlers before `create_server`, aimed at a server holder —
is a production-startup change and is deliberately NOT in
this release; it is recorded here for the owner's call.

### Follow-up 2 (same day): SIGTERM audit race — root fix SHIPPED in this release, at the owner's call

The owner was told of the race above and directed: "Fix it."
The root fix is now in this release. `main()` installs the
SIGTERM (POSIX) / SIGBREAK (Windows) handlers BEFORE
`create_server()` runs, aimed at a holder dict
(`{"server": None, "stop_requested": False}`). The handler
shuts the server down when one exists; before that, it records
the request, and `main()` — right after `create_server()`
returns — runs the same audited shutdown path (shutdown thread
+ `serve_forever` + the `finally` that writes `server_stop`)
instead of serving. A stop signal can therefore no longer land
in a handler-less window after `server_start` is audited: the
window is closed by construction, not narrowed. The
imports-before-`log_start()` ordering in `create_server()` is
kept but is no longer load-bearing; its comment says so.

**Verified (Muse's Linux VM, 2026-11-24):** new regression
test `test_agent_immediate_sigterm_still_writes_server_stop`
(GracefulShutdownTests) stops a fresh agent the instant
`server_start` appears in the audit log, 6 attempts per run,
asserting exit code 0 and an audited `server_stop` every time —
the exact probe that default-killed 3/12 on v1.2.1. Full
suite: **302 tests, OK (skipped=3)**; the graceful-shutdown
class re-run 3x consecutively, all OK (18 further immediate
stops, all clean).

**NOT verified:** the Windows side. SIGBREAK handler
installation before `create_server()` is the same code path,
but CTRL_BREAK_EVENT delivery during startup has not been
exercised on the owner's PC; it rides the same deploy smoke
as the rest of this release. Still NOT deployed — production
remains v1.2.1, and deploying this branch (now including the
root fix) is the owner's call at a gap, as before.

### Follow-up 3 (2026-11-24, later): DEPLOYED 1.3.1; graceful-shutdown gap found; 1.3.2 STAGED

At the owner's word the release was deployed the same day:
1.3.0 (VERSION bump `27fd875`) went live, the on-PC suite
passed under Windows Python (306 tests, 16 platform skips),
and the smokes passed — presence with real values, session
spawns with proof of life, raise-window on Muse's own
Notepad with zero disturbance to other windows, and an
abrupt-kill job resume verified live across a real reboot.

Two defects surfaced during the smoke:

1. Every detached PowerShell spawn exited 0 without running.
   Root cause isolated on the PC: any creation-flag
   combination containing DETACHED_PROCESS makes Windows
   PowerShell 5.1 exit 0 silently (this was also the true
   cause of the 2026-11-21 incident, previously misattributed
   to quoting). Fixed in 1.3.1 (`2b4b904`): the flag removed
   from `spawn_detached` and Project Mode's launcher, with
   regression tests. 1.3.1 is what production runs now.
2. The graceful-reboot leg of the resume smoke FAILED: the
   demo job's sleep stage was terminated by Windows seconds
   before the runner worker, the worker recorded exit 1 as a
   stage failure, and the job was failed with nothing left to
   resume. (The abrupt-kill leg passed; see `docs/JOB_RUNNER.md`
   §1, "Graceful shutdown vs abrupt kill".)

Fix STAGED as 1.3.2 on this branch, NOT deployed (the owner
directed staging only — the PC was unreachable and no restart
was authorized): the runner probes
`bridge_agent.system_shutting_down()` (GetSystemMetrics
SM_SHUTTINGDOWN); a shutdown beginning mid-stage returns the
stage to pending, and every non-zero stage exit is arbitrated
against the probe across a grace window (config
`job_shutdown_grace_s`, default 10 s) before it may be
recorded as a failure. New tests:
`tests/test_v1_3_2_shutdown_resume.py` (7). **Verified on
Muse's Linux VM: full suite 313 tests, OK (3 skips).** NOT
verified: the real Windows shutdown path — the graceful-reboot
resume re-test is an owner-PC smoke for the next deploy gap,
together with the still-outstanding Project Mode smoke.

### Follow-up 4 (2026-11-24, later still): 1.4.0 completion notification STAGED

Owner-approved feature (2026-11-24, voice): the durable
runner now emails nyx-adam@muse.ai when a job reaches a
terminal state (`done` / `failed`), so completion/failure is
learned event-driven instead of by polling a watcher — the
gap the owner hit repeatedly ("I don't know the job is done
unless I ask"). Design and setup steps:
`docs/JOB_RUNNER.md`, "Completion notification".

What shipped on this branch, VM-side only (the PC was NOT
touched; production still runs 1.3.1):

- `agent/job_runner.py`: notification engine — one email per
  terminal transition, sent after the outcome is recorded;
  best-effort (any send error → `notify_failed` event with a
  scrubbed, non-secret summary; the job is never affected);
  exactly-once anchored on the job record (`notified`,
  `notify_pending`, `notify_attempts`, `notify_given_up`); a
  failed send retries at most once on the next runner start,
  then `notify_gave_up`. Transport is stdlib `smtplib` +
  STARTTLS with a configurable timeout. Email: subject
  `[pc-bridge] job <id> completed|failed`; body with times,
  duration, per-stage summary, and for failures the reason,
  failing stage, and last log line.
- Config keys (in `bridge_agent.DEFAULT_CONFIG` and
  `config.example.json`): `notify_email_enabled` (default
  false — feature dark), `notify_smtp_host`,
  `notify_smtp_port`, `notify_smtp_user`,
  `notify_recipient` (default nyx-adam@muse.ai),
  `notify_smtp_timeout_s`. **Secret rule (design decision,
  simpler of the two spec options): the app password is read
  ONLY from the environment variable
  `BRIDGE_NOTIFY_APP_PASSWORD` — never from the config file,
  never committed, and error summaries are scrubbed of its
  value before being written anywhere.**
- VERSION bumped to **1.4.0**; this supersedes the staged
  1.3.2 bump — the graceful-shutdown fix (follow-up 3) rides
  along unchanged.
- New tests `tests/test_v1_4_0_notify.py` (8): fake SMTP
  factory + injectable sender; success/failure/unconfigured/
  restart/give-up paths and secret hygiene. **Verified on
  Muse's Linux VM: full suite 321 tests, OK (skipped=3).**

Still owed, at the next deploy gap and only with the
owner's explicit word:

1. Deploy 1.4.0 (carrying the 1.3.2 shutdown fix) — including
   the graceful-reboot resume re-test from follow-up 3 and
   the still-outstanding Project Mode smoke.
2. Adam's one-time Gmail app-password setup (2-Step
   Verification → App passwords on the sending account),
   `notify_smtp_user` + `notify_email_enabled: true` in the
   PC config, and `BRIDGE_NOTIFY_APP_PASSWORD` set in the
   runner supervisor's environment. The password is entered
   only on the PC.
3. Windows-side verification, UNVERIFIED until then: a real
   Gmail send from the PC for one `done` job and one
   `failed` job, end-to-end arrival at nyx-adam@muse.ai,
   `notify_sent` events on the PC, and no duplicate email
   after a runner restart.

## 1.4.0 DEPLOYED 2026-11-24 (production, Adam's PC)

- **First attempt (PC reboot) rolled back, by design.** The core
  supervisor applies a staged update at ANY agent restart boundary —
  including the boundary created by `shutdown /r` terminating the
  agent while the supervisor was still alive. It applied 1.4.0
  mid-shutdown (2026-11-24 17:28:39 CST); the health check polls
  `http://<tailscale-ip>:8765/v1/status` and fails instantly when the
  child dies, so in a tearing-down network stack it never had a
  chance. Automatic rollback restored 1.3.1 cleanly
  (`update-result.json`: rolled_back_version 1.4.0, "post-update
  health check failed"). No evidence of a 1.4.0 code defect: both
  files py_compile clean under the core's Python 3.13 and the
  Windows suite had passed (321 tests, 16 skipped, 1 teardown error —
  see below).
- **Fix direction for the next version:** the supervisor's apply
  path must consult the 1.3.2 `system_shutting_down()` probe and
  defer the apply when a shutdown is in progress.
- **Second attempt (same day, Adam's word) applied cleanly.** The
  retained release zip (`bridge-files\bridge-release-1.4.0.zip`,
  sha256 d552bccf… re-verified) was re-staged through
  `/v1/update/stage`, the core agent was killed at a controlled
  boundary with the machine up, and the supervisor applied 1.4.0 and
  passed the health check: `last_result = applied_ok` at
  17:39:35 CST. Backup of the 1.3.1 files:
  `agent\state\backup\1.4.0-20261124-233934`.
- **Post-apply smokes on the real PC, all passing:** status reports
  1.4.0; exec round-trip; detached-PowerShell marker proof (the
  1.3.1 DETACHED_PROCESS regression stays fixed); presence returns
  real data (input idle, foreground app, GPU via nvidia-smi,
  gaming=false); window raise by title topped a self-spawned Notepad
  via SetWindowPos WITHOUT stealing foreground from the user's app
  (SetForegroundWindow not granted while the user is away — the
  designed non-disturbance behaviour). Note: pid-based raise 404s on
  the Windows 11 Notepad stub pid — the real window lives under the
  packaged-app child pid; raise packaged apps by title.
- **Still owed:** (1) the graceful-reboot resume re-test (needs its
  own authorization; a demo job must be mid-stage at a graceful
  shutdown); (2) the Project Mode smoke; (3) Adam's one-time Gmail
  app-password activation — notify stays dark until
  `BRIDGE_NOTIFY_APP_PASSWORD` is set on the PC and
  `notify_email_enabled: true` + `notify_smtp_user` are in the PC
  config; (4) a test-hygiene fix for the Windows suite's one error:
  `test_v1_3_2_shutdown_resume` teardown hits WinError 32 deleting a
  still-open temp log (all assertions pass; Windows-only).

## 2026-12-11 — avatar tray menu has no Restart (found by Adam, live)

- **What happened:** Tailscale on the PC had logged out, so the
  bridge was unreachable; Adam relogged Tailscale, but the bridge
  still did not answer and the Muse icon showed "agent not
  responding". Right-clicking the icon offered only "Stop bridge".
  Adam called the missing Restart an oversight. He clicked Stop,
  which shut the supervisor AND the agent and closed the window
  with it — there is no dormant state with a Start button — and
  relaunched it himself from
  `D:\shiny-dollop\projects\muse-pc-bridge\scripts\start-bridge-gui.cmd`.
  Bridge verified answering again at 02:39 UTC, AthenZ971, up about
  a minute, nothing stuck running.
- **Root cause (code, read 2026-12-11):** in
  `agent/supervisor_gui.py`, `AvatarWindow.__init__` builds the
  right-click menu with exactly one own-form command, "Stop bridge"
  (`command=self.stop`), and `stop()` stops the supervisor, which
  stops the agent, then destroys the window. Attach mode already
  has its own label ("Close avatar (bridge keeps running)").
- **Fix owed (NOT built, NOT deployed):** add a "Restart bridge"
  menu item in the own form only. The cheap correct mechanism is
  already in the supervisor: `Supervisor.run()` restarts the agent
  automatically whenever the child exits while `_stop` is unset
  (`agent/supervisor.py`, run loop), and `_stop_child()` delivers
  the graceful CTRL_BREAK_EVENT / SIGTERM first, so the agent's
  shutdown is audited. So Restart should stop the child agent
  only — never set `_stop`, never destroy the window — and let the
  supervisor loop bring the agent back; the poll loop already
  shows the "connecting"/"restarting" state while it is down.
  Do NOT wire Restart to `stop()` plus a relaunch of the GUI
  process: that is the manual path Adam just had to do by hand.
  Attach mode needs no Restart item (the window owns nothing
  there; closing it leaves the bridge running).
- **Acceptance:** VM suite green (`python -m unittest discover -s
  tests -v`); a headless test that a restart request leaves the
  supervisor loop alive and the window un-destroyed; Windows
  verification on Adam's PC only, at a deploy gap and only with
  his word — the same rule as every other bridge release. This
  entry is the record Nyx promised Adam in chat on 2026-12-11
  ("written down ... so it doesn't get lost"); the chat claim
  alone was not a record.

## 1.4.1 DEPLOYED 2026-12-11 (production, Adam's PC) — avatar Restart

- **Built to the spec in the 2026-12-11 entry above, at the
  owner's word the same evening** (branch
  `muse-pc-bridge/restart-menu`): `Supervisor.restart_agent()`
  in `agent/supervisor.py` stops the child only (graceful
  signal, audited; `_stop` unset), and `supervisor_gui.py`
  adds a "Restart bridge" menu item wired to a new
  `AvatarWindow.restart()` in the own form only. Attach mode
  unchanged. `VERSION` bumped to 1.4.1 (the only
  `bridge_agent.py` change). `scripts/start-bridge-gui.cmd`'s
  comment now mentions Restart alongside the kill switch.
- **VM verification:** `tests/test_v1_4_1_restart.py` (5 tests)
  — the real supervisor loop cycles its fake agent on
  `restart_agent()` (new pid, restarts counted, loop alive);
  no-child restart is a no-op; the window's `restart()` calls
  through without destroying the window or marking it stopped,
  and is inert once stopped and in attach mode. Full suite:
  **326 tests, OK (3 skips)** on the Linux VM.
- **Deploy:** bundle `bridge-release-1.4.1.zip` (sha256
  16647e84…, retained in production `bridge-files\`) uploaded
  and staged via `/v1/update/stage`; the agent child was
  killed at a controlled boundary (detached spawn, pid 1604);
  the supervisor applied 1.4.1 and the health check passed —
  `update-result.json`: `applied_ok` at 2026-12-12 03:48 UTC.
  Deployed `bridge_agent.py` / `supervisor.py` /
  `supervisor_gui.py` verified SHA-256-identical to the
  tested repo copies.
- **GUI relaunch via temporary second bridge** (the owner's
  suggestion — the Nov 5/8 pattern): a bare temp agent on
  port 8768 (production config cloned to `config-temp.json`,
  separate state/file roots, same token) was spawned through
  production; through it, the production GUI (pyw 38784 /
  pythonw 35372) and agent (pid 3428) were stopped, the stale
  `supervisor-status.json` removed, and
  `scripts\start-bridge-gui.cmd` relaunched. New GUI
  (pyw 13448 / pythonw 27536) owns production again; agent
  started as pid 17392. A scripted reloader attempted first
  died on its first log write (its `state-temp` log directory
  did not exist — the temp agent resolves its state beside
  the production layout, not under `agent\state-temp`); the
  steps were then driven directly through the temp bridge.
  Temp instance fully cleaned up afterwards: agent killed,
  port 8768 silent, `config-temp.json`, `reloader-141.ps1`
  and `bridge-files-temp` removed.
- **Live mechanism verification:** the production agent
  (pid 17392) was killed via exec; the NEW supervisor
  restarted it in place as pid 19152 (`supervisor-status.json`:
  `restarts: 1`, state "running"). That is the exact loop
  `restart_agent()` drives; the menu item itself is in the
  hash-verified deployed `supervisor_gui.py`.
- **NOT verified:** the literal right-click menu sighting.
  The bridge screenshot route returns a 1536x864 frame that
  does not include the avatar's corner at this display's
  scaling (the avatar window is placed in physical
  coordinates beyond the captured region; the desktop and
  taskbar are likewise cropped), so the menu could not be
  photographed or clicked remotely. The owner's next
  right-click on the avatar is the sighting: "Restart bridge"
  above "Stop bridge", and a click should cycle the agent
  while the window stays up.
