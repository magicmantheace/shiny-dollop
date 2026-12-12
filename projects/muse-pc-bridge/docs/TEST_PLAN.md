# Test plan — muse-pc-bridge

## Automated suite

Run from the project directory:

```
python -m unittest discover -s tests -v
```

(`tests/test_bridge.py`; on the Linux dev VM use `python3`.)

The suite boots the **real** agent on an ephemeral loopback port
(127.0.0.1, port 0) with a temp config, temp file root, and temp
audit log, and drives it over real HTTP with `urllib`. It is hermetic:
no real config, repo files, or external network are touched.

### What it proves

| Area | Tests |
| --- | --- |
| Auth | `/v1/status` without a token → 401; with a wrong token → 401 |
| Status | 200 with token; response carries agent name, version, hostname, platform, python, uptime, default shell, file root |
| Exec | echo command exits 0 with the expected stdout; a command exiting 3 reports `exit_code: 3`; a long command with `timeout_s: 0.3` reports `timed_out: true` and `exit_code: null`; a missing `command` field → 400 |
| Files | put → get round-trip is byte-identical with matching sha256; list shows the stored file |
| Path safety | put to `../evil.txt` is rejected and creates **no** file outside the root; get of `../..` and of an absolute path are rejected |
| Audit | log file exists; every line parses as JSON; it contains `server_start`, at least one `auth_failed`, and at least one `/v1/exec` request entry; the token string appears **nowhere** in the log |

Shell commands in the suite are chosen per platform (`cmd` on
Windows, `posix` elsewhere) so the same suite can run on the owner's
PC during install verification.

### v1 suites (added 2026-11-04)

