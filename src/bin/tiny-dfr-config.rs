//! Reads and changes the Touch Bar's configuration for a settings UI, such as
//! the Omarchy shell plugin in omarchy/.
//!
//!   tiny-dfr-config get           the merged configuration, as JSON
//!   tiny-dfr-config set '<json>'  set keys of /etc/tiny-dfr/config.toml (null removes one)
//!   tiny-dfr-config restart       restart tiny-dfr.service
//!
//! `set` and `restart` need root and are meant to be run through pkexec
//! (share/polkit-1). `set` checks the whole result the way the daemon would
//! load it before it writes anything, because a configuration the daemon
//! cannot load makes it panic. It changes only the keys it is given and
//! keeps the rest of the file, comments included.

#[path = "../schema.rs"]
#[allow(dead_code)]
mod schema;

use anyhow::{anyhow, bail, Context, Result};
use chrono::format::StrftimeItems;
use schema::{parse_color, ButtonConfig, ConfigProxy};
use serde::Deserialize;
use serde_json::{json, Map, Value as Json};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::Path,
    process::Command,
};
use toml_edit::{Array, DocumentMut, InlineTable, Item, Value};

const BASE_CFG_PATH: &str = "/usr/share/tiny-dfr/config.toml";
const USER_CFG_PATH: &str = "/etc/tiny-dfr/config.toml";
const ICON_DIRS: [&str; 2] = ["/etc/tiny-dfr", "/usr/share/tiny-dfr"];

/// The keys a settings UI may set, and so the only ones `set` accepts.
const KEYS: [&str; 13] = [
    "MediaLayerDefault",
    "ShowButtonOutlines",
    "EnablePixelShift",
    "FontTemplate",
    "SystemFont",
    "AdaptiveBrightness",
    "ActiveBrightness",
    "DoublePressSwitchLayers",
    "ButtonColor",
    "ButtonActiveColor",
    "TextColor",
    "PrimaryLayerKeys",
    "MediaLayerKeys",
];
const BUTTON_KEYS: [&str; 16] = [
    "Icon", "Svg", "Text", "Font", "Theme", "Time", "Battery", "Graph", "Slider", "Color", "Locale",
    "Action", "HoldAction", "Stretch", "IconWidth", "IconHeight",
];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["get"] => get(),
        ["set", patch] => set(patch),
        ["restart"] => restart(),
        _ => Err(anyhow!(
            "usage: tiny-dfr-config get | set '<json object>' | restart"
        )),
    };
    if let Err(e) = result {
        eprintln!("{e:#}");
        std::process::exit(1);
    }
}

fn read_table(path: &str) -> Result<toml::Table> {
    match fs::read_to_string(path) {
        Ok(text) => text.parse().with_context(|| format!("{path} is not valid TOML")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(toml::Table::new()),
        Err(e) => Err(e).with_context(|| format!("cannot read {path}")),
    }
}

/// The base file with the user's keys over it, as the daemon merges them.
fn merged(user: &toml::Table) -> Result<toml::Table> {
    let mut cfg = read_table(BASE_CFG_PATH)?;
    for (key, value) in user {
        cfg.insert(key.clone(), value.clone());
    }
    Ok(cfg)
}

fn icons() -> Map<String, Json> {
    let mut found = Map::new();
    // /etc first: the daemon looks there first, so its icon wins.
    for dir in ICON_DIRS {
        let Ok(entries) = fs::read_dir(dir) else { continue };
        let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            let (Some(stem), Some(ext)) = (path.file_stem(), path.extension()) else { continue };
            if ext != "svg" && ext != "png" {
                continue;
            }
            let stem = stem.to_string_lossy().into_owned();
            found
                .entry(stem)
                .or_insert_with(|| Json::String(path.to_string_lossy().into_owned()));
        }
    }
    found
}

fn get() -> Result<()> {
    let user = read_table(USER_CFG_PATH)?;
    let cfg = merged(&user)?;
    let out = json!({
        "config": serde_json::to_value(&cfg)?,
        "userKeys": user.keys().collect::<Vec<_>>(),
        "icons": icons(),
        "version": env!("CARGO_PKG_VERSION"),
    });
    println!("{out}");
    Ok(())
}

