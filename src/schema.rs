//! The configuration file's format, shared by the daemon and tiny-dfr-config.
use input_linux::Key;
use serde::{
    de::{self, Visitor},
    Deserialize, Deserializer,
};
use std::fmt;

pub type Rgb = (f64, f64, f64);


/// Parses "#rrggbb" or "#rgb". Anything else is reported and ignored.
pub fn parse_color(value: &str) -> Option<Rgb> {
    let hex = value.trim().trim_start_matches('#');
    let digits = match hex.len() {
        3 => hex.chars().flat_map(|ch| [ch, ch]).collect::<String>(),
        6 => hex.to_string(),
        _ => String::new(),
    };
    let parsed = u32::from_str_radix(&digits, 16).ok().filter(|_| digits.len() == 6);
    match parsed {
        Some(rgb) => Some((
            ((rgb >> 16) & 0xff) as f64 / 255.0,
            ((rgb >> 8) & 0xff) as f64 / 255.0,
            (rgb & 0xff) as f64 / 255.0,
        )),
        None => {
            println!("Invalid color {value:?}, expected #rrggbb or #rgb, ignoring it.");
            None
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ConfigProxy {
    pub media_layer_default: Option<bool>,
    pub show_button_outlines: Option<bool>,
    pub enable_pixel_shift: Option<bool>,
    pub font_template: Option<String>,
    pub system_font: Option<bool>,
    pub adaptive_brightness: Option<bool>,
    pub active_brightness: Option<u32>,
    pub double_press_switch_layers: Option<u32>,
    pub button_color: Option<String>,
    pub button_active_color: Option<String>,
    pub text_color: Option<String>,
    pub primary_layer_keys: Option<Vec<ButtonConfig>>,
    pub media_layer_keys: Option<Vec<ButtonConfig>>,
}

fn array_or_single<'de, D>(deserializer: D) -> Result<Vec<Key>, D::Error>
where
    D: Deserializer<'de>,
{
    struct ArrayOrSingle;

    impl<'de> Visitor<'de> for ArrayOrSingle {
        type Value = Vec<Key>;

        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("string or array of strings")
        }

        fn visit_str<E: de::Error>(self, value: &str) -> Result<Vec<Key>, E> {
            Ok(vec![Deserialize::deserialize(
                de::value::BorrowedStrDeserializer::new(value),
            )?])
        }

        fn visit_seq<A: de::SeqAccess<'de>>(self, seq: A) -> Result<Vec<Key>, A::Error> {
            Deserialize::deserialize(de::value::SeqAccessDeserializer::new(seq))
        }
    }

    deserializer.deserialize_any(ArrayOrSingle)
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ButtonConfig {
    #[serde(alias = "Svg")]
    pub icon: Option<String>,
    pub text: Option<String>,
    // fontconfig pattern for this button's Text, instead of FontTemplate
    pub font: Option<String>,
    pub theme: Option<String>,
    pub time: Option<String>,
    pub battery: Option<String>,
    pub graph: Option<String>,
    pub slider: Option<String>,
    pub color: Option<String>,
    pub locale: Option<String>,
    #[serde(deserialize_with = "array_or_single", default)]
    pub action: Vec<Key>,
    // sent instead of Action when the button is held
    #[serde(deserialize_with = "array_or_single", default)]
    pub hold_action: Vec<Key>,
    pub stretch: Option<usize>,
    pub icon_width: Option<i32>,
    pub icon_height: Option<i32>,
}
