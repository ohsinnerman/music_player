//! Yamaha MusicCast (YXC HTTP API) for AV receivers found over DLNA: power, input, sound
//! program, volume and mute of the main zone.

use std::time::Duration;

use serde_json::Value;

#[derive(Clone, Debug, Default)]
pub struct Status {
    pub power_on: bool,
    pub volume: i64,
    pub max_volume: i64,
    pub mute: bool,
    pub input: String,
    pub program: String,
    pub inputs: Vec<(String, String)>,
    pub programs: Vec<(String, String)>,
}

fn get(base: &str, path: &str) -> Result<Value, String> {
    let agent = crate::api::agent(Some(Duration::from_secs(4)));
    let mut r = agent.get(format!("{base}{path}")).call().map_err(|e| format!("receiver didn't answer ({e})"))?;
    let v: Value = serde_json::from_str(&r.body_mut().read_to_string().unwrap_or_default()).map_err(|e| e.to_string())?;
    match v["response_code"].as_i64() {
        Some(0) | None => Ok(v),
        Some(c) => Err(format!("receiver refused (code {c})")),
    }
}

fn label(id: &str, names: &[(String, String)]) -> String {
    if let Some((_, n)) = names.iter().find(|(i, _)| i == id) {
        return n.clone();
    }
    match id {
        "server" => "Server (DLNA)".into(),
        "net_radio" => "Net Radio".into(),
        "mc_link" => "MusicCast Link".into(),
        "2ch_stereo" => "2ch Stereo".into(),
        "all_ch_stereo" => "All-Ch Stereo".into(),
        "surr_decoder" => "Surround Decoder".into(),
        _ => {
            let mut s: String = id.replace('_', " ");
            if let Some(f) = s.get_mut(..1) {
                f.make_ascii_uppercase();
            }
            s
        }
    }
}

pub fn status(base: &str) -> Result<Status, String> {
    let features = get(base, "system/getFeatures")?;
    let names_v = get(base, "system/getNameText").unwrap_or(Value::Null);
    let mut names = Vec::new();
    for list in ["input_list", "sound_program_list"] {
        for x in names_v[list].as_array().into_iter().flatten() {
            if let (Some(i), Some(t)) = (x["id"].as_str(), x["text"].as_str()) {
                names.push((i.to_owned(), t.to_owned()));
            }
        }
    }
    let zone = features["zone"].as_array().and_then(|z| z.iter().find(|z| z["id"] == "main")).cloned().unwrap_or(Value::Null);
    let strs = |v: &Value| -> Vec<String> { v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_owned)).collect() };
    let s = get(base, "main/getStatus")?;
    Ok(Status {
        power_on: s["power"] == "on",
        volume: s["volume"].as_i64().unwrap_or(0),
        max_volume: s["max_volume"].as_i64().unwrap_or(100),
        mute: s["mute"].as_bool().unwrap_or(false),
        input: s["input"].as_str().unwrap_or_default().to_owned(),
        program: s["sound_program"].as_str().unwrap_or_default().to_owned(),
        inputs: strs(&zone["input_list"]).into_iter().map(|i| (label(&i, &names), i)).collect(),
        programs: strs(&zone["sound_program_list"]).into_iter().map(|i| (label(&i, &names), i)).collect(),
    })
}

pub fn power(base: &str, on: bool) -> Result<(), String> {
    get(base, &format!("main/setPower?power={}", if on { "on" } else { "standby" })).map(|_| ())
}
pub fn volume(base: &str, v: i64) -> Result<(), String> {
    get(base, &format!("main/setVolume?volume={}", v.max(0))).map(|_| ())
}
pub fn mute(base: &str, on: bool) -> Result<(), String> {
    get(base, &format!("main/setMute?enable={on}")).map(|_| ())
}
pub fn input(base: &str, id: &str) -> Result<(), String> {
    get(base, &format!("main/setInput?input={id}")).map(|_| ())
}
pub fn program(base: &str, id: &str) -> Result<(), String> {
    get(base, &format!("main/setSoundProgram?program={id}")).map(|_| ())
}
