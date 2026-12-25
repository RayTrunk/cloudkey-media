# cloudkey-media

A TV interface for Linux TV boxes, written in Rust. It is meant for boxes such as the
[BuzzTV Essential E2](https://github.com/RayTrunk/cloudkey-linux-buzztvEssentialE2) and runs directly on the
console, without a desktop, a browser or Android.

**Status:** early. Live TV and YouTube are tested on the BuzzTV Essential E2, the X88 Pro 13, the
X88 PRO (S905W2) and the X96H.

![Home screen with clock, weather and the cards for live TV, YouTube, radio, news and weather](docs/images/home.png)

| Channel list | News |
| --- | --- |
| ![Channel list with groups](docs/images/channels.png) | ![An article](docs/images/news.png) |

## Set up from your phone

Typing with a remote control is tedious. Instead, choose "Set up from your phone" in the settings, scan the QR code on the
TV with your phone, and enter the rest there: your place for the weather, channel lists (M3U, by address or as a file
from the phone) and single TV and radio channels. It needs no app and no account, and also works from a PC.

| On the TV | On the phone |
| --- | --- |
| ![QR code and address on the TV](docs/images/setup-tv.png) | <img src="docs/images/setup-phone.png" alt="The page for setting up on the phone" width="300"> |

The box serves the page itself, only while that window is open and only under an address with a random code. It is not
encrypted, so use it in your own network only.

## Installation

On Debian 13 (arm64), from our [package repository](https://github.com/RayTrunk/cloudkey-apt), which also brings updates:

```sh
curl -fLO https://raytrunk.github.io/cloudkey-apt/cloudkey-archive-keyring.deb   # not needed if the box knows it
sudo apt install ./cloudkey-archive-keyring.deb
sudo apt update
sudo apt install cloudkey-media cloudkey-mpv
```

For YouTube, add the packages listed under [YouTube](#youtube). Then start it as shown below.

Without the repository, with the bundle built as described under [Building](#building):

```sh
tar -xf cloudkey-media-0.1.32-arm64.tar
sudo sh cloudkey-media-0.1.32/install.sh
```

This installs the package, ffmpeg and mpv with hardware decoding, the browser for YouTube (`--no-youtube` leaves it
out), and starts the TV interface now and at every boot. It runs as the user who called `sudo`; another one can be
given at the end. The video decoder itself is part of the kernel of the box.

To install only the package: `sudo apt install ./cloudkey-media_0.1.32_arm64.deb`. Then start it on the TV, with your
user name after the `@`. This also works over SSH:

```sh
sudo systemctl start cloudkey-media@NAME
sudo systemctl enable cloudkey-media@NAME    # at every start of the box
sudo systemctl stop cloudkey-media@NAME
```

It runs on console 7, away from the login on console 1, and is controlled with a keyboard connected to the box.
After logging in at the TV, `cloudkey-media` starts it there; the user then needs the groups `video` and `render`.
Messages are in `~/.cache/cloudkey-media/home.log` and `mpv.log`.

## Usage

```sh
cloudkey-media                 # home screen: arrow keys, Enter, Esc to leave
cloudkey-media tv              # list the TV channels
cloudkey-media tv arte         # play one
cloudkey-media radio
cloudkey-media radio swr3
```

While watching TV:

| Key | Action |
| --- | --- |
| Up, Down (or Page Up, Page Down) | next or previous channel; a banner shows its name |
| Enter (or Tab, Menu) | channel list, sorted by the groups of the playlist |
| in the list: arrow keys, Enter, Esc | choose a group and a channel, watch it, close the list |
| F9, F10, F8 | volume down, up, mute; also in the radio and YouTube |
| Space | pause |
| Esc, Home, `q` | back to the home screen |

Enter on the TV and radio cards opens all channels by groups, Enter there starts one.

The gear in the corner of the home screen opens the settings; so does Tab or the Menu key.

The interface is in English or German, to be switched in the settings under "Sprache / Language".

![The settings](docs/images/settings.png)

On boxes with separate sound cards for HDMI and the audio jack (AUX), such as the X88 Pro 13, the settings also choose
where the sound goes: HDMI, AUX or both. The choice is kept in `/etc/cloudkey/audio`.

An infrared remote control works as well, on all three boxes: OK is Enter, Back is Esc, Menu opens the channel list. The remote of the
X96 Max, which many boxes share, is known; others are taught in the settings, several can be used at once. The
protocols NEC, RC-5, RC-6, JVC, Sony, Sanyo and Sharp are supported. The learned codes are in
`~/.config/cloudkey-media-remote.conf`.

The start of a channel name is enough. If a stream does not open, the next one of the same channel is tried.

Requirements: `curl`, and mpv from the package `cloudkey-mpv` (hardware decoding) or any other mpv in `PATH`.

With a Mali-400 or Mali-450 GPU, the home screen and YouTube are shown in 720p, as these are too slow for more. Live TV
keeps the resolution of the TV.

## YouTube

The card opens the TV version of YouTube in the browser Cog; the Home key leads back. It needs these packages:

```sh
sudo apt install --no-install-recommends cog gstreamer1.0-{alsa,gl,plugins-bad,plugins-good}
```

Boxes without a hardware video decoder, such as the X88 PRO (S905W2), also need `gstreamer1.0-libav`. The video is then
decoded by all CPUs and limited to 720p.

YouTube makes this version for TVs and may stop showing it in Cog at any time.
Messages are in `~/.cache/cloudkey-media/youtube.log`.

## Channels

TV channels come from the list of [iptv-org](https://github.com/iptv-org/iptv), downloaded once a day. By default
only German public broadcasters are shown, and streams served by the broadcasters themselves are preferred over
third parties. Streams missing from that list are in [data/tv-de.m3u](data/tv-de.m3u), German radio stations
in [data/radio-de.m3u](data/radio-de.m3u). They are followed by the curated international stations of
[mikepierce/internet-radio-streams](https://github.com/mikepierce/internet-radio-streams), downloaded once a day. Some streams only work in Germany.

This project hosts no streams. If you add other channels, check that you are allowed to watch them.

## Settings

The easiest way is to [set up the box from your phone](#set-up-from-your-phone). The same and more can be written to a file:

Optional, in `~/.config/cloudkey-media.conf` or `/etc/cloudkey-media.conf`:

```ini
# en or de
language = de
# device from: mpv --audio-device=help
audio_device = alsa/default
# place for the weather: name, latitude and longitude
place = Berlin
location = 52.52, 13.41
# further channels by their id in the German iptv-org list, separated by commas
channels = RedBullTV.at
# lists (M3U, files or addresses) whose channels are all shown after the others; may be repeated
playlists = /home/NAME/other.m3u
radio_playlists = https://example.org/radio.m3u
# normally chosen automatically
hwdec = v4l2m2m-copy
mpv = /opt/cloudkey-media/bin/mpv
```

The forecast comes from [Open-Meteo](https://open-meteo.com/) (CC BY 4.0, free for non-commercial use). Only the
coordinates are sent there, and nothing is loaded without `location`.

The news come from the feeds of [tagesschau.de](https://www.tagesschau.de/), including the video "tagesschau in 100
Sekunden", or in English from [Deutsche Welle](https://www.dw.com/en/). They are meant for private use.

## Building

```sh
cargo build --release
cargo test
cargo run --example snapshot -- DIRECTORY   # pictures of the home screen
```

The Debian package for arm64 is built on a Debian 13 PC with `tools/build-deb.sh WORK_DIR`.
`tools/build-bundle.sh WORK_DIR MEDIA_ARCHIVE` packs it with `cloudkey-media-arm64.tar.gz` of the X96H project and
`tools/install.sh` into one file.

`--no-default-features` builds the command line only, without Slint.

## License

The source code is under the MIT license, see [LICENSE](LICENSE). The home screen uses [Slint](https://slint.dev/)
under the GPLv3, so binaries that contain it are covered by the GPLv3. The Debian package also
contains two V4L2 plugins of [GStreamer](https://gstreamer.freedesktop.org/) (LGPL 2.0 or later) with the changes in
[patches](patches), which keep YouTube from freezing, from crashing at a seek and from showing picture errors.
