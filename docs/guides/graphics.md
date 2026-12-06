# Pictures in Flaxative: sizes, formats and how to make them

This guide is for anyone who uploads a picture to a Fluxer server: your own avatar and banners,
a community's icon, banner, emoji and name banners, or an instance's name banners. For each kind
it gives the size, the formats, the limits, what part of the picture people actually see, and a
way to make one with free tools.

The numbers are a Fluxer server's **defaults**. An instance administrator can change the byte
limits (and switch some kinds on or off). When the client knows your instance's value, it uses
it. The [sources](#sources-for-the-numbers) at the end say where each number comes from.

## Contents

- [At a glance](#at-a-glance)
- [Tools](#tools)
- I want to make…
  - [a profile picture (avatar)](#a-profile-picture-avatar)
  - [a profile banner](#a-profile-banner)
  - [a name banner](#a-name-banner) (yours, a community's, or an instance's)
  - [a community icon](#a-community-icon)
  - [a community banner](#a-community-banner)
  - [an invite background (splash)](#an-invite-background-splash)
  - [a group chat icon](#a-group-chat-icon)
  - [a custom emoji](#a-custom-emoji)
  - [a sticker](#a-sticker)
  - [a role icon](#a-role-icon)
  - [a community tag badge](#a-community-tag-badge)
  - [a sound for the soundboard](#a-sound-for-the-soundboard-or-an-entrance-sound)
- [Things you cannot upload](#things-you-cannot-upload)
- [Recipes](#recipes): still pictures, animations, loops, converting a GIF or video, checking a file
- [When the upload is refused](#when-the-upload-is-refused)
- [Tips](#tips)

## At a glance

| Picture | Best size | Formats | Largest file | Animation | Who can set it |
|---|---|---|---|---|---|
| Avatar | 512 × 512 (square) | PNG, JPEG, WebP, GIF | 10 MB | GIF, APNG or WebP, if the instance allows it | you |
| Profile banner | 1200 × 420 (20:7) | PNG, JPEG, WebP, GIF | 10 MB | yes, if the instance allows banners | you, if the instance allows banners |
| Name banner | **640 × 128** (5:1) | PNG, JPEG, WebP, GIF | 8 MB (5 MB after conversion) | up to **8 s** and **150 frames** | you (personal), anyone with *Create expressions* (community), instance admins |
| Community icon | 512 × 512 (square) | PNG, JPEG, WebP, GIF | 10 MB | with the community's ANIMATED_ICON feature | *Manage community* |
| Community banner | 960 × 540 (16:9) | PNG, JPEG, WebP, GIF | 10 MB | with the ANIMATED_BANNER feature | *Manage community*, with the BANNER feature |
| Invite background | 1920 × 1080 (16:9) | PNG, JPEG, WebP | 10 MB | no | *Manage community*, with the INVITE_SPLASH feature (web app only) |
| Group chat icon | 512 × 512 (square) | PNG, JPEG, WebP | 10 MB | not in Flaxative | any member of the group |
| Custom emoji | 128 × 128 (square) | PNG, JPEG, WebP, GIF | 512 KB | yes | *Create expressions* (web app only) |
| Sticker | 320 × 320 (square) | PNG, JPEG, WebP, GIF | 512 KB | yes | *Create expressions* (web app only) |
| Role icon | 64 × 64 (32 to 1024) | PNG, JPEG, WebP | 256 KB | no | *Manage roles* (web app only) |
| Tag badge | an emoji | not a file | | shown still | *Manage community* |
| Soundboard sound | 0.1 to 30 s | MP3, OGG, M4A, WAV | 20 MB | | *Create expressions* |
| Entrance sound | 0.1 to 5.2 s | MP3, OGG, M4A, WAV | 1 MB | | you |

"MB" here means mebibytes (1 MB = 1,048,576 bytes), which is what the client and the server
count in. "Best size" is what looks sharp on every screen, including high-density ones. The
server takes other sizes too: for most kinds it keeps your picture as it is and the client cuts it
to the shape shown; **only name banners are resized by the server** (to exactly 640 × 128).

The server also accepts AVIF, HEIC, JPEG XL and SVG for avatars, icons, banners, emoji and
stickers. They work, but not every client shows them well; stick to PNG, JPEG, WebP and GIF.

## Tools

Everything here works with free software:

- **GIMP** or **Krita** for still pictures: crop, resize, paint, export.
- **ffmpeg** for animations: turn frames, a GIF or a video into an animated WebP, trim it, change
  its size and speed. Its WebP encoder is called `libwebp_anim`; check you have it with
  `ffmpeg -hide_banner -encoders | grep webp`.
- **Python 3** with **numpy** and **Pillow** (`pip install numpy pillow`) to draw animations with a
  few lines of code, and to check a file before you upload it:
  [`graphics/check_graphic.py`](graphics/check_graphic.py) prints a file's size, frames and length
  and says which limit, if any, it breaks.

```text
python3 check_graphic.py name-banner my-banner.webp
my-banner.webp: WEBP, 640x128, 224 KiB, 80 frames, 4.00 s
OK for name-banner
```

(Note that `ffprobe` cannot read animated WebP files; use the script to check them.)

---

## A profile picture (avatar)

| | |
|---|---|
| **Size** | square, 512 × 512 is plenty (at least 256 × 256) |
| **Formats** | PNG, JPEG, WebP; GIF, APNG or animated WebP to animate |
| **Largest file** | 10 MB (the instance's "avatar max size") |
| **Animation** | only if the instance allows animated avatars; no length limit, but keep it short |
| **Where** | Settings → Profile → *Change avatar* |

<img src="graphics/avatar-safe-area.svg" alt="A square picture with the circle that is shown; the corners are hidden and the status dot covers the lower right" width="300">

**What people see.** Your avatar is always drawn as a **circle**, from 16 px (replies) through
32 px (member list), 40 px (messages), 80 px (profile card) to 120 px (profile window). The
corners of your square are never shown, and the presence dot (online, idle…) sits over the lower
right. Keep the face or the subject in the middle and big: at 32 px, fine detail disappears.

When you pick a still picture, Flaxative opens *Crop avatar*: drag to place it in the circle,
scroll to zoom, then *Save avatar* (or *Skip cropping* to send it as it is). Animated pictures skip
this step and are sent as picked, so cut them square yourself.

**Make one.** In GIMP: *Image → Canvas Size* or the crop tool with *Fixed: Aspect ratio 1:1*, then
*Image → Scale Image* to 512 × 512, *File → Export As…* `avatar.png`. Or with ffmpeg, the square
from the middle of any picture:

```sh
ffmpeg -i photo.jpg -vf "crop='min(iw,ih)':'min(iw,ih)',scale=512:512" avatar.png
```

An animated avatar from a video, 4 seconds starting at 0:01, 15 frames a second:

```sh
ffmpeg -ss 1 -t 4 -i clip.mp4 -an \
  -vf "fps=15,crop='min(iw,ih)':'min(iw,ih)',scale=256:256" \
  -c:v libwebp_anim -q:v 80 -loop 0 avatar.webp
```

## A profile banner

| | |
|---|---|
| **Size** | 1200 × 420 (20:7); at least 600 × 210 |
| **Formats** | PNG, JPEG, WebP; GIF, APNG or animated WebP to animate |
| **Largest file** | 10 MB (the same limit as avatars) |
| **Animation** | yes, but banners as a whole need the instance's "animated banner" feature (see below) |
| **Where** | Settings → Profile → *Change banner* |

<img src="graphics/profile-banner-safe-area.svg" alt="A 20:7 banner with the avatar circle over its lower left corner" width="560">

**What people see.** The banner is the top of your profile card (300 × 105 px) and of your
profile window (up to 600 × 210 px), cut to fill that shape from the middle. Your avatar circle
sits over the **lower left**, overlapping the bottom edge. Nothing is dimmed or faded. Keep the
interesting part in the right two thirds, and do not put text near the edges, which may be cut.
When you have no banner, the card shows your accent colour instead.

**Who may.** A Fluxer server lets you set any banner, still or animated, only when the instance
grants the "animated banner" feature (`feature_animated_banner`). Without it the page says
*"Profile banners are not enabled on this instance."* and the server refuses with
*"Banners require Premium"*. On a self-hosted instance with default settings everyone has it.

**Make one.** In GIMP: *File → New* 1200 × 420, paint or paste, export. With ffmpeg, from any
picture, filling 20:7 and cutting the overflow from the middle:

```sh
ffmpeg -i photo.jpg -vf "scale=1200:420:force_original_aspect_ratio=increase,crop=1200:420" profile-banner.png
```

## A name banner

A name banner is the picture behind a member's row in a community's member list, with their
avatar, name and tag drawn over it. There are three kinds, all with the same format:

- **Personal**: your own, uploaded in the *Your banner* card (Settings → Profile → *Name style*,
  or a community's *Edit community profile*). The instance sets how many you may hold (1 by
  default).
- **Community**: uploaded by a member with *Create expressions* in Community settings →
  *Banners*; up to 20 per community by default. Members of that community can wear them.
- **Instance**: uploaded by the instance's administrators (up to 200), wearable by everyone.

| | |
|---|---|
| **Size** | **640 × 128** (5:1). Anything else is cut to 5:1 from the middle and resized to 640 × 128. At least 320 × 64. |
| **Formats** | PNG, JPEG, WebP, GIF. A still APNG is fine; an *animated* APNG is refused. |
| **Largest file** | 8 MB uploaded; **5 MB** once the server has converted it to WebP |
| **Animation** | yes, for everyone: at most **8 seconds** and **150 frames**. Longer is refused, never cut. |
| **Stored as** | WebP, quality 95, 640 × 128, looping forever |
| **Where** | Community settings → *Banners* → *Upload banner*; *Your banner* → *Upload banner…* |

<img src="graphics/name-banner-safe-area.svg" alt="A 640 by 128 banner: dimmed towards the left with the avatar and name over it, full strength right of x = 448, 12 px cut off top and bottom on a one-line row, 73 px cut off on the left on a three-line row" width="700">

**What people see.** The member list row is 248 px wide and 40 px tall (taller when the member
has a custom status or is playing a game). Flaxative draws your banner to fill the row, keeping
its right edge on the row's right edge:

- On a one-line row the whole width shows, and about **12 px are cut off at the top and the
  bottom** of your 640 × 128 picture.
- On a three-line row (status and game) the row is 56 px tall and about **73 px are cut off on the
  left**.
- The banner is **dimmed towards the left**: at the left edge it is mixed about 72 % with the
  list's background (78 % in the light theme), easing off to nothing at **70 % of the width**
  (x = 448 in your picture). Right of that it shows at full strength.
- The **avatar** (a 32 px circle) covers roughly x = 20 to 103 of your picture, and the **name**
  starts at about x = 130. Behind the name and the status line a soft shade (65 % in the dark
  theme, 70 % in light) keeps the text readable; it reaches a little past the end of the name and
  fades out over the next 200 or so pixels of your picture, so a long name shades more of it.
- The row has rounded corners (6 px at row size).
- An offline member's whole row, banner included, is drawn at 30 % opacity.
- An animated banner plays **only while the pointer is over the row** (and never with reduced
  motion on); otherwise its first frame shows. **Make the first frame a good still.**

In the *Banners* tab and the *Your banner* card the preview shows your picture cut to 5:1 from the
middle at 320 × 64, as members will see it.

**Make one.** The surest way is to draw at exactly 640 × 128, so nothing is cut where you do not
expect it. Put the strongest colour and the detail in the **right third**, keep the left half
calm and fairly dark (or light, for the light theme) so the name stays readable, and keep
anything important out of the top and bottom 12 px.

A still from any picture, keeping its right side (the side that shows best):

```sh
ffmpeg -i photo.jpg \
  -vf "scale=640:128:force_original_aspect_ratio=increase,crop=640:128:iw-640:(ih-128)/2" \
  -q:v 90 banner.webp
```

For an animated one, see [Converting a GIF or a video](#converting-a-gif-or-a-video) and
[Drawing a seamless loop with Python](#drawing-a-seamless-loop-with-python).

## A community icon

| | |
|---|---|
| **Size** | square, 512 × 512 (at least 256 × 256) |
| **Formats** | PNG, JPEG, WebP; GIF or APNG to animate |
| **Largest file** | 10 MB (the instance's "avatar max size") |
| **Animation** | only with the community's ANIMATED_ICON feature (new communities have it) |
| **Who** | *Manage community*; also when creating a community (still pictures only there) |
| **Where** | Community settings → *Overview* → *Upload icon*; *Create a community* → *Upload icon* |

**What people see.** In the community list on the left the icon is 44 px, a **circle**, which
becomes a rounded square (30 % corners) when the community is selected. Keep the
subject centred with some margin; the corners are cut. A still icon goes through *Crop community
icon* (round, like the avatar). Recipe: as for [an avatar](#a-profile-picture-avatar).

## A community banner

| | |
|---|---|
| **Size** | 16:9, 960 × 540 or larger (up to 2400 px wide is served) |
| **Formats** | PNG, JPEG, WebP; GIF or APNG to animate |
| **Largest file** | 10 MB |
| **Animation** | with the ANIMATED_BANNER feature |
| **Who** | *Manage community*, and the community needs the BANNER feature (new ones have it) |
| **Where** | Community settings → *Overview* → *Upload banner* |

<img src="graphics/community-banner-safe-area.svg" alt="A 16:9 banner shown 320 px wide; the top 40 px are shaded and the community name sits over the top 56 px" width="400">

**What people see.** At the top of the channel list, 320 px wide and 180 px tall (16:9), cut
from the **top centre** if your picture has another shape. The community's **name and menu
arrow are drawn over the top 56 px**, on a dark shade that fades out over the top 40 px. Keep text
and faces below that strip. Flaxative sends the banner as picked (there is no crop step yet); the
preview in *Overview* shows it at 240 × 135.

```sh
ffmpeg -i photo.jpg -vf "scale=960:540:force_original_aspect_ratio=increase,crop=960:540:(iw-960)/2:0" community-banner.jpg
```

(`crop=…:(iw-960)/2:0` keeps the top, as the client does.)

## An invite background (splash)

A still picture shown behind a community's invite. PNG, JPEG or WebP, **never animated**, up to
10 MB, 16:9 (1920 × 1080 is a good size). It needs the community's INVITE_SPLASH feature and
*Manage community*. Flaxative cannot upload one yet; use the web app.

## A group chat icon

Square, 512 × 512, PNG, JPEG or WebP, up to 10 MB. Any member of the group can change it from
the group's settings (*Change icon*); it opens *Crop group icon* like the avatar. Shown as a
circle. Flaxative takes still pictures only here (the server would take an animated one).

## A custom emoji

| | |
|---|---|
| **Size** | square, 128 × 128 (the server keeps 32 to 512 px sizes) |
| **Formats** | PNG, JPEG, WebP, GIF (and APNG) |
| **Largest file** | **512 KB** (the instance's "emoji max size") |
| **Animation** | yes, in any community; keep it short and light |
| **Who** | *Create expressions*; a community holds up to 500 |

Emoji are shown 20 to 24 px inside text and reactions, 40 px in the picker and 48 px when a
message is only emoji. They are **cut square** from the middle if they are not square. Use a
transparent background (PNG, WebP or GIF) and bold shapes: at 22 px, thin lines vanish.
Flaxative shows custom emoji but cannot upload them yet; use the web app.

```sh
# a still emoji from the middle of a picture
ffmpeg -i photo.png -vf "crop='min(iw,ih)':'min(iw,ih)',scale=128:128" emoji.png
# an animated one, 2 s at 15 frames a second, as WebP (much lighter than GIF)
ffmpeg -t 2 -i in.gif -vf "fps=15,crop='min(iw,ih)':'min(iw,ih)',scale=128:128" \
  -c:v libwebp_anim -q:v 75 -loop 0 emoji.webp
```

## A sticker

Square, 320 × 320 (the server serves 128 to 512 px), PNG, JPEG, WebP or GIF (APNG, AVIF and SVG
too; **no Lottie**), up to **512 KB**, animated or not. Shown at 160 × 160 in messages, cut square.
*Create expressions*; up to 500 per community. Upload in the web app for now.

## A role icon

A small picture after a member's name for a role. PNG, JPEG or WebP (AVIF too), **still only**,
up to **256 KB**, and **each side between 32 and 1024 px**: this is the one kind whose pixel size
the server checks. 64 × 64 or 128 × 128 square is right. Instead of a picture a role can have one
Unicode emoji. *Manage roles*; not on @everyone. Flaxative does not show or set role icons yet.

## A community tag badge

Not a file: the badge of a community's tag is **one of that community's custom emoji, or one
Unicode emoji**, chosen in Community settings → *Tag*. It is drawn small and **always still**,
even when the emoji is animated. To use your own picture, upload it as a custom emoji first.

## A sound for the soundboard, or an entrance sound

Not pictures, but uploaded the same way. Soundboard: MP3, OGG (Opus too), M4A or WAV, up to
**20 MB** and **0.1 to 30 seconds**; *Create expressions*; up to 200 per community. A sound's
"icon" is an emoji you pick (the community's or a Unicode one), not an upload. Entrance sound:
the same formats, up to **1 MB** and **5.2 seconds**. Flaxative opens a trimmer before each
upload, so a longer file can be cut down there.

```sh
# cut 29.5 s from 0:12 and make it a light Opus file (an Ogg file's length comes out a few
# milliseconds longer than asked, so stay a little under 30 s)
ffmpeg -ss 12 -t 29.5 -i song.mp3 -vn -c:a libopus -b:a 96k sound.ogg
```

## Things you cannot upload

- **Flag banners.** A flag behind your member row is not a picture file: the server stores only
  a country or region code, and every client draws and animates the flag itself.
- **Game pictures.** The small game icon and the square cover beside "Playing …" come from Steam,
  fetched and stored by the server (icons at most 64 × 64, covers 128 × 128).
- **Default avatars.** The coloured default avatars are built in.
- **A per-community avatar or profile banner.** The server supports them (when the instance turns
  on per-community profiles), but Flaxative cannot set them yet.

---

## Recipes

All commands below were run with ffmpeg 7 and Python 3 with Pillow and numpy; their outputs were
checked with `check_graphic.py`.

### Still pictures in GIMP or Krita

1. *File → New*, the exact size from the box above (for example 640 × 128).
2. Paint, or *File → Open as Layers* a photo and scale it (*Layer → Scale Layer*) and move it into
   place. For a name banner put the subject on the right.
3. Check the safe area: *Image → Guides → New Guide* at the positions given for the kind (for a
   name banner: horizontal at 12 and 116, vertical at 448).
4. *File → Export As…* and choose `.png` or `.webp`. In the WebP dialog a quality of 90 is plenty.

Krita: *File → New* with the size, paint, *File → Export* as PNG or WebP. Krita can also animate
(the *Animation* workspace) and export frames as a numbered PNG sequence, which the next recipe
turns into an animated WebP.

### From frames to an animated WebP

Number your frames `frames/000.png`, `frames/001.png`, … (every frame the same size), then:

```sh
ffmpeg -framerate 20 -i frames/%03d.png \
  -c:v libwebp_anim -lossless 0 -q:v 90 -compression_level 6 -loop 0 banner.webp
```

- `-framerate 20` is how fast it plays: 20 frames a second. For a name banner, frames ÷ rate must
  be at most 8 seconds and the frame count at most 150 (20 fps × 4 s = 80 frames is a good
  choice; 18 fps × 8 s = 144 is the most you can use at full length).
- `-q:v 90` is the quality (0 to 100). Use `-lossless 1` instead for flat colours and dark
  gradients, if the file stays under the limit.
- `-loop 0` loops forever.

### Converting a GIF or a video

A GIF or an MP4 to a **name banner**: at most 8 s, 18 frames a second (144 frames), filling
640 × 128 and cut from the middle:

```sh
ffmpeg -i in.gif -t 8 \
  -vf "fps=18,scale=640:128:force_original_aspect_ratio=increase,crop=640:128" \
  -c:v libwebp_anim -lossless 0 -q:v 75 -compression_level 6 -loop 0 banner.webp
```

From a video, starting at 0:02, keeping the right side of the picture and dropping the sound:

```sh
ffmpeg -ss 2 -t 8 -i clip.mp4 -an \
  -vf "fps=18,scale=640:128:force_original_aspect_ratio=increase,crop=640:128:iw-640:(ih-128)/2" \
  -c:v libwebp_anim -lossless 0 -q:v 75 -compression_level 6 -loop 0 banner.webp
```

What each part does:

- `-ss 2` start 2 seconds in; `-t 8` keep 8 seconds (**trimming to the limit**).
- `fps=18` resample to 18 frames a second (**keeping under 150 frames**: 8 × 18 = 144).
- `scale=…:force_original_aspect_ratio=increase` scale until the picture covers 640 × 128.
- `crop=640:128` cut 640 × 128 from the middle; `crop=640:128:iw-640:(ih-128)/2` from the right.

The same lines make other kinds; change the size (`512:512` and the square crop for an avatar,
`1200:420` for a profile banner) and the length.

**Too heavy?** A busy, noisy animation can be large. In testing, a noisy 8-second, 144-frame
banner came out at 5.4 MB when encoded at quality 95, which is what the server uses, so it would
be refused after conversion; the same clip at 12 frames a second and 6 seconds came out at 2.7
MB. In order of effect: fewer frames per second (`fps=12`), a shorter loop (`-t 4`), lower
quality (`-q:v 70`), less noise and fewer fine details in the picture.

### Drawing a seamless loop with Python

A loop "closes" when the last frame leads smoothly into the first. The trick: let time `t` run
from 0 to 1 over the loop (never reaching 1) and make everything that moves complete a **whole
number** of cycles in that time, `sin(2π (k t + …))` with `k` = 1, 2, −1… This draws a 4-second
name banner (save it as `make_loop.py`):

```python
import math, os
import numpy as np
from PIL import Image

W, H = 640, 128            # the stored size of a name banner
FPS, SECONDS = 20, 4       # 80 frames: well under 8 s and 150 frames
N = FPS * SECONDS
TAU = 2 * math.pi
yy, xx = np.mgrid[0:H, 0:W].astype(np.float32)
u, v = xx / (W - 1), yy / (H - 1)        # 0..1 left to right, top to bottom

def frame(t):
    # calm and dark on the left, where the name sits; bright on the right
    left, right = np.array([20, 16, 50]) / 255, np.array([255, 120, 60]) / 255
    img = left + (right - left) * (u ** 1.5)[..., None]
    # two ribbons of light: 1 and -2 whole cycles per loop, so the loop closes
    for k, y0, colour in ((1, 0.35, (120, 255, 230)), (-2, 0.70, (255, 200, 255))):
        centre = y0 + 0.12 * np.sin(TAU * (u * 1.8 + k * t))
        ribbon = np.exp(-((v - centre) / 0.08) ** 2) * np.clip(u * 1.5 - 0.3, 0, 1)
        img = img + (0.5 * ribbon)[..., None] * (np.array(colour) / 255)
    return Image.fromarray((np.clip(img, 0, 1) * 255).astype(np.uint8), "RGB")

os.makedirs("frames", exist_ok=True)
for i in range(N):
    frame(i / N).save(f"frames/{i:03d}.png")
frame(0.0).save("still.png")              # the first frame: what the row shows at rest
```

```sh
python3 make_loop.py
ffmpeg -framerate 20 -i frames/%03d.png -c:v libwebp_anim -lossless 0 -q:v 90 \
  -compression_level 6 -loop 0 banner.webp
python3 check_graphic.py name-banner banner.webp
```

This gives an 80-frame, 4-second, 640 × 128 WebP of about 230 KB. More ideas in the same style:
stars that twinkle a whole number of times per loop, a diagonal band of light that sweeps across
once per loop (wrapping around off the edges), particles that rise and fade in and out with
`sin(π × progress)` so nothing pops at the wrap. Drawing at twice the size and shrinking each
frame with `Image.resize((640, 128), Image.LANCZOS)` gives smoother edges.

### Checking a file before uploading

```sh
python3 check_graphic.py name-banner banner.webp
python3 check_graphic.py avatar me.gif
```

Kinds: `avatar`, `profile-banner`, `name-banner`, `community-icon`, `community-banner`,
`invite-splash`, `group-icon`, `emoji`, `sticker`, `role-icon`. It reads the file only, prints its
format, pixel size, weight, frames and length, warns when the shape will be cut, and says
`REFUSED:` with the reason for each limit the file breaks.

## When the upload is refused

| The message | What it means | What to do |
|---|---|---|
| *Avatar / Banner / Icon file is too large. Choose a file smaller than 10MB.* | The file is over the byte limit (Flaxative checks before sending). | Smaller size in pixels, fewer frames, lower quality, or JPEG/WebP instead of PNG. |
| *Banner file is too large. Choose a file smaller than 8MB.* (name banner) | Over the name banner upload limit. | As above. |
| *That image is invalid. Try another one.* / *Invalid image format* | Not a format this kind takes, or the file is damaged or misnamed (the server looks at the content, not the name). | Re-export as PNG, JPEG, WebP or GIF. For a name banner, an animated APNG is refused: use WebP or GIF. |
| *Animated avatars (GIF, APNG, WebP) are not available on this instance.* / *Animated avatars require Premium* | The instance does not allow animated avatars for you. | Upload a still picture. |
| *Profile banners are not enabled on this instance.* / *Banners require Premium* | The instance does not grant profile banners. | Ask the instance's administrator. |
| *Animated icons require the ANIMATED_ICON community feature.* (and banners: ANIMATED_BANNER) | The community lacks the feature. | Use a still picture or ask the instance's administrator. |
| *Animated icons are not supported when creating a new community. Use a static image.* | Creating a community takes still icons only (Flaxative also shows this for a file that is not a picture at all). | Use a still picture; you can change it to an animated one in *Overview* later. |
| *Animated name banners can have at most 150 frames and last at most 8 seconds* | Too long or too many frames. It is never cut for you. | Trim (`-t 8`) and lower the rate (`fps=18`). |
| *Name banner sources can have at most 8 megapixels per frame and 48 megapixels across all frames* | The source is huge (for example a 4K video's frames). | Scale it to 640 × 128 first. |
| *This name banner is too large after conversion. Try a shorter or simpler image* | After the server made it a 640 × 128 WebP at quality 95, it was over 5 MB. | Fewer frames per second, a shorter loop, less noise. |
| *Image width and height must each be between 32 and 1024 pixels* | Role icons only. | Resize to 64 × 64 or 128 × 128. |
| *Explicit content can't be sent* | The server's image filter flagged the picture. | Use another picture. |
| *You're doing that too often. Try again in a moment.* | Avatars, banners and name banners have rate limits (avatar and profile banner: 25 changes per 30 minutes). | Wait. |

## Tips

- **Loops that close.** Make every motion a whole number of cycles per loop; check the last frame
  against the first. Things that appear and disappear should fade (`sin(π × progress)`) rather
  than pop.
- **First frame.** Name banners, avatars and icons show their first frame when not animating, so
  make it a good picture on its own.
- **Name banners: detail on the right.** The left is dimmed and covered by the avatar and name;
  the right 30 % shows at full strength. A banner with nothing on the right reads as an empty
  grey row.
- **Contrast under text.** The client shades the area behind the name, but a calm, darker left
  half (in the dark theme) keeps the status and game lines readable too. Try your banner in both
  themes: the light theme dims towards white.
- **Keep the edges quiet.** Avatars and icons lose their corners; name banners lose 12 px top and
  bottom; community banners have the name over their top.
- **File weight.** WebP is usually far smaller than GIF for the same animation (in testing, a
  2-second 128 px emoji was 376 KB as GIF and 80 KB as WebP). Big flat areas compress well, noise
  and grain do not. Every viewer downloads your picture, so lighter is kinder.
- **Draw big, shrink once.** Drawing at 2× and resizing once at the end gives smoother edges than
  drawing at the final size.

## Sources for the numbers

Server: the Fluxer fork, `origin/main` at `76f585427`.

- Formats and per-kind byte defaults: `packages/constants/src/AssetFormatPolicy.ts:66-197`;
  format detection by content: `fluxer_api/src/api/infrastructure/ImageUploadValidation.ts:53-92`.
- Instance limits and their defaults: `packages/constants/src/LimitConfigMetadata.ts:18-78`,
  `packages/limits/src/LimitDefaults.ts:56-142`; banners, icons and splashes use the
  `avatar_max_size` key: `fluxer_api/src/api/infrastructure/EntityAssetService.ts:421-424`.
- Name banners: `packages/constants/src/CosmeticsConstants.ts:4-51` (8 MiB upload, 5 MiB stored,
  640 × 128, at least 320 × 64, 8 and 48 megapixels, 150 frames, 8 s);
  `fluxer_api/src/api/cosmetics/NameplateImageService.ts:60-69` (quality 95, short frame delays
  count as 100 ms), `:156-172` (animated APNG refused), `:278-297` (cover resize, centre crop).
- Profile banners need `feature_animated_banner`:
  `fluxer_api/src/api/user/services/UserAccountProfileService.ts:335-344`.
- Community banner and splash features:
  `fluxer_api/src/api/guild/services/data/GuildOperationsService.ts:127-144, 802-816`.
- Role icons 32 to 1024 px, 256 KiB: `AssetFormatPolicy.ts:157-164`, `EntityAssetService.ts:70-81`.
- Emoji and stickers 512 KiB: `LimitDefaults.ts:58, 117`.
- Sounds: `packages/constants/src/SoundboardConstants.ts:11-17`,
  `packages/constants/src/EntranceSoundConstants.ts:3-7`.
- Error texts: `fluxer_docs/src/content/docs/http-api/errors.md`.

Client (this repository):

- Name banner drawing: `crates/flaxative-ui/src/widgets/nameplate.rs:70-96` (dimming to 70 %, 72 %
  and 78 %, scrim 65 % and 70 %), `:177-199` (cover, anchored right);
  row size: `crates/flaxative-ui/src/screens/main/member_list.rs:87-101, 168-170, 355-366`.
- Name banner upload: `crates/flaxative-ui/src/screens/main/banner_upload.rs:40-60, 89-108`.
- Profile card and window: `crates/flaxative-ui/src/screens/main/profile_popout.rs:51-67`,
  `crates/flaxative-ui/src/screens/main/profile_modal/mod.rs:67-73`.
- Community banner: `crates/flaxative-ui/src/screens/main/sidebar.rs:104-109, 274-300`;
  community icon: `crates/flaxative-ui/src/theme/tokens.rs:678`,
  `crates/flaxative-ui/src/screens/main/guild_rail.rs:40`.
- Profile picture checks and messages: `crates/flaxative-core/src/profile_edit/images.rs`;
  community images: `crates/flaxative-core/src/admin/guild.rs:1201-1270`.
