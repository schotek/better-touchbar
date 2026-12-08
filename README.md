# Better Touchbar

A Touch Bar daemon for Linux on Macs. It is a fork of [tiny-dfr](https://github.com/AsahiLinux/tiny-dfr)
by the Asahi Linux contributors, with a few additions.

Better Touchbar is an independent project. It is not affiliated with or endorsed by Asahi Linux or the
tiny-dfr authors. Parts of it are written with the help of an AI assistant (Claude), so please report
problems with it here and not to tiny-dfr.

![The Touch Bar with brightness and volume sliders, media keys, CPU and memory graphs and the battery](docs/touchbar.png)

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
  a small helper in the session. Install `bin/tiny-dfr-volume` to `/usr/bin`, the files in
  `etc/tmpfiles.d` and `etc/systemd/user`, then run `systemctl --user enable --now tiny-dfr-volume`.
  It needs `wpctl` and `pactl` (PipeWire). Without it the slider works, it just shows no level.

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

- **Settings in Omarchy.** A bar icon with the everyday settings and a layout editor for the
  buttons, for the [Omarchy](https://omarchy.org) shell. See [omarchy/README.md](omarchy/README.md).
  It changes the configuration through `tiny-dfr-config`, a small helper that a settings UI of any
  desktop can use:

  ```sh
  tiny-dfr-config get                                  # the merged configuration, as JSON
  pkexec tiny-dfr-config set '{"MediaLayerDefault": true}'   # null removes a key
  ```

  `set` refuses anything the daemon could not load, and keeps the file's comments.

`cargo test` draws a bar with every button type into `target/preview.png`, to look at a change
without the hardware. `cargo test --release screenshots -- --ignored` redraws the pictures above in
`docs/` (graphs and volume are made up there; the battery and brightness are the machine's own).

Everything else works as in tiny-dfr. The program, the systemd service and the config paths keep the
`tiny-dfr` name (`/usr/bin/tiny-dfr`, `/etc/tiny-dfr/config.toml`), so this is a drop-in replacement
and an existing configuration keeps working.

## Building

```sh
cargo build --release
```

On Arch Linux (Asahi, Omarchy) [packaging/arch](packaging/arch/README.md) builds a package with
everything installed.

The binaries are `target/release/tiny-dfr` and `target/release/tiny-dfr-config`. The files in `etc/`
and `share/` go to `/etc` and `/usr/share`.

## Dependencies
cairo, libinput, freetype, fontconfig, librsvg 2.59 or later, uinput enabled in kernel config

## License

Better Touchbar is licensed under the MIT license, as included in the [LICENSE](LICENSE) file,
the same as tiny-dfr.

* Copyright The Asahi Linux Contributors (tiny-dfr)
* Copyright the Better Touchbar contributors (changes in this fork)

Please see the Git history for authorship information.

It embeds Google's [material-design-icons](https://github.com/google/material-design-icons)
which are licensed under [Apache License Version 2.0](LICENSE.material)
Some icons are derivatives of material-icons, with edits made by kekrby.
