<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/banner-dark.png">
    <img src="docs/banner-light.png" alt="PrintWrangler" width="537">
  </picture>
</h1>

<p align="center"><strong>Keep an eye on all your 3D printers at once.</strong></p>

PrintWrangler is a Linux desktop app that shows the camera from every Klipper
printer you own in one window, with each print's progress, time left and
temperatures on top. It works with any printer running Moonraker, so Mainsail
and Fluidd setups work, and so does the Snapmaker U1.

![PrintWrangler watching three printers, with one printer's console open](docs/screenshot.jpg)

## What it does

- **One window, every printer.** The cameras rearrange themselves to fit
  whatever shape the window is, from a tall monitor to a wide strip.
- **Print status at a glance:** progress, time left, layer, nozzle, bed and
  chamber temperatures, and the filament loaded (Happy Hare MMU gates, Snapmaker U1
  tools, or your Spoolman spool).
- **Zoom in** on any camera with the scroll wheel, and drag to look around.
- **Several cameras per printer.** Switch between them, or give a second
  camera a pane of its own.
- **Console.** See each printer's console, with errors highlighted.
- **Notifications** when a print finishes, pauses, fails or a printer drops
  off the network.
- **Finds printers for you** on your network.
- **Watch-only by default.** Sending G-code, and pausing, cancelling or
  emergency-stopping prints, can be turned on in Settings if you want them.

It runs on KDE Plasma, and on other Wayland desktops such as Niri and
Hyprland.

## Install

### Arch Linux, CachyOS and other Arch-based systems

```sh
git clone https://github.com/Aleblazer/printwrangler.git
cd printwrangler/packaging/arch
makepkg -si
```

That builds and installs PrintWrangler with its menu entry and icon.

Recommended extras:

- `gst-plugin-va` lets your graphics card decode the camera video, which
  keeps CPU use low. Without it, install `gst-libav` instead.
- `libnice` is needed for cameras that only offer WebRTC.

### Other distributions

PrintWrangler isn't packaged for other distributions yet. You can build it
yourself; see [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md).

## Getting started

1. Open **PrintWrangler** from your app menu.
2. Click **Add Printer…**. Printers on your network are listed, ready to
   add with one click. You can also type an address such as `voron.local`
   or `192.168.1.20`.
3. That's it. Cameras come from your printer's Moonraker settings, the same
   ones Mainsail or Fluidd use.

The toolbar appears when you move the mouse and hides again when it stops.

## Using it

| To… | Do this |
| --- | --- |
| Zoom in on a camera | Scroll over it, or pinch on a touchpad |
| Look around a zoomed camera | Drag it |
| Reset zoom, or switch between fit and crop | Double-click the camera |
| Switch to a printer's other camera | Click its thumbnail |
| Give a camera its own pane | Right-click the printer › **Own Pane** |
| See a printer's console | Click the terminal icon on its tile |
| Rotate or flip a camera | **Settings** › edit the printer |
| More options | Right-click a printer (or long-press it) |
| Full screen | F11 |
| Settings | Ctrl+, |

A red dot on the console icon means there are new errors you haven't seen.

PrintWrangler remembers your window size, and each camera's zoom and crop.

## Settings

Open **Settings** (Ctrl+,) to add, edit, reorder or remove printers, and to
choose:

- **Tiles:** whether to show the chamber temperature. It appears on printers
  with a sensor or heater named `chamber` or `enclosure` (or the Snapmaker
  U1's `cavity`).
- **Notifications:** which events show a desktop notification. Use **Send
  Test Notification** to check they're working.
- **Control:** whether you can send G-code from the console, and whether
  pause, resume, cancel and emergency stop are offered. Both are off until
  you turn them on. Cancel and emergency stop always ask first.

Editing a printer also lets you:

- set a different Moonraker or web port;
- use HTTPS, for printers behind a reverse proxy;
- enter an API key, if your Moonraker asks for one;
- hide cameras, or rotate and flip them.

Settings are saved in `~/.config/printwrangler/config.toml`. You can also edit
that file by hand:

```toml
[[printer]]
name = "Voron"
host = "192.168.1.20"
```

## Troubleshooting

- **A printer says it can't connect.** Check that you can open Mainsail or
  Fluidd for it in a browser, and that the address in PrintWrangler matches.
  Moonraker normally listens on port 7125.
- **A camera shows "no usable stream or snapshot".** Check the camera works
  in Mainsail or Fluidd. If it only offers WebRTC, install `libnice`.
- **Camera video uses a lot of CPU.** Install `gst-plugin-va` for hardware
  decoding.
- **No notifications.** Use **Send Test Notification** in Settings, and check
  that your desktop isn't in Do Not Disturb mode.

To see more detail, start it from a terminal with
`PRINTWRANGLER_DEBUG=1 printwrangler`.

## Contributing

Bug reports and pull requests are welcome on
[GitHub](https://github.com/Aleblazer/printwrangler/issues). See
[docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) for how it's built.

## License

MIT. See [LICENSE](LICENSE).
