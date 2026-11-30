#!/bin/sh
# system-pulse — a reference Venu plugin in `poll` mode.
#
# Venu runs this file with one PluginRequest JSON object on stdin and reads one
# PluginResponse object from stdout. Everything here is plain POSIX shell and
# reads only local files, so it works offline and needs no dependencies.
set -eu
LC_ALL=C
export LC_ALL

# -- the request ---------------------------------------------------------
# A shell script has no JSON parser, so the two things this plugin cares about
# are pulled out with a small sed expression: the event and the action id.
request=$(cat 2>/dev/null || true)
action=$(printf '%s' "$request" \
  | sed -n 's/.*"action_id"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' \
  | head -n 1)
if [ "$action" = "refresh" ]; then
  footer="Refreshed on demand."
else
  footer="Updates every 5 seconds."
fi

# -- uptime --------------------------------------------------------------
uptime_s=0
if [ -r /proc/uptime ]; then
  uptime_s=$(awk '{ printf "%d", $1 }' /proc/uptime)
fi
days=$((uptime_s / 86400))
hours=$(((uptime_s % 86400) / 3600))
minutes=$(((uptime_s % 3600) / 60))
if [ "$days" -gt 0 ]; then
  uptime_label=$(printf '%dd %02dh' "$days" "$hours")
else
  uptime_label=$(printf '%dh %02dm' "$hours" "$minutes")
fi

# -- one-minute load average ---------------------------------------------
load1=0.00
if [ -r /proc/loadavg ]; then
  load1=$(awk '{ printf "%.2f", $1 }' /proc/loadavg)
fi

# -- root filesystem usage -----------------------------------------------
disk_pct=0
disk_used="?"
disk_total="?"
if df_output=$(df -P / 2>/dev/null); then
  # -P gives the portable, one-line-per-filesystem layout: the usage figure is
  # field 5 and the 1024-byte block counts are fields 2 and 3.
  set -- $(printf '%s\n' "$df_output" | awk 'NR==2 { print $2, $3, $5 }')
  if [ $# -eq 3 ]; then
    total_kb=$1
    used_kb=$2
    disk_pct=$(printf '%s' "$3" | tr -d '%')
    disk_used=$(awk -v kb="$used_kb" 'BEGIN { printf "%.1f", kb / 1048576 }')
    disk_total=$(awk -v kb="$total_kb" 'BEGIN { printf "%.1f", kb / 1048576 }')
  fi
fi
disk_fraction=$(awk -v pct="$disk_pct" 'BEGIN { printf "%.2f", pct / 100 }')

# -- the reply -----------------------------------------------------------
cat <<JSON
{
  "api_version": 1,
  "status": "ok",
  "pill": {
    "title": "System",
    "subtitle": "load $load1",
    "icon": "stats",
    "badge": "$disk_pct%"
  },
  "pod": {
    "label": "$load1 load",
    "icon": "stats",
    "progress": $disk_fraction,
    "active": false
  },
  "panel": [
    { "type": "heading", "text": "System pulse" },
    { "type": "row", "gap": 12, "children": [
      { "type": "metric", "label": "Uptime", "value": "$uptime_label" },
      { "type": "metric", "label": "Load 1m", "value": "$load1" },
      { "type": "metric", "label": "Disk /", "value": "$disk_pct", "unit": "%" }
    ] },
    { "type": "progress", "label": "Root disk $disk_used of $disk_total GiB", "fraction": $disk_fraction },
    { "type": "text", "text": "$footer", "muted": true },
    { "type": "button", "id": "refresh", "label": "Refresh", "icon": "refresh", "style": "accent" }
  ]
}
JSON
