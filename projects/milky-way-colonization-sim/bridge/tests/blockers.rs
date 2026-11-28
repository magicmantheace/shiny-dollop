//! 1.0-blockers tests: the colony view carries the second
//! specialization slot (DESIGN §3 — primary at development 3,
//! second at development 7), null until assigned.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};

use mwcs_bridge::json::{parse, Value};
use mwcs_pipeline::table::{write_table, PlanetRecord, StarRecord};

const NOW: u64 = 1_700_000_000;

fn test_dir(test_name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "mwcs-bridge-test-blockers-{}-{}",
        std::process::id(),
        test_name
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create test dir");
    dir
}

fn record(id: u32, name: &str, pos: [f32; 3], spectral: u8) -> StarRecord {
    StarRecord {
        id,
        pos_ly: pos,
        absmag: 4.8,
        bv: 0.65,
        teff: 5200.0,
        mass: 1.0,
        spectral,
        flags: 0,
        planets: vec![PlanetRecord {
            name: format!("{name} b"),
            period_days: 365.0,
            semimajor_au: 1.0,
            radius_earth: 1.0,
            mass_earth: 1.0,
            eq_temp: 273.0,
            disc_year: 2024,
            method: 2,
            flags: 0b1111,
        }],
        name: name.into(),
    }
}

fn write_stars(dir: &Path) -> PathBuf {
    let mut records = vec![record(0, "Sol", [0.0, 0.0, 0.0], 4)];
    let mut id = 1u32;
    for &x in &[-55.0f32, -28.0, 0.0, 28.0, 55.0] {
        for &y in &[-36.0f32, 0.0, 36.0] {
            for &z in &[-22.0f32, 22.0] {
                if x == 0.0 && y == 0.0 {
                    continue;
                }
                let spectral = [4u8, 5, 6][(id % 3) as usize];
                records.push(record(id, &format!("Star{id}"), [x, y, z], spectral));
                id += 1;
            }
        }
    }
    let path = dir.join("stars.bin");
    std::fs::write(&path, write_table(&records)).expect("write stars.bin");
    path
}

fn run_bridge(dir: &Path, data: &Path, request_text: &str, tag: &str) -> (Value, ExitStatus) {
    let req_path = dir.join(format!("req-{tag}.json"));
    let res_path = dir.join(format!("res-{tag}.json"));
    std::fs::write(&req_path, request_text).expect("write request");
    let status = Command::new(env!("CARGO_BIN_EXE_sim-bridge"))
        .arg("--data")
        .arg(data)
        .arg("--request")
        .arg(&req_path)
        .arg("--response")
        .arg(&res_path)
        .status()
        .expect("run sim-bridge");
    let text = std::fs::read_to_string(&res_path)
        .unwrap_or_else(|e| panic!("response file for {tag} unreadable ({e}); status={status}"));
    let value =
        parse(&text).unwrap_or_else(|e| panic!("response for {tag} not JSON ({e}): {text}"));
    (value, status)
}

fn run_req(dir: &Path, data: &Path, req: Value, tag: &str) -> Value {
    let (value, status) = run_bridge(dir, data, &req.to_json_string(), tag);
    assert!(status.success(), "bridge exited with {status} for tag {tag}");
    value
}

fn req_obj(pairs: Vec<(&str, Value)>) -> Value {
    Value::obj(pairs)
}

fn view_of(response: &Value) -> &Value {
    response.get("view").expect("response has a view")
}

fn arr<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(|v| v.as_array().ok())
        .unwrap_or_else(|| panic!("field {key} is not an array in {value:?}"))
}

fn is_null(value: &Value) -> bool {
    matches!(value, Value::Null)
}

#[test]
fn homeworld_colony_view_carries_second_specialization_null() {
    let dir = test_dir("second-spec-null");
    let data = write_stars(&dir);
    let save = dir.join("campaign.mwsb");
    let resp = run_req(
        &dir,
        &data,
        req_obj(vec![
            ("op", Value::from("new")),
            ("save", Value::from(save.to_string_lossy().to_string())),
            ("seed", Value::from(7u64)),
            ("now_unix", Value::from(NOW)),
        ]),
        "new-game",
    );
    let view = view_of(&resp);
    let home_system = view
        .get("home_system")
        .and_then(|v| v.as_u64().ok())
        .expect("view has home_system");
    let home = arr(view, "systems")
        .iter()
        .find(|s| s.get("id").and_then(|v| v.as_u64().ok()) == Some(home_system))
        .unwrap_or_else(|| panic!("home system {home_system} not in view systems: {view:?}"));
    let colony = home.get("colony").expect("home system has a colony field");
    assert!(!is_null(colony), "player homeworld has a colony");
    let second = colony
        .get("second_specialization")
        .expect("colony view carries second_specialization");
    assert!(
        is_null(second),
        "second_specialization is null before assignment, got {second:?}"
    );
    // The primary slot is present alongside it (also null at start).
    assert!(colony.get("specialization").is_some());
}
