.pragma library

// Pure helpers for the Touch Bar settings panel: what a button in the
// configuration is, how it reads in the preview, and the colours the Touch
// Bar takes from an Omarchy theme. No QML objects in here, so it is easy to
// reason about (and to test with node).

var KINDS = ["text", "icon", "slider", "graph", "battery", "time", "spacer"]

// Material Design glyphs of the Nerd Font the bar uses.
var KIND_ICON = {
  text: "\u{F0284}", icon: "\u{F0976}", slider: "\u{F057E}", graph: "\u{F012A}",
  battery: "\u{F0080}", time: "\u{F0150}", spacer: "\u{F1050}"
}

// Ready-made buttons for Omarchy, offered below the kinds. They send Omarchy's
// default key bindings, and are ordinary buttons once added. The menu's logo is
// a glyph of the font Omarchy installs.
var PRESETS = ["menu", "dictation", "both"]
var PRESET_ICON = { menu: "\u{F035C}", dictation: "\u{F036C}", both: "\u{F035C}" }

function newPreset(name) {
  switch (name) {
  case "menu": return { Text: "\u{E900}", Font: "omarchy", Action: ["LeftMeta", "Space"] }
  case "dictation": return { Icon: "mic", Action: "RightAlt" }
  case "both": return { Text: "\u{E900}", Font: "omarchy", Action: ["LeftMeta", "Space"], HoldAction: "RightAlt" }
  }
}

// The configuration key that makes a button of each kind.
var KIND_KEY = { text: "Text", icon: "Icon", slider: "Slider", graph: "Graph", battery: "Battery", time: "Time" }

function kindOf(button) {
  if (!button) return "spacer"
  if (button.Text !== undefined) return "text"
  if (button.Icon !== undefined || button.Svg !== undefined) return "icon"
  if (button.Slider !== undefined) return "slider"
  if (button.Graph !== undefined) return "graph"
  if (button.Battery !== undefined) return "battery"
  if (button.Time !== undefined) return "time"
  return "spacer"
}

function stretchOf(button) {
  var s = button && button.Stretch !== undefined ? Number(button.Stretch) : 1
  return isFinite(s) && s >= 1 ? Math.round(s) : 1
}

// The family of a button's own font, which is a fontconfig pattern.
function fontFamily(button) {
  return button && button.Font !== undefined ? String(button.Font).split(":")[0] : ""
}

function iconOf(button) {
  return button ? String(button.Icon !== undefined ? button.Icon : (button.Svg || "")) : ""
}

// Action and HoldAction are a key name or a list of them (a combination).
function actionText(button, key) {
  var action = button ? button[key || "Action"] : undefined
  if (action === undefined) return ""
  return Array.isArray(action) ? action.join(" + ") : String(action)
}

function parseAction(text) {
  var parts = String(text || "").split(/[+,]/).map(function(p) { return p.trim() }).filter(function(p) { return p !== "" })
  if (parts.length === 0) return undefined
  return parts.length === 1 ? parts[0] : parts
}

// A new button of a kind, as the palette adds it.
function newButton(kind) {
  switch (kind) {
  case "text": return { Text: "F1", Action: "F1" }
  case "icon": return { Icon: "play_pause", Action: "PlayPause" }
  case "slider": return { Slider: "volume", Stretch: 3 }
  case "graph": return { Graph: "cpu", Stretch: 2 }
  case "battery": return { Battery: "both", Action: "Battery", Stretch: 2 }
  case "time": return { Time: "24hr", Action: "Time", Stretch: 3 }
  default: return { Stretch: 1 }
  }
}

// Changing a button's kind keeps its width and colour, and nothing that
// belonged to the old kind.
function withKind(button, kind) {
  var next = newButton(kind)
  if (button && button.Stretch !== undefined) next.Stretch = button.Stretch
  if (button && button.Color !== undefined && kind !== "spacer") next.Color = button.Color
  return next
}

function clone(value) {
  return JSON.parse(JSON.stringify(value === undefined ? null : value))
}

// Key order does not matter in the configuration: tiny-dfr-config hands
// the tables back sorted, the editor builds them in its own order.
function canonical(value) {
  if (Array.isArray(value)) return value.map(canonical)
  if (value && typeof value === "object") {
    var out = {}
    Object.keys(value).sort().forEach(function(k) { out[k] = canonical(value[k]) })
    return out
  }
  return value
}

function same(a, b) {
  return JSON.stringify(canonical(a)) === JSON.stringify(canonical(b))
}

// A button's keys in the order a person writes them, for the file:
// what it is first, then what it does, then how it looks.
var KEY_ORDER = ["Text", "Font", "Icon", "Svg", "Theme", "Time", "Locale", "Battery", "Graph", "Slider", "Action", "HoldAction", "Stretch", "Color", "IconWidth", "IconHeight"]

function ordered(button) {
  var out = {}
  KEY_ORDER.forEach(function(k) { if (button[k] !== undefined) out[k] = button[k] })
  Object.keys(button).forEach(function(k) { if (out[k] === undefined) out[k] = button[k] })
  return out
}

// ---- Colours ----------------------------------------------------------

function channel(c) {
  return c <= 0.03928 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4)
}

function luminance(c) {
  return 0.2126 * channel(c.r) + 0.7152 * channel(c.g) + 0.0722 * channel(c.b)
}

function hex(c) {
  function two(v) {
    var s = Math.round(Math.max(0, Math.min(1, v)) * 255).toString(16)
    return s.length < 2 ? "0" + s : s
  }
  return "#" + two(c.r) + two(c.g) + two(c.b)
}

function mix(a, b, t) {
  return { r: a.r + (b.r - a.r) * t, g: a.g + (b.g - a.g) * t, b: a.b + (b.b - a.b) * t }
}

// The Touch Bar is a dark strip whatever the theme, so the theme's darker
// end is the bar, a step up from it the buttons, its lighter end the text,
// and its accent a pressed button. A light theme gives dark buttons with
// light text, as the screen's own dark surfaces do. Colours are {r, g, b}
// in 0..1, as QML colours are.
function themeColors(background, foreground, accent) {
  var darkFirst = luminance(background) <= luminance(foreground)
  var dark = darkFirst ? background : foreground
  var light = darkFirst ? foreground : background
  var button = mix(dark, light, 0.12)
  // An accent too close to the button colour would make a press invisible.
  var pressed = Math.abs(luminance(accent) - luminance(button)) < 0.05 ? mix(dark, light, 0.4) : accent
  return {
    ButtonColor: hex(button),
    ButtonActiveColor: hex(pressed),
    TextColor: hex(light)
  }
}

// The patch that makes the configuration's colours `colors`, or null when
// they already are.
function colorPatch(config, colors) {
  var patch = {}
  var changed = false
  for (var key in colors) {
    if (String(config[key] || "").toLowerCase() !== colors[key]) {
      patch[key] = colors[key]
      changed = true
    }
  }
  return changed ? patch : null
}

function validColor(text) {
  return /^#([0-9a-fA-F]{3}|[0-9a-fA-F]{6})$/.test(String(text || "").trim())
}
