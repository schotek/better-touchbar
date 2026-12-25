# Better Touchbar

A Touch Bar daemon for Linux on Macs. It is a fork of [tiny-dfr](https://github.com/AsahiLinux/tiny-dfr)
by the Asahi Linux contributors, with a few additions.

Better Touchbar is an independent project. It is not affiliated with or endorsed by Asahi Linux or the
tiny-dfr authors. Parts of it are written with the help of an AI assistant (Claude), so please report
problems with it here and not to tiny-dfr.

![The Touch Bar with the Omarchy menu, brightness and volume sliders, media keys, CPU and memory graphs, the battery and dictation](docs/touchbar.png)

After a tap on the memory graph and the battery, and with a finger on the volume slider:

![The same Touch Bar showing memory in use in GB, the power draw in watts, and the volume slider being dragged](docs/touchbar-tapped.png)

## What it adds to tiny-dfr

- **CPU and memory graphs.** A button that draws a usage history graph (one sample every 2 seconds,
  the last 2 minutes) with the current percentage on top. A tap on the memory graph switches
  between percent and the amount in use (`RAM 5.2 GB`):

  ```toml
  { Graph = "cpu",    Stretch = 2 },
  { Graph = "memory", Stretch = 2 },
  ```

- **Power draw on the battery button.** A tap on it switches between the charge and what the whole
  machine draws right now (`9.6 W`). On the charger that is the charger's input minus what goes
  into the battery. The battery button also no longer picks the battery of a connected mouse or
  keyboard.

  These numbers can differ from a desktop's battery widget, and both are right:

  - The **percentage** is the one the Mac's battery controller reports (the kernel's `capacity`),
    the same one macOS shows. UPower, and widgets built on it, work it out themselves as the energy
    left over the full capacity, which is often a point lower.
  - The **watts** are what the whole machine uses. A widget built on UPower shows the power going
    into or out of the battery instead. On battery the two are the same; on the charger the widget
    shows how fast the battery charges, and the Touch Bar shows what the Mac uses besides that.

- **Volume and brightness sliders.** Slide a finger along the button, or tap its left or right half
  for one step. A slider sends the ordinary volume or brightness keys (one press per 12 px of finger
  travel), so the desktop reacts as it does to the keys. Both show the current level:

  ```toml
  { Slider = "brightness", Stretch = 3 },
  { Slider = "volume",     Stretch = 3 },
  ```

  The daemon is a system service and cannot see a session's audio, so the volume level comes from
  a small helper in the session: `systemctl --user enable --now tiny-dfr-volume`. It needs `wpctl`
  and `pactl` (PipeWire). Without it the slider works, it just shows no level.

- **Colors.** `ButtonColor`, `ButtonActiveColor` and `TextColor` set the colors of the whole bar
  (`"#rrggbb"`); with `TextColor` set, icons are drawn in that color too. A single button can have
  its own with `Color`, which on a graph or a slider is the color of the graph or the slider:

  ```toml
  ButtonColor = "#1d2a44"
  TextColor = "#ffd27f"
  # ...
  { Icon = "play_pause", Action = "PlayPause", Color = "#803030" },
  { Graph = "memory", Stretch = 2, Color = "#ff9040" },
  ```

- **Tap and hold.** `HoldAction` gives a button a second key, sent after it has been held for 0.4 s and
  until the finger lifts. `Font` draws a button's `Text` in another font, such as an icon font. On
  Omarchy with its default key bindings, this one opens the menu with a tap and dictates while held:

  ```toml
  { Text = "\ue900", Font = "omarchy", Action = ["LeftMeta", "Space"], HoldAction = "RightAlt" },
  ```

- **The desktop's font.** With `SystemFont = true` the labels use the desktop's monospace font and
  follow its changes. A small helper in the session tells the daemon which one it is:
  `systemctl --user enable --now tiny-dfr-font.service tiny-dfr-font.path`. The font has to be
  installed for all users; with one from a home folder, `FontTemplate` stays in use.

