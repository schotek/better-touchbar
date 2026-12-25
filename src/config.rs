use crate::fonts::{FontConfig, Pattern};
use crate::{read_session_file, FunctionLayer};
use anyhow::{anyhow, Error};
use cairo::FontFace;
use freetype::Library as FtLibrary;
use input_linux::Key;
use nix::{
    errno::Errno,
    sys::inotify::{AddWatchFlags, InitFlags, Inotify, InotifyEvent, WatchDescriptor},
};
use std::{fs::read_to_string, os::fd::AsFd};

pub use crate::schema::{parse_color, ButtonConfig, Rgb};
use crate::schema::ConfigProxy;

const DEFAULT_BUTTON_COLOR: Rgb = (0.2, 0.2, 0.2);
const DEFAULT_BUTTON_ACTIVE_COLOR: Rgb = (0.4, 0.4, 0.4);

const USER_CFG_PATH: &str = "/etc/tiny-dfr/config.toml";

/// Written by the tiny-dfr-font helper in the user's session: the name of the
/// desktop's monospace font. The daemon cannot see the settings in a home folder.
const SESSION_DIR: &str = "/run/tiny-dfr";
const SYSTEM_FONT_PATH: &str = "/run/tiny-dfr/font";

/// Where the font of the labels comes from
#[derive(Default)]
pub struct FontSource {
    template: String,
    follow_system: bool,
    // what SYSTEM_FONT_PATH said when the font was loaded
    system: Option<String>,
}

fn read_system_font() -> Option<String> {
    let text = read_session_file(SYSTEM_FONT_PATH, 256)?;
    let name = text.trim();
    (!name.is_empty() && !name.chars().any(char::is_control)).then(|| name.to_string())
}

/// The bold style of the font called `family`, only if that very font is installed
fn load_family(family: &str) -> Result<FontFace, Error> {
    let mut pattern = String::new();
    for c in family.chars() {
        // these mean something in a fontconfig pattern
        if matches!(c, '\\' | '-' | ':' | ',') {
            pattern.push('\\');
        }
        pattern.push(c);
    }
    find_font(&(pattern + ":bold"), Some(family))
}

impl FontSource {
    fn load(&mut self) -> FontFace {
        self.system = if self.follow_system { read_system_font() } else { None };
        if let Some(name) = &self.system {
            match load_family(name) {
                Ok(face) => return face,
                Err(e) => eprintln!("System font: {e:#}"),
            }
        }
        try_load_font(&self.template).unwrap_or_else(|e| {
            eprintln!("FontTemplate: {e:#}");
            load_font(":bold")
        })
    }
}

pub struct Config {
    pub font_source: FontSource,
    pub show_button_outlines: bool,
    pub enable_pixel_shift: bool,
    pub font_face: FontFace,
    pub adaptive_brightness: bool,
    pub active_brightness: u32,
    pub double_press_switch_layers: u32,
    pub button_color: Rgb,
    pub button_active_color: Rgb,
    // None keeps white text and the icons' own colors
    pub text_color: Option<Rgb>,
}

pub(crate) fn load_font(name: &str) -> FontFace {
    try_load_font(name).expect("Unable to find specified font. If you are using the default config, make sure you have at least one font installed")
}

pub(crate) fn try_load_font(name: &str) -> Result<FontFace, Error> {
    find_font(name, None)
}

/// `family` is the one the font found must have
fn find_font(name: &str, family: Option<&str>) -> Result<FontFace, Error> {
    // the pattern becomes a C string, which cannot hold a NUL
    if name.contains('\0') {
        return Err(anyhow!("invalid font name {name:?}"));
    }
    let fontconfig = FontConfig::new();
    let mut pattern = Pattern::new(name);
    fontconfig.perform_substitutions(&mut pattern);
    let pat_match = fontconfig
        .match_pattern(&pattern)
        .map_err(|_| anyhow!("no font matches {name:?}"))?;
    if let Some(family) = family {
        if !pat_match.has_family(family) {
            return Err(anyhow!("{family:?} is not installed for all users"));
        }
    }
    let file_name = pat_match.get_file_name();
    let file_idx = pat_match.get_font_index();
    let ft_library = FtLibrary::init()?;
    let face = ft_library.new_face(file_name, file_idx)?;
    Ok(FontFace::create_from_ft(&face)?)
}

