# Touch Bar settings for Omarchy

A plugin for the [Omarchy](https://omarchy.org) shell: a Touch Bar icon in the bar whose card
changes the everyday settings at once and opens a layout editor for the buttons.

- **Card:** the default layer (media keys or F1–F12), button backgrounds, brightness following the
  screen, pixel shift, the maximum brightness, and colours that follow the Omarchy theme. A right
  click on the icon switches the default layer without opening anything. The icon turns to the
  urgent colour when `tiny-dfr` is not running. At the bottom: the version and a link to this
  project on GitHub.
- **Layout editor:** both layers drawn as the Touch Bar shows them. Pick a button to change its
  type, label, icon, key, width and colour; add buttons after the selected one, move or remove
  them. Keys: ←/→ select, Ctrl+←/→ move, +/− width, Del remove, Ctrl+S save, Esc back.
  `omarchy-shell schotek.touchbar edit` opens it directly, for a keybinding.

## How it works

The daemon runs as root and reads `/etc/tiny-dfr/config.toml`. The plugin never writes that file
itself: it runs `pkexec tiny-dfr-config set '<json>'`, which checks the whole result the way the
daemon loads it (a configuration the daemon cannot load would make it panic) and changes only the
keys it was given, comments included. The daemon sees the write and reloads, so nothing restarts.

`share/polkit-1` allows that for members of `wheel` in the active local session without a
password. Anyone else is asked for an administrator password.

With *Colors from the theme* on, the plugin writes `ButtonColor`, `ButtonActiveColor` and
`TextColor` from the Omarchy theme whenever it changes. The Touch Bar stays a dark strip, so a
light theme gives dark buttons with light text, and the accent marks a pressed button. Turning it
off removes the three keys again.

## Install

With the Arch package (see [packaging/arch](../packaging/arch/README.md)):

```sh
better-touchbar-omarchy
```

From this checkout, while working on it:

```sh
omarchy/install.sh
```

It builds the daemon and `tiny-dfr-config`, installs them to `/usr/bin` with the polkit files (with
sudo), restarts `tiny-dfr` and copies the plugin to `~/.config/omarchy/plugins/schotek.touchbar`,
putting it on the right of the bar. After changing the QML, `omarchy/install.sh plugin` copies only
the plugin and restarts the shell, which does not always pick up a changed plugin by itself.
