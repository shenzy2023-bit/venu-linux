#!/usr/bin/env python3
"""weather-demo — a reference Venu plugin in `poll` mode.

Venu writes one PluginRequest JSON object to stdin and reads one PluginResponse
object from stdout:

    {"api_version": 1, "event": "render", "settings": {...}, "lang": "en", "theme": "dark"}

The weather below is deterministic demo data: no network, no clock, no API key,
so the example works offline and inside tests. Replace `profile_for()` with a
real HTTP call when you write your own plugin.
"""

import json
import sys

# city -> (condition, high °C, low °C, humidity %, wind km/h, rain chance)
DEMO_CITIES = {
    "istanbul": ("Partly cloudy", 21, 14, 68, 18, 0.25),
    "ankara": ("Clear", 24, 11, 38, 12, 0.05),
    "izmir": ("Sunny", 27, 17, 42, 15, 0.00),
    "london": ("Light rain", 14, 9, 82, 22, 0.75),
    "berlin": ("Overcast", 16, 8, 71, 17, 0.35),
    "paris": ("Cloudy", 18, 11, 66, 14, 0.30),
    "new york": ("Thunderstorms", 26, 19, 74, 20, 0.65),
    "tokyo": ("Humid haze", 29, 23, 78, 10, 0.30),
}

CONDITIONS = [
    "Sunny",
    "Mostly sunny",
    "Partly cloudy",
    "Cloudy",
    "Light rain",
    "Showers",
]

FORECAST_LABELS = ["Today", "Tomorrow", "In two days"]


def read_request() -> dict:
    """The request Venu wrote to stdin; a bare manual run still renders."""
    raw = sys.stdin.read()
    try:
        request = json.loads(raw) if raw.strip() else {}
    except json.JSONDecodeError:
        request = {}
    return request if isinstance(request, dict) else {}


def profile_for(city: str):
    """A stable profile for `city`: known cities from the table, anything else
    derived from the name itself so two runs always agree."""
    key = city.strip().lower()
    if key in DEMO_CITIES:
        return DEMO_CITIES[key]
    seed = sum(ord(char) for char in key) or 1
    high = 12 + seed % 15
    return (
        CONDITIONS[seed % len(CONDITIONS)],
        high,
        high - 6 - seed % 4,
        35 + seed % 50,
        5 + seed % 25,
        (seed % 60) / 100,
    )


def to_fahrenheit(celsius: float) -> int:
    return round(celsius * 9 / 5 + 32)


def temperature(celsius: float, units: str) -> int:
    return to_fahrenheit(celsius) if units == "imperial" else round(celsius)


def wind_speed(kmh: float, units: str) -> int:
    return round(kmh * 0.621371) if units == "imperial" else round(kmh)


def tone_for(rain_chance: float) -> str:
    if rain_chance >= 0.6:
        return "warning"
    if rain_chance <= 0.1:
        return "success"
    return "neutral"


def build_response(request: dict) -> dict:
    settings = request.get("settings")
    if not isinstance(settings, dict):
        settings = {}

    city = str(settings.get("city") or "Istanbul").strip() or "Istanbul"
    units = settings.get("units")
    if units not in ("metric", "imperial"):
        units = "metric"

    condition, high, low, humidity, wind_kmh, rain_chance = profile_for(city)
    unit_label = "°F" if units == "imperial" else "°C"
    wind_unit = "mph" if units == "imperial" else "km/h"

    # A little deterministic "feels like" so the panel has something to say.
    feels = high
    if humidity >= 70 and high >= 24:
        feels += 2
    if wind_kmh >= 20:
        feels -= 1

    event = request.get("event")
    action_id = request.get("action_id")
    if event == "action" and action_id == "refresh":
        footer = "Refreshed on demand."
    else:
        footer = "Demo data · updates every 5 minutes."

    forecast = []
    for index, label in enumerate(FORECAST_LABELS):
        day_condition = CONDITIONS[
            (CONDITIONS.index(condition) + index) % len(CONDITIONS)
            if condition in CONDITIONS
            else index % len(CONDITIONS)
        ]
        day_high = high - index * 2
        forecast.append(
            {
                "type": "list_item",
                "title": label,
                "subtitle": day_condition,
                "trailing": f"{temperature(day_high, units)}°",
            }
        )

    return {
        "api_version": 1,
        "status": "ok",
        "pill": {
            "title": city,
            "subtitle": condition,
            "icon": "sparkle",
            "badge": f"{temperature(high, units)}°",
        },
        "pod": {
            "label": f"{temperature(high, units)}° · {condition}",
            "icon": "sparkle",
            "progress": rain_chance,
            "active": False,
        },
        "panel": [
            {"type": "heading", "text": f"{city} weather"},
            {
                "type": "row",
                "gap": 12,
                "children": [
                    {
                        "type": "metric",
                        "label": "Feels like",
                        "value": str(temperature(feels, units)),
                        "unit": unit_label,
                    },
                    {
                        "type": "metric",
                        "label": "Humidity",
                        "value": str(humidity),
                        "unit": "%",
                    },
                    {
                        "type": "metric",
                        "label": "Wind",
                        "value": str(wind_speed(wind_kmh, units)),
                        "unit": wind_unit,
                    },
                ],
            },
            {"type": "badge", "text": condition, "tone": tone_for(rain_chance)},
            {
                "type": "text",
                "text": (
                    f"High {temperature(high, units)}° · low {temperature(low, units)}°"
                    f" · {humidity}% humidity"
                ),
                "muted": True,
            },
            {"type": "divider"},
        ]
        + forecast
        + [
            {"type": "text", "text": footer, "muted": True},
            {
                "type": "button",
                "id": "refresh",
                "label": "Refresh",
                "icon": "refresh",
                "style": "accent",
            },
        ],
    }


def main() -> int:
    response = build_response(read_request())
    json.dump(response, sys.stdout, ensure_ascii=False)
    sys.stdout.write("\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
