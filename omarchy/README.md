# Touch Bar settings for Omarchy

A plugin for the [Omarchy](https://omarchy.org) shell: a Touch Bar icon in the bar whose card
changes the everyday settings at once and opens a layout editor for the buttons.

<img src="../docs/omarchy-card.png" alt="The Touch Bar card: a picture of the Touch Bar, the default layer, switches for button backgrounds, brightness and pixel shift, the maximum brightness, the system font, colors from the theme, and buttons to edit the layout and restart" width="300">

![The layout editor: the Touch Bar with the Omarchy menu button selected, a list of buttons to add, and the selected button's type, label, key, key when held, width and color](../docs/omarchy-editor.png)

## Install

With the Arch package (see [packaging/arch](../packaging/arch/README.md)), as your user:

```sh
better-touchbar-omarchy
```

It links the plugin from `/usr/share/better-touchbar/omarchy/schotek.touchbar` into
`~/.config/omarchy/plugins/schotek.touchbar`, puts the icon on the right of the bar and restarts the
shell when it replaces an older copy. Package upgrades reach the plugin through the link at the
next start of the shell (`omarchy-restart-shell`, or logging in again).

To move the icon: `omarchy bar move schotek.touchbar --section <left|center|right|…>`.
To take it out: `better-touchbar-omarchy --remove`.

The plugin needs `tiny-dfr-config` and the polkit files, which the package installs.

## Using it

**Card** (click the icon):

- a picture of the layer the Touch Bar shows without Fn
- *Default layer*: media keys or F1–F12 without Fn (`MediaLayerDefault`); Fn shows the other one.
  A right click on the bar icon switches it without opening the card.
- *Button backgrounds* (`ShowButtonOutlines`), *Follow screen brightness* (`AdaptiveBrightness`),
  *Pixel shift* (`EnablePixelShift`) and the maximum brightness (`ActiveBrightness`)
- *System font* (`SystemFont`): the labels use the desktop's font and follow its changes. The switch
  also turns the `tiny-dfr-font` user service on or off, which tells the daemon the font's name.
- *Colors from the theme*: see below
- *Edit layout…* opens the editor, *Restart* restarts `tiny-dfr.service`
- at the bottom, the version and a link to this project on GitHub

The icon turns to the bar's urgent colour when `tiny-dfr` is not running, and the card says so.

**Layout editor** (*Edit layout…*):

- *Media* / *F1–F12* chooses the layer to edit; the note on the right says which one shows without Fn
- click a button on the drawing to select it, then change its type, label, icon, the key it sends
  (one key, or a combination such as `LeftCtrl + LeftAlt + F1`), the key it sends when held
  (`HoldAction`), width and colour
- *Add after selected* adds a key, an icon with an action, a slider, a graph, the battery, the time
  or a spacer after the selected button. The last three are ready-made for Omarchy: its menu,
  dictation for as long as the button is held, and both on one button. They send Omarchy's default
  key bindings; if you changed those, change the button's keys too.
- *Double Fn switches layers* sets `DoublePressSwitchLayers`
- nothing changes until *Save*; *Revert* drops the changes, *Back* keeps them for later

Keys in the editor: ←/→ select, Ctrl+←/→ move, +/− width, Del remove, Ctrl+S save, Esc back.
Key names are those of
[input_linux::Key](https://docs.rs/input-linux/latest/input_linux/enum.Key.html), as in
`config.toml`.

Opening the editor from a keybinding, e.g. Super+Alt+T in `~/.config/hypr/bindings.lua`:

```lua
o.bind("SUPER + ALT + T", "Touch Bar layout", "omarchy-shell schotek.touchbar edit")
```

`omarchy-shell schotek.touchbar open | close | toggle | edit` are the plugin's commands.

**Colors from the theme.** With it on, the plugin writes `ButtonColor`, `ButtonActiveColor` and
`TextColor` from the Omarchy theme now and whenever the theme changes. The Touch Bar stays a dark
strip, so a light theme gives dark buttons with light text, and the accent marks a pressed button.
Turning it off removes the three keys again. A button's own `Color` stays as it is.

## How it works

The daemon runs as root and reads `/etc/tiny-dfr/config.toml`. The plugin never writes that file
itself: it runs `pkexec tiny-dfr-config set '<json>'`, which checks the whole result the way the
daemon loads it (a configuration the daemon cannot load would make it crash) and changes only the
keys it was given, comments included. The daemon sees the write and reloads, so nothing restarts.

`share/polkit-1` allows that for members of `wheel` in the active local session without a
password. Anyone else is asked for an administrator password. The plugin's own setting, whether
colours follow the theme, is kept with the bar in `~/.config/omarchy/shell.json`.

## Troubleshooting

- **"tiny-dfr-config is not installed"**: install the package (or `omarchy/install.sh`).
- **"Not allowed to change the Touch Bar settings"**: you are not in `wheel`, or the password
  dialog was dismissed. Check that `/usr/share/polkit-1/actions/cz.schotek.better-touchbar.policy`
  exists, and try `pkexec tiny-dfr-config set '{}'` in a terminal.
- **The icon is in the urgent colour**: `tiny-dfr` is not running. `journalctl -u tiny-dfr -b`
  says why; a configuration edited by hand that it cannot load is the usual reason.
- **The volume slider shows no level**: `systemctl --user enable --now tiny-dfr-volume.service`.
- **A changed plugin does not show**: `omarchy-restart-shell`.
- **The icon is not in the bar**: `omarchy bar put schotek.touchbar --section right`.

## Developing

```sh
omarchy/install.sh          # build, install this checkout with sudo, copy the plugin
omarchy/install.sh plugin   # only copy the plugin and restart the shell
```

The script copies the plugin rather than linking it, so each run brings the QML in this checkout
into the shell. `omarchy agent look plugin omarchy/schotek.touchbar` draws the bar icon and lists
QML errors; `omarchy plugin validate omarchy/schotek.touchbar` checks the manifest. The strings are
in `schotek.touchbar/i18n` (English and Czech; other languages fall back to English).