fn check_button(b: &ButtonConfig, raw: &toml::Table, at: &str, icon_dirs: &[&str]) -> Result<()> {
    for key in raw.keys() {
        if !BUTTON_KEYS.contains(&key.as_str()) {
            bail!("{at}: unknown key {key}");
        }
    }
    let kinds = [&b.icon, &b.text, &b.time, &b.battery, &b.graph, &b.slider];
    if kinds.iter().filter(|k| k.is_some()).count() > 1 {
        bail!("{at}: a button can be only one of Text, Icon, Time, Battery, Graph or Slider");
    }
    if let Some(font) = &b.font {
        if b.text.is_none() {
            bail!("{at}: Font goes with Text");
        }
        if font.contains('\0') {
            bail!("{at}: invalid font {font:?}");
        }
    }
    if !b.hold_action.is_empty() && (b.slider.is_some() || kinds.iter().all(|k| k.is_none())) {
        bail!("{at}: a slider or a spacer cannot have a HoldAction");
    }
    if b.stretch == Some(0) {
        bail!("{at}: Stretch must be 1 or more");
    }
    if let Some(icon) = &b.icon {
        let safe = !icon.is_empty() && !icon.contains('/') && !icon.contains("..");
        if !safe {
            bail!("{at}: invalid icon name {icon:?}");
        }
        // A Theme's icons are looked up by the daemon in XDG_DATA_DIRS.
        let exists = b.theme.is_some()
            || icon_dirs.iter().any(|dir| {
                ["svg", "png"]
                    .iter()
                    .any(|ext| Path::new(&format!("{dir}/{icon}.{ext}")).exists())
            });
        if !exists {
            bail!("{at}: there is no icon {icon:?} in /etc/tiny-dfr or /usr/share/tiny-dfr");
        }
    }
    if let Some(time) = &b.time {
        if time != "24hr" && time != "12hr" && StrftimeItems::new(time).parse().is_err() {
            bail!("{at}: invalid time format {time:?}");
        }
    }
    let one_of = |value: &Option<String>, name: &str, allowed: &[&str]| -> Result<()> {
        match value {
            Some(v) if !allowed.contains(&v.as_str()) => {
                bail!("{at}: {name} must be one of {}", allowed.join(", "))
            }
            _ => Ok(()),
        }
    };
    one_of(&b.battery, "Battery", &["percentage", "icon", "both"])?;
    one_of(&b.graph, "Graph", &["cpu", "memory"])?;
    one_of(&b.slider, "Slider", &["volume", "brightness"])?;
    if let Some(color) = &b.color {
        if parse_color(color).is_none() {
            bail!("{at}: invalid color {color:?}");
        }
    }
    Ok(())
}

/// Fails on anything the daemon would refuse or panic on. Icons are looked
/// up in `icon_dirs`, the daemon's own (ICON_DIRS) outside of tests.
fn check(cfg: &toml::Table, icon_dirs: &[&str]) -> Result<()> {
    let proxy = ConfigProxy::deserialize(toml::Value::Table(cfg.clone()))
        .map_err(|e| anyhow!("invalid configuration: {e}"))?;
    for (name, color) in [
        ("ButtonColor", &proxy.button_color),
        ("ButtonActiveColor", &proxy.button_active_color),
        ("TextColor", &proxy.text_color),
    ] {
        if let Some(c) = color {
            if parse_color(c).is_none() {
                bail!("{name}: invalid color {c:?}");
            }
        }
    }
    if proxy.active_brightness.is_some_and(|b| b > 255) {
        bail!("ActiveBrightness must be 0 to 255");
    }
    for layer in ["PrimaryLayerKeys", "MediaLayerKeys"] {
        let raw = cfg
            .get(layer)
            .and_then(|v| v.as_array())
            .ok_or_else(|| anyhow!("{layer} is missing"))?;
        if raw.is_empty() {
            bail!("{layer} needs at least one button");
        }
        let parsed = match layer {
            "PrimaryLayerKeys" => proxy.primary_layer_keys.as_ref(),
            _ => proxy.media_layer_keys.as_ref(),
        }
        .ok_or_else(|| anyhow!("{layer} is missing"))?;
        for (i, (button, raw)) in parsed.iter().zip(raw).enumerate() {
            let raw = raw
                .as_table()
                .ok_or_else(|| anyhow!("{layer}[{i}] is not a table"))?;
            check_button(button, raw, &format!("{layer}, button {}", i + 1), icon_dirs)?;
        }
    }
    Ok(())
}

