#!/usr/bin/env bash
# Venu soak test — watches the release binary for CPU/RSS/thread regressions.
#
# What it does
#   * Runs `target/release/venu` for SOAK_SECS (default 60) using
#     `--smoke-secs N`. That flag is the isolated harness mode: it skips the
#     single-instance IPC handshake, binds its sockets in a private temp dir
#     (so it can run next to an installed `venu.service` on port 18923) and
#     exits by itself after N seconds instead of being killed.
#   * Samples `/proc/<pid>/stat` (utime+stime), `/proc/<pid>/status`
#     (VmRSS, Threads) once per second.
#   * Prints CPU (min/avg/max), max RSS, RSS growth and the thread count, and
#     fails when the process uses more than SOAK_MAX_CPU_PCT of one core or when
#     RSS grows more than SOAK_MAX_RSS_GROWTH_KIB after warm-up.
#
# CPU is reported as a rolling average over SOAK_CPU_WINDOW_SECS samples, not as
# a per-second spike: one second resolves to a single 100 Hz clock tick, so a
# 1 % budget would otherwise trip on scheduler noise. The warm-up window is
# excluded from both the CPU budget and the RSS growth baseline, because
# attaching to the compositor and painting the first frames is not steady state.
#
# A real layer-shell surface is created, so a Wayland compositor is required.
# Without one the script prints SKIP and exits 0 (headless CI has no sway/weston
# in this repo's toolchain, so this is the expected outcome there).
#
# Usage
#   scripts/soak.sh                          # 60 s against target/release/venu
#   SOAK_SECS=600 scripts/soak.sh            # long soak
#   VENU_BIN=/usr/bin/venu scripts/soak.sh   # soak the installed build
#
# Tunables (all optional)
#   SOAK_SECS                   total runtime, seconds            (default 60)
#   SOAK_WARMUP_SECS            seconds excluded from RSS growth  (default 5)
#   SOAK_MAX_CPU_PCT            fail above this CPU %, one core   (default 1.0)
#   SOAK_MAX_RSS_GROWTH_KIB     fail above this growth, KiB       (default 8192)
#   SOAK_CPU_WINDOW_SECS        CPU averaging window, seconds     (default 5)
#
# Exit codes: 0 pass or SKIP, 1 regression, 2 usage/setup problem.

set -uo pipefail

REPO_ROOT=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
BIN=${VENU_BIN:-"$REPO_ROOT/target/release/venu"}

SOAK_SECS=${SOAK_SECS:-60}
SOAK_WARMUP_SECS=${SOAK_WARMUP_SECS:-5}
SOAK_MAX_CPU_PCT=${SOAK_MAX_CPU_PCT:-1.0}
SOAK_MAX_RSS_GROWTH_KIB=${SOAK_MAX_RSS_GROWTH_KIB:-8192}
SOAK_CPU_WINDOW_SECS=${SOAK_CPU_WINDOW_SECS:-5}

log() { printf 'soak: %s\n' "$*"; }
skip() { printf 'soak: SKIP — %s\n' "$*"; exit 0; }

case $SOAK_SECS in
    '' | *[!0-9]*) printf 'soak: FAIL — SOAK_SECS must be a whole number of seconds, got %s\n' "$SOAK_SECS" >&2; exit 2 ;;
esac
if [ "$SOAK_SECS" -lt 2 ]; then
    printf 'soak: FAIL — SOAK_SECS must be at least 2, got %s\n' "$SOAK_SECS" >&2
    exit 2
fi
if [ ! -x "$BIN" ]; then
    printf 'soak: FAIL — %s is missing or not executable\n' "$BIN" >&2
    printf 'soak:        build it first: cargo build --release -p venu\n' >&2
    exit 2
fi

# --- headless guard ---------------------------------------------------------
if [ -z "${WAYLAND_DISPLAY:-}" ]; then
    skip 'no WAYLAND_DISPLAY; the notch needs a layer-shell compositor'
