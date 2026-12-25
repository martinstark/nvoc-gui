# nvoc-gui

Graphical interface for [nvoc](https://github.com/martinstark/nvoc), the NVIDIA GPU overclocking and undervolting utility for Linux.

Monitor clocks, temperature and power draw. Adjust core offset, memory offset, power limit and locked clocks. Save settings as profiles.

<img src="docs/screenshot.png" alt="nvoc-gui with controls, charts and messages" width="600">

## Requirements

- Linux, Wayland or X11 (X11 is untested)
- Blackwell GPU (GeForce RTX 50-series or RTX PRO Blackwell)
- nvidia-open 555+ driver
- nvoc 0.5.0+ at `/usr/bin/nvoc`. Not released yet: with 0.4.0 you get readings, but can't change settings
- polkit and a polkit agent

## Install

### From source

```bash
# Install dependencies (Arch Linux)
sudo pacman -S rustup pkgconf fontconfig freetype2 libxcb libxkbcommon libxkbcommon-x11 vulkan-icd-loader polkit adwaita-fonts

# Build and install
cargo build --release
sudo cp target/release/nvoc-gui /usr/local/bin/

# Optional: don't ask for the password again for 5 minutes
sudo cp packaging/io.github.martinstark.nvoc-gui.policy /usr/share/polkit-1/actions/
```

The optional policy lets nvoc-gui run any nvoc command as root during those 5 minutes, until you close it.

### Polkit agent

nvoc-gui runs as your user and changes settings through `pkexec /usr/bin/nvoc`, which needs a polkit agent to ask for your password. GNOME and KDE Plasma have one built in. On Sway and similar, install one such as `mate-polkit` and start it from your config:

```
exec /usr/lib/mate-polkit/polkit-mate-authentication-agent-1
```

## Usage

- **Edit** a slider or value. Unapplied settings are amber. Nothing reaches the GPU yet.
- **Preview** shows what nvoc would do. No password needed.
- **Apply** sends the unapplied settings.
- **Reset** restores the defaults and unlocks the clocks.
- **Profiles** are saved per GPU. Loading one only fills in the controls, press Apply to use it.
- **UI scale** is in the settings menu, top right, from 100% to 200%.

Profiles and settings are stored in `~/.config/nvoc-gui/`.

### Locked clocks

NVML can't read locked clocks back, so nvoc-gui shows what nvoc last applied. It is `n/a` after a reboot until nvoc sets them, and out of date if another tool changes them.

> **Warning:** A high core offset may only be stable with its clock lock. Changing the offset alone does not send the lock, and nvoc-gui tells you so. Set both, or save them as a profile.

## Limitations

- No fan control
- No XBAR/SYS offsets, use `nvoc --experimental`. Reset leaves them as they are
- Does not apply profiles on boot, use the [systemd service](https://github.com/martinstark/nvoc#apply-on-boot-systemd) from nvoc

## Development

```bash
cargo test

# Run against another nvoc (debug builds only)
NVOC_GUI_NVOC=~/dev/nvoc/target/debug/nvoc cargo run

# Run without touching the GPU, readings only
NVOC_GUI_NVOC=$PWD/tests/fixtures/nvoc-two NVOC_GUI_PKEXEC=/usr/bin/false cargo run
```

Apply and Reset change the real GPU in debug builds too.

## License

MIT. Icons from [Lucide](https://lucide.dev), see [their license](assets/icons/LICENSE).

Overclocking can crash your system or damage hardware. Use at your own risk. Not affiliated with NVIDIA.
