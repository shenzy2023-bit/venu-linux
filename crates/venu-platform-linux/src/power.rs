//! Linux power and battery state provider (`org.freedesktop.UPower` with
//! `/sys/class/power_supply/` fallback).

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use venu_core::platform::{PowerProvider, PowerState};
use zbus::blocking::Connection;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

const CACHE_TTL: Duration = Duration::from_secs(2);
const UPOWER_DEST: &str = "org.freedesktop.UPower";
const UPOWER_PATH: &str = "/org/freedesktop/UPower";
const UPOWER_IFACE: &str = "org.freedesktop.UPower";
const UPOWER_DEVICE_IFACE: &str = "org.freedesktop.UPower.Device";
const UPOWER_DEFAULT_DISPLAY_DEVICE: &str = "/org/freedesktop/UPower/devices/DisplayDevice";
const DBUS_PROPS_IFACE: &str = "org.freedesktop.DBus.Properties";

/// UPower `DeviceType::Battery`
const UPOWER_TYPE_BATTERY: u32 = 2;
/// UPower `DeviceState` values
const UPOWER_STATE_CHARGING: u32 = 1;
const UPOWER_STATE_DISCHARGING: u32 = 2;
const UPOWER_STATE_FULLY_CHARGED: u32 = 4;
const UPOWER_STATE_PENDING_CHARGE: u32 = 5;
const UPOWER_STATE_PENDING_DISCHARGE: u32 = 6;

#[derive(Debug, Default)]
struct CachedPower {
    state: PowerState,
    updated_at: Option<Instant>,
}

/// Linux implementation of [`PowerProvider`].
///
/// Queries `org.freedesktop.UPower` on the system D-Bus and falls back to
/// reading `/sys/class/power_supply/`. Results are cached for a short TTL
/// so calling [`PowerProvider::power_state`] from a 60 Hz UI loop is cheap.
pub struct LinuxPowerProvider {
    cache: Mutex<CachedPower>,
    cache_ttl: Duration,
}

impl Default for LinuxPowerProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl LinuxPowerProvider {
    pub fn new() -> Self {
        Self {
            cache: Mutex::new(CachedPower::default()),
            cache_ttl: CACHE_TTL,
        }
    }

    /// Forces an immediate refresh bypassing the TTL cache.
    pub fn refresh(&self) -> PowerState {
        let fresh = read_power_state();
        let mut guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.state = fresh;
        guard.updated_at = Some(Instant::now());
        fresh
    }
}

impl PowerProvider for LinuxPowerProvider {
    fn power_state(&self) -> PowerState {
        {
            let guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            if guard
                .updated_at
                .is_some_and(|t| t.elapsed() < self.cache_ttl)
            {
                return guard.state;
            }
        }
        self.refresh()
    }
}

fn read_power_state() -> PowerState {
    if let Some(state) = read_upower() {
        return state;
    }
    read_sysfs_dir(Path::new("/sys/class/power_supply")).unwrap_or(PowerState {
        on_ac: true,
        battery_percent: None,
        charging: false,
    })
}

fn read_upower() -> Option<PowerState> {
    let conn = Connection::system().ok()?;

    let display_path = conn
        .call_method(
            Some(UPOWER_DEST),
            UPOWER_PATH,
            Some(UPOWER_IFACE),
            "GetDisplayDevice",
            &(),
        )
        .ok()
        .and_then(|reply| reply.body().deserialize::<OwnedObjectPath>().ok())
        .map(|p| p.to_string())
        .unwrap_or_else(|| UPOWER_DEFAULT_DISPLAY_DEVICE.to_string());

    let on_battery = conn
        .call_method(
            Some(UPOWER_DEST),
            UPOWER_PATH,
            Some(DBUS_PROPS_IFACE),
            "Get",
            &(UPOWER_IFACE, "OnBattery"),
        )
        .ok()
        .and_then(|reply| reply.body().deserialize::<OwnedValue>().ok())
        .and_then(|v| match &*v {
            Value::Bool(b) => Some(*b),
            _ => None,
        });

    let props_reply = conn
        .call_method(
            Some(UPOWER_DEST),
            display_path.as_str(),
            Some(DBUS_PROPS_IFACE),
            "GetAll",
            &(UPOWER_DEVICE_IFACE,),
        )
        .ok()?;
    let props = props_reply
        .body()
        .deserialize::<HashMap<String, OwnedValue>>()
        .ok()?;

    Some(map_upower_props(&props, on_battery))
}

fn prop_u32(props: &HashMap<String, OwnedValue>, key: &str) -> Option<u32> {
    match &**props.get(key)? {
        Value::U32(v) => Some(*v),
        Value::I32(v) if *v >= 0 => Some(*v as u32),
        _ => None,
    }
}

fn prop_bool(props: &HashMap<String, OwnedValue>, key: &str) -> Option<bool> {
    match &**props.get(key)? {
        Value::Bool(v) => Some(*v),
        _ => None,
    }
}

fn prop_f64(props: &HashMap<String, OwnedValue>, key: &str) -> Option<f64> {
    match &**props.get(key)? {
        Value::F64(v) => Some(*v),
        Value::U32(v) => Some(f64::from(*v)),
        Value::I32(v) => Some(f64::from(*v)),
        _ => None,
    }
}

