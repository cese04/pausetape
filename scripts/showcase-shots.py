#!/usr/bin/env python3
"""Screenshots with real albums, for posts and announcements (the website's stay made-up:
scripts/site-shots.py).

    python3 scripts/showcase-shots.py [run …]   ->  target/showcase-shots/<run>-<theme>/<shot>.png

The music is whatever is in /Users/Shared/Music (or PAUSETAPE_SHOWCASE_MUSIC): a folder outside
anyone's home, so the paths in the shots name nobody. Copy the albums there rather than pointing
at a real library; then, so that no red marks crowd the shots, give each album its cover inside
the songs and in a format the Echo Mini plays (FLAC or MP3). The card is the website's FAT32
image (made by site-shots.py), mounted as /Volumes/ECHO MINI and never written to; HOME is
target/showcase-shots/home, so the app's database and settings are its own.

RUNS names the albums played, one run per album; change them to what's in the folder. A window
1440 wide has room for the details panel (lyrics); 1240 leaves MusicBrainz's suggestions in the
library, shown once. Needs Pillow and the internet (MusicBrainz, LRCLIB); MusicBrainz answers
one request a second, so a run that shows "503" or "timeout" is worth taking again.
"""

import os
import subprocess
import sys
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
DEMO = ROOT / "target/showcase-shots"
IMAGE = ROOT / "target/site-demo/echo-mini.sparseimage"
MUSIC = Path(os.environ.get("PAUSETAPE_SHOWCASE_MUSIC", "/Users/Shared/Music"))
CARD = Path("/Volumes/ECHO MINI")

RUNS = {
    # A song in time with its lyrics, in the details panel; no album lookup to push them down.
    "porcupine": {"PAUSETAPE_SHOT_ARTIST": "Porcupine Tree", "PAUSETAPE_SHOT_ALBUM": "Fear", "PAUSETAPE_SHOT_TRACK": "3",
                  "PAUSETAPE_SHOT_LYRICS": "1", "PAUSETAPE_SHOT_NO_LOOKUP": "1", "PAUSETAPE_SHOT_FILTER": "porcupine"},
    # MusicBrainz's suggestions for the album.
    "genesis": {"PAUSETAPE_SHOT_ARTIST": "Genesis", "PAUSETAPE_SHOT_TRACK": "1", "PAUSETAPE_SHOT_FILTER": "genesis",
                "PAUSETAPE_SHOT_SIZE": "1240x900"},
    # The whole library, for the card's view.
    "deftones": {"PAUSETAPE_SHOT_ARTIST": "Deftones", "PAUSETAPE_SHOT_TRACK": "6"},
}


def run(*args, **kw):
    subprocess.run(args, check=True, **kw)


def shoot(name, settings, theme):
    shots = DEMO / f"ppm-{name}-{theme}"
    shots.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ, HOME=str(DEMO / "home"), PAUSETAPE_SHOT=str(shots), PAUSETAPE_SHOT_SOURCE=str(MUSIC),
               PAUSETAPE_SHOT_CARD=str(CARD), PAUSETAPE_SHOT_THEME=theme, PAUSETAPE_SHOT_QUIET="1")
    env.update({"PAUSETAPE_SHOT_SIZE": "1440x900", **settings})
    run(str(ROOT / "target/debug/pausetape"), env=env, timeout=600)
    out = DEMO / f"{name}-{theme}"
    out.mkdir(parents=True, exist_ok=True)
    for ppm in shots.glob("*.ppm"):
        Image.open(ppm).convert("RGB").save(out / f"{ppm.stem}.png", optimize=True)


if __name__ == "__main__":
    if not MUSIC.is_dir():
        sys.exit(f"no music in {MUSIC}: copy the albums there first")
    if not IMAGE.exists():
        sys.exit(f"no card image at {IMAGE}: python3 scripts/site-shots.py makes it")
    only = sys.argv[1:] or list(RUNS)
    run("cargo", "build", cwd=ROOT)
    (DEMO / "home").mkdir(parents=True, exist_ok=True)
    if not CARD.exists():
        run("hdiutil", "attach", "-quiet", "-nobrowse", "-mountpoint", str(CARD), str(IMAGE))
    try:
        for name in only:
            for theme in ("light", "dark"):
                shoot(name, RUNS[name], theme)
                print("done", name, theme, flush=True)
    finally:
        run("hdiutil", "detach", "-quiet", str(CARD))
    print(f"screenshots in {DEMO.relative_to(ROOT)}")