fi
case ${WAYLAND_DISPLAY:-} in
    /*) wayland_socket=$WAYLAND_DISPLAY ;;
    *) wayland_socket=${XDG_RUNTIME_DIR:-}/$WAYLAND_DISPLAY ;;
esac
if [ -z "${XDG_RUNTIME_DIR:-}" ] || [ ! -S "$wayland_socket" ]; then
    skip "Wayland socket ${wayland_socket:-<unset>} not found"
fi

WORK_DIR=$(mktemp -d "${TMPDIR:-/tmp}/venu-soak.XXXXXX") || {
    printf 'soak: FAIL — cannot create a temp dir\n' >&2
    exit 2
}
SAMPLES="$WORK_DIR/samples.tsv"
CHILD_LOG="$WORK_DIR/venu.log"
CHILD=""
cleanup() {
    if [ -n "$CHILD" ] && kill -0 "$CHILD" 2>/dev/null; then
        kill -TERM "$CHILD" 2>/dev/null
        sleep 1
        kill -KILL "$CHILD" 2>/dev/null
    fi
    rm -rf "$WORK_DIR"
}
trap cleanup EXIT INT TERM

now_ms() {
    if [ -n "${EPOCHREALTIME:-}" ]; then
        local stamp=${EPOCHREALTIME/[.,]/}
        printf '%s\n' "$((stamp / 1000))"
    else
        printf '%s000\n' "$(date +%s)"
    fi
}

clock_ticks() { getconf CLK_TCK 2>/dev/null || printf '100\n'; }
CLK_TCK=$(clock_ticks)
case $CLK_TCK in
    '' | *[!0-9]* | 0)
        printf 'soak: FAIL — getconf CLK_TCK returned %s\n' "$CLK_TCK" >&2
        exit 2
        ;;
esac

# The background job may be a wrapper subshell, so walk down to the process that
# actually runs `venu` (comm is truncated to 15 chars but `venu*` matches).
resolve_pid() {
    local cur=$1 next comm i
    for i in 1 2 3 4; do
        comm=$(cat "/proc/$cur/comm" 2>/dev/null) || break
        case $comm in
            venu*) printf '%s\n' "$cur"; return 0 ;;
        esac
        next=$(awk '{print $1; exit}' "/proc/$cur/task/$cur/children" 2>/dev/null)
        [ -n "$next" ] || break
        cur=$next
    done
    printf '%s\n' "$cur"
}

# utime (field 14) + stime (field 15). The comm field can contain spaces and
# parentheses, so drop everything through the last ')' first; the remaining
# fields start at overall field 3, which makes utime/stime f[12]/f[13].
read_ticks() {
    local stat
    stat=$(cat "/proc/$1/stat" 2>/dev/null) || return 1
    stat=${stat##*')'}
    # shellcheck disable=SC2086  # deliberate word splitting into $1..$13
    set -- $stat
    [ $# -ge 13 ] || return 1
    printf '%s\n' "$((${12} + ${13}))"
}

read_status() {
    local key value _rss="" _threads="" path="/proc/$1/status"
    while read -r key value _; do
        case $key in
            VmRSS:) _rss=$value ;;
            Threads:) _threads=$value ;;
        esac
    done <"$path" 2>/dev/null
    printf '%s %s\n' "${_rss:-0}" "${_threads:-0}"
}

# A zombie still answers `kill -0`, so look at the state field (`Z`) as well;
# otherwise a finished process would be sampled until the watchdog fires.
is_alive() {
    local stat
    stat=$(awk '{print $3}' "/proc/$1/stat" 2>/dev/null) || return 1
    [ -n "$stat" ] && [ "$stat" != "Z" ]
}

log "binary: $BIN"
log "running $SOAK_SECS s (warm-up ${SOAK_WARMUP_SECS} s, ${CLK_TCK} Hz clock)"

"$BIN" --smoke-secs "$SOAK_SECS" >"$CHILD_LOG" 2>&1 &
CHILD=$!
PID=$(resolve_pid "$CHILD")
log "pid: $PID (harness job $CHILD)"

: >"$SAMPLES"
start_ms=$(now_ms)
last_ms=$start_ms
while is_alive "$PID"; do
    ticks=$(read_ticks "$PID") || break
    status=$(read_status "$PID")
    rss=${status%% *}
    threads=${status##* }
    ms=$(now_ms)
    printf '%s\t%s\t%s\t%s\n' "$ms" "$ticks" "$rss" "$threads" >>"$SAMPLES"

    if [ $((ms - last_ms)) -gt 3000 ]; then
        log "warning: sampling stalled for $((ms - last_ms)) ms"
    fi
    last_ms=$ms

    if [ $(((ms - start_ms) / 1000)) -gt $((SOAK_SECS + 20)) ]; then
        log "error: process outlived the ${SOAK_SECS} s run; killing it"
        kill -TERM "$PID" 2>/dev/null
        sleep 1
        kill -KILL "$PID" 2>/dev/null
        break
    fi
    sleep 1
done

if wait "$CHILD"; then
    child_status=0
else
    child_status=$?
fi

samples=$(wc -l <"$SAMPLES" | tr -d ' ')
if [ "${samples:-0}" -lt 2 ]; then
    printf 'soak: FAIL — captured %s sample(s); venu exited too early\n' "${samples:-0}" >&2
    log '--- last venu output ---'
    tail -n 20 "$CHILD_LOG" >&2
    exit 1
fi

# One awk pass turns the raw samples into the numbers we report. CPU is
# integrated over a sliding window (default 5 s) because a single second only
# resolves to one clock tick (1 % at 100 Hz), which would make a 1 % budget
# meaningless.
summary=$(awk -v warmup_ms="$((SOAK_WARMUP_SECS * 1000))" \
    -v hz="$CLK_TCK" \
    -v window_s="$SOAK_CPU_WINDOW_SECS" '
    BEGIN { n = 0; max_threads = 0 }
    NF >= 4 && $1 != "" {
        n++
        ms[n] = $1; ticks[n] = $2; rss[n] = $3; threads[n] = $4
        if ($4 > max_threads) max_threads = $4
    }
    END {
        if (n < 2) { print "ERROR"; exit }
        t0 = ms[1]
        # Last sample inside the warm-up window; everything after it is steady
        # state. Startup work (compositor attach, font loading, first paint) is
        # not what a soak guards against, and it would swamp a 1 % CPU budget.
        warm = 1
        for (i = 1; i <= n; i++) if (ms[i] - t0 <= warmup_ms) warm = i
        if (warm >= n) warm = n - 1

        max_rss = rss[warm + 1]
        base_rss = rss[warm + 1]
        max_cpu = 0; min_cpu = -1; sum_cpu = 0; windows = 0
        for (i = warm + 2; i <= n; i++) {
            if (rss[i] > max_rss) max_rss = rss[i]
            j = i
            while (j - 1 >= warm + 1 && ms[i] - ms[j - 1] <= window_s * 1000) j--
            dms = ms[i] - ms[j]
            if (dms < 500) dms = ms[i] - ms[i - 1]
            dt = ticks[i] - ticks[j]
            pct = (dms > 0) ? (dt * 100000.0) / (hz * dms) : 0
            if (pct > max_cpu) max_cpu = pct
            if (min_cpu < 0 || pct < min_cpu) min_cpu = pct
            sum_cpu += pct; windows++
        }
        if (windows == 0) {
            # Run shorter than warm-up plus one sample: report what we have.
            min_cpu = 0; max_cpu = 0
        }
        avg_window = (windows > 0) ? sum_cpu / windows : 0
        post_ms = ms[n] - ms[warm + 1]
        post_ticks = ticks[n] - ticks[warm + 1]
        avg_total = (post_ms > 0) ? (post_ticks * 100000.0) / (hz * post_ms) : 0
        growth = max_rss - base_rss
        printf "OK %.2f %.2f %.2f %.2f %d %d %d %.1f %d %d\n", \
            min_cpu, avg_window, max_cpu, avg_total, max_rss, base_rss, growth, \
            (ms[n] - ms[1]) / 1000.0, max_threads, ticks[n] - ticks[1]
    }
' "$SAMPLES")

if [ -z "$summary" ] || [ "${summary%% *}" != "OK" ]; then
    printf 'soak: FAIL — could not summarise %s samples\n' "$samples" >&2
    exit 1
fi
# shellcheck disable=SC2086  # summary is a flat word list of numbers
set -- $summary
cpu_min=$2
cpu_avg=$3
cpu_max=$4
cpu_total_avg=$5
rss_max=$6
rss_base=$7
rss_growth=$8
runtime_s=$9
threads_max=${10}
tick_total=${11}

log '--------------------------------------------------------'
printf 'soak: runtime            %s s (%s samples, %s ticks @ %s Hz)\n' \
    "$runtime_s" "$samples" "$tick_total" "$CLK_TCK"
printf 'soak: cpu %% of one core  min %s  avg %s  max %s  (whole run %s)\n' \
    "$cpu_min" "$cpu_avg" "$cpu_max" "$cpu_total_avg"
printf 'soak: rss                max %s KiB  (warm-up baseline %s KiB, growth %s KiB)\n' \
    "$rss_max" "$rss_base" "$rss_growth"
printf 'soak: threads            max %s\n' "$threads_max"
log '--------------------------------------------------------'

failed=0
if [ "$child_status" -ne 0 ]; then
    printf 'soak: FAIL — venu exited with status %s\n' "$child_status" >&2
    log '--- last venu output ---'
    tail -n 20 "$CHILD_LOG" >&2
    failed=1
fi

# awk only knows floats; compare in hundredths to stay in shell integer maths.
cpu_limit_hundredths=$(awk -v limit="$SOAK_MAX_CPU_PCT" 'BEGIN { printf "%d", limit * 100 }')
cpu_max_hundredths=$(awk -v v="$cpu_max" 'BEGIN { printf "%d", v * 100 }')
if [ "$cpu_max_hundredths" -gt "$cpu_limit_hundredths" ]; then
    printf 'soak: FAIL — max CPU %s %% exceeds the %s %% budget\n' \
        "$cpu_max" "$SOAK_MAX_CPU_PCT" >&2
    failed=1
fi
if [ "$rss_growth" -gt "$SOAK_MAX_RSS_GROWTH_KIB" ]; then
    printf 'soak: FAIL — RSS grew %s KiB after warm-up (budget %s KiB)\n' \
        "$rss_growth" "$SOAK_MAX_RSS_GROWTH_KIB" >&2
    failed=1
fi

if [ "$failed" -ne 0 ]; then
    log '--- last venu output ---'
    tail -n 20 "$CHILD_LOG"
    exit 1
fi

log 'PASS'
exit 0
