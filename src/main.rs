use anyhow::{anyhow, Result};
use cairo::{Antialias, Context, Format, ImageSurface, LineCap, Surface};
use chrono::{
    format::{Item as ChronoItem, StrftimeItems},
    Local, Locale, Timelike,
};
use drm::control::ClipRect;
use freedesktop_icons::lookup;
use input::{
    event::{
        device::DeviceEvent,
        keyboard::{KeyState, KeyboardEvent, KeyboardEventTrait},
        touch::{TouchEvent, TouchEventPosition, TouchEventSlot},
        Event, EventTrait,
    },
    Device as InputDevice, Libinput, LibinputInterface,
};
use input_linux::{uinput::UInputHandle, EventKind, Key, SynchronizeKind};
use input_linux_sys::{input_event, input_id, timeval, uinput_setup};
use libc::{c_char, O_ACCMODE, O_RDONLY, O_RDWR, O_WRONLY};
use librsvg_rebind::{prelude::HandleExt, Handle, Rectangle};
use nix::{
    errno::Errno,
    sys::{
        epoll::{Epoll, EpollCreateFlags, EpollEvent, EpollFlags},
        signal::{SigSet, Signal},
    },
};
use privdrop::PrivDrop;
use std::{
    cmp::min,
    collections::{HashMap, VecDeque},
    fs::{self, File, OpenOptions},
    os::{
        fd::{AsFd, AsRawFd},
        unix::{fs::OpenOptionsExt, io::OwnedFd},
    },
    panic::{self, AssertUnwindSafe},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use udev::MonitorBuilder;

mod backlight;
mod config;
mod display;
mod fonts;
mod pixel_shift;
mod schema;

use crate::config::ConfigManager;
use backlight::{display_brightness_fraction, find_display_backlight, BacklightManager};
use config::{parse_color, ButtonConfig, Config, Rgb};
use display::DrmBackend;
use pixel_shift::{PixelShiftManager, PIXEL_SHIFT_WIDTH_PX};

const BUTTON_SPACING_PX: i32 = 16;
const BUTTON_COLOR_INACTIVE: f64 = 0.200;
const BUTTON_COLOR_ACTIVE: f64 = 0.400;
const DEFAULT_ICON_SIZE: i32 = 48;
const TIMEOUT_MS: i32 = 10 * 1000;
const GRAPH_INTERVAL_MS: i32 = 2 * 1000;
const GRAPH_HISTORY_LEN: usize = 60;
const GRAPH_FONT_SIZE: f64 = 26.0;
const DEFAULT_FONT_SIZE: f64 = 32.0;
const OWN_FONT_SIZE: f64 = 40.0;
// how long a touch lasts before it is a hold
const HOLD_AFTER: Duration = Duration::from_millis(400);
// finger travel that sends one key press of a slider
const SLIDER_STEP_PX: f64 = 12.0;
const SLIDER_ICON_SIZE: f64 = 40.0;
const SLIDER_INSET_PX: f64 = 10.0;
// how often and how long the real level is re-read after a change
const SLIDER_FAST_POLL_MS: i32 = 100;
const SLIDER_FAST_POLL_FOR: Duration = Duration::from_millis(1500);
const WHITE: Rgb = (1.0, 1.0, 1.0);
// written by the tiny-dfr-volume helper in the user's session: "<0.0..1.0>[ muted]"
const VOLUME_LEVEL_PATH: &str = "/run/tiny-dfr/volume";

/// What a helper in the user's session published in /run/tiny-dfr.
/// The directory is writable by every user, so the file is treated as untrusted:
/// regular files only, never blocking, `limit` bytes at most.
fn read_session_file(path: &str, limit: u64) -> Option<String> {
    use std::io::Read;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)
        .ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    file.take(limit).read_to_string(&mut text).ok()?;
    Some(text)
}

/// Volume published by the session helper, and whether the output is muted.
fn read_volume_level() -> (Option<f64>, bool) {
    let Some(text) = read_session_file(VOLUME_LEVEL_PATH, 64) else {
        return (None, false);
    };
    let mut parts = text.split_whitespace();
    let level = parts
        .next()
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(0.0, 1.0));
    (level, level.is_some() && parts.next() == Some("muted"))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SliderKind {
    Volume,
    Brightness,
}

impl SliderKind {
    /// (key sent when sliding left, key sent when sliding right)
    fn keys(self) -> (Key, Key) {
        match self {
            SliderKind::Volume => (Key::VolumeDown, Key::VolumeUp),
            SliderKind::Brightness => (Key::BrightnessDown, Key::BrightnessUp),
        }
    }
    fn icons(self) -> (&'static str, &'static str) {
        match self {
            SliderKind::Volume => ("volume_down", "volume_up"),
            SliderKind::Brightness => ("brightness_low", "brightness_high"),
        }
    }
}

/// A slider does not set a level itself: it sends the ordinary volume or
/// brightness keys, one press per SLIDER_STEP_PX of finger travel, so the
/// desktop reacts exactly as it does to the keys.
struct SliderState {
    kind: SliderKind,
    low: Handle,
    high: Handle,
    // real level if it is known, drawn as the filled part
    level: Option<f64>,
    muted: bool,
    level_path: Option<PathBuf>,
    touch_x: Option<f64>,
    anchor_x: f64,
    moved: bool,
}

impl SliderState {
    fn refresh_level(&mut self) -> bool {
        let (level, muted) = match self.kind {
            SliderKind::Brightness => (
                self.level_path
                    .as_deref()
                    .and_then(display_brightness_fraction),
                false,
            ),
            SliderKind::Volume => read_volume_level(),
        };
        let changed = level != self.level || muted != self.muted;
        self.level = level;
        self.muted = muted;
        changed
    }
    fn touch_start(&mut self, x: f64) {
        self.touch_x = Some(x);
        self.anchor_x = x;
        self.moved = false;
    }
    /// Returns how many steps the finger moved since the last call, negative to the left
    fn touch_move(&mut self, x: f64) -> i32 {
        self.touch_x = Some(x);
        let steps = ((x - self.anchor_x) / SLIDER_STEP_PX).trunc();
        if steps != 0.0 {
            self.anchor_x += steps * SLIDER_STEP_PX;
            self.moved = true;
        }
        steps as i32
    }
    /// Ends the touch. A tap without sliding is one step: Some(true) for the
    /// right half of the button (up), Some(false) for the left half (down).
    fn touch_end(&mut self, button_center: f64) -> Option<bool> {
        let x = self.touch_x.take()?;
        if self.moved {
            None
        } else {
            Some(x >= button_center)
        }
    }
}

fn slider_track(button_left_edge: f64, button_width: f64) -> (f64, f64) {
    let margin = SLIDER_INSET_PX * 2.0 + SLIDER_ICON_SIZE;
    (
        button_left_edge + margin,
        button_left_edge + button_width - margin,
    )
}

/// Renders an icon, in its own colors or, with a tint, as a single-color shape
fn render_svg(c: &Context, svg: &Handle, rect: &Rectangle, tint: Option<Rgb>) {
    match tint {
        None => svg.render_document(c, rect).unwrap(),
        Some((r, g, b)) => {
            c.push_group();
            svg.render_document(c, rect).unwrap();
            let shape = c.pop_group().unwrap();
            c.set_source_rgb(r, g, b);
            c.mask(&shape).unwrap();
        }
    }
}

fn lighten((r, g, b): Rgb) -> Rgb {
    let mix = |v: f64| v + (1.0 - v) * 0.3;
    (mix(r), mix(g), mix(b))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GraphKind {
    Cpu,
    Memory,
}

impl GraphKind {
    fn label(self) -> &'static str {
        match self {
            GraphKind::Cpu => "CPU",
            GraphKind::Memory => "RAM",
        }
    }
    fn color(self) -> (f64, f64, f64) {
        match self {
            GraphKind::Cpu => (0.25, 0.60, 1.00),
            GraphKind::Memory => (0.30, 0.80, 0.50),
        }
    }
}

/// Usage history of one graph button, values are fractions in 0.0..=1.0
struct GraphState {
    kind: GraphKind,
    history: VecDeque<f64>,
    // (idle, total) jiffies seen at the previous sample
    prev_cpu: Option<(u64, u64)>,
    // memory in use at the last sample, in KiB
    used_kib: Option<f64>,
    // a tap on a memory graph switches between percent and the amount in use
    show_absolute: bool,
}

/// "5.2 GB" for KiB in use (binary units, as free(1) and most system monitors count)
fn format_memory(kib: f64) -> String {
    let gib = kib / (1024.0 * 1024.0);
    if gib >= 10.0 {
        format!("{gib:.0} GB")
    } else if gib >= 1.0 {
        format!("{gib:.1} GB")
    } else {
        format!("{:.0} MB", kib / 1024.0)
    }
}

fn read_cpu_times() -> Option<(u64, u64)> {
    let stat = fs::read_to_string("/proc/stat").ok()?;
    let fields = stat
        .lines()
        .next()?
        .split_whitespace()
        .skip(1)
        .take(8)
        .map(|f| f.parse::<u64>().ok())
        .collect::<Option<Vec<_>>>()?;
    if fields.len() < 5 {
        return None;
    }
    // idle + iowait
    Some((fields[3] + fields[4], fields.iter().sum()))
}

/// (fraction in use, KiB in use)
fn read_memory_usage() -> Option<(f64, f64)> {
    let meminfo = fs::read_to_string("/proc/meminfo").ok()?;
    let field = |name: &str| {
        meminfo
            .lines()
            .find_map(|l| l.strip_prefix(name))
            .and_then(|l| l.split_whitespace().next())
            .and_then(|v| v.parse::<f64>().ok())
    };
    let total = field("MemTotal:")?;
    let available = field("MemAvailable:")?;
    if total <= 0.0 {
        return None;
    }
    Some((1.0 - available / total, (total - available).max(0.0)))
}