fn to_toml(value: &Json, at: &str) -> Result<Value> {
    Ok(match value {
        Json::Bool(b) => Value::from(*b),
        Json::Number(n) => match n.as_i64() {
            Some(i) => Value::from(i),
            None => bail!("{at}: only whole numbers are supported"),
        },
        Json::String(s) => Value::from(s.as_str()),
        Json::Array(items) => {
            let mut array = Array::new();
            for item in items {
                array.push(to_toml(item, at)?);
            }
            array.into()
        }
        Json::Object(map) => {
            let mut table = InlineTable::new();
            for (k, v) in map {
                table.insert(k, to_toml(v, at)?);
            }
            table.into()
        }
        Json::Null => bail!("{at}: null is only allowed for a whole key"),
    })
}

/// One button per line, the way the shipped files lay out a layer.
fn layout_layer(value: &mut Value) {
    if let Value::Array(array) = value {
        for item in array.iter_mut() {
            item.decor_mut().set_prefix("\n    ");
            item.decor_mut().set_suffix("");
            if let Value::InlineTable(t) = item {
                t.fmt();
            }
        }
        array.set_trailing("\n");
        array.set_trailing_comma(false);
    }
}

/// The user's file with the patch applied, everything else in it kept.
fn apply(text: &str, patch: &Map<String, Json>) -> Result<String> {
    let mut doc: DocumentMut = text
        .parse()
        .with_context(|| format!("{USER_CFG_PATH} is not valid TOML"))?;
    for (key, value) in patch {
        if !KEYS.contains(&key.as_str()) {
            bail!("unknown key {key}");
        }
        if value.is_null() {
            doc.remove(key);
            continue;
        }
        let mut value = to_toml(value, key)?;
        if key.ends_with("LayerKeys") {
            layout_layer(&mut value);
        }
        match doc.get_mut(key) {
            // Keeps the comment above the key and the spacing around it.
            Some(Item::Value(existing)) => {
                let decor = existing.decor().clone();
                *existing = value;
                *existing.decor_mut() = decor;
            }
            _ => {
                doc.remove(key);
                doc.insert(key, Item::Value(value));
            }
        }
    }
    Ok(doc.to_string())
}

fn set(patch: &str) -> Result<()> {
    let patch: Map<String, Json> = match serde_json::from_str(patch) {
        Ok(Json::Object(map)) => map,
        Ok(_) => bail!("the argument must be a JSON object"),
        Err(e) => bail!("the argument is not valid JSON: {e}"),
    };
    let text = match fs::read_to_string(USER_CFG_PATH) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            "# tiny-dfr overrides; defaults live in /usr/share/tiny-dfr/config.toml\n".into()
        }
        Err(e) => return Err(e).with_context(|| format!("cannot read {USER_CFG_PATH}")),
    };
    let new_text = apply(&text, &patch)?;
    let user: toml::Table = new_text.parse().context("the result is not valid TOML")?;
    check(&merged(&user)?, &ICON_DIRS)?;
    if new_text == text {
        return Ok(());
    }
    if let Some(dir) = Path::new(USER_CFG_PATH).parent() {
        fs::create_dir_all(dir)?;
    }
    // Written in place: the daemon watches this file for a write.
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(USER_CFG_PATH)
        .with_context(|| format!("cannot write {USER_CFG_PATH}"))?;
    file.write_all(new_text.as_bytes())?;
    file.sync_all()?;
    Ok(())
}