| File | Covers |
| --- | --- |
| `tests/test_v1_jobs.py` (14) | job submit returns immediately with a job id; result/output/exit code; incremental byte-offset reads (head + tail reconstruct the whole, no repeats); **first line visible via the API while the job is still running** (regression for the pipe-pump starvation below); cancel → killed; timeout → failed + timed_out + null exit code; job list; unknown job → 404; **job_finish audited with a 64-char stdout SHA-256**; detached process spawn/list/kill with log tails; PTY session echo round-trip; **pipe-pump regression: session output reaches the buffer while the shell is still alive** (pipe path forced, echo child — fails against the pre-fix pump); missing session → 400 |
| `tests/test_v1_platform.py` (16) | PNG encoder structure (IHDR, filter-0 scanlines round-trip), BMP structure, BGRA→RGBA conversion; PNG round-trip at real capture size (1536x864, per-chunk CRC + pixel-exact decode) and the declared ctypes capture-signature table pinned with stand-in functions (regressions for the staging-found screenshot HTTP 500); the same signature pinning for the kernel32 process calls in `pid_alive` (OpenProcess/GetExitCodeProcess/CloseHandle) and for the clipboard path's user32/kernel32 calls (HGLOBAL round-trip, incl. GlobalAlloc's SIZE_T parameter); capabilities vs platform_limited in /v1/status; screenshot/input/clipboard/UIA → 501 off Windows; bad format → 400; empty input actions → 400; real-capture test is Windows-only (skipped on the VM) |
| `tests/test_v1_lifecycle.py` (13) | update stage/apply/rollback file cycle; wrong SHA-256, version mismatch, and zip-slip bundles rejected; apply without pending → error; **unsafe update versions rejected before any delete** (absolute path, `..` traversal, non-component — Codex PR #27 regressions, victim dirs verified intact); supervisor restarts a twice-crashing agent and reports it; a staged **unhealthy update is rolled back automatically** (file bytes restored); a healthy update stays applied; **graceful-stop audit regressions** (POSIX): the real agent writes `server_stop` to the audit log on SIGTERM, both directly and via `Supervisor._stop_child()` (Codex PR #27) |
| `tests/test_v1_files.py` (12) | hash endpoint + ranged get; chunked upload round-trip through the client library; **resume after partial upload** (2 chunks sent, client resumes by id); hash mismatch at completion rejected with no file placed; wrong chunk size rejected; upload discard; tree/mkdir/move/delete incl. root protection; **tree never follows a symlink out of the root** (escapes skipped, inside-root links still followed — Codex PR #27 regression); a second named root (and unknown root → 400); path escapes still confined; client `exec_run`; **client `job_wait` drains output past one 256 KiB response slice** (600,000-byte job returns every byte, untruncated — Codex PR #27 regression) |
| `tests/test_v1_hardening.py` (6) | audit rotation bounds the log and honors `audit_keep`; audit tail returns well-formed recent entries from the current file and clamps n; the rate-limit flow end-to-end (401 → 429 + `retry_after_s`, real token unaffected, blocked attempts still audited with `rate_limited: true`); update staging API (empty → staged; running agent untouched) |

### Avatar-display suites (added 2026-11-05)

| File | Covers |
| --- | --- |
| `tests/test_display_state.py` (18) | the pure signal→display mapping: idle / working (job or tracked process) / session outranks working / staged update → connecting / fresh `applied_ok` → celebrate, stale → falls through / apply + rollback failures and a fresh rollback → alert / supervisor failure states → alert / agent unreachable: briefly → connecting, during restart states → connecting, too long → alert / alert outranks activity / **v1.1: an active UAC prompt → alert art with label "Approval needed at PC", outranking working/session but not update failures; inactive or absent `uac_prompt` falls through** |
| `tests/test_supervisor_gui.py` (4) | import-level smoke only (module imports with no window created); every art key the mapping can emit has a committed animation asset; the mapping only ever emits known art keys; every asset declares a transparent colour (byte-level Graphic Control Extension check — the floating window is colour-key transparent). A real Tk window needs a display and is verified on the owner's PC, never claimed from a headless run |

### v1.1 suites (added 2026-11-08)

| File | Covers |
| --- | --- |
| `tests/test_v1_gui_spawn.py` (9) | detached GUI launch: `{"gui": true, "executable", "args"}` spawns the executable directly and the registry tracks its real, live pid (the pid's own cmdline is the spawned program, not a wrapper); client-library round trip; missing/nonexistent `executable` → 400; bad `args` (string, non-string list, object) → 400; bad `cwd` → 400; the `gui` flag persists in `state/processes.json` and survives a record restore; a restored record (no Popen handle) reports liveness by OS pid; shell spawn still works and reports `gui: false` |
| `tests/test_v1_wol.py` (12, 2 environment-skipped) | magic-packet layout (102 bytes: 6×0xFF + MAC×16); MAC normalization (colon/dash/bare/lowercase) and rejection of garbage; payload validation incl. defaults (255.255.255.255:9) and bad port/broadcast rejection; the route with the sender stubbed (validation → sender called with canonical values → result returned → audit line written with the MAC, status 200); auth required (401 both ways); `wol` in status capabilities; the standalone `scripts/wol-send.py` produces byte-identical packets. **Live delivery tests** (agent → UDP listener on loopback receives the exact packet; client-library live send) run only where the environment permits outbound UDP — the build VM's sandbox refuses ALL UDP sends (EPERM, verified for plain loopback with no broadcast flag), so they skip there with the reason stated |
| `tests/test_v1_uac.py` (7) | monitor transitions with a stubbed probe: appear (snapshot `active` + ISO `since`), steady state (no duplicate transition, stable `since`), clear; exactly one `uac_prompt_shown` and one `uac_prompt_cleared` audit event, the cleared event carrying the waited seconds, and no credential strings anywhere in the events; a raising probe reads as no prompt; poll-interval config hardening (junk → 2.0 default, floor 0.5 s); the real probe returns False off Windows; `/v1/status` carries `uac_prompt: {active: false, since: null}` by default and flips when the core monitor transitions |
| `tests/test_v1_boot_core.py` (18) | the supervisor core publishes `display-state.json` itself: working / idle / agent-down-too-long → alert states resolved from stubbed signals; write-on-change only (identical bytes incl. `since` on a repeat publish); **a label-only change (alert reason: agent down → UAC waiting) republishes with the original `since`**; the real run loop with a fake agent publishes and settles to idle; `choose_gui_mode` — attach when our agent answers, foreign when another agent answers, own immediately when nothing answers and no live core is evidenced (no status file / "stopped" / stale timestamp with a dead pid), **wait while a core may be alive (fresh status — including steady "running", which the supervisor writes before the agent binds — or a live agent_pid), then attach when the agent starts answering**, own after the bounded wait when it never answers; **stop-request file: a running supervisor consumes it and stops gracefully (status "stopped", no restart, file consumed), and a stale file is cleared at startup**; `--headless` stdio guard redirects pythonw-style None streams to `supervisor-core.log`; a real `supervisor.py --headless` subprocess starts its fake agent and reports `running` |
| `tests/test_v1_session_broker.py` (11) | the session broker: desktop-route whitelist matrix (exec/status/files/sessions/WoL/update all excluded); the helper server 404s non-desktop routes, 501s desktop routes honestly off Windows, still enforces auth; registration lifecycle (fresh registry with port/pid/session, removed on stop); **a real main server proxies a GUI spawn → inspect → kill to a real helper, the record living with the helper, and both sides audit with `via` markers (`session-broker` / `session-helper`)**; a stale registration or `session_broker: false` means local service; **a session-0 agent (session probe patched to 0) refuses desktop routes 501 without a helper and proxies them with one**; the helper starts no second UAC watch (watch starts counted via the entry point; the monitor loop itself is a no-op off Windows); **the listing merge (Codex PR #47 re-review): a brokered spawn appears in the main agent's `GET /v1/processes` (tagged `via: session-helper`) and in `/v1/status` process counts, kill through the main agent is reflected in both, and the listing/counts degrade to local-only when the helper stops** |
| `tests/test_v1_audit_coordination.py` (2) | audit coordination across two cores sharing ONE log (Codex PR #47 re-review): two `BridgeCore` instances append in strict alternation with entries in order; **the rotation race — the log + archives are primed with sentinel entries, the cap is derived from measured on-disk sizes so exactly one of two concurrent appends may rotate, and the first writer is parked between its rotation size check and the renames until the second writer has fully rotated and appended; every entry a serialized run retains (all but the oldest archive) must survive**. The cap deliberately comes from measured sizes: a line occupies one more byte on disk on Windows than POSIX (text-mode CRLF) while the core accounts `len(line)+1`, and an arithmetic cap made the second append rotate legitimately on Windows |
| `tests/test_script_encoding.py` (2) | every shipped `.ps1`/`.cmd` file is **pure ASCII bytes** -- Windows PowerShell 5.1 reads a BOM-less `.ps1` as ANSI, so a UTF-8 em dash decodes to bytes including a stray `"` and the whole file fails to parse (the `bridge-core.ps1` install failure on the owner's PC, 2026-11-08). The scan must find the scripts (incl. `bridge-core.ps1`) and every byte must be < 128 |
| `tests/test_v1_status_helper_timeout.py` (2) | **status-probe deadlines vs a hung helper (Codex PR #47 re-review)**: a raw TCP listener accepts connections and never answers while a heartbeat thread keeps its registration fresh (the real failure shape — heartbeat and request handling are separate threads); `/v1/status` must answer **well inside the supervisor health check's 3 s** (asserted < 2 s), twice in a row, with local process counts intact; `GET /v1/processes` still returns the local listing. Pre-fix, status took **5.01 s** (the listing's fetch budget, synchronous in `_status_obj`) |
| `tests/test_v1_helper_ownership.py` (5) | **single-helper ownership of the state dir (Codex PR #47 re-review)**: a second `SessionHelper` against the same state dir is refused (`HelperOwnershipError`) and the first helper's registration is untouched; `supervisor_gui.start_attach_helper` reuses a live registration (returns None, registration unchanged) and a process spawned through the surviving helper stays visible via the main agent by id and in the listing; a stale registration does not block attach; a stopped owner frees the state dir for the next helper |
| `tests/test_v1_shell_resolution.py` (13) | **Windows shell-executable resolution (defect found at the boot-core activation)**: the pure seam `_resolve_windows_shell_exe` with injected env/which/exists — a PATH hit pointing at the per-user **WindowsApps execution alias** loses to the System32 powershell path and is never returned even when nothing "exists" (the fallback is the canonical System32 path, never the alias, never a bare name); a real pwsh install (Program Files) keeps its historical preference; hits under a user profile or per-user AppData are rejected; cmd resolves to System32; `pwsh` returns None when only an alias exists; bare/relative PATH results are rejected. Plus `build_command`/`shell_argv` integration under a simulated SYSTEM environment (patched `IS_WINDOWS`/`which`/`exists`): argv[0] is the System32 path, where pre-fix it was the alias verbatim; POSIX behaviour pinned unchanged. The SYSTEM/session-0 context itself cannot be reproduced in the suite |

### Verified so far

- 2026-11-04, Muse's Linux VM (Python 3.12.3): **10 tests, all
  passing** (run output recorded in `docs/MUSE_HANDOFF.md`).
- Manual smoke on the same VM: `--init` generated a config + token;
  the client CLI completed status / put / list / get / exec against a
  locally running agent; the resulting audit log contained the
  requests and no token.
- 2026-11-04 night, same VM: **full suite 57 tests, OK (1 skip)** —
  the skip is the Windows-only real-screenshot test. Plus a client
  CLI smoke run (status / exec / put / get / jobs / hash /
  audit-tail / update-status) against a locally running v1 agent,
  all exit 0 with verified hashes.
- **PC staging verification of v1 (port 8766 beside the live v0.1)**
  has since run — see the next bullet for its screenshot findings.
  Apart from that BMP result, nothing in the v1 column above is a
  Windows result.
- 2026-11-04 night, later (defect fix): the first PC staging run
  reported `GET /v1/screenshot?format=png` → HTTP 500
  (`argument 1: OverflowError: int too long to convert`) while
  `format=bmp` returned 200 with a real 1536x864 capture and a
  correct SHA-256 — a live Windows result for the BMP path. Root
  cause: undeclared ctypes `argtypes` in the GDI capture (see
  `docs/MUSE_HANDOFF.md`). Fixed on this branch; **full suite on
  the VM: 59 tests, OK (1 skip)**, including the new real-size PNG
  round-trip and capture-signature regression tests. Live Windows
  re-verification of `format=png` is still pending (the staging
  session re-runs it on the PC).
- 2026-11-04 night, later still (same-class follow-up): the
  undeclared-signature pattern the screenshot fix noted in the jobs
  process-exit helper was fixed, and an audit of the remaining
  Windows ctypes surface found the same class in the clipboard
  path (HGLOBAL handle arguments and GlobalAlloc's SIZE_T
  parameter had no declared `argtypes`). Signatures are now
  declared for the `pid_alive` kernel32 calls and the full
  clipboard table; the rest of the surface was inspected and is
  not in the class (SendInput and GetSystemMetrics pass only
  small ints / ctypes arrays; GetCursorPos takes a byref;
  `supervisor.py` and `bridge_update.py` use no ctypes). **Full
  suite on the VM: 61 tests, OK (1 skip)**, including the two new
  signature-pinning tests — both confirmed to fail (errors)
  against the pre-fix agent code. VM result only: live Windows
  verification of the process/clipboard paths rides on the
  staging session's re-run on the PC.
- 2026-11-04 night, staging re-run (parent session): tip
  `232b6d3` deployed as a staging instance on the PC (port 8766).
  Live Windows results: `format=png` now 200 (valid PNG,
  1536x864, real desktop frame); a job ran to done after the
  process-signature fix; clipboard GET 200; jobs, cancel,
  file hash, chunked upload, audit tail (`job_finish` with
  output hashes), and UIA window enumeration all verified
  working. Staging agent stopped afterwards; live v0.1 agent
  untouched and healthy. See `docs/MUSE_HANDOFF.md`.
- 2026-11-05 morning (cutover): the full suite ran under Windows
  Python on the PC. First run (at `bc48202`): 61 tests,
  failures=1/errors=1/skipped=4 — session output starvation
  (product bug, pump read) + a jobs tearDownClass WinError 32
  (test cleanup race). After the fixes, re-run at `14970e4`:
  **63 tests, OK (skipped=4)**; the teardown error is flaky
  (absent in an isolated module run and in the green full run,
  present in two earlier full runs) and its retry window was
  widened. The supervised service form was then installed and
  started on the PC, and the live v1.0.0 agent verified end to
  end (status, job, session round-trip, PNG screenshot). See
  `docs/MUSE_HANDOFF.md`.
- 2026-11-05 morning (owner PC): **the full suite ran under
  Windows Python for the first time** (Windows 11, Python 3.14.2,
  checkout at tip `bc48202`): **61 tests, FAILED (failures=1,
  errors=1, skipped=4)** in 37.7s. The 4 skips are the expected
  platform-conditional ones (`test_{screenshot,input,clipboard,uia}_501_off_windows`
  in `test_v1_platform.py`); the Windows-only real-capture test
  ran and passed. Everything else passed, including jobs, files,
  self-update rollback, and hardening. Two findings:
  (1) **FAIL `test_session_roundtrip`** — a real product bug:
  `Session._pump_pipe` (and `Job._pump`, same pattern) used
  `BufferedReader.read(65536)`, which blocks until the buffer
  fills or EOF; an interactive shell never EOFs, so session
  output starved indefinitely (also live-reproduced over the API
  against a staging agent: powershell and cmd sessions returned
  empty output forever). On POSIX the session test uses the PTY
  path, which is why the VM never saw it. Fixed: both pumps now
  read via a shared `_read_available()` helper (`read1()`), so
  partial output lands promptly; jobs gain the same incremental
  visibility while running.
  (2) **ERROR `tearDownClass (JobsTestCase)`** — test harness
  only: `WinError 32` deleting a detached process's log file
  during temp-dir cleanup, because the process still held it
  open (Windows refuses to delete open files; POSIX allows it).
  Fixed in the tests: teardown now kills any spawned detached
  processes via the API, waits until none report alive, then
  cleans up with a short retry. No agent behavior changed.
- 2026-11-05 morning (fix verification, Muse's Linux VM):
  new regression tests in `tests/test_v1_jobs.py` —
  `PipePumpRegressionTests.test_session_pipe_output_streams_while_shell_alive`
  (confirmed to FAIL against the pre-fix agent with the fix
  stashed: buffer empty, same symptom as Windows) and
  `JobsTestCase.test_job_output_visible_while_job_still_running`.
  **Full suite on the VM after the fix: 63 tests, OK (1 skip)** —
  the skip remains the Windows-only real-capture test.
  **Windows re-verification is PENDING** the parent session's
  re-run on the PC; the Windows suite is not claimed green.
- 2026-11-05 afternoon (avatar-display form, owner's PC, TEMPORARY
  instance on port 8768 beside the untouched production bridge —
  the same isolation pattern as the self-update test): full suite
  on the VM **80 tests, OK (1 skip)** including the 17 new display
  tests. On the PC the GUI supervisor was verified live: window
  rendered fully on-screen (Win32 rect + PrintWindow capture) with
  the idle animation; display state followed real signals —
  **working** during a running job, **session** while a session
  was open (outranking the job), **connecting** sampled during an
  agent-kill restart gap, back to **idle** after; the supervisor
  restarted the killed agent under the GUI form (restarts counted,
  new pid); the **kill switch** (WM_CLOSE to the window) stopped
  supervisor + agent, the port closed, and after a shutdown fix
  `supervisor-status.json` records the final **stopped** state.
  Three defects were found by this PC run and fixed (window placed
  off-screen when sized before its first frame; Tk not compositing
  GIF difference frames — assets regenerated full-frame; slow
  synchronous GIF loading freezing the window — now lazy/chunked).
  One observation, not a defect of the window: the agent's own
  full-screen capture does not show the DPI-aware avatar window
  (the capturing process is DPI-virtualized); the window itself
  was proven by window rect + PrintWindow + state files.
  **Production form, updated 2026-11-05 evening:** the owner
  approved the switch; the console production was stopped and its
  logon task disabled (kept as the rollback path), the owner
  started the GUI form directly, and a new enabled logon task
  "Muse PC Bridge (avatar)" now autostarts the GUI form. The
  avatar window and live `display-state.json` were verified on
  the production instance after the switch.
- 2026-11-05 evening (transparent avatar, owner's request): the
  six state GIFs were regenerated with the videos' near-white
  backdrop keyed out (border-connected flood keying + 1 px
  foreground erosion; full frames, shared 255-colour palette,
  index 255 transparent — frame transparency 42–66%). The GUI
  window now colour-keys that transparency on Windows
  (`-transparentcolor`): only the character and the status line
  show; the alert flash moved to the status strip so it no longer
  paints the window background. A new byte-level test proves
  every asset declares a transparent colour. **Full suite on the
  VM: 81 tests, OK (1 skip). Owner-PC verification (same
  evening):** the production checkout was pulled to the change
  and the GUI form restarted through its own kill switch
  (WM_CLOSE) + the avatar logon task; a screen grab of the
  window's region shows the working avatar composited directly
  over the desktop wallpaper and taskbar — no backdrop box, no
  key colour visible — with the status line and ✕ rendered over
  the desktop. The pet (running concurrently) was unaffected.
- 2026-11-08 (Codex PR #27 fixes, Muse's Linux VM, Python 3.12):
  the four Codex findings on the merged v1 PR were each reproduced
  by a new regression test that failed against the pre-fix code
  (staging `rmtree` deleted the victim dir; tree leaked an
  outside symlink's contents; `job_wait` returned 262,144 of
  600,000 bytes; SIGTERM left only `server_start` in the audit
  log), then fixed: version validation in `stage_update`, per-entry
  containment in `/v1/file/tree`, offset accounting in the client's
  `job_wait`, and a graceful SIGTERM/SIGBREAK shutdown path in the
  agent + supervisor. **Full suite on the VM: 88 tests, OK
  (1 skip)** — the skip is still the Windows-only real-capture
  test. **Not verified:** the Windows graceful-stop path
  (CTRL_BREAK_EVENT) and everything else Windows-side; nothing was
  deployed to the owner's PC — the production bridge is untouched.
- 2026-11-08 (v1.1 features, Muse's Linux VM, Python 3.12):
  baseline re-run before the work: **88 tests, OK (1 skip)**.
  After: **full suite 132 tests, OK (3 skips)** — the pre-existing
  Windows-only real-capture skip plus the two WoL live-delivery
  tests, which skip in this sandbox because it refuses all outbound
  UDP (EPERM on a plain loopback send, no broadcast involved);
  the WoL route is still proven end-to-end there with the sender
  stubbed, and the packet bytes are proven exactly. The 44 new
  tests cover GUI-mode detached spawn, Wake-on-LAN, the UAC
  monitor + status field + display mapping, and the boot-core
  topology (display publishing, GUI mode choice, headless entry).
  **Not verified (owner-PC only, activation not performed):** the
  Toolhelp32 consent.exe probe against a real UAC prompt; a real
  GUI application launched via gui mode (window appears, pid
  tracked, breakaway flags); a magic packet actually waking a
  sleeping machine; the SYSTEM boot task starting the core before
  logon and the avatar attaching on the real desktop. Nothing was
  deployed to the owner's PC.
- 2026-11-08 (Codex PR #47 fixes, Muse's Linux VM, Python 3.12):
  Codex reviewed `12efcdb` and left four findings (3 P1, 1 P2); all
  four were verified real against the code and fixed. (1) The
  SYSTEM boot core lives in session 0, so desktop routes served
  locally would act on the wrong desktop — the agent now brokers
  them to an interactive **session helper** hosted by the avatar
  (new `agent/session_helper.py`, desktop-routes-only, loopback,
  same token, shared audit log) and answers an honest 501 for them
  from session 0 when no helper is registered. (2) `choose_gui_mode`
  treated a fresh "running" supervisor status as "core gone" and
  could race a second supervisor onto the port — it now waits while
  a core may be alive (fresh status or live agent_pid) and answers
  "own" immediately only for stopped/stale/absent evidence. (3) The
  management scripts' stop killed processes outright, bypassing the
  audited agent shutdown — they now drop a **stop-request file**
  the supervisor consumes for a graceful stop, with the process
  sweep kept only as a 20 s fallback. (4) Display-state publishing
  compared only the state, leaving a stale label when the alert
  reason changed — it now compares state+art+label and republishes,
  preserving `since`. **Full suite on the VM: 147 tests, OK
  (3 skips)** — the same three skips as the 132 run.
- 2026-11-08 (script encoding fix, Muse's Linux VM, Python 3.12):
  the owner's first run of `scripts/bridge-core.ps1 -Action install`
  on the PC failed to parse under Windows PowerShell 5.1 with
  cascading errors (the error text itself showed mojibake): every
  shipped `.ps1`/`.cmd` file contained UTF-8 em dashes saved
  without a BOM, and 5.1 reads BOM-less files as ANSI, so the em
  dash decoded to bytes including a stray `"` that broke string
  quoting. All 21 em dashes across 8 files replaced with `--`;
  files are byte-pure ASCII. New regression suite
  `tests/test_script_encoding.py` (2 tests) asserts ASCII-only
  bytes for every shipped script -- verified to FAIL against the
  pre-fix `bridge-core.ps1` and pass after. **Full suite on the
  VM: 149 tests, OK (3 skips).** Owner-PC proof the same day:
  PowerShell's own parser (`Parser::ParseFile`) run over the
  pulled scripts on the PC reported 0 errors for each -- see the
  run note in `docs/MUSE_HANDOFF.md`.
- 2026-11-08 (Codex PR #47 re-review fixes, VM + owner's PC):
  Codex's re-review of the broker fix round left two findings;
  both verified real and fixed. (P1) The agent and the session
  helper append to ONE audit log through separate `BridgeCore`
  instances whose per-instance threading locks cannot coordinate
  rotation: both could rotate from the same stale size and shift
  the archives twice, discarding retained entries. `audit()` now
  wraps rotate+append in two layers — a threading lock shared per
  resolved log path within the process, and an OS file lock on a
  sidecar (`audit.jsonl.lock`) across processes; acquisition
  failure degrades to the previous unlocked behaviour with a
  stderr warning (never a crash, never a dropped entry; no entry
  content or rotation policy change). (P2) Brokered GUI spawns
  lived only in the helper's registry while `GET /v1/processes`
  and the `/v1/status` counts read only the local one; both now
  merge the helper's records (tagged `via: session-helper`), and
  a missing/unanswering helper degrades the merge to local-only.
  **Full suite on the VM: 153 tests, OK (3 skips).** Owner-PC
  runs (checkout pulled through the production bridge as jobs;
  production 1.1.0 in the avatar form stayed up throughout;
  Windows, Python 3.14.2): at `7664444` (the two fixes) the suite
  ran 153 with **one failure** — the new audit race test lost a
  retained archive (R2); at `73f53ab` (shared per-path lock added)
  the same single failure recurred. Root cause then traced to the
  TEST, not the lock: Windows text mode writes CRLF, so a line
  occupies `len+2` bytes on disk while the core accounts an
  incoming line as `len(line)+1`; the test's arithmetic cap sat
  low enough on Windows that the second append rotated
  legitimately and discarded R2 by the book. (The `73f53ab`
  commit message attributed the first PC failure to msvcrt
  same-process lock semantics; that claim is not established —
  the accounting bug fully explains both PC runs — and commit
  `f4d0306` corrects the record in the code/test comments. The
  shared lock stays as deliberate hardening.) The test now
  derives its cap from measured on-disk sizes and forces the
  interleave structurally (first writer parked between its size
  check and the renames until the second writer has fully
  rotated and appended): against the pre-fix agent on the VM it
  fails 3/3 with exactly the predicted R2 loss, and at
  `f4d0306` the **owner-PC suite is fully green: 153 tests, OK
  (8 skips)** — the 8 skips are the platform-mirror tests. Still
  unproven: the file-lock layer under the real two-PROCESS split
  (both suites run the two cores in one process, exercising the
  in-process layer; the cross-process layer is exercised by the
  activation verification below, not by the suite), and the boot
  topology activation itself — see "What the tests cannot prove".

- 2026-11-08 (Codex PR #47 second re-review fixes, VM + owner's
  PC): Codex's review of the re-review fix round left two more
  findings; both verified real against the code and fixed, each
  with regression tests written first and demonstrated failing on
  the pre-fix code. (P2) `/v1/status` merged helper processes
  through the listing's 5 s fetch synchronously, so a helper that
  stays registered and heartbeating but stops answering HTTP
  stalled status for 5 s — past the avatar readers' 1.5 s and the
  supervisor health check's 3 s, whose failure after an update
  triggers rollback of a healthy update. The status path now has
  its own bounded merge: a fresh-enough last-known merge (2 s) is
  served without touching the network, a failed fetch backs off
  for 1 s instead of stalling every poll, and a cold fetch is
  bounded at 0.75 s; the plain listing keeps its 5 s budget and
  refreshes the cache, and the merge behaviour when the helper
  answers is unchanged. The new deadline test measured status at
  **5.01 s pre-fix** against a hung-helper stub (accepts, never
  answers, heartbeat keeps the registration fresh) and inside
  2 s post-fix. (P2) Opening the avatar launcher twice started
  two session helpers whose heartbeats overwrote the one
  registration while their process registries diverged, so
  brokered processes 404'd or vanished; `SessionHelper.start()`
  now claims an OS exclusive lock on
  `state/session-helper-owner.lock` before loading anything,
  held until `stop()` and released by process death (no
  stale-lock janitor), and a second start is refused with
  `HelperOwnershipError`. The GUI attach path applies the agent's
  own liveness test first — a live registration is reused, a
  stale one never blocks. **Full suite on the VM: 160 tests, OK
  (3 skips). Owner-PC run (checkout fast-forwarded to `6fbdd3d`
  through the production bridge as a job; production 1.1.0 in
  the avatar form was NOT restarted — its uptime ran
  continuously through the pull and the run; Windows,
  Python 3.14.2): 160 tests, OK (8 skips)** — the 8 skips are
  the platform-mirror tests. Still unproven: the ownership lock
  under the real two-PROCESS split on Windows (both suites
  exercise it between two helpers in one process; the
  cross-process case is the owner opening the launcher twice,
  which the staged core-switch verification covers), and the
  boot topology activation itself.

- 2026-11-08 (shell resolution fix — defect found live at the
  boot-core activation, VM + owner's PC): during the activation
  verification, with production running as the session-0 core
  (SYSTEM), every `powershell` job (the agent's default shell)
  failed at spawn — `[WinError 1920] The file cannot be accessed
  by the system` — while `cmd` jobs under the same core worked,
  and the full System32 path to powershell.exe invoked through
  cmd worked. Root cause, verified in `agent/bridge_agent.py`:
  `build_command`/`shell_argv` resolved the executable with a
  bare-name `shutil.which()` over the process PATH, which in the
  boot-task environment returns the per-user WindowsApps
  execution alias for powershell.exe — a reparse stub inside the
  interactive user's profile that SYSTEM cannot execute. cmd
  survived only because it was passed bare and Windows'
  CreateProcess search order found System32\cmd.exe. Fix
  (commit `6855539`): a new `resolve_shell_exe()` with a pure,
  injectable Windows seam — PATH hits are vetted (absolute, and
  never under WindowsApps, a user profile, or per-user AppData)
  and the fixed System32 locations are preferred and fallen
  back to; a real pwsh install keeps its preference, so
  user-session behaviour is unchanged in effect; `run_uia`'s
  lookup routes through the same resolver. The new
  `tests/test_v1_shell_resolution.py` (13 tests) pins the seam
  contract with injected env/which/exists (the SYSTEM context
  cannot be reproduced in the suite), and its `build_command`
  cases fail behaviourally pre-fix (argv[0] was the WindowsApps
  alias verbatim). **Full suite on the VM: 173 tests, OK
  (3 skips). Owner-PC runs (checkout fast-forwarded to
  `6855539` through the production core as cmd jobs — git
  needed a per-invocation `-c safe.directory` because the core
  runs as SYSTEM against the owner's checkout; production was
  NOT restarted, its /v1/status uptime ran 547 s → 952 s
  continuously across the pull and all runs; Windows,
  Python 3.14.2): the new shell-resolution file passes
  standalone — 13 tests, OK (1 skip: the POSIX-only case). The
  full suite in this topology ran 173 tests, FAILED
  (19 failures, 1 error, 8 skips) in aggregate; the per-file
  breakdown attributes the failures to the suite now executing
  IN session 0 (the test agents it boots inherit session 0, so
  desktop routes answer the honest 501): `test_v1_gui_spawn.py`
  (7 failures, 2 errors), `test_v1_session_broker.py` (6),
  `test_v1_platform.py` screenshot/input (3),
  `test_v1_status_helper_timeout.py` (2, local process spawn
  answered 501), `test_v1_helper_ownership.py` (1, brokered
  spawn) — plus `test_v1_uac.py`'s status-transition test
  (1 failure, deterministic 2/2 in this topology; no shell or
  desktop route is involved, and its mechanism was not pinned
  down in this pass — recorded, not absorbed). The identical
  suite was green in the interactive-session PC runs earlier
  the same day (160/160 under the avatar form); none of these
  failures touches shell resolution and none is claimed as a
  pass. Still unproven: PowerShell jobs actually spawning
  under the core with the fix in place — that requires the
  core to restart onto the new code, which is the owner's
  step; until then the running core still fails powershell
  jobs with WinError 1920, and cmd / full-path jobs are the
  working route.**

### v1.2 suites (added 2026-11-13)

| File | Covers |
| --- | --- |
| `tests/test_v1_2_audit.py` (12) | `GET /v1/audit`: auth required (401 both ways); entries oldest-first from the agent's own log; `since` is at-or-after (an entry whose ts equals `since` is included); `next_since` paging over a dedicated core covers all entries with no duplicates and no loss (the cursor is the last ts + 0.5 ms and a page never splits a same-millisecond group); limit default/cap (<= 1000); non-numeric params → 400; **escape attempts (`?path=`, `?file=`, absolute paths) still return only the configured log — a planted marker file's content never appears**; `/v1/audit/tail` behavior preserved; **the read itself is audited** (a request entry with an "audit read" summary lands in the log); **token-absence regression (spec §2): the dummy token is seeded into an exec command — it appears in the job's stdout (output is not audit content) but in NEITHER the audit file NOR the endpoint output, while the exec entry itself remains present with the token masked to `***`**; client `audit()` paging method and the CLI `audit` subcommand printing one JSON object per line |
| `tests/test_v1_2_uac.py` (29) | the static classifier: positive + negative cases per spec §1 family (msiexec, setup*.exe, .msi, Start-Process -Verb RunAs / runas, HKLM: vs HKCU, Program Files / %SystemRoot% vs user paths, net start\|stop and sc config\|create vs net use / sc query, machine-scope vs CurrentUser Set-ExecutionPolicy, dism/sfc/bcdedit vs lookalike words, schtasks /create + /RU SYSTEM vs a plain user task, pnputil /add-driver vs /enum-drivers; multiple reasons accumulate); `assess_uac` takes `consent_pending` from the monitor snapshot (stubbed both ways); over HTTP: the `uac` object rides on 202 and waited-200 exec responses, a likely command **executes by default** and reports likely, `require_no_uac` on a likely command returns **409 {error: uac_likely} and creates NO job** (job count unchanged; the refusal is audited with status 409), and a benign command with `require_no_uac` runs normally |
| `tests/test_v1_2_queue.py` (20) | lifecycle over HTTP: submit → run → done with the queue audit trail (submitted/started/finished + exit code, all carrying the queue job id) and the underlying executor job's real output; **strictly sequential** (two sleep jobs' execution windows never overlap); script job runs when its pin matches; schema validation → 400s store nothing (escape path, bad hash, bad enums); auth required; client-library round trip. Policy: **hash mismatch refuses and never executes** (marker-file proof), including a script edited after submission; **skip-if-likely never executes** (marker proof) while run-anyway does; **require_no_uac on POST /v1/queue → 409 and the queue store is byte-identical afterwards**. Failure modes: exit-code failure records reason `exit_code`; **on_failure=stop halts the runner** (next job stays pending, `halted: true`) until resume; continue proceeds. Pause/cancel: API pause blocks starts and resume releases (PAUSED file present/absent as expected); **a PAUSED file dropped directly on disk also pauses** (the local kill switch) and its removal resumes; cancel-pending → failed/cancelled, re-cancel → 409, unknown → 404; **DELETE on a running job → 409, and cancelling it through /v1/jobs/<exec_job_id>/cancel lands it in failed/killed**. Direct-runner units: **restart recovery moves a planted running/ job to failed/core_restarted without executing it**; **waiting_uac grace expiry** (stub monitor reports a prompt throughout; grace 0.5 s → failed/uac_timeout, queue_waiting_uac audited); the runner thread starts and stops cleanly (no leaked thread) |

## v1.2 verification — 2026-11-13 (Muse's Linux VM, Python 3.12)

Built per `docs/V1_2_SPEC.md` §5 build order (audit read → UAC
pre-flight → queue runner), one commit per item plus this docs/
version commit, on branch `muse-pc-bridge/v1-2`. **Full suite:
234 tests, OK (skipped=3)** — the 173-test v1.1 baseline plus 61
new v1.2 tests; the 3 skips are the pre-existing platform ones.
Per-item runs during development: audit 12 OK; UAC 29 OK (one
classifier false positive found and fixed in development —
`dism` matched inside `dism-notes`); queue 20 OK, repeated 3x
after a FIFO tie-break fix (same-second submissions order by
job-file write order, not random id).

**One spec-driven behavior change beyond the three items:** the
§2 token-absence regression failed against the pre-v1.2 code —
a token seeded into a command was written into the audit log via
command summaries (verified on the VM before the fix).
`BridgeCore.audit()` now scrubs the exact configured token value
from every audit line at write time, enforcing the §0 invariant
("the token is never written to the audit log") that §2 asserts.
Commands still execute verbatim; only the audit copy is masked.
No audit entries are dropped, reordered, or otherwise redacted.

**NOT verified — everything Windows-side.** The build was
VM-only at the owner's direction (no PC contact of any kind):
PowerShell/cmd queue jobs, the classifier against real installer
command lines, the consent probe's interaction with the queue's
waiting_uac path against a real prompt, and the runner under the
SYSTEM boot core are all unproven. The spec §4 gate stands: a
Windows smoke on the owner's PC (non-elevated) comes before any
production switch, and the switch itself is the owner pressing
go. Production still runs v1.1.

## v1.2 verification — 2026-11-14 (owner's PC, Windows 11, Python 3.14.2)

The §4 Windows smoke ran in a clean diagnostic worktree of
`muse-pc-bridge/v1-2`. **First run (branch tip `2993e2a`): 234
tests, FAILED (4 failures, 1 error, 9 skips)** — all four
failures in `tests/test_v1_2_queue.py` (jobs never reached
done/ within the tests' wait windows) and the error in
`GuiSpawnTests.tearDownClass` (WinError 32). Instrumented runs on
the PC pinned three Windows-only defects, each reproduced
firsthand before fixing:

1. **cmd quoting.** `build_command`'s list form
   `[cmd, /d, /s, /c, command]` is quoted by `list2cmdline` in a
   way cmd's `/c` parsing mangles: any command containing a
   quoted argument or redirect target exits 1 with "The filename,
   directory name, or volume label syntax is incorrect" and never
   executes (proven through the production v1.1 executor and a
   variant matrix: list forms all fail, the verbatim string form
   works). Every queue script job quotes its marker paths, so
   script jobs failed instantly with reason `exit_code` while the
   tests waited on `done/`. Fix: `popen_target()` passes cmd
   commands to Popen as a single verbatim command-line string on
   Windows; other shells/platforms keep the argv list.
2. **Tree kill + pipe drain.** `kill_tree` on Windows was
   `proc.kill()` (shell only). A cancelled job's child (ping)
   survived holding the job's pipes; the pump threads never saw
   EOF and the two 5 s joins stalled completion by 10.02 s
   (measured in the runner trace), blowing the waiting_uac
   test's 10 s budget by ~0.9 s. Fix: `kill_tree` uses
   `taskkill /T /F` (as `kill_pid_tree` already did), and the
   post-exit pump drain is bounded to a 1 s shared window so a
   lingering grandchild can never stall completion.
3. **Record-file sharing races.** `QueueRunner._move` unlinked
   the source record after writing the destination, swallowing
   `OSError`; a concurrent reader (the status endpoint the tests
   poll) holds record files without delete sharing, so the
   unlink intermittently failed with PermissionError and stranded
   a stale copy (a finished job still counted as running). Fix:
   record writes/moves retry `PermissionError` briefly
   (`_with_sharing_retry`).

Plus two smaller items: `GuiSpawnTests.tearDownClass` now waits
for killed processes to actually exit before temp cleanup (the
WinError 32 race), and `UacMonitor.check_once` samples the probe
under the state lock — sampling outside it let a concurrent poll
apply a stale result after a state change; the Windows status
test (`test_status_reflects_monitor_transitions`, the failure
class noted as unpinned in the 2026-11-08 session-0 runs) hit
exactly this against the watch thread's first poll and failed
deterministically in the rerun before this fix.

**After the fixes (branch tip `7fa13fa`): VM suite 234 tests,
OK (skipped=3); owner-PC Windows smoke 234 tests, OK
(skipped=9)** — the 9 skips are the platform-conditional ones.
Production was switched to 1.2.0 the same evening and verified
live (status version, audit + queue endpoints, audited
`server_start` for 1.2.0; see the 2026-11-14 MUSE_HANDOFF
entry). **Still unverified:** `waiting_uac` against a genuine
consent prompt, the queue runner under the SYSTEM core across a
real reboot (restart recovery remains suite-proven with planted
records), and the UAC classifier against real installer command
lines.

### v1.2.1 suite (added 2026-11-21)

| File | Covers |
| --- | --- |
| `tests/test_v1_2_1_no_window.py` (8) | the console-free spawn fix: `hidden_spawn_kwargs` / `spawn_kwargs` return the pre-v1.2.1 kwargs on POSIX and `CREATE_NO_WINDOW` under a simulated Windows branch (IS_WINDOWS + os.name stubbed), with `visible=True` opting back out in both; `Job.visible` is set only by a literal `"visible": true` in the payload; the supervisor's `_has_console` probe is true off Windows and its POSIX `_start_child` passes no creationflags; end-to-end exec (default and `visible`) and detached process spawn with `visible` run to completion with output intact against a hermetic agent |

## v1.2.1 verification — 2026-11-21 (Muse's Linux VM, Python 3.12)

**Full suite: 242 tests, OK (skipped=3)** — the 234-test v1.2
baseline plus the 8 new no-window tests; the 3 skips are the
pre-existing environment ones. **Owner-PC checks: DONE the
same day as part of the production switch** (deployed via the
bridge's own staged self-update; both supervisors logged
`update_applied` / `update_healthy` for 1.2.1, with backups
of all three files). Verified on the PC: both agents report
`1.2.1`; a job pinned to the interactive session created no
new window (UIA top-level window diff) and a mid-job
screenshot over the owner's fullscreen game showed no console;
a `"gui": true` Notepad launch opened a real window (closed
afterwards); an exec with `"visible": true` in the
interactive session produced a new console window (UIA diff).
Still unverified: the console service form (not run in
production — its shared-console behaviour is unchanged by
inspection) and a session spawn under load; sessions use the
same hidden kwargs as jobs.

### Durable job runner release suites (added 2026-11-24)

| File | Covers |
| --- | --- |
| `tests/test_job_runner.py` (10) | submit → run → complete with per-stage checkpoints and marker-file proof; failing stage (exit 3) marks the job failed with `failed_stage` + `exit_code`; manifest retry (flaky stage succeeds on attempt 2); invalid manifests (bad JSON + bad schema) become failed records with the queue files retired `.rejected`; **PAUSED kills the running stage's tree, returns the job to queued (never failed), blocks new starts, and both jobs complete after the flag is removed**; per-job stop flag stops a running job and a restarted engine does not resume it; a `gpu: true` job waits checkpointed behind a stubbed Wow.exe process list (`waiting_for_gpu` + `gpu_wait` event) and runs when it clears; manifest validation rejects bad shapes; **a real worker subprocess is SIGKILLed mid-stage-2 and a fresh worker resumes: stage 1 never re-runs (marker count 1), stage 2 completes (count 2), `orphan_killed` + `resume` + `completed` events recorded** (POSIX-only; skipped on Windows) |
| `tests/test_presence.py` (15) | game detection is pure: launchers-only lists (steam/battle.net/epic helpers) are NOT gaming; Wow.exe-class executables are; anchored + case-insensitive matching (`notwow.exe`, `wow.exe.bak` rejected); extra blocker patterns extend detection; `gpu_contention` combines game detection with the utilization threshold via stubbed probes; nvidia-smi CSV parsing incl. garbage → None; snapshot shape and honest per-field degradation with notes |
| `tests/test_boot_beacon.py` (6) | fresh-boot detection with a monkeypatched boot-time seam: first start counts fresh, same-boot restart is not fresh, a changed boot time is fresh, an unknown boot time records `fresh_boot: null` (never guessed); the beacon state file tracks the last boot; `jobs_resumed` events append with their payload |
| `tests/test_window_raise.py` (7) | `pick_window` selection: by pid, by case-insensitive title substring, visible windows preferred, no match → None, exactly-one-selector validation; off Windows `raise_window` refuses with `WindowUnavailable` (skipped on Windows) |
| `tests/test_project_mode.py` (12) | engage/disengage against a FakeOps seam: engage records and applies (power-plan GUID recorded then High Performance set, Lively + listed helper + OneDrive closed, WSearch stopped) while **unlisted processes (chrome, explorer) are never touched**; disengage restores exactly the record (scheme GUID back, precisely the closed exes relaunched, service restarted once); double-engage is a no-op; a service stop that needs elevation degrades that step to `skipped` without failing the toggle and is never "restored"; a process refusing graceful close is left running and reported (the Ops API has no force operation); close-list matching, powercfg/sc output parsers, and the presence auto-disengage decision (settle window, game launch, idle-drop = fresh input, idle growth = nobody home) are pure-tested; the monitor disengages end-to-end on a stubbed game launch |
| `tests/test_v1_3_bridge_additions.py` (9) | over real HTTP against the real agent: `GET /v1/presence` shape with honest null idle/foreground off Windows; `POST /v1/window/raise` → 501 off Windows + selector validation 400s; spawn proof of life — a sleeper reports `proof.alive: true`, an instant-exit command reports `alive: false` with `exit_code: 0` and `ok: false` in the 201 response; `"session": "interactive"` spawn carries the session echo + proof; bad session value and out-of-range `proof_delay_s` are 400s (validated before spawning); Project Mode routes engage/disengage/status with per-step honest statuses off Windows |

## Durable job runner release verification — 2026-11-24 (Muse's Linux VM, Python 3.12)

**Full suite: 301 tests, OK (skipped=3)** — the 242-test
v1.2.1 baseline plus 59 new tests; the 3 skips are the
pre-existing environment ones. **Owner-PC checks: NOT done.**
Everything Windows about this release — the presence ctypes
probes (idle/foreground), tasklist-based process probes,
session-1 spawn behaviour and the verbatim-powershell
mitigation, the window raise, Project Mode's Windows
operations (powercfg, WM_CLOSE closes, service control), and
above all a **real reboot** mid-job with resume — is unproven
until the deploy smoke in `docs/JOB_RUNNER.md` runs.
Production still runs v1.2.1; this release is not deployed.

**Addendum (same day, owner's direction): the SIGTERM startup
audit race root fix.** `main()` now installs the SIGTERM/SIGBREAK
handlers before `create_server()`, aimed at a holder; a stop
arriving during startup is remembered and runs the audited
shutdown instead of killing the agent by default action.
Regression test
`test_agent_immediate_sigterm_still_writes_server_stop` stops a
fresh agent the instant `server_start` is audited, 6 attempts,
asserting exit 0 + `server_stop` each time. **Full suite: 302
tests, OK (skipped=3)**; the graceful-shutdown class re-run 3x
consecutively, all OK. POSIX-proven only — the Windows
CTRL_BREAK_EVENT path during startup is the same code shape but
remains owner-PC verification, like the rest of this release.

## What the tests cannot prove

These require the owner's PC and are **not** claimed by any VM test:

- **Windows execution**: PowerShell and cmd shells actually spawning
  under Windows, path/drive-letter handling on a real NTFS volume,
  console behavior of `scripts/start-bridge.cmd`.
- **Tailscale link**: binding to the PC's real `100.x` address,
  reachability from Muse's VM over the tailnet, firewall behavior.
- **Autostart task**: `scripts/install-autostart.ps1` registering and
  firing on the owner's machine.
- **Long-session behavior**: hours-long uptime, log growth, Windows
  sleep/wake effects on the listener.
- **v1 Windows-only services**: the ctypes GDI screenshot, SendInput
  injection, clipboard, and the `uia.ps1` helper (the VM proves the
  encoders, the protocol, and the 501 behavior only); Windows
  sessions are pipe-based by design.
- **v1 service form on Windows**: the supervisor's crash-restart and
  update rollback are proven with fake agents on the VM; the logon
  task from `scripts/bridge-service.ps1` has never been installed.
- **v1 exit criteria from the plan**: surviving a reboot and a week
  of unattended running, and the four 2026-11-04 workflows running
  with zero workarounds — these are owner-PC, elapsed-time checks.
- **v1.1 UAC probe on real Windows**: that consent.exe presence
  tracks a real elevation prompt's lifetime, that the agent (in
  whichever session the core runs) can enumerate it, and that the
  avatar flips to "Approval needed at PC" while a prompt is up and
  back when it clears. The VM proves the monitor logic and every
  surface with the probe stubbed — never the probe itself.
- **v1.1 shell resolution under SYSTEM/session 0**: the
  resolver's contract is suite-proven with injected inputs and
  the defect it fixes was observed live at the boot-core
  activation, but the fixed code has not yet executed under the
  core — the running core holds its pre-fix loaded code until
  the owner restarts it, so PowerShell jobs spawning under the
  core with the fix in place remain unproven until then.
- **v1.1 GUI launch on real Windows**: spawning an actual GUI
  executable (e.g. Godot) with `gui: true` — window opens, the
  tracked pid is the app, the app survives the request and agent
  restarts of the supervisor, and the breakaway-from-job flags
  behave. The VM proves the direct-spawn mechanics with a console
  child only.
- **v1.1 Wake-on-LAN end-to-end**: a packet from the agent (or from
  `scripts/wol-send.py` on another LAN device) actually waking a
  configured, sleeping machine — a property of that machine's
  BIOS/NIC/OS settings. The VM build sandbox cannot even send UDP,
  so live delivery is unproven there by environment, not by code.
- **v1.1 boot topology activation**: the "Muse PC Bridge (core)"
  task firing at boot as SYSTEM, the agent answering before logon,
  the avatar attaching at logon (and its close leaving the core
  running), and rollback to the logon form. Script/code + VM tests
  only; activation is a separate owner-approved step.
- **v1.1 session broker on real Windows**: the SYSTEM core
  brokering desktop routes to the avatar's session helper —
  screenshot/content, input, clipboard and GUI launch acting on the
  owner's real desktop through the core's port — plus the honest
  501 for desktop routes before logon (no helper yet). The VM
  proves the proxy, whitelist, registry and audit mechanics with
  both servers on loopback; it cannot prove session behaviour.
- **v1.2 on real Windows** (narrowed 2026-11-14): the full suite
  now passes on the owner's PC and production runs 1.2.0, so
  queue jobs under cmd, the queue store on NTFS, and the runner
  inside the session-0 SYSTEM core are proven at suite level.
  Still unproven: the UAC classifier against real installer
  command lines, the `waiting_uac` path against a genuine
  consent prompt (everywhere it is driven by a stubbed monitor),
  and the runner's restart recovery across a real reboot
  (recovery is suite-proven with a planted record only).
- **Durable job runner release on real Windows** (added
  2026-11-24): everything in the deploy smoke in
  `docs/JOB_RUNNER.md` — the runner worker/supervisor as
  Windows processes; a real reboot mid-job with checkpoint
  resume and orphan cleanup; presence's ctypes probes
  (GetLastInputInfo idle, foreground window) and tasklist
  process probe against the real desktop; nvidia-smi readings
  from the owner's RTX 3060; session-mode spawn side effects
  (including whether the verbatim-command form fixes the
  2026-11-21 powershell no-run incident — the diagnosis is a
  suspect, not a proven cause); the window raise against real
  windows incl. foreground-lock behaviour; Project Mode's
  powercfg scheme switch, WM_CLOSE closes of Lively/launcher
  helpers, OneDrive quit/relaunch, WSearch stop under
  elevation, and presence-triggered auto-disengage with the
  owner actually at the keyboard. The VM suite proves the
  logic, state machines, file contracts, and HTTP shapes on
  POSIX only.

## v1.3.2 — graceful-shutdown job interruption (2026-11-24)

**Implemented, VM-verified, NOT deployed.** Production runs
1.3.1. Found by the 1.3.1 deploy smoke: a demo job mid-stage
was failed (not resumed) by a graceful reboot, because Windows
kills stage processes seconds before the runner worker and the
worker recorded the stage's exit 1 as a failure.

New tests: `tests/test_v1_3_2_shutdown_resume.py` (7 tests).

Proven here (Linux VM):

- `system_shutting_down()` is False on POSIX, False when the
  (stubbed) Windows metric reads 0, True when it reads 1, and
  False when the API raises — a failed probe never fakes a
  shutdown.
- A stage that exits non-zero while the (stubbed) shutdown
  probe is set is interrupted, not failed: the job record is
  left `queued` with the stage `pending`, a
  `shutdown_interrupted` event is written, and a fresh runner
  completes the job without re-running the finished stage.
- A stage still running when the shutdown begins returns to
  `pending` the same way and completes after the restart.
- A genuine failure with the probe clear still fails with
  reason `exit_code` — after waiting out the grace window
  (`job_shutdown_grace_s`; the test uses 0.3 s and asserts the
  stage record spans at least 0.25 s).

Full suite after this change: **313 tests, OK (3 skips)** on
Muse's Linux VM.

NOT proven here: everything Windows — the real
SM_SHUTTINGDOWN metric under an actual shutdown, the timing
of the flag relative to the stage kills, and the end-to-end
graceful-reboot resume. Owner-PC smoke for the next deploy
gap: submit the demo job (stage 2 = a long sleep), reboot
gracefully mid-stage, and confirm the job resumes and
completes instead of failing.

## v1.4.0 — completion notification by email (2026-11-24)

Feature (owner-approved 2026-11-24): the durable runner
emails nyx-adam@muse.ai when a job reaches a terminal state
(`done` / `failed`), so completion is learned event-driven
instead of by polling. This release supersedes the staged
1.3.2 version bump — the graceful-shutdown fix rides along;
VERSION is 1.4.0.

New tests: `tests/test_v1_4_0_notify.py` (8 tests), all with a
fake SMTP factory or an injectable sender — no network, no
real credentials (an obvious dummy password):

- A completed job sends exactly once: record marked
  `notified`, `notify_sent` event, and a fresh runner over
  the same store never re-sends.
- A failing send leaves the job's own outcome untouched,
  logs `notify_failed`, and is retried exactly once on the
  next runner start (success on retry lands, attempts = 2).
- A second failure gives up: `notify_gave_up` event, and a
  third runner start makes no further attempt.
- A failed job notifies too (sender sees state `failed`).
- Unconfigured (no notify keys): nothing is sent, no notify
  events, record fields stay at their defaults — the feature
  is dark.
- SMTP composition through the fake factory: connects to
  `smtp.gmail.com:587`, STARTTLS, login with the configured
  user and the password taken from the
  `BRIDGE_NOTIFY_APP_PASSWORD` environment variable only;
  subject `[pc-bridge] job <id> completed`; body carries the
  job name, outcome, duration, and per-stage summary; the
  dummy password appears in NO email body, event, or record.
- A failed job's body names the failing stage and reason
  and includes the last line of the job's stage log.
- Missing password: a clean `notify_failed`, no SMTP
  connection attempted, job record intact.

Full suite after this change: **321 tests, OK (3 skips)** on
Muse's Linux VM (313-test 1.3.2 baseline + 8 new).

NOT proven here: everything Windows and everything real —
the actual Gmail send from the owner's PC (real app
password, real STARTTLS session), and end-to-end arrival at
nyx-adam@muse.ai. Owner-PC smoke for the deploy gap (with
the 1.3.2 graceful-reboot re-test and the Project Mode
smoke): complete the app-password setup in
`docs/JOB_RUNNER.md` ("Completion notification"), enable the
feature, run one job to `done` and one to `failed`, confirm
both emails arrive with the right subjects, `notify_sent`
events are recorded, and a runner restart produces no
duplicate email.

## v1.4.1 — avatar "Restart bridge" menu item

Fix (owner-found live 2026-12-11; spec recorded in
`docs/MUSE_HANDOFF.md` under that date): the own-form
right-click menu offered only the kill switch, so recovering a
wedged agent meant stopping the whole bridge and relaunching
the GUI by hand. 1.4.1 adds `Supervisor.restart_agent()` (stop
the child only; the run loop restarts it, `_stop` unset) and a
"Restart bridge" menu item wired to it in the own form only —
attach mode owns nothing and gets no item. VERSION is 1.4.1.

New tests: `tests/test_v1_4_1_restart.py` (5 tests):

- The real supervisor loop with the fake HTTP agent:
  `restart_agent()` cycles the child (new agent pid in the
  status file, `restarts` counted), the supervisor thread stays
  alive with `_stop` unset, and a later `stop()` still lands
  "stopped".
- `restart_agent()` with no child running is a no-op (no raise,
  nothing stopped).
- `AvatarWindow.restart()` on a window built without
  `__init__` (no Tk, no display): calls the supervisor's
  `restart_agent()` exactly once and does NOT destroy the
  window or mark it stopped; ignored once the window is
  stopped; a safe no-op in attach mode (supervisor is None).

Full suite after this change: **326 tests, OK (3 skips)** on
Muse's Linux VM (321-test 1.4.0 baseline + 5 new).

NOT proven here: the literal menu on the owner's desktop.
Deployed to the owner's PC 2026-12-11 (record in
`docs/MUSE_HANDOFF.md`): the deployed files are SHA-256
identical to the tested copies, the new GUI/supervisor is the
running process, and the supervisor's in-place agent cycle —
the mechanism Restart drives — was exercised live on the PC.
The screenshot route's capture region does not include the
avatar's corner at this display scaling, so the one remaining
sighting is the owner's own right-click: the menu should list
"Restart bridge" above "Stop bridge", and clicking it should
cycle the agent while the window stays up.

## Owner-PC verification checklist (part of install)

From `docs/INSTALL_WINDOWS.md`:

1. `python -m unittest discover -s tests -v` in the project folder on
   the PC — expect all tests to pass under Windows (cmd shell paths).
2. Agent running via `scripts\start-bridge.cmd`; from the PC itself:
   client `status` returns the PC's hostname; client `exec` of a
   harmless command (e.g. `hostname`) returns its output.
3. `logs/audit.jsonl` on the PC shows those requests.
4. Only then: Muse runs the same `status` check from the VM over the
   tailnet.
