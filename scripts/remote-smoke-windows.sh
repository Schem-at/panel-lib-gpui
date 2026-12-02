#!/bin/sh
# Run scripts/smoke.py on a Windows machine (OpenSSH server with PowerShell as its shell): copy this checkout there,
# run it in the signed-in user's desktop session, copy the screenshots back.
#   scripts/remote-smoke-windows.sh [-J jump-host] <ssh host> [smoke.py args...]
# An SSH session is session 0 on Windows, where OpenGL has no GPU and windows are invisible, so the run goes through
# MC-Inspector's scripts/desktop-run.ps1. The host needs Python 3, a JDK 21+ (java on PATH), Rust with the MSVC build
# tools, and a world per version in ~/fleet-worlds/<version>/New World. A user must be signed in at the desktop.
set -e
jump=
if [ "$1" = "-J" ]; then jump="-J $2"; shift 2; fi
if [ -n "$1" ] && [ "${1#-}" = "$1" ]; then host=$1; shift; else host=$SMOKE_HOST; fi
[ -n "$host" ] || { echo "usage: $0 [-J jump] <ssh host> [smoke.py args...]  (or set SMOKE_HOST)" >&2; exit 2; }
here=$(cd "$(dirname "$0")/.." && pwd)
dest=code/panel-lib-gpui
remote() { ssh $jump -o BatchMode=yes "$host" "$@"; }
# Tracked and new files, without the README media. Files deleted here stay on the host (harmless for a build).
(cd "$here" && git ls-files -co --exclude-standard | grep -v '^docs/media/' | COPYFILE_DISABLE=1 tar -cf - -T -) |
  remote "New-Item -ItemType Directory -Force $dest | Out-Null; tar -xf - -C $dest"
# MC-Inspector's fleet scripts, when a local checkout is given ($FLEET_REPO), so the remote copy is never stale.
if [ -n "$FLEET_REPO" ] && [ -d "$FLEET_REPO/scripts" ]; then
  COPYFILE_DISABLE=1 tar -C "$FLEET_REPO" -cf - scripts |
    remote "New-Item -ItemType Directory -Force code/mc-inspector-fleet | Out-Null; tar -xf - -C code/mc-inspector-fleet"
fi
status=0
remote "Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $dest/build/smoke; powershell -NoProfile -ExecutionPolicy Bypass -File code/mc-inspector-fleet/scripts/desktop-run.ps1 -Cwd \$HOME\\code\\panel-lib-gpui -Command 'python scripts\\smoke.py --out build\\smoke $*'; exit \$LASTEXITCODE" || status=$?
mkdir -p "$here/build/smoke"
remote "tar -cf - -C $dest/build smoke" | tar -xf - -C "$here/build"
echo "screenshots: $here/build/smoke"
exit $status
