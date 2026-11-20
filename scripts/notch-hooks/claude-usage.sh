#!/usr/bin/env bash
# Claude Code statusLine hook -> Venu notch webhook.
# Registered in ~/.claude/settings.json under statusLine.command.

HOST="${VENU_WEBHOOK_HOST:-127.0.0.1}"
PORT="${VENU_WEBHOOK_PORT:-18923}"

RAW=""
if [ ! -t 0 ]; then
    RAW="$(cat 2>/dev/null || true)"
fi

PAYLOAD=""
STATUS_LINE=""

if command -v python3 >/dev/null 2>&1; then
    OUT="$(python3 -c '
import json, sys
raw = sys.stdin.read().strip()
data = {}
if raw:
    try:
        parsed = json.loads(raw)
        if isinstance(parsed, dict):
            data = parsed
    except Exception:
        pass

ctx_pct = None
cw = data.get("context_window") or {}
if isinstance(cw, dict) and cw.get("used_percentage") is not None:
    ctx_pct = round(float(cw["used_percentage"]), 1)

cost = None
c = data.get("cost") or {}
if isinstance(c, dict) and c.get("total_cost_usd") is not None:
    cost = round(float(c["total_cost_usd"]), 2)

rate_5h = None
rate_5h_resets = None
rate_7d = None
rate_7d_resets = None
rl = data.get("rate_limits") or {}
if isinstance(rl, dict):
    fh = rl.get("five_hour") or {}
    if isinstance(fh, dict):
        if fh.get("used_percentage") is not None:
            rate_5h = round(float(fh["used_percentage"]), 1)
        rate_5h_resets = fh.get("resets_at")
    sd = rl.get("seven_day") or {}
    if isinstance(sd, dict):
        if sd.get("used_percentage") is not None:
            rate_7d = round(float(sd["used_percentage"]), 1)
        rate_7d_resets = sd.get("resets_at")

payload = json.dumps({
    "context_used_pct": ctx_pct,
    "cost_usd": cost,
    "rate_5h_pct": rate_5h,
    "rate_5h_resets_at": rate_5h_resets,
    "rate_7d_pct": rate_7d,
    "rate_7d_resets_at": rate_7d_resets,
}, separators=(",", ":"))

parts = []
if ctx_pct is not None:
    parts.append(f"ctx {ctx_pct}%")
if cost is not None:
    parts.append(f"${cost}")
if rate_5h is not None:
    parts.append(f"5h {rate_5h}%")

print(payload)
print("  |  ".join(parts))
' <<<"$RAW" 2>/dev/null)"
    PAYLOAD="$(printf '%s\n' "$OUT" | sed -n '1p')"
    STATUS_LINE="$(printf '%s\n' "$OUT" | sed -n '2p')"
fi

if [ -n "$PAYLOAD" ]; then
    if command -v curl >/dev/null 2>&1; then
        curl -sS -m 2 -X POST -H "Content-Type: application/json" -d "$PAYLOAD" "http://${HOST}:${PORT}/usage" >/dev/null 2>&1 || true
    elif command -v nc >/dev/null 2>&1; then
        LEN=$(printf '%s' "$PAYLOAD" | wc -c | tr -d ' ')
        printf 'POST /usage HTTP/1.1\r\nHost: %s:%s\r\nContent-Type: application/json\r\nContent-Length: %s\r\nConnection: close\r\n\r\n%s' \
            "$HOST" "$PORT" "$LEN" "$PAYLOAD" | nc -w 2 "$HOST" "$PORT" >/dev/null 2>&1 || true
    fi
fi

printf '%s\n' "$STATUS_LINE"
exit 0