fn map_upower_props(
    props: &HashMap<String, OwnedValue>,
    on_battery: Option<bool>,
) -> PowerState {
    let device_type = prop_u32(props, "Type").unwrap_or(0);
    let is_present = prop_bool(props, "IsPresent").unwrap_or(false);
    let state = prop_u32(props, "State").unwrap_or(0);

    if device_type != UPOWER_TYPE_BATTERY || !is_present {
        return PowerState {
            on_ac: !on_battery.unwrap_or(false),
            battery_percent: None,
            charging: false,
        };
    }

    let pct = prop_f64(props, "Percentage")
        .map(|p| p.round().clamp(0.0, 100.0) as u8);
    let charging = state == UPOWER_STATE_CHARGING;
    let on_ac = match on_battery {
        Some(bat) => !bat,
        None => match state {
            UPOWER_STATE_CHARGING
            | UPOWER_STATE_FULLY_CHARGED
            | UPOWER_STATE_PENDING_CHARGE => true,
            UPOWER_STATE_DISCHARGING | UPOWER_STATE_PENDING_DISCHARGE => false,
            _ => false,
        },
    };

    PowerState {
        on_ac,
        battery_percent: pct,
        charging,
    }
}

fn read_trimmed(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_string())
}

fn read_sysfs_dir(base: &Path) -> Option<PowerState> {
    let entries = fs::read_dir(base).ok()?;

    let mut mains_found = false;
    let mut mains_online = false;
    let mut battery_pct: Option<u8> = None;
    let mut battery_charging = false;
    let mut battery_status_on_ac: Option<bool> = None;

    for entry in entries.flatten() {
        let path = entry.path();
        let Some(kind) = read_trimmed(&path.join("type")) else {
            continue;
        };

        match kind.as_str() {
            "Mains" | "AC" | "USB" => {
                mains_found = true;
                if read_trimmed(&path.join("online")).as_deref() == Some("1") {
                    mains_online = true;
                }
            }
            "Battery" => {
                if let Some(present) = read_trimmed(&path.join("present")) {
                    if present == "0" {
                        continue;
                    }
                }
                if battery_pct.is_none() {
                    if let Some(cap) = read_trimmed(&path.join("capacity"))
                        .and_then(|s| s.parse::<u8>().ok())
                    {
                        battery_pct = Some(cap.min(100));
                    }
                }
                if let Some(status) = read_trimmed(&path.join("status")) {
                    if status.eq_ignore_ascii_case("Charging") {
                        battery_charging = true;
                        battery_status_on_ac = Some(true);
                    } else if status.eq_ignore_ascii_case("Full")
                        || status.eq_ignore_ascii_case("Not charging")
                    {
                        battery_status_on_ac.get_or_insert(true);
                    } else if status.eq_ignore_ascii_case("Discharging") {
                        battery_status_on_ac.get_or_insert(false);
                    }
                }
            }
            _ => {}
        }
    }

    if !mains_found && battery_pct.is_none() {
        return None;
    }

    let on_ac = if mains_found {
        mains_online
    } else {
        battery_status_on_ac.unwrap_or(true)
    };

    Some(PowerState {
        on_ac,
        battery_percent: battery_pct,
        charging: battery_charging,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_upower_charging_battery() {
        let mut props = HashMap::new();
        props.insert("Type".to_string(), OwnedValue::from(UPOWER_TYPE_BATTERY));
        props.insert("IsPresent".to_string(), OwnedValue::from(true));
        props.insert("Percentage".to_string(), OwnedValue::from(74.6f64));
        props.insert("State".to_string(), OwnedValue::from(UPOWER_STATE_CHARGING));

        let state = map_upower_props(&props, Some(false));
        assert_eq!(
            state,
            PowerState {
                on_ac: true,
                battery_percent: Some(75),
                charging: true,
            }
        );
    }

    #[test]
    fn maps_upower_desktop_without_battery() {
        let mut props = HashMap::new();
        props.insert("Type".to_string(), OwnedValue::from(1u32));
        props.insert("IsPresent".to_string(), OwnedValue::from(false));

        let state = map_upower_props(&props, Some(false));
        assert_eq!(
            state,
            PowerState {
                on_ac: true,
                battery_percent: None,
                charging: false,
            }
        );
    }

    #[test]
    fn reads_sysfs_fallback_directory() {
        let dir = std::env::temp_dir().join(format!("venu-power-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("AC")).unwrap();
        fs::create_dir_all(dir.join("BAT0")).unwrap();

        fs::write(dir.join("AC/type"), "Mains\n").unwrap();
        fs::write(dir.join("AC/online"), "0\n").unwrap();

        fs::write(dir.join("BAT0/type"), "Battery\n").unwrap();
        fs::write(dir.join("BAT0/present"), "1\n").unwrap();
        fs::write(dir.join("BAT0/capacity"), "42\n").unwrap();
        fs::write(dir.join("BAT0/status"), "Discharging\n").unwrap();

        let state = read_sysfs_dir(&dir).unwrap();
        assert_eq!(
            state,
            PowerState {
                on_ac: false,
                battery_percent: Some(42),
                charging: false,
            }
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