- **Settings in Omarchy.** A bar icon with the everyday settings and a layout editor for the
  buttons, for the [Omarchy](https://omarchy.org) shell. See [omarchy/README.md](omarchy/README.md).

  <img src="docs/omarchy-card.png" alt="The Touch Bar card in the Omarchy bar: a picture of the Touch Bar, the default layer, switches for button backgrounds, brightness and pixel shift, the maximum brightness, the system font, colors from the theme, and buttons to edit the layout and restart" width="300"> <img src="docs/omarchy-editor.png" alt="The layout editor: the Touch Bar with the Omarchy menu button selected, a list of buttons to add, and the selected button's type, label, key, key when held, width and color" width="520">

  It changes the configuration through `tiny-dfr-config`, a small helper that a settings UI of any
  desktop can use (see [Configuring](#configuring)).

Everything else works as in tiny-dfr. The program, the systemd service and the config paths keep the
`tiny-dfr` name (`/usr/bin/tiny-dfr`, `/etc/tiny-dfr/config.toml`), so this is a drop-in replacement
and an existing configuration keeps working.

## Installing

It runs on Macs with a Touch Bar: Apple Silicon (M1, M2) under Asahi Linux, and Intel Macs with a T2
chip under a [T2 Linux](https://t2linux.org) kernel.

### Arch Linux (Asahi, Omarchy)

Download the package for your Mac from the
[latest release](https://github.com/schotek/better-touchbar/releases/latest) and install it:

| Mac | Package |
|-----|---------|
| Apple Silicon (Asahi) | `better-touchbar-<version>-aarch64.pkg.tar.*` |
| Intel with T2 | `better-touchbar-<version>-x86_64.pkg.tar.*` |

```sh
sudo pacman -U better-touchbar-*.pkg.tar.*
```

or build it from source:

```sh
git clone https://github.com/schotek/better-touchbar.git
cd better-touchbar/packaging/arch
makepkg -si
```

The package replaces `tiny-dfr`. udev starts the daemon when the Touch Bar appears, so reboot or run
`sudo systemctl start tiny-dfr.service`. Then, as your user:

```sh
systemctl --user enable --now tiny-dfr-volume.service   # volume level on the volume slider
better-touchbar-omarchy                                 # on Omarchy: Touch Bar settings in the bar
```

Coming from `tiny-dfr` installed by hand, see
[packaging/arch/README.md](packaging/arch/README.md#coming-from-a-manual-install) first; updating,
removing and what goes where are there too.

### Other distributions

Build it (needs Rust, and the libraries under [Dependencies](#dependencies)):

```sh
cargo build --release
```

and install the files where the package puts them:

| From | To |
|------|----|
| `target/release/tiny-dfr`, `target/release/tiny-dfr-config`, `bin/tiny-dfr-volume`, `bin/tiny-dfr-font` | `/usr/bin/` |
| `share/tiny-dfr/*` (icons, default configuration) | `/usr/share/tiny-dfr/` |
| `share/polkit-1/actions/*`, `share/polkit-1/rules.d/*` | `/usr/share/polkit-1/actions/`, `/usr/share/polkit-1/rules.d/` |
| `etc/systemd/system/*` | `/usr/lib/systemd/system/` |
| `etc/systemd/user/*` | `/usr/lib/systemd/user/` |
| `etc/udev/rules.d/*` | `/usr/lib/udev/rules.d/` |
| `etc/tmpfiles.d/tiny-dfr.conf` | `/usr/lib/tmpfiles.d/` |

then `sudo systemd-tmpfiles --create tiny-dfr.conf`, `sudo udevadm control --reload` and reboot.

## Configuring

`/usr/share/tiny-dfr/config.toml` holds the defaults and documents every key; do not edit it.
Copy the keys you want to change to `/etc/tiny-dfr/config.toml`, which wins over it, for example
with `sudoedit /etc/tiny-dfr/config.toml`. The daemon reloads the file when it is written to; an
editor that saves by replacing the file is not noticed, so restart the daemon after one. A configuration the daemon
cannot load (an icon that does not exist, a bad time format, an empty layer) makes it crash, so
check its log with `journalctl -u tiny-dfr` after an edit by hand.

`tiny-dfr-config` changes the file safely and is what the Omarchy settings use:

```sh
tiny-dfr-config get                                         # the merged configuration, as JSON
pkexec tiny-dfr-config set '{"MediaLayerDefault": true}'    # set keys; null removes one
pkexec tiny-dfr-config restart                              # restart tiny-dfr.service
```

`set` takes the keys of `config.toml` as JSON, refuses anything the daemon could not load and keeps
the rest of the file, comments included. Members of `wheel` may run it through `pkexec` without a
password; anyone else is asked for an administrator's.

## Development

```sh
cargo build --release
cargo test
```

`cargo test` draws a bar with every button type into `target/preview.png`, to look at a change
without the hardware. `cargo test --release screenshots -- --ignored` redraws the pictures above in
`docs/` (graphs and volume are made up there; the battery and brightness are the machine's own).
`omarchy/install.sh` installs this checkout over the system and copies the Omarchy plugin, see
[omarchy/README.md](omarchy/README.md#developing).

## Dependencies

cairo, libinput, freetype, fontconfig, librsvg 2.59 or later, systemd (libudev), polkit, and uinput
enabled in the kernel config. The volume level needs PipeWire (`wpctl`, `pactl`).

## License

Better Touchbar is licensed under the MIT license, as included in the [LICENSE](LICENSE) file,
the same as tiny-dfr.

* Copyright The Asahi Linux Contributors (tiny-dfr)
* Copyright the Better Touchbar contributors (changes in this fork)

Please see the Git history for authorship information.

It embeds Google's [material-design-icons](https://github.com/google/material-design-icons)
which are licensed under [Apache License Version 2.0](LICENSE.material)
Some icons are derivatives of material-icons, with edits made by kekrby.
