"""Makes the README's pictures (docs/readme/*.webp) from the self-test's.

    python tools/readme_shots.py <folder with st-<theme> folders>

Run the self-test once per theme first, at 168 DPI (PONI_SELFTEST_DPI=168) so
the pictures stay sharp. Nothing of the desktop is in them: the self-test
draws its own ground, and the songs, messages and tasks are made up. Needs
Pillow.
"""
import glob
import os
import re
import sys

from PIL import Image, ImageDraw, ImageFilter

W = 1760
ROOT = sys.argv[1]
OUT = os.path.join(os.path.dirname(__file__), "..", "docs", "readme")


def shot(theme, state):
    """A state's picture by its name (the number before it may change), cut out by its
    "-alpha" companion, which holds how solid each pixel is as a grey."""
    found = [f for f in glob.glob(os.path.join(ROOT, f"st-{theme}", "*.png")) if re.fullmatch(rf"(\d+-)?{re.escape(state)}\.png", os.path.basename(f))]
    if len(found) != 1:
        raise SystemExit(f"{theme}/{state}: {found}")
    im = Image.open(found[0]).convert("RGBA")
    alpha = Image.open(found[0][:-4] + "-alpha.png").convert("L")
    # The picture has a margin of ground at its sides and bottom.
    solid = Image.new("L", im.size, 0)
    solid.paste(alpha, ((im.width - alpha.width) // 2, 0))
    # Smoke and Glass let the ground through, which the picture already has in
    # it: whole inside, soft only along the edge; shadows go.
    inside = solid.point(lambda a: min(255, max(0, a - 40) * 4))
    im.putalpha(inside)
    return im.crop(inside.getbbox())


def ground(w, h):
    """A calm dusk: a diagonal blend with two soft lights, no picture of anyone's."""
    small = Image.new("RGB", (64, 64))
    a, b, c = (44, 54, 92), (112, 92, 138), (206, 150, 128)
    for y in range(64):
        for x in range(64):
            t = (x * 0.45 + y * 0.8) / 79
            p, q, k = (a, b, t * 2) if t < 0.5 else (b, c, t * 2 - 1)
            small.putpixel((x, y), tuple(round(m + (n - m) * k) for m, n in zip(p, q)))
    return small.resize((w, h), Image.BICUBIC).filter(ImageFilter.GaussianBlur(12))


def put(base, im, x, y):
    """`im` with a soft shadow, its left top at (x, y)."""
    shadow = Image.new("RGBA", base.size, (0, 0, 0, 0))
    dark = Image.new("RGBA", im.size, (0, 0, 0, 255))
    dark.putalpha(im.getchannel("A").point(lambda a: a * 90 // 255))
    shadow.alpha_composite(dark, (x, y + 10)) if y + 10 + im.height <= base.height else None
    base.alpha_composite(shadow.filter(ImageFilter.GaussianBlur(18)))
    base.alpha_composite(im, (x, y))


def rounded(im, r=28):
    mask = Image.new("L", im.size, 0)
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, im.width - 1, im.height - 1), r, fill=255)
    im.putalpha(mask)
    return im


def fit(im, w, h):
    k = min(w / im.width, h / im.height, 1.0)
    return im if k == 1.0 else im.resize((round(im.width * k), round(im.height * k)), Image.LANCZOS)


# Themes whose island floats below the screen's top edge instead of hanging from it.
FLOATS = {"pill", "edge_light", "diorama"}


def grid(name, cells, cols, room, gap=20):
    """Little screens in a grid, an island at the top of each with `room` under it."""
    cw = (W - gap * (cols - 1)) // cols
    ims = [fit(shot(*cell), cw - 60, 4000) for cell in cells]
    rows = [range(i, min(i + cols, len(cells))) for i in range(0, len(cells), cols)]
    heights = [max(ims[i].height for i in row) + room for row in rows]
    sheet = Image.new("RGBA", (W, sum(heights) + gap * (len(rows) - 1)), (0, 0, 0, 0))
    y = 0
    for row, h in zip(rows, heights):
        # A last row with fewer stays centred.
        x = (W - len(row) * cw - (len(row) - 1) * gap) // 2
        for i in row:
            tile = ground(cw, h).convert("RGBA")
            put(tile, ims[i], (cw - ims[i].width) // 2, 18 if cells[i][0] in FLOATS else 0)
            sheet.alpha_composite(rounded(tile), (x, y))
            x += cw + gap
        y += h + gap
    save(name, sheet)


def save(name, im):
    path = os.path.join(OUT, name + ".webp")
    im.save(path, "WEBP", quality=88, method=6)
    print(name, im.size, os.path.getsize(path) // 1024, "KB")


def main():
    os.makedirs(OUT, exist_ok=True)
    only = sys.argv[2:]
    for name, args in SHEETS.items():
        if not only or name in only:
            grid(name, *args)


SHEETS = {
    # Indigo, Teal, a custom colour and one of the day's.
    "aurora": ([("aurora", n) for n in ("idle-clock", "aurora-teal", "aurora-custom", "aurora-daily")], 4, 60),
    "hero": ([("aurora", "page-media-karaoke")], 1, 130),
    "glance": (
        [
            ("aurora", "media-lyric"),
            ("aurora", "message-over-music"),
            ("aurora", "prayer-countdown"),
            ("aurora", "timer-activity"),
            ("aurora", "volume-hud"),
            ("aurora", "bluetooth-hud"),
        ],
        2,
        70,
    ),
    "pages": (
        [
            ("aurora", "page-today"),
            ("aurora", "page-clipboard-pictures"),
            ("aurora", "page-timer-idle"),
            ("aurora", "page-prayer"),
            ("aurora", "page-tasks"),
            ("aurora", "page-shelf"),
        ],
        2,
        60,
    ),
    "themes": ([(t, "media-lyric") for t in ("classic", "smoke", "glass", "pill", "diorama", "edge_light", "aurora")], 2, 80),
}

if __name__ == "__main__":
    main()