fn load_config(width: u16) -> (Config, [FunctionLayer; 2]) {
    let mut base =
        toml::from_str::<ConfigProxy>(&read_to_string("/usr/share/tiny-dfr/config.toml").unwrap())
            .unwrap();
    let user = read_to_string(USER_CFG_PATH)
        .map_err::<Error, _>(|e| e.into())
        .and_then(|r| Ok(toml::from_str::<ConfigProxy>(&r)?));
    if let Ok(user) = user {
        base.media_layer_default = user.media_layer_default.or(base.media_layer_default);
        base.show_button_outlines = user.show_button_outlines.or(base.show_button_outlines);
        base.enable_pixel_shift = user.enable_pixel_shift.or(base.enable_pixel_shift);
        base.font_template = user.font_template.or(base.font_template);
        base.system_font = user.system_font.or(base.system_font);
        base.adaptive_brightness = user.adaptive_brightness.or(base.adaptive_brightness);
        base.media_layer_keys = user.media_layer_keys.or(base.media_layer_keys);
        base.primary_layer_keys = user.primary_layer_keys.or(base.primary_layer_keys);
        base.active_brightness = user.active_brightness.or(base.active_brightness);
        base.double_press_switch_layers = user.double_press_switch_layers.or(base.double_press_switch_layers);
        base.button_color = user.button_color.or(base.button_color);
        base.button_active_color = user.button_active_color.or(base.button_active_color);
        base.text_color = user.text_color.or(base.text_color);
    };
    let mut media_layer_keys = base.media_layer_keys.unwrap();
    let mut primary_layer_keys = base.primary_layer_keys.unwrap();
    if width >= 2170 {
        for layer in [&mut media_layer_keys, &mut primary_layer_keys] {
            layer.insert(
                0,
                ButtonConfig {
                    icon: None,
                    text: Some("esc".into()),
                    font: None,
                    theme: None,
                    action: vec![Key::Esc],
                    hold_action: vec![],
                    stretch: None,
                    time: None,
                    locale: None,
                    battery: None,
                    graph: None,
                    slider: None,
                    color: None,
                    icon_width: None,
                    icon_height: None,
                },
            );
        }
    }
    let media_layer = FunctionLayer::with_config(media_layer_keys);
    let fkey_layer = FunctionLayer::with_config(primary_layer_keys);
    let layers = if base.media_layer_default.unwrap() {
        [media_layer, fkey_layer]
    } else {
        [fkey_layer, media_layer]
    };
    let mut font_source = FontSource {
        template: base.font_template.unwrap(),
        follow_system: base.system_font.unwrap_or(false),
        system: None,
    };
    let cfg = Config {
        show_button_outlines: base.show_button_outlines.unwrap(),
        enable_pixel_shift: base.enable_pixel_shift.unwrap(),
        adaptive_brightness: base.adaptive_brightness.unwrap(),
        font_face: font_source.load(),
        font_source,
        active_brightness: base.active_brightness.unwrap(),
        double_press_switch_layers: base.double_press_switch_layers.unwrap(),
        button_color: base
            .button_color
            .and_then(|c| parse_color(&c))
            .unwrap_or(DEFAULT_BUTTON_COLOR),
        button_active_color: base
            .button_active_color
            .and_then(|c| parse_color(&c))
            .unwrap_or(DEFAULT_BUTTON_ACTIVE_COLOR),
        text_color: base.text_color.and_then(|c| parse_color(&c)),
    };
    (cfg, layers)
}

pub struct ConfigManager {
    inotify_fd: Inotify,
    watch_desc: Option<WatchDescriptor>,
}

fn arm_inotify(inotify_fd: &Inotify) -> Option<WatchDescriptor> {
    // Only a write reloads: IN_CLOSE also fired when something merely read the
    // file, such as tiny-dfr-config showing the settings.
    let flags = AddWatchFlags::IN_MOVED_TO | AddWatchFlags::IN_CLOSE_WRITE | AddWatchFlags::IN_ONESHOT;
    match inotify_fd.add_watch(USER_CFG_PATH, flags) {
        Ok(wd) => Some(wd),
        Err(Errno::ENOENT) => None,
        e => Some(e.unwrap()),
    }
}

impl ConfigManager {
    pub fn new() -> ConfigManager {
        let inotify_fd = Inotify::init(InitFlags::IN_NONBLOCK).unwrap();
        let watch_desc = arm_inotify(&inotify_fd);
        // Only wakes the main loop, which then looks at what changed. Without the
        // directory (no tmpfiles.d entry) the loop still looks every few seconds.
        _ = inotify_fd.add_watch(SESSION_DIR, AddWatchFlags::IN_MOVED_TO);
        ConfigManager {
            inotify_fd,
            watch_desc,
        }
    }
    pub fn load_config(&self, width: u16) -> (Config, [FunctionLayer; 2]) {
        load_config(width)
    }
    pub fn update_config(
        &mut self,
        cfg: &mut Config,
        layers: &mut [FunctionLayer; 2],
        width: u16,
    ) -> bool {
        // read in any case, or the pending events would keep waking the loop
        let events = self.inotify_fd.read_events();
        if self.watch_desc.is_none() {
            self.watch_desc = arm_inotify(&self.inotify_fd);
            if self.watch_desc.is_none() {
                return false;
            }
            // the file has just appeared
            (*cfg, *layers) = load_config(width);
            return true;
        }
        match events {
            Err(Errno::EAGAIN) => false,
            r => self.handle_events(cfg, layers, width, r),
        }
    }
    /// Loads the desktop's font again when it has changed
    pub fn update_font(&self, cfg: &mut Config) -> bool {
        if !cfg.font_source.follow_system || read_system_font() == cfg.font_source.system {
            return false;
        }
        cfg.font_face = cfg.font_source.load();
        true
    }
    #[cold]
    fn handle_events(&mut self, cfg: &mut Config, layers: &mut [FunctionLayer; 2], width: u16, evts: Result<Vec<InotifyEvent>, Errno>) -> bool {
        let mut ret = false;
        for evt in evts.unwrap() {
            if Some(evt.wd) != self.watch_desc {
                continue;
            }
            let parts = load_config(width);
            *cfg = parts.0;
            *layers = parts.1;
            ret = true;
            self.watch_desc = arm_inotify(&self.inotify_fd);
        }
        ret
    }
    pub fn fd(&self) -> &impl AsFd {
        &self.inotify_fd
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_font_must_be_installed() {
        assert!(load_family("No Such Font: really-not, \\ here").is_err());
        // whatever fontconfig finds, asked for by its own name
        let fontconfig = FontConfig::new();
        let mut pattern = Pattern::new("monospace");
        fontconfig.perform_substitutions(&mut pattern);
        let found = fontconfig.match_pattern(&pattern).ok().unwrap();
        let family = found.family().unwrap();
        assert!(load_family(&family).is_ok(), "{family}");
    }

    #[test]
    fn unknown_template_falls_back() {
        let mut source = FontSource {
            template: "x\0y".into(),
            ..Default::default()
        };
        source.load();
    }
}