fn restart() -> Result<()> {
    let status = Command::new("systemctl")
        .args(["restart", "tiny-dfr.service"])
        .status()
        .context("cannot run systemctl")?;
    if !status.success() {
        bail!("systemctl restart tiny-dfr.service failed");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // The icons in this checkout, so the tests do not depend on an installed
    // tiny-dfr (a clean build machine has none).
    const SHIPPED_ICONS: [&str; 1] = ["share/tiny-dfr"];

    fn cfg(extra: &str) -> toml::Table {
        let mut base: toml::Table = fs::read_to_string("share/tiny-dfr/config.toml")
            .unwrap()
            .parse()
            .unwrap();
        let extra: toml::Table = extra.parse().unwrap();
        base.extend(extra);
        base
    }

    #[test]
    fn shipped_config_passes() {
        check(&cfg(""), &SHIPPED_ICONS).unwrap();
    }

    #[test]
    fn omarchy_buttons_pass() {
        let layer = r#"MediaLayerKeys = [
            { Text = "\ue900", Font = "omarchy", Action = ["LeftMeta", "Space"] },
            { Icon = "mic", Action = "RightAlt" },
            { Text = "\ue900", Font = "omarchy", Action = ["LeftMeta", "Space"], HoldAction = "RightAlt" },
        ]"#;
        check(&cfg(layer), &SHIPPED_ICONS).unwrap();
    }

    #[test]
    fn refuses_what_the_daemon_would_panic_on() {
        for bad in [
            "MediaLayerKeys = []",
            r#"MediaLayerKeys = [{ Time = "%Q" }]"#,
            r#"MediaLayerKeys = [{ Icon = "no_such_icon" }]"#,
            r#"MediaLayerKeys = [{ Graph = "disk" }]"#,
            r#"MediaLayerKeys = [{ Text = "x", Action = "NoSuchKey" }]"#,
            r#"MediaLayerKeys = [{ Text = "x", Stretch = 0 }]"#,
            r#"MediaLayerKeys = [{ Icon = "mic", Font = "omarchy" }]"#,
            r#"MediaLayerKeys = [{ Slider = "volume", HoldAction = "F1" }]"#,
            r#"MediaLayerKeys = [{ HoldAction = "F1" }]"#,
            r#"ButtonColor = "red""#,
            "ActiveBrightness = 300",
        ] {
            assert!(check(&cfg(bad), &SHIPPED_ICONS).is_err(), "{bad} was accepted");
        }
    }

    #[test]
    fn patch_keeps_comments_and_other_keys() {
        let text = "# top\n\n# outlines\nShowButtonOutlines = true\n\n# media\nMediaLayerKeys = [\n    { Graph = \"cpu\" }\n]\nMediaLayerDefault = true\n";
        let patch = json!({"ShowButtonOutlines": false, "MediaLayerDefault": null, "TextColor": "#ffffff",
            "MediaLayerKeys": [{"Slider": "volume", "Stretch": 3}]});
        let out = apply(text, patch.as_object().unwrap()).unwrap();
        assert_eq!(
            out,
            "# top\n\n# outlines\nShowButtonOutlines = false\n\n# media\nMediaLayerKeys = [\n    { Slider = \"volume\", Stretch = 3 }\n]\nTextColor = \"#ffffff\"\n"
        );
        assert!(apply(text, json!({"Bogus": 1}).as_object().unwrap()).is_err());
    }

    #[test]
    fn layer_is_laid_out_one_button_per_line() {
        let mut v = to_toml(&json!([{"Text": "F1", "Action": "F1"}, {"Graph": "cpu", "Stretch": 2}]), "x").unwrap();
        layout_layer(&mut v);
        let mut doc = DocumentMut::new();
        doc.insert("MediaLayerKeys", Item::Value(v));
        assert_eq!(
            doc.to_string(),
            "MediaLayerKeys = [\n    { Text = \"F1\", Action = \"F1\" },\n    { Graph = \"cpu\", Stretch = 2 }\n]\n"
        );
    }
}