impl GraphState {
    fn new(kind: GraphKind) -> GraphState {
        let mut state = GraphState {
            kind,
            history: VecDeque::with_capacity(GRAPH_HISTORY_LEN),
            prev_cpu: None,
            used_kib: None,
            show_absolute: false,
        };
        state.sample();
        state
    }
    fn sample(&mut self) {
        let value = match self.kind {
            GraphKind::Cpu => {
                let now = read_cpu_times();
                let value = match (self.prev_cpu, now) {
                    (Some((prev_idle, prev_total)), Some((idle, total))) if total > prev_total => {
                        let busy = (total - prev_total).saturating_sub(idle.saturating_sub(prev_idle));
                        Some(busy as f64 / (total - prev_total) as f64)
                    }
                    _ => None,
                };
                self.prev_cpu = now;
                value
            }
            GraphKind::Memory => read_memory_usage().map(|(fraction, used_kib)| {
                self.used_kib = Some(used_kib);
                fraction
            }),
        };
        if let Some(value) = value {
            if self.history.len() == GRAPH_HISTORY_LEN {
                self.history.pop_front();
            }
            self.history.push_back(value.clamp(0.0, 1.0));
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BatteryState {
    NotCharging,
    Charging,
    Low,
}

struct BatteryImages {
    plain: Vec<Handle>,
    charging: Vec<Handle>,
    bolt: Handle,
}

#[derive(Eq, PartialEq, Copy, Clone)]
enum BatteryIconMode {
    Percentage,
    Icon,
    Both,
}

impl BatteryIconMode {
    fn should_draw_icon(self) -> bool {
        self != BatteryIconMode::Percentage
    }
    fn should_draw_text(self) -> bool {
        self != BatteryIconMode::Icon
    }
}

enum ButtonImage {
    Text(String),
    Svg(Handle),
    Bitmap(ImageSurface),
    Time(Vec<ChronoItem<'static>>, Locale),
    // the last field: a tap switches the text to the current power draw
    Battery(String, BatteryIconMode, BatteryImages, bool),
    Graph(GraphState),
    Slider(SliderState),
    Spacer,
}

struct Button {
    image: ButtonImage,
    changed: bool,
    active: bool,
    action: Vec<Key>,
    icon_width: f64,
    icon_height: f64,
    // from the button's Color key: background of a plain button,
    // accent of a graph or a slider
    color: Option<Rgb>,
    // from the button's Font key: the font of its Text
    font: Option<cairo::FontFace>,
    // from the button's HoldAction key
    hold: Option<Hold>,
}

/// What a button with a HoldAction is doing. Its Action waits for the finger
/// to lift, because only then it is clear that the touch was not a hold.
struct Hold {
    action: Vec<Key>,
    // a touch that is not a hold yet
    pressed_at: Option<Instant>,
    // the hold's keys are down
    down: bool,
}

fn try_load_svg(path: &str) -> Result<ButtonImage> {
    Ok(ButtonImage::Svg(
        Handle::from_file(path).map_err(|_| anyhow!("failed to load image"))?,
    ))
}

fn try_load_png(path: impl AsRef<Path>, icon_width: i32, icon_height: i32) -> Result<ButtonImage> {
    let mut file = File::open(path)?;
    let surf = ImageSurface::create_from_png(&mut file)?;
    if surf.height() == icon_height && surf.width() == icon_width {
        return Ok(ButtonImage::Bitmap(surf));
    }
    let resized = ImageSurface::create(Format::ARgb32, icon_width, icon_height).unwrap();
    let c = Context::new(&resized).unwrap();
    c.scale(
        icon_width as f64 / surf.width() as f64,
        icon_height as f64 / surf.height() as f64,
    );
    c.set_source_surface(surf, 0.0, 0.0).unwrap();
    c.set_antialias(Antialias::Best);
    c.paint().unwrap();
    Ok(ButtonImage::Bitmap(resized))
}

fn try_load_image(
    name: impl AsRef<str>,
    theme: Option<impl AsRef<str>>,
    icon_width: i32,
    icon_height: i32,
) -> Result<ButtonImage> {
    let name = name.as_ref();
    let mut locations: Vec<PathBuf>;

    // Load list of candidate locations
    if let Some(theme) = theme {
        // Freedesktop icons
        let theme = theme.as_ref();
        let candidates = vec![
            lookup(name)
                .with_cache()
                .with_theme(theme)
                .with_size(icon_height as u16)
                .force_svg()
                .find(),
            lookup(name)
                .with_cache()
                .with_theme(theme)
                .force_svg()
                .find(),
        ];

        // .flatten() removes `None` and unwraps `Some` values
        locations = candidates.into_iter().flatten().collect();
    } else {
        // Standard file icons
        locations = vec![
            PathBuf::from(format!("/etc/tiny-dfr/{name}.svg")),
            PathBuf::from(format!("/etc/tiny-dfr/{name}.png")),
            PathBuf::from(format!("/usr/share/tiny-dfr/{name}.svg")),
            PathBuf::from(format!("/usr/share/tiny-dfr/{name}.png")),
        ];
    };
    // so that a test does not need the checkout's newest icons installed
    if cfg!(test) {
        locations.push(PathBuf::from(format!("share/tiny-dfr/{name}.svg")));
    }

    // Try to load each candidate
    let mut last_err = anyhow!("no suitable icon path was found"); // in case locations is empty

    for location in locations {
        let result = match location.extension().and_then(|s| s.to_str()) {
            Some("png") => try_load_png(&location, icon_width, icon_height),
            Some("svg") => try_load_svg(
                location
                    .to_str()
                    .ok_or(anyhow!("image path is not unicode"))?,
            ),
            _ => Err(anyhow!("invalid file extension")),
        };

        match result {
            Ok(image) => return Ok(image),
            Err(err) => {
                last_err = err.context(format!("while loading path {}", location.display()));
            }
        };
    }

    // if function hasn't returned by now, all sources have been exhausted
    Err(last_err.context(format!("failed loading all possible paths for icon {name}")))
}

fn find_battery_device() -> Option<String> {
    let power_supply_path = "/sys/class/power_supply";
    if let Ok(entries) = fs::read_dir(power_supply_path) {
        for entry in entries.flatten() {
            let dev_path = entry.path();
            let type_path = dev_path.join("type");
            // "Device" is the battery of a mouse or a keyboard, not the Mac's
            let scope = fs::read_to_string(dev_path.join("scope")).unwrap_or_default();
            if let Ok(typ) = fs::read_to_string(&type_path) {
                if typ.trim() == "Battery" && scope.trim() != "Device" {
                    if let Some(name) = dev_path.file_name().and_then(|n| n.to_str()) {
                        return Some(name.to_string());
                    }
                }
            }
        }
    }
    None
}

fn read_power_supply_attr(supply: &str, attr: &str) -> Option<f64> {
    fs::read_to_string(format!("/sys/class/power_supply/{supply}/{attr}"))
        .ok()
        .and_then(|s| s.trim().parse::<f64>().ok())
}

/// Power flowing in or out of a power supply, in watts
fn read_power_w(supply: &str) -> Option<f64> {
    let microwatts = read_power_supply_attr(supply, "power_now").or_else(|| {
        let current = read_power_supply_attr(supply, "current_now")?;
        let voltage = read_power_supply_attr(supply, "voltage_now")?;
        Some(current * voltage / 1e6)
    })?;
    Some(microwatts.abs() / 1e6)
}

fn find_mains_supply() -> Option<String> {
    for entry in fs::read_dir("/sys/class/power_supply").ok()?.flatten() {
        let typ = fs::read_to_string(entry.path().join("type")).unwrap_or_default();
        let online = fs::read_to_string(entry.path().join("online")).unwrap_or_default();
        if typ.trim() == "Mains" && online.trim() != "0" {
            return entry.file_name().to_str().map(str::to_string);
        }
    }
    None
}

/// What the whole machine draws, in watts. On battery that is the battery's
/// discharge. On the charger it is the charger's input minus what goes into
/// the battery, when the charger reports its input.
fn get_power_draw(battery: &str) -> Option<f64> {
    let status = fs::read_to_string(format!("/sys/class/power_supply/{battery}/status"))
        .unwrap_or_default();
    let battery_w = read_power_w(battery);
    if status.trim() == "Discharging" {
        return battery_w;
    }
    match find_mains_supply().and_then(|ac| read_power_w(&ac)) {
        Some(ac_w) => {
            let charging_w = if status.trim() == "Charging" {
                battery_w.unwrap_or(0.0)
            } else {
                0.0
            };
            Some((ac_w - charging_w).max(0.0))
        }
        None => battery_w,
    }
}

fn format_power(watts: f64) -> String {
    if watts < 10.0 {
        format!("{watts:.1} W")
    } else {
        format!("{watts:.0} W")
    }
}

fn get_battery_state(battery: &str) -> (u32, BatteryState) {
    let status_path = format!("/sys/class/power_supply/{}/status", battery);
    let status = fs::read_to_string(&status_path).unwrap_or_else(|_| "Unknown".to_string());

    let capacity = {
        if Path::new("/sys/class/power_supply/BAT0").exists() {
            let charge_now_path = format!("/sys/class/power_supply/{}/charge_now", battery);
            let charge_full_path = format!("/sys/class/power_supply/{}/charge_full", battery);
            let charge_now = fs::read_to_string(&charge_now_path)
                .ok()
                .and_then(|s| s.trim().parse::<f64>().ok());
            let charge_full = fs::read_to_string(&charge_full_path)
                .ok()
                .and_then(|s| s.trim().parse::<f64>().ok());
            match (charge_now, charge_full) {
                (Some(now), Some(full)) if full > 0.0 => ((now / full) * 100.0).round() as u32,
                _ => 100,
            }
        } else {
            let capacity_path = format!("/sys/class/power_supply/{}/capacity", battery);
            fs::read_to_string(&capacity_path)
                .ok()
                .and_then(|s| s.trim().parse::<u32>().ok())
                .unwrap_or(100)
        }
    };

    let status = match status.trim() {
        "Charging" | "Full" => BatteryState::Charging,
        "Discharging" if capacity < 10 => BatteryState::Low,
        _ => BatteryState::NotCharging,
    };
    (capacity, status)
}

impl Button {
    fn with_config(mut cfg: ButtonConfig) -> Button {
        let color = cfg.color.take().and_then(|c| parse_color(&c));
        // A font that cannot be loaded leaves the button in the common one.
        let font = cfg.font.take().and_then(|f| {
            config::try_load_font(&f)
                .map_err(|e| eprintln!("Font {f:?}: {e:#}"))
                .ok()
        });
        let hold_action = std::mem::take(&mut cfg.hold_action);
        let mut button = Button::from_config(cfg);
        button.color = color;
        button.font = font;
        if !hold_action.is_empty()
            && !matches!(button.image, ButtonImage::Slider(_) | ButtonImage::Spacer)
        {
            button.hold = Some(Hold {
                action: hold_action,
                pressed_at: None,
                down: false,
            });
        }
        button
    }
    fn from_config(cfg: ButtonConfig) -> Button {
        if let Some(text) = cfg.text {
            Button::new_text(text, cfg.action)
        } else if let Some(icon) = cfg.icon {
            Button::new_icon(
                &icon,
                cfg.theme,
                cfg.action,
                cfg.icon_width.unwrap_or(DEFAULT_ICON_SIZE),
                cfg.icon_height.unwrap_or(DEFAULT_ICON_SIZE),
            )
        } else if let Some(time) = cfg.time {
            Button::new_time(cfg.action, &time, cfg.locale.as_deref())
        } else if let Some(battery_mode) = cfg.battery {
            if let Some(battery) = find_battery_device() {
                Button::new_battery(cfg.action, battery, battery_mode, cfg.theme)
            } else {
                Button::new_text("Battery N/A".to_string(), cfg.action)
            }
        } else if let Some(slider) = cfg.slider {
            match slider.as_str() {
                "volume" => Button::new_slider(SliderKind::Volume, cfg.theme),
                "brightness" => Button::new_slider(SliderKind::Brightness, cfg.theme),
                _ => Button::new_text("Slider N/A".to_string(), cfg.action),
            }
        } else if let Some(graph) = cfg.graph {
            match graph.as_str() {
                "cpu" => Button::new_graph(cfg.action, GraphKind::Cpu),
                "memory" => Button::new_graph(cfg.action, GraphKind::Memory),
                _ => Button::new_text("Graph N/A".to_string(), cfg.action),
            }
        } else {
            Button::new_spacer()
        }
    }
    fn new_slider(kind: SliderKind, theme: Option<impl AsRef<str>>) -> Button {
        let (low, high) = kind.icons();
        let mut state = SliderState {
            kind,
            low: Self::load_battery_image(low, theme.as_ref()),
            high: Self::load_battery_image(high, theme.as_ref()),
            level: None,
            muted: false,
            level_path: match kind {
                SliderKind::Brightness => find_display_backlight().ok(),
                SliderKind::Volume => None,
            },
            touch_x: None,
            anchor_x: 0.0,
            moved: false,
        };
        state.refresh_level();
        Button {
            // the keys are sent by the touch handling, not by set_active
            action: vec![],
            active: false,
            changed: false,
            color: None,
            font: None,
            hold: None,
            image: ButtonImage::Slider(state),
            icon_width: 0.0,
            icon_height: 0.0,
        }
    }
    /// Background set with the Color key. Graphs and sliders use it as their accent instead.
    fn background_override(&self) -> Option<Rgb> {
        match self.image {
            ButtonImage::Graph(_) | ButtonImage::Slider(_) => None,
            _ => self.color,
        }
    }
    fn new_graph(action: Vec<Key>, kind: GraphKind) -> Button {
        Button {
            action,
            active: false,
            changed: false,
            color: None,
            font: None,
            hold: None,
            image: ButtonImage::Graph(GraphState::new(kind)),
            icon_width: 0.0,
            icon_height: 0.0,
        }
    }
    fn new_spacer() -> Button {
        Button {
            action: vec![],
            active: false,
            changed: false,
            color: None,
            font: None,
            hold: None,
            image: ButtonImage::Spacer,
            icon_width: 0.0,
            icon_height: 0.0,
        }
    }
    fn new_text(text: String, action: Vec<Key>) -> Button {
        Button {
            action,
            active: false,
            changed: false,
            color: None,
            font: None,
            hold: None,
            image: ButtonImage::Text(text),
            icon_width: 0.0,
            icon_height: 0.0,
        }
    }
    fn new_icon(
        path: impl AsRef<str>,
        theme: Option<impl AsRef<str>>,
        action: Vec<Key>,
        icon_width: i32,
        icon_height: i32,
    ) -> Button {
        let image =
            try_load_image(path, theme, icon_width, icon_height).expect("failed to load icon");
        Button {
            action,
            image,
            icon_width: icon_width as f64,
            icon_height: icon_height as f64,
            active: false,
            changed: false,
            color: None,
            font: None,
            hold: None,
        }
    }
    fn load_battery_image(icon: &str, theme: Option<impl AsRef<str>>) -> Handle {
        if let ButtonImage::Svg(svg) =
            try_load_image(icon, theme, DEFAULT_ICON_SIZE, DEFAULT_ICON_SIZE).unwrap()
        {
            return svg;
        }
        panic!("failed to load icon");
    }
    fn new_battery(
        action: Vec<Key>,
        battery: String,
        battery_mode: String,
        theme: Option<impl AsRef<str>>,
    ) -> Button {
        let bolt = Self::load_battery_image("bolt", theme.as_ref());
        let mut plain = Vec::new();
        let mut charging = Vec::new();
        for icon in [
            "battery_0_bar", "battery_1_bar", "battery_2_bar", "battery_3_bar",
            "battery_4_bar", "battery_5_bar", "battery_6_bar", "battery_full",
        ] {
            plain.push(Self::load_battery_image(icon, theme.as_ref()));
        }
        for icon in [
            "battery_charging_20", "battery_charging_30", "battery_charging_50",
            "battery_charging_60", "battery_charging_80",
            "battery_charging_90", "battery_charging_full",
        ] {
            charging.push(Self::load_battery_image(icon, theme.as_ref()));
        }
        let battery_mode = match battery_mode.as_str() {
            "icon" => BatteryIconMode::Icon,
            "percentage" => BatteryIconMode::Percentage,
            "both" => BatteryIconMode::Both,
            _ => panic!("invalid battery mode, accepted modes: icon, percentage, both"),
        };
        Button {
            action,
            active: false,
            changed: false,
            color: None,
            font: None,
            hold: None,
            image: ButtonImage::Battery(
                battery,
                battery_mode,
                BatteryImages {
                    plain,
                    bolt,
                    charging,
                },
                false,
            ),
            icon_width: 0.0,
            icon_height: 0.0,
        }
    }

    fn new_time(action: Vec<Key>, format: &str, locale_str: Option<&str>) -> Button {
        let format_str = if format == "24hr" {
            "%H:%M    %a %-e %b"
        } else if format == "12hr" {
            "%-l:%M %p    %a %-e %b"
        } else {
            format
        };

        let format_items = match StrftimeItems::new(format_str).parse_to_owned() {
            Ok(s) => s,
            Err(e) => panic!("Invalid time format, consult the configuration file for examples of correct ones: {e:?}"),
        };

        let locale = locale_str
            .and_then(|l| Locale::try_from(l).ok())
            .unwrap_or(Locale::POSIX);
        Button {
            action,
            active: false,
            changed: false,
            color: None,
            font: None,
            hold: None,
            image: ButtonImage::Time(format_items, locale),
            icon_width: 0.0,
            icon_height: 0.0,
        }
    }
    fn needs_faster_refresh(&self) -> bool {
        match &self.image {
            ButtonImage::Time(items, _) => items.iter().any(|item| {
                use chrono::format::{Item, Numeric};
                match item {
                    Item::Numeric(Numeric::Second, _)
                    | Item::Numeric(Numeric::Nanosecond, _)
                    | Item::Numeric(Numeric::Timestamp, _) => true,
                    _ => false,
                }
            }),
            _ => false,
        }
    }
    fn render(
        &self,
        c: &Context,
        height: i32,
        button_left_edge: f64,
        button_width: u64,
        y_shift: f64,
        text_color: Rgb,
        tint: Option<Rgb>,
    ) {
        match &self.image {
            // An icon font's glyph is drawn as an icon: larger, and centered by
            // its own shape, which need not sit on the baseline.
            ButtonImage::Text(text) if self.font.is_some() => {
                c.save().unwrap();
                c.set_font_face(self.font.as_ref().unwrap());
                c.set_font_size(OWN_FONT_SIZE);
                let extents = c.text_extents(text).unwrap();
                c.move_to(
                    button_left_edge
                        + (button_width as f64 / 2.0 - extents.width() / 2.0 - extents.x_bearing())
                            .round(),
                    y_shift
                        + (height as f64 / 2.0 - extents.height() / 2.0 - extents.y_bearing())
                            .round(),
                );
                c.show_text(text).unwrap();
                c.restore().unwrap();
            }
            ButtonImage::Text(text) => {
                let extents = c.text_extents(text).unwrap();
                c.move_to(
                    button_left_edge + (button_width as f64 / 2.0 - extents.width() / 2.0).round(),
                    y_shift + (height as f64 / 2.0 + extents.height() / 2.0).round(),
                );
                c.show_text(text).unwrap();
            }
            ButtonImage::Svg(svg) => {
                let x =
                    button_left_edge + (button_width as f64 / 2.0 - self.icon_width / 2.0).round();
                let y = y_shift + ((height as f64 - self.icon_height) / 2.0).round();

                render_svg(
                    c,
                    svg,
                    &Rectangle::new(x, y, self.icon_width, self.icon_height),
                    tint,
                );
            }
            ButtonImage::Bitmap(surf) => {
                let x =
                    button_left_edge + (button_width as f64 / 2.0 - self.icon_width / 2.0).round();
                let y = y_shift + ((height as f64 - self.icon_height) / 2.0).round();
                c.set_source_surface(surf, x, y).unwrap();
                c.rectangle(x, y, self.icon_width, self.icon_height);
                c.fill().unwrap();
            }
            ButtonImage::Time(format, locale) => {
                let current_time = Local::now();
                let formatted_time = current_time
                    .format_localized_with_items(format.iter(), *locale)
                    .to_string();
                let time_extents = c.text_extents(&formatted_time).unwrap();
                c.move_to(
                    button_left_edge
                        + (button_width as f64 / 2.0 - time_extents.width() / 2.0).round(),
                    y_shift + (height as f64 / 2.0 + time_extents.height() / 2.0).round(),
                );
                c.show_text(&formatted_time).unwrap();
            }
            ButtonImage::Battery(battery, battery_mode, icons, show_power) => {
                let (capacity, state) = get_battery_state(battery);
                let icon = if battery_mode.should_draw_icon() {
                    Some(match state {
                        BatteryState::Charging => match capacity {
                            0..=20 => &icons.charging[0],
                            21..=30 => &icons.charging[1],
                            31..=50 => &icons.charging[2],
                            51..=60 => &icons.charging[3],
                            61..=80 => &icons.charging[4],
                            81..=99 => &icons.charging[5],
                            _ => &icons.charging[6],
                        },
                        _ => match capacity {
                            0 => &icons.plain[0],
                            1..=20 => &icons.plain[1],
                            21..=30 => &icons.plain[2],
                            31..=50 => &icons.plain[3],
                            51..=60 => &icons.plain[4],
                            61..=80 => &icons.plain[5],
                            81..=99 => &icons.plain[6],
                            _ => &icons.plain[7],
                        },
                    })
                } else if state == BatteryState::Charging {
                    Some(&icons.bolt)
                } else {
                    None
                };
                let draw_text = battery_mode.should_draw_text() || *show_power;
                let percent_str = if *show_power {
                    get_power_draw(battery)
                        .map(format_power)
                        .unwrap_or_else(|| "– W".to_string())
                } else {
                    format!("{:.0}%", capacity)
                };
                let extents = c.text_extents(&percent_str).unwrap();
                let mut width = extents.width();
                let mut text_offset = 0;
                if let Some(svg) = icon {
                    if !draw_text {
                        width = DEFAULT_ICON_SIZE as f64;
                    } else {
                        width += DEFAULT_ICON_SIZE as f64;
                    }
                    text_offset = DEFAULT_ICON_SIZE;
                    let x = button_left_edge + (button_width as f64 / 2.0 - width / 2.0).round();
                    let y = y_shift + ((height as f64 - DEFAULT_ICON_SIZE as f64) / 2.0).round();

                    render_svg(
                        c,
                        svg,
                        &Rectangle::new(x, y, DEFAULT_ICON_SIZE as f64, DEFAULT_ICON_SIZE as f64),
                        tint,
                    );
                }
                if draw_text {
                    c.move_to(
                        button_left_edge
                            + (button_width as f64 / 2.0 - width / 2.0 + text_offset as f64)
                                .round(),
                        y_shift + (height as f64 / 2.0 + extents.height() / 2.0).round(),
                    );
                    c.show_text(&percent_str).unwrap();
                }
            }
            ButtonImage::Graph(graph) => {
                // same vertical extent as the button box drawn by FunctionLayer::draw
                let top = height as f64 * 0.15;
                let bottom = height as f64 * 0.85;
                let inset = 8.0;
                let x0 = button_left_edge + inset;
                let w = button_width as f64 - inset * 2.0;
                let n = graph.history.len();
                if n >= 2 && w > 0.0 {
                    let (r, g, b) = self.color.unwrap_or(graph.kind.color());
                    let step = w / (GRAPH_HISTORY_LEN - 1) as f64;
                    // newest sample sits at the right edge
                    let first_x = x0 + w - step * (n - 1) as f64;
                    let point = |i: usize, v: f64| {
                        (first_x + step * i as f64, bottom - v * (bottom - top))
                    };
                    c.save().unwrap();
                    c.rectangle(x0, top, w, bottom - top);
                    c.clip();
                    c.new_path();
                    c.move_to(first_x, bottom);
                    for (i, v) in graph.history.iter().enumerate() {
                        let (x, y) = point(i, *v);
                        c.line_to(x, y);
                    }
                    c.line_to(x0 + w, bottom);
                    c.close_path();
                    c.set_source_rgba(r, g, b, 0.45);
                    c.fill().unwrap();
                    for (i, v) in graph.history.iter().enumerate() {
                        let (x, y) = point(i, *v);
                        if i == 0 {
                            c.move_to(x, y);
                        } else {
                            c.line_to(x, y);
                        }
                    }
                    c.set_line_width(2.0);
                    c.set_source_rgb(r, g, b);
                    c.stroke().unwrap();
                    c.restore().unwrap();
                }
                let text = match (graph.history.back(), graph.used_kib) {
                    (Some(_), Some(kib)) if graph.show_absolute && graph.kind == GraphKind::Memory => {
                        format!("{} {}", graph.kind.label(), format_memory(kib))
                    }
                    (Some(v), _) => format!("{} {:.0}%", graph.kind.label(), v * 100.0),
                    (None, _) => graph.kind.label().to_string(),
                };
                c.set_source_rgb(text_color.0, text_color.1, text_color.2);
                c.set_font_size(GRAPH_FONT_SIZE);
                let extents = c.text_extents(&text).unwrap();
                c.move_to(
                    button_left_edge + (button_width as f64 / 2.0 - extents.width() / 2.0).round(),
                    y_shift + (height as f64 / 2.0 + extents.height() / 2.0).round(),
                );
                c.show_text(&text).unwrap();
                c.set_font_size(DEFAULT_FONT_SIZE);
            }
            ButtonImage::Slider(slider) => {
                let mid = y_shift + (height as f64 / 2.0).round();
                let icon_y = mid - SLIDER_ICON_SIZE / 2.0;
                let left = button_left_edge + SLIDER_INSET_PX;
                let right = button_left_edge + button_width as f64 - SLIDER_INSET_PX;
                render_svg(
                    c,
                    &slider.low,
                    &Rectangle::new(left, icon_y, SLIDER_ICON_SIZE, SLIDER_ICON_SIZE),
                    tint,
                );
                render_svg(
                    c,
                    &slider.high,
                    &Rectangle::new(
                        right - SLIDER_ICON_SIZE,
                        icon_y,
                        SLIDER_ICON_SIZE,
                        SLIDER_ICON_SIZE,
                    ),
                    tint,
                );
                let (track_a, track_b) = slider_track(button_left_edge, button_width as f64);
                if track_b > track_a {
                    let (ar, ag, ab) = self.color.unwrap_or(text_color);
                    c.save().unwrap();
                    c.new_path();
                    c.set_line_cap(LineCap::Round);
                    c.set_line_width(6.0);
                    c.set_source_rgba(text_color.0, text_color.1, text_color.2, 0.3);
                    c.move_to(track_a, mid);
                    c.line_to(track_b, mid);
                    c.stroke().unwrap();
                    if let Some(level) = slider.level {
                        c.set_source_rgba(ar, ag, ab, if slider.muted { 0.35 } else { 1.0 });
                        c.move_to(track_a, mid);
                        c.line_to(track_a + (track_b - track_a) * level, mid);
                        c.stroke().unwrap();
                    }
                    if let Some(x) = slider.touch_x {
                        c.set_source_rgb(ar, ag, ab);
                        c.arc(
                            x.clamp(track_a, track_b),
                            mid,
                            9.0,
                            0.0,
                            std::f64::consts::TAU,
                        );
                        c.fill().unwrap();
                    }
                    c.restore().unwrap();
                }
            }
            ButtonImage::Spacer => (),
        }
    }
    fn set_active<F>(&mut self, uinput: &mut UInputHandle<F>, active: bool)
    where
        F: AsRawFd,
    {
        if self.active != active {
            self.active = active;
            self.changed = true;

            toggle_keys(uinput, &self.action, active as i32);
        }
    }
    /// A finger lands on the button
    fn touch_down<F: AsRawFd>(&mut self, uinput: &mut UInputHandle<F>, now: Instant) {
        match &mut self.hold {
            // a second finger on it changes nothing
            Some(_) if self.active => {}
            Some(hold) => {
                hold.pressed_at = Some(now);
                self.active = true;
                self.changed = true;
            }
            None => self.set_active(uinput, true),
        }
    }
    /// The finger moved; `hit` tells whether it is still on the button
    fn touch_move<F: AsRawFd>(&mut self, uinput: &mut UInputHandle<F>, hit: bool) {
        match &mut self.hold {
            // a hold lasts until the finger lifts, wherever it drifts meanwhile
            Some(hold) if hold.down => {}
            // sliding off before that calls the touch off
            Some(hold) => {
                if !hit && hold.pressed_at.take().is_some() {
                    self.active = false;
                    self.changed = true;
                }
            }
            None => self.set_active(uinput, hit),
        }
    }
    /// Starts the hold once the touch is long enough. Returns how long that
    /// still takes, if the button is waiting for it.
    fn update_hold<F: AsRawFd>(
        &mut self,
        uinput: &mut UInputHandle<F>,
        now: Instant,
    ) -> Option<Duration> {
        let hold = self.hold.as_mut()?;
        let left = HOLD_AFTER.saturating_sub(now.duration_since(hold.pressed_at?));
        if !left.is_zero() {
            return Some(left);
        }
        hold.pressed_at = None;
        hold.down = true;
        toggle_keys(uinput, &hold.action, 1);
        self.changed = true;
        None
    }
    /// The finger lifts. Returns true for a tap: a touch that ended on the
    /// button and was not a hold. A `cancelled` touch is never one.
    fn touch_up<F: AsRawFd>(&mut self, uinput: &mut UInputHandle<F>, cancelled: bool) -> bool {
        let Some(hold) = &mut self.hold else {
            let tap = self.active && !cancelled;
            self.set_active(uinput, false);
            return tap;
        };
        if hold.down {
            hold.down = false;
            toggle_keys(uinput, &hold.action, 0);
        }
        let tap = hold.pressed_at.take().is_some() && !cancelled;
        if tap {
            toggle_keys(uinput, &self.action, 1);
            toggle_keys(uinput, &self.action, 0);
        }
        if self.active {
            self.active = false;
            self.changed = true;
        }
        tap
    }
    /// The keys this button holds down right now
    fn keys_down(&self) -> &[Key] {
        match &self.hold {
            Some(hold) if hold.down => &hold.action,
            None if self.active => &self.action,
            _ => &[],
        }
    }
    /// `level` is the brightness used for the battery's charging and low states,
    /// `rgb` the background in every other case
    fn set_background_color(&self, c: &Context, level: f64, rgb: Rgb) {
        let (r, g, b) = rgb;
        if let ButtonImage::Battery(battery, _, _, _) = &self.image {
            let (_, state) = get_battery_state(battery);
            match state {
                BatteryState::NotCharging => c.set_source_rgb(r, g, b),
                BatteryState::Charging => c.set_source_rgb(0.0, level, 0.0),
                BatteryState::Low => c.set_source_rgb(level, 0.0, 0.0),
            }
        } else {
            c.set_source_rgb(r, g, b);
        }
    }
}

#[derive(Default)]
pub struct FunctionLayer {
    displays_time: bool,
    displays_battery: bool,
    displays_graph: bool,
    buttons: Vec<(usize, Button)>,
    virtual_button_count: usize,
    faster_refresh: bool,
}

impl FunctionLayer {
    fn with_config(cfg: Vec<ButtonConfig>) -> FunctionLayer {
        if cfg.is_empty() {
            panic!("Invalid configuration, layer has 0 buttons");
        }

        let mut virtual_button_count = 0;
        let displays_time = cfg.iter().any(|cfg| cfg.time.is_some());
        let displays_battery = cfg.iter().any(|cfg| cfg.battery.is_some());
        let displays_graph = cfg.iter().any(|cfg| cfg.graph.is_some());
        let buttons = cfg
            .into_iter()
            .scan(&mut virtual_button_count, |state, cfg| {
                let i = **state;
                let mut stretch = cfg.stretch.unwrap_or(1);
                if stretch < 1 {
                    println!("Stretch value must be at least 1, setting to 1.");
                    stretch = 1;
                }
                **state += stretch;
                Some((i, Button::with_config(cfg)))
            })
            .collect::<Vec<_>>();
        let faster_refresh = buttons.iter().any(|(_, b)| b.needs_faster_refresh());
        FunctionLayer {
            displays_time,
            displays_battery,
            displays_graph,
            buttons,
            virtual_button_count,
            faster_refresh,
        }
    }
    fn draw(
        &mut self,
        config: &Config,
        width: i32,
        height: i32,
        surface: &Surface,
        pixel_shift: (f64, f64),
        complete_redraw: bool,
    ) -> Vec<ClipRect> {
        let c = Context::new(surface).unwrap();
        let mut modified_regions = if complete_redraw {
            vec![ClipRect::new(0, 0, height as u16, width as u16)]
        } else {
            Vec::new()
        };
        c.translate(height as f64, 0.0);
        c.rotate((90.0f64).to_radians());
        let pixel_shift_width = if config.enable_pixel_shift {
            PIXEL_SHIFT_WIDTH_PX
        } else {
            0
        };
        let virtual_button_width = ((width - pixel_shift_width as i32)
            - (BUTTON_SPACING_PX * (self.virtual_button_count - 1) as i32))
            as f64
            / self.virtual_button_count as f64;
        let radius = 8.0f64;
        let bot = (height as f64) * 0.15;
        let top = (height as f64) * 0.85;
        let (pixel_shift_x, pixel_shift_y) = pixel_shift;

        if complete_redraw {
            c.set_source_rgb(0.0, 0.0, 0.0);
            c.paint().unwrap();
        }
        c.set_font_face(&config.font_face);
        c.set_font_size(DEFAULT_FONT_SIZE);

        for i in 0..self.buttons.len() {
            let end = if i + 1 < self.buttons.len() {
                self.buttons[i + 1].0
            } else {
                self.virtual_button_count
            };
            let (start, button) = &mut self.buttons[i];
            let start = *start;

            if !button.changed && !complete_redraw {
                continue;
            };

            let left_edge = (start as f64 * (virtual_button_width + BUTTON_SPACING_PX as f64))
                .floor()
                + pixel_shift_x
                + (pixel_shift_width / 2) as f64;

            let button_width = virtual_button_width
                + ((end - start - 1) as f64 * (virtual_button_width + BUTTON_SPACING_PX as f64))
                    .floor();

            let color = if button.active {
                BUTTON_COLOR_ACTIVE
            } else if config.show_button_outlines {
                BUTTON_COLOR_INACTIVE
            } else {
                0.0
            };
            if !complete_redraw {
                c.set_source_rgb(0.0, 0.0, 0.0);
                c.rectangle(
                    left_edge,
                    bot - radius,
                    button_width,
                    top - bot + radius * 2.0,
                );
                c.fill().unwrap();
            }
            if !matches!(button.image, ButtonImage::Spacer) {
                let own = button.background_override();
                let rgb = if button.active {
                    let active = own.map(lighten).unwrap_or(config.button_active_color);
                    // a step further shows that the hold has started
                    if button.hold.as_ref().is_some_and(|h| h.down) {
                        lighten(active)
                    } else {
                        active
                    }
                } else if let Some(own) = own {
                    own
                } else if config.show_button_outlines {
                    config.button_color
                } else {
                    (0.0, 0.0, 0.0)
                };
                button.set_background_color(&c, color, rgb);
                // draw box with rounded corners
                c.new_sub_path();
                let left = left_edge + radius;
                let right = (left_edge + button_width.ceil()) - radius;
                c.arc(
                    right,
                    bot,
                    radius,
                    (-90.0f64).to_radians(),
                    (0.0f64).to_radians(),
                );
                c.arc(
                    right,
                    top,
                    radius,
                    (0.0f64).to_radians(),
                    (90.0f64).to_radians(),
                );
                c.arc(
                    left,
                    top,
                    radius,
                    (90.0f64).to_radians(),
                    (180.0f64).to_radians(),
                );
                c.arc(
                    left,
                    bot,
                    radius,
                    (180.0f64).to_radians(),
                    (270.0f64).to_radians(),
                );
                c.close_path();
                c.fill().unwrap();
            }
            let text_color = config.text_color.unwrap_or(WHITE);
            c.set_source_rgb(text_color.0, text_color.1, text_color.2);
            button.render(
                &c,
                height,
                left_edge,
                button_width.ceil() as u64,
                pixel_shift_y,
                text_color,
                config.text_color,
            );

            button.changed = false;

            if !complete_redraw {
                modified_regions.push(ClipRect::new(
                    height as u16 - top as u16 - radius as u16,
                    left_edge as u16,
                    height as u16 - bot as u16 + radius as u16,
                    left_edge as u16 + button_width as u16,
                ));
            }
        }

        modified_regions
    }

    /// Left edge and width of button `i` in touch coordinates
    fn button_bounds(&self, width: u16, i: usize) -> (f64, f64) {
        let virtual_button_width =
            (width as i32 - (BUTTON_SPACING_PX * (self.virtual_button_count - 1) as i32)) as f64
                / self.virtual_button_count as f64;
        let start = self.buttons[i].0;
        let end = if i + 1 < self.buttons.len() {
            self.buttons[i + 1].0
        } else {
            self.virtual_button_count
        };
        let left_edge = (start as f64 * (virtual_button_width + BUTTON_SPACING_PX as f64)).floor();
        let button_width = virtual_button_width
            + ((end - start - 1) as f64 * (virtual_button_width + BUTTON_SPACING_PX as f64))
                .floor();
        (left_edge, button_width)
    }

    fn hit(&self, width: u16, height: u16, x: f64, y: f64, i: Option<usize>) -> Option<usize> {
        let virtual_button_width =
            (width as i32 - (BUTTON_SPACING_PX * (self.virtual_button_count - 1) as i32)) as f64
                / self.virtual_button_count as f64;

        let i = i.unwrap_or_else(|| {
            let virtual_i = (x / (width as f64 / self.virtual_button_count as f64)) as usize;
            self.buttons
                .iter()
                .position(|(start, _)| *start > virtual_i)
                .unwrap_or(self.buttons.len())
                - 1
        });
        if i >= self.buttons.len() {
            return None;
        }

        let start = self.buttons[i].0;
        let end = if i + 1 < self.buttons.len() {
            self.buttons[i + 1].0
        } else {
            self.virtual_button_count
        };

        let left_edge = (start as f64 * (virtual_button_width + BUTTON_SPACING_PX as f64)).floor();

        let button_width = virtual_button_width
            + ((end - start - 1) as f64 * (virtual_button_width + BUTTON_SPACING_PX as f64))
                .floor();

        if x < left_edge
            || x > (left_edge + button_width)
            || y < 0.1 * height as f64
            || y > 0.9 * height as f64
        {
            return None;
        }

        Some(i)
    }
}

struct Interface;

impl LibinputInterface for Interface {
    fn open_restricted(&mut self, path: &Path, flags: i32) -> Result<OwnedFd, i32> {
        let mode = flags & O_ACCMODE;

        OpenOptions::new()
            .custom_flags(flags)
            .read(mode == O_RDONLY || mode == O_RDWR)
            .write(mode == O_WRONLY || mode == O_RDWR)
            .open(path)
            .map(|file| file.into())
            .map_err(|err| err.raw_os_error().unwrap())
    }
    fn close_restricted(&mut self, fd: OwnedFd) {
        _ = File::from(fd);
    }
}

fn emit<F>(uinput: &mut UInputHandle<F>, ty: EventKind, code: u16, value: i32)
where
    F: AsRawFd,
{
    uinput
        .write(&[input_event {
            value,
            type_: ty as u16,
            code,
            time: timeval {
                tv_sec: 0,
                tv_usec: 0,
            },
        }])
        .unwrap();
}

fn toggle_keys<F>(uinput: &mut UInputHandle<F>, codes: &Vec<Key>, value: i32)
where
    F: AsRawFd,
{
    if codes.is_empty() {
        return;
    }
    for kc in codes {
        emit(uinput, EventKind::Key, *kc as u16, value);
    }
    emit(
        uinput,
        EventKind::Synchronize,
        SynchronizeKind::Report as u16,
        0,
    );
}

/// One press and release of a key
fn tap_key<F>(uinput: &mut UInputHandle<F>, key: Key)
where
    F: AsRawFd,
{
    let keys = vec![key];
    toggle_keys(uinput, &keys, 1);
    toggle_keys(uinput, &keys, 0);
}

fn main() {
    let mut drm = DrmBackend::open_card().unwrap();
    let (height, width) = drm.mode().size();
    let _ = panic::catch_unwind(AssertUnwindSafe(|| real_main(&mut drm)));
    let crash_bitmap = include_bytes!("crash_bitmap.raw");
    let mut map = drm.map().unwrap();
    let data = map.as_mut();
    let mut wptr = 0;
    for byte in crash_bitmap {
        for i in 0..8 {
            let bit = ((byte >> i) & 0x1) == 0;
            let color = if bit { 0xFF } else { 0x0 };
            data[wptr] = color;
            data[wptr + 1] = color;
            data[wptr + 2] = color;
            data[wptr + 3] = color;
            wptr += 4;
        }
    }
    drop(map);
    drm.dirty(&[ClipRect::new(0, 0, height, width)]).unwrap();
    let mut sigset = SigSet::empty();
    sigset.add(Signal::SIGTERM);
    sigset.wait().unwrap();
}

fn real_main(drm: &mut DrmBackend) {
    let (height, width) = drm.mode().size();
    let (db_width, db_height) = drm.fb_info().unwrap().size();
    let mut uinput = UInputHandle::new(OpenOptions::new().write(true).open("/dev/uinput").unwrap());
    let mut backlight = BacklightManager::new();
    let mut cfg_mgr = ConfigManager::new();
    let (mut cfg, mut layers) = cfg_mgr.load_config(width);
    let mut pixel_shift = PixelShiftManager::new();
    let mut last = Instant::now();
    let mut last_graph_sample = Instant::now();
    let mut fast_poll_until = Instant::now();

    // drop privileges to input and video group
    let groups = ["input", "video"];

    PrivDrop::default()
        .user("nobody")
        .group_list(&groups)
        .apply()
        .unwrap_or_else(|e| panic!("Failed to drop privileges: {}", e));

    let mut surface =
        ImageSurface::create(Format::ARgb32, db_width as i32, db_height as i32).unwrap();
    let mut active_layer = 0;
    let mut needs_complete_redraw = true;

    let mut input_tb = Libinput::new_with_udev(Interface);
    let mut input_main = Libinput::new_with_udev(Interface);
    input_tb.udev_assign_seat("seat-touchbar").unwrap();
    input_main.udev_assign_seat("seat0").unwrap();
    let udev_monitor = MonitorBuilder::new()
        .unwrap()
        .match_subsystem("power_supply")
        .unwrap()
        .listen()
        .unwrap();
    let epoll = Epoll::new(EpollCreateFlags::empty()).unwrap();
    epoll
        .add(input_main.as_fd(), EpollEvent::new(EpollFlags::EPOLLIN, 0))
        .unwrap();
    epoll
        .add(input_tb.as_fd(), EpollEvent::new(EpollFlags::EPOLLIN, 1))
        .unwrap();
    epoll
        .add(cfg_mgr.fd(), EpollEvent::new(EpollFlags::EPOLLIN, 2))
        .unwrap();
    epoll
        .add(&udev_monitor, EpollEvent::new(EpollFlags::EPOLLIN, 3))
        .unwrap();
    uinput.set_evbit(EventKind::Key).unwrap();
    for k in Key::iter() {
        uinput.set_keybit(k).unwrap();
    }
    let mut dev_name_c = [0 as c_char; 80];
    let dev_name = "Dynamic Function Row Virtual Input Device".as_bytes();
    for i in 0..dev_name.len() {
        dev_name_c[i] = dev_name[i] as c_char;
    }
    uinput
        .dev_setup(&uinput_setup {
            id: input_id {
                bustype: 0x19,
                vendor: 0x1209,
                product: 0x316E,
                version: 1,
            },
            ff_effects_max: 0,
            name: dev_name_c,
        })
        .unwrap();
    uinput.dev_create().unwrap();

    let mut digitizer: Option<InputDevice> = None;
    let mut touches = HashMap::<u32, (usize, usize)>::new();
    let mut last_redraw_ts = if layers[active_layer].faster_refresh {
        Local::now().second()
    } else {
        Local::now().minute()
    };
    loop {
        // The new layers know nothing of a button being touched, so let go of its
        // keys: they would stay pressed for good, and dictation would not end.
        let held: Vec<Vec<Key>> = touches
            .values()
            .map(|&(layer, btn)| layers[layer].buttons[btn].1.keys_down().to_vec())
            .collect();
        if cfg_mgr.update_config(&mut cfg, &mut layers, width) {
            for keys in &held {
                toggle_keys(&mut uinput, keys, 0);
            }
            touches = HashMap::<u32, (usize, usize)>::new();
            active_layer = 0;
            needs_complete_redraw = true;
        }
        if cfg_mgr.update_font(&mut cfg) {
            needs_complete_redraw = true;
        }

        let now = Local::now();
        let ms_left = if layers[active_layer].faster_refresh {
            (1000 - now.timestamp_subsec_millis() % 1000) as i32
        } else {
            ((60 - now.second()) * 1000) as i32
        };
        let mut next_timeout_ms = min(ms_left, TIMEOUT_MS);

        for &(layer, btn) in touches.values() {
            let button = &mut layers[layer].buttons[btn].1;
            if let Some(left) = button.update_hold(&mut uinput, Instant::now()) {
                next_timeout_ms = min(next_timeout_ms, left.as_millis() as i32 + 1);
            }
        }

        if layers.iter().any(|l| l.displays_graph) {
            let elapsed = last_graph_sample.elapsed().as_millis() as i32;
            if elapsed >= GRAPH_INTERVAL_MS {
                // sample every layer so the history has no gap after a layer switch
                for layer in layers.iter_mut() {
                    for button in &mut layer.buttons {
                        if let ButtonImage::Graph(graph) = &mut button.1.image {
                            graph.sample();
                            button.1.changed = true;
                        }
                    }
                }
                last_graph_sample = Instant::now();
                next_timeout_ms = min(next_timeout_ms, GRAPH_INTERVAL_MS);
            } else {
                next_timeout_ms = min(next_timeout_ms, GRAPH_INTERVAL_MS - elapsed);
            }
        }

        // sliders that show a level follow the real one
        for button in &mut layers[active_layer].buttons {
            if let ButtonImage::Slider(slider) = &mut button.1.image {
                if slider.refresh_level() {
                    button.1.changed = true;
                }
            }
        }
        if Instant::now() < fast_poll_until {
            next_timeout_ms = min(next_timeout_ms, SLIDER_FAST_POLL_MS);
        }

        if cfg.enable_pixel_shift {
            let (pixel_shift_needs_redraw, pixel_shift_next_timeout_ms) = pixel_shift.update();
            if pixel_shift_needs_redraw {
                needs_complete_redraw = true;
            }
            next_timeout_ms = min(next_timeout_ms, pixel_shift_next_timeout_ms);
        }

        let current_ts = if layers[active_layer].faster_refresh {
            Local::now().second()
        } else {
            Local::now().minute()
        };
        if layers[active_layer].displays_time && (current_ts != last_redraw_ts) {
            needs_complete_redraw = true;
            last_redraw_ts = current_ts;
        }
        if layers[active_layer].displays_battery {
            for button in &mut layers[active_layer].buttons {
                if let ButtonImage::Battery(..) = button.1.image {
                    button.1.changed = true;
                }
            }
        }

        if needs_complete_redraw || layers[active_layer].buttons.iter().any(|b| b.1.changed) {
            let shift = if cfg.enable_pixel_shift {
                pixel_shift.get()
            } else {
                (0.0, 0.0)
            };
            let clips = layers[active_layer].draw(
                &cfg,
                width as i32,
                height as i32,
                &surface,
                shift,
                needs_complete_redraw,
            );
            let data = surface.data().unwrap();
            drm.map().unwrap().as_mut()[..data.len()].copy_from_slice(&data);
            drm.dirty(&clips).unwrap();
            needs_complete_redraw = false;
        }

        match epoll.wait(
            &mut [EpollEvent::new(EpollFlags::EPOLLIN, 0)],
            next_timeout_ms as u16,
        ) {
            Err(Errno::EINTR) | Ok(_) => 0,
            e => e.unwrap(),
        };

        _ = udev_monitor.iter().last();

        input_tb.dispatch().unwrap();
        input_main.dispatch().unwrap();
        for event in &mut input_tb.clone().chain(input_main.clone()) {
            backlight.process_event(&event);
            match event {
                Event::Device(DeviceEvent::Added(evt)) => {
                    let dev = evt.device();
                    if dev.name().contains(" Touch Bar") {
                        digitizer = Some(dev);
                    }
                }
                Event::Keyboard(KeyboardEvent::Key(key)) => {
                    if [
                        Key::BrightnessUp,
                        Key::BrightnessDown,
                        Key::VolumeUp,
                        Key::VolumeDown,
                        Key::Mute,
                    ]
                    .iter()
                    .any(|k| key.key() == *k as u32)
                    {
                        // the desktop changes the level shortly after the key
                        fast_poll_until = Instant::now() + SLIDER_FAST_POLL_FOR;
                    }
                    if key.key() == Key::Fn as u32 {
                        if cfg.double_press_switch_layers > 0 && key.key_state() == KeyState::Pressed {
                            if last.elapsed() < Duration::from_millis(cfg.double_press_switch_layers.into()) {
                                layers.swap(0, 1);
                                // a touch stays with its button
                                for (layer, _) in touches.values_mut() {
                                    *layer = 1 - *layer;
                                }
                            }
                            last = Instant::now();
                        }
                        let new_layer = match key.key_state() {
                            KeyState::Pressed => 1,
                            KeyState::Released => 0,
                        };
                        if active_layer != new_layer {
                            active_layer = new_layer;
                            needs_complete_redraw = true;
                        }
                    }
                }
                Event::Touch(te) => {
                    if Some(te.device()) != digitizer {
                        continue;
                    }
                    // A dark bar ignores a new touch, but must see the end of one that
                    // began before it went dark: its keys are still pressed.
                    if backlight.current_bl() == 0 && matches!(te, TouchEvent::Down(_)) {
                        continue;
                    }
                    match te {
                        TouchEvent::Down(dn) => {
                            let x = dn.x_transformed(width as u32);
                            let y = dn.y_transformed(height as u32);
                            if let Some(btn) = layers[active_layer].hit(width, height, x, y, None) {
                                touches.insert(dn.seat_slot(), (active_layer, btn));
                                let button = &mut layers[active_layer].buttons[btn].1;
                                if let ButtonImage::Slider(slider) = &mut button.image {
                                    slider.touch_start(x);
                                }
                                button.touch_down(&mut uinput, Instant::now());
                            }
                        }
                        TouchEvent::Motion(mtn) => {
                            if !touches.contains_key(&mtn.seat_slot()) {
                                continue;
                            }

                            let x = mtn.x_transformed(width as u32);
                            let y = mtn.y_transformed(height as u32);
                            let (layer, btn) = *touches.get(&mtn.seat_slot()).unwrap();
                            let button = &mut layers[layer].buttons[btn].1;
                            if let ButtonImage::Slider(slider) = &mut button.image {
                                if slider.touch_x.is_none() {
                                    continue;
                                }
                                let steps = slider.touch_move(x);
                                let (down, up) = slider.kind.keys();
                                for _ in 0..steps.abs() {
                                    tap_key(&mut uinput, if steps > 0 { up } else { down });
                                }
                                button.changed = true;
                                continue;
                            }
                            let hit = layers[active_layer]
                                .hit(width, height, x, y, Some(btn))
                                .is_some();
                            layers[layer].buttons[btn].1.touch_move(&mut uinput, hit);
                        }
                        TouchEvent::Up(up) => {
                            let Some((layer, btn)) = touches.remove(&up.seat_slot()) else {
                                continue;
                            };
                            let (left, button_width) = layers[layer].button_bounds(width, btn);
                            let button = &mut layers[layer].buttons[btn].1;
                            if let ButtonImage::Slider(slider) = &mut button.image {
                                if let Some(up) = slider.touch_end(left + button_width / 2.0) {
                                    let (down_key, up_key) = slider.kind.keys();
                                    tap_key(&mut uinput, if up { up_key } else { down_key });
                                }
                                button.changed = true;
                            }
                            // still on the button when the finger lifts: a tap
                            if button.touch_up(&mut uinput, false) {
                                match &mut button.image {
                                    ButtonImage::Graph(graph) if graph.kind == GraphKind::Memory => {
                                        graph.show_absolute = !graph.show_absolute;
                                        button.changed = true;
                                    }
                                    ButtonImage::Battery(_, _, _, show_power) => {
                                        *show_power = !*show_power;
                                        button.changed = true;
                                    }
                                    _ => {}
                                }
                            }
                        }
                        TouchEvent::Cancel(cancel) => {
                            let Some((layer, btn)) = touches.remove(&cancel.seat_slot()) else {
                                continue;
                            };
                            let button = &mut layers[layer].buttons[btn].1;
                            if let ButtonImage::Slider(slider) = &mut button.image {
                                slider.touch_end(0.0);
                                button.changed = true;
                            }
                            button.touch_up(&mut uinput, true);
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        backlight.update_backlight(&cfg);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Layer {
        keys: Vec<ButtonConfig>,
    }

    fn slider() -> SliderState {
        SliderState {
            kind: SliderKind::Volume,
            low: Button::load_battery_image("volume_down", None::<&str>),
            high: Button::load_battery_image("volume_up", None::<&str>),
            level: None,
            muted: false,
            level_path: None,
            touch_x: None,
            anchor_x: 0.0,
            moved: false,
        }
    }

    #[test]
    fn slider_sends_one_step_per_12_px() {
        let mut s = slider();
        s.touch_start(500.0);
        assert_eq!(s.touch_move(505.0), 0); // not far enough yet
        assert_eq!(s.touch_move(513.0), 1);
        assert_eq!(s.touch_move(523.0), 0); // 23 px in total: still one step
        assert_eq!(s.touch_move(560.0), 4); // 60 px in total: five steps
        assert_eq!(s.touch_move(500.0), -5); // and all the way back
        // total travel of a slide to the right and back sends as many downs as ups
        assert_eq!(s.touch_end(500.0), None); // a slide is not a tap
    }

    #[test]
    fn slider_tap_is_one_step_by_half() {
        let mut s = slider();
        s.touch_start(480.0);
        assert_eq!(s.touch_move(483.0), 0); // a finger never rests perfectly still
        assert_eq!(s.touch_end(500.0), Some(false)); // left half: down
        s.touch_start(520.0);
        assert_eq!(s.touch_end(500.0), Some(true)); // right half: up
        assert_eq!(s.touch_end(500.0), None); // no touch, nothing to end
    }

    /// The key events `f` makes a button send, as (key, pressed)
    fn sent(name: &str, f: impl Fn(&mut Button, &mut UInputHandle<File>)) -> Vec<(u16, i32)> {
        let layer: Layer = toml::from_str(
            r#"Keys = [{ Text = "x", Action = ["LeftMeta", "Space"], HoldAction = "RightAlt" }]"#,
        )
        .unwrap();
        let mut layer = FunctionLayer::with_config(layer.keys);
        let path = std::env::temp_dir().join(format!("tiny-dfr-{}-{name}", std::process::id()));
        let mut uinput = UInputHandle::new(File::create(&path).unwrap());
        f(&mut layer.buttons[0].1, &mut uinput);
        let bytes = fs::read(&path).unwrap();
        fs::remove_file(&path).unwrap();
        let word = |e: &[u8], at: usize| u16::from_ne_bytes([e[at], e[at + 1]]);
        // struct input_event ends with type, code (u16) and value (i32)
        bytes
            .chunks(std::mem::size_of::<input_event>())
            .map(|e| &e[e.len() - 8..])
            .filter(|e| word(e, 0) == EventKind::Key as u16)
            .map(|e| (word(e, 2), i32::from_ne_bytes(e[4..8].try_into().unwrap())))
            .collect()
    }

    #[test]
    fn tap_and_hold() {
        let (meta, space, alt) = (Key::LeftMeta as u16, Key::Space as u16, Key::RightAlt as u16);
        let start = Instant::now();
        let ms = |n| start + Duration::from_millis(n);
        let tap = sent("tap", |b, u| {
            b.touch_down(u, start);
            assert!(b.update_hold(u, ms(100)).is_some());
            assert!(b.touch_up(u, false));
            assert!(!b.active);
        });
        assert_eq!(tap, [(meta, 1), (space, 1), (meta, 0), (space, 0)]);
        let hold = sent("hold", |b, u| {
            b.touch_down(u, start);
            assert!(b.update_hold(u, ms(401)).is_none());
            assert_eq!(b.keys_down(), [Key::RightAlt]);
            b.update_hold(u, ms(900)); // pressed once only
            b.touch_move(u, false); // drifting off does not end it
            assert!(!b.touch_up(u, false));
            assert!(b.keys_down().is_empty());
        });
        assert_eq!(hold, [(alt, 1), (alt, 0)]);
        let off = sent("off", |b, u| {
            b.touch_down(u, start);
            b.touch_move(u, false);
            b.touch_move(u, true);
            assert!(b.update_hold(u, ms(500)).is_none());
            assert!(!b.touch_up(u, false));
        });
        assert_eq!(off, []);
        let cancelled = sent("cancelled", |b, u| {
            b.touch_down(u, start);
            assert!(!b.touch_up(u, true));
        });
        assert_eq!(cancelled, []);
    }

    #[test]
    fn memory_formats() {
        assert_eq!(format_memory(5.2 * 1024.0 * 1024.0), "5.2 GB");
        assert_eq!(format_memory(12.4 * 1024.0 * 1024.0), "12 GB");
        assert_eq!(format_memory(800.0 * 1024.0), "800 MB");
    }

    #[test]
    fn power_formats() {
        assert_eq!(format_power(9.64), "9.6 W");
        assert_eq!(format_power(21.8), "22 W");
    }

    #[test]
    fn colors_parse() {
        assert_eq!(parse_color("#ff0000"), Some((1.0, 0.0, 0.0)));
        assert_eq!(parse_color("#0f0"), Some((0.0, 1.0, 0.0)));
        assert_eq!(parse_color("0000ff"), Some((0.0, 0.0, 1.0)));
        assert_eq!(parse_color("#12345"), None);
        assert_eq!(parse_color("red"), None);
        assert_eq!(parse_color("#ggg"), None);
    }

    /// Draws `keys` the way the Touch Bar shows them and saves a landscape PNG
    fn render_landscape(keys: &str, setup: impl Fn(&mut Button), path: &str) {
        let layer: Layer = toml::from_str(keys).unwrap();
        let mut layer = FunctionLayer::with_config(layer.keys);
        for (_, button) in layer.buttons.iter_mut() {
            setup(button);
        }
        let config = Config {
            show_button_outlines: true,
            enable_pixel_shift: false,
            font_source: Default::default(),
            font_face: config::load_font(&std::env::var("PREVIEW_FONT").unwrap_or(":bold".into())),
            adaptive_brightness: true,
            active_brightness: 128,
            double_press_switch_layers: 0,
            button_color: (0.2, 0.2, 0.2),
            button_active_color: (0.4, 0.4, 0.4),
            text_color: None,
        };
        let (width, height) = (2008, 60);
        // the Touch Bar's framebuffer is portrait; turn it for a picture
        let portrait = ImageSurface::create(Format::ARgb32, height, width).unwrap();
        layer.draw(&config, width, height, &portrait, (0.0, 0.0), true);
        let landscape = ImageSurface::create(Format::ARgb32, width, height).unwrap();
        let c = Context::new(&landscape).unwrap();
        c.translate(0.0, height as f64);
        c.rotate((-90.0f64).to_radians());
        c.set_source_surface(&portrait, 0.0, 0.0).unwrap();
        c.paint().unwrap();
        drop(c);
        let mut file = File::create(path).unwrap();
        landscape.write_to_png(&mut file).unwrap();
    }

    /// Screenshots for the README, in docs/. The battery and the brightness are this
    /// machine's at the time of the run, the graphs and the volume are made up.
    /// Run with: cargo test --release screenshots -- --ignored
    #[test]
    #[ignore]
    fn screenshots() {
        const KEYS: &str = r##"Keys = [
            { Text = "\ue900", Font = "omarchy", Action = ["LeftMeta", "Space"], HoldAction = "RightAlt" },
            { Slider = "brightness", Stretch = 3 },
            { Icon = "backlight_low",   Action = "IllumDown" },
            { Icon = "backlight_high",  Action = "IllumUp" },
            { Icon = "fast_rewind",     Action = "PreviousSong" },
            { Icon = "play_pause",      Action = "PlayPause" },
            { Icon = "fast_forward",    Action = "NextSong" },
            { Icon = "volume_off",      Action = "Mute" },
            { Slider = "volume",        Stretch = 3 },
            { Graph = "cpu",            Stretch = 2 },
            { Graph = "memory",         Stretch = 2 },
            { Battery = "both", Action = "Battery", Stretch = 2 },
            { Icon = "mic",             Action = "RightAlt" },
        ]"##;
        let fill = |graph: &mut GraphState| {
            graph.history.clear();
            let offset = if graph.kind == GraphKind::Cpu { 0.0 } else { 9.0 };
            for n in 0..GRAPH_HISTORY_LEN {
                let x = n as f64 + offset;
                let v = match graph.kind {
                    GraphKind::Cpu => 0.25 + 0.2 * (x / 4.0).sin() + 0.1 * (x / 1.3).sin(),
                    GraphKind::Memory => 0.62 + 0.04 * (x / 9.0).sin(),
                };
                graph.history.push_back(v);
            }
            graph.used_kib = Some(9.8 * 1024.0 * 1024.0);
        };
        std::fs::create_dir_all("docs").unwrap();
        render_landscape(
            KEYS,
            |button| match &mut button.image {
                ButtonImage::Graph(graph) => fill(graph),
                ButtonImage::Slider(slider) if slider.kind == SliderKind::Volume => {
                    slider.level = Some(0.45);
                }
                _ => {}
            },
            "docs/touchbar.png",
        );
        render_landscape(
            KEYS,
            |button| match &mut button.image {
                ButtonImage::Graph(graph) => {
                    fill(graph);
                    graph.show_absolute = true;
                }
                ButtonImage::Battery(_, _, _, show_power) => *show_power = true,
                ButtonImage::Slider(slider) if slider.kind == SliderKind::Volume => {
                    slider.level = Some(0.65);
                    // the volume slider spans about 1012-1300 in this layout
                    slider.touch_start(1200.0);
                    button.active = true;
                }
                _ => {}
            },
            "docs/touchbar-tapped.png",
        );
    }

    /// Draws a layer with every button type into target/preview.png (rotated like the
    /// Touch Bar's framebuffer) so that a change can be looked at without the hardware.
    #[test]
    fn render_preview() {
        let layer: Layer = toml::from_str(
            r##"Keys = [
                { Slider = "brightness", Stretch = 3 },
                { Icon = "backlight_low", Action = "IllumDown" },
                { Icon = "play_pause", Action = "PlayPause", Color = "#803030" },
                { Text = "\ue900", Font = "omarchy", Action = [ "LeftMeta", "Space" ] },
                { Icon = "mic", Action = "RightAlt" },
                { Text = "F1", Action = "F1" },
                { Slider = "volume", Stretch = 3, Color = "#40a0ff" },
                { Graph = "cpu", Stretch = 2 },
                { Graph = "memory", Stretch = 2, Color = "#ff9040" },
                { Stretch = 1 },
                { Time = "%H:%M", Action = "Time", Stretch = 2 },
            ]"##,
        )
        .unwrap();
        let mut layer = FunctionLayer::with_config(layer.keys);
        for (i, (_, button)) in layer.buttons.iter_mut().enumerate() {
            match &mut button.image {
                ButtonImage::Graph(graph) => {
                    if graph.kind == GraphKind::Memory {
                        graph.used_kib = Some(5.2 * 1024.0 * 1024.0);
                        graph.show_absolute = true;
                    }
                    graph.history.clear();
                    for n in 0..GRAPH_HISTORY_LEN {
                        let v = 0.5 + 0.4 * ((n + i * 7) as f64 / 5.0).sin();
                        graph.history.push_back(v);
                    }
                }
                ButtonImage::Slider(slider) => {
                    if slider.kind == SliderKind::Volume {
                        slider.touch_start(900.0);
                        slider.level = Some(0.5);
                        button.active = true;
                    } else {
                        slider.level = Some(0.6);
                    }
                }
                _ => {}
            }
        }
        let colors = std::env::var("PREVIEW_COLORS").is_ok();
        let config = Config {
            show_button_outlines: true,
            enable_pixel_shift: false,
            font_source: Default::default(),
            font_face: config::load_font(&std::env::var("PREVIEW_FONT").unwrap_or(":bold".into())),
            adaptive_brightness: true,
            active_brightness: 128,
            double_press_switch_layers: 0,
            button_color: if colors { parse_color("#1d2a44").unwrap() } else { (0.2, 0.2, 0.2) },
            button_active_color: if colors { parse_color("#35508a").unwrap() } else { (0.4, 0.4, 0.4) },
            text_color: if colors { parse_color("#ffd27f") } else { None },
        };
        let (width, height) = (2008, 60);
        let surface = ImageSurface::create(Format::ARgb32, height, width).unwrap();
        layer.draw(&config, width, height, &surface, (0.0, 0.0), true);
        let name = if colors { "target/preview-colors.png" } else { "target/preview.png" };
        let mut file = File::create(name).unwrap();
        surface.write_to_png(&mut file).unwrap();
    }
}
