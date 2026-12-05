# Better Touchbar

A Touch Bar daemon for Linux on Macs. It is a fork of [tiny-dfr](https://github.com/AsahiLinux/tiny-dfr)
by the Asahi Linux contributors, with a few additions.

Better Touchbar is an independent project. It is not affiliated with or endorsed by Asahi Linux or the
tiny-dfr authors. Parts of it are written with the help of an AI assistant (Claude), so please report
problems with it here and not to tiny-dfr.

## What it adds to tiny-dfr

- **CPU and memory graphs.** A button that draws a usage history graph (one sample every 2 seconds,
  the last 2 minutes) with the current percentage on top:

  ```toml
  { Graph = "cpu",    Stretch = 2 },
  { Graph = "memory", Stretch = 2 },
  ```

Everything else works as in tiny-dfr. The program, the systemd service and the config paths keep the
`tiny-dfr` name (`/usr/bin/tiny-dfr`, `/etc/tiny-dfr/config.toml`), so this is a drop-in replacement
and an existing configuration keeps working.

## Building

```sh
cargo build --release
```

The binary is `target/release/tiny-dfr`. The files in `etc/` and `share/` go to `/etc` and `/usr/share`.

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
