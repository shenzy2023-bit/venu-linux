#![cfg(target_os = "linux")]

//! The examples under `examples/plugins/` are documentation that runs. This
//! test keeps them honest: each one must be discoverable, must answer a real
//! `PluginRequest` with a `PluginResponse` the protocol parser accepts, and the
//! weather demo must honour its `settings_schema`.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use venu_core::plugin::{PluginCapability, PluginRecord, PluginRequest};
use venu_platform_linux::plugin_host::{discover_plugins, execute_plugin_once};

fn examples_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/plugins")
}

fn examples() -> Vec<PluginRecord> {
    discover_plugins(&[examples_dir()], &[])
}

fn example(id: &str) -> PluginRecord {
    examples()
        .into_iter()
        .find(|record| record.id().as_str() == id)
        .unwrap_or_else(|| panic!("example plugin `{id}` is missing or invalid"))
}

fn render(record: &PluginRecord) -> venu_core::plugin::PluginResponse {
    execute_plugin_once(record, &PluginRequest::render("en", "dark"))
        .unwrap_or_else(|err| panic!("plugin `{}` failed: {err}", record.id()))
}

#[test]
fn every_example_is_discoverable_and_answers_with_a_valid_response() {
    let records = examples();
    let ids: Vec<&str> = records.iter().map(|record| record.id().as_str()).collect();
    for expected in ["system-pulse", "weather-demo"] {
        assert!(
            ids.contains(&expected),
            "missing example `{expected}`: {ids:?}"
        );
    }

    for record in &records {
        let response = render(record);
        assert!(
            !response.is_error(),
            "`{}` reported an error: {:?}",
            record.id(),
            response.error_message()
        );

        let pill = response
            .pill
            .as_ref()
            .unwrap_or_else(|| panic!("`{}` sent no pill", record.id()));
        assert!(!pill.title.is_empty());
        assert!(pill.badge.is_some(), "`{}` pill has no badge", record.id());

        let pod = response
            .pod
            .as_ref()
            .unwrap_or_else(|| panic!("`{}` sent no pod", record.id()));
        assert!(!pod.label.is_empty());

        assert!(
            response.panel.len() >= 4,
            "`{}` sent a thin panel: {:?}",
            record.id(),
            response.panel
        );
        let action_ids: Vec<&str> = response
            .panel
            .iter()
            .flat_map(|node| node.action_ids())
            .collect();
        assert!(
            action_ids.contains(&"refresh"),
            "`{}` has no refresh action: {action_ids:?}",
            record.id()
        );

        for capability in [
            PluginCapability::Slide,
            PluginCapability::Pod,
            PluginCapability::Actions,
        ] {
            assert!(
                record.manifest.supports(capability),
                "`{}` must declare {:?}",
                record.id(),
                capability
            );
        }
    }
}

#[test]
fn weather_demo_honours_city_and_units_settings() {
    let record = example("weather-demo");
    let request =
        r#"{"api_version":1,"event":"render","settings":{"city":"Ankara","units":"imperial"}}"#;

    let mut child = Command::new(&record.entry_path)
        .current_dir(&record.root_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn the weather demo");
    child
        .stdin
        .as_mut()
        .expect("stdin pipe")
        .write_all(request.as_bytes())
        .expect("write the request");
    let output = child.wait_with_output().expect("wait for the weather demo");
    assert!(
        output.status.success(),
        "weather demo failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let reply = String::from_utf8(output.stdout).expect("utf-8 reply");
    assert!(reply.contains("Ankara"), "{reply}");
    assert!(
        reply.contains("\"badge\": \"75°\""),
        "imperial badge: {reply}"
    );
    assert!(reply.contains("\"unit\": \"°F\""), "imperial unit: {reply}");
    assert!(
        reply.contains("\"unit\": \"mph\""),
        "imperial wind: {reply}"
    );
    assert!(
        reply.contains("\"label\": \"Refresh\""),
        "refresh button: {reply}"
    );

    // The same city in metric is Celsius, and the action event is answered too.
    let request =
        r#"{"api_version":1,"event":"action","action_id":"refresh","settings":{"city":"Ankara"}}"#;
    let mut child = Command::new(&record.entry_path)
        .current_dir(&record.root_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn the weather demo");
    child
        .stdin
        .as_mut()
        .expect("stdin pipe")
        .write_all(request.as_bytes())
        .expect("write the request");
    let output = child.wait_with_output().expect("wait for the weather demo");
    assert!(
        output.status.success(),
        "weather demo failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let reply = String::from_utf8(output.stdout).expect("utf-8 reply");
    assert!(
        reply.contains("\"badge\": \"24°\""),
        "metric badge: {reply}"
    );
    assert!(reply.contains("\"unit\": \"°C\""), "metric unit: {reply}");
    assert!(reply.contains("Refreshed on demand."), "{reply}");
}
