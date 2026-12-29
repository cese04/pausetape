#!/usr/bin/env python3
"""Give ET Book real single guillemets.

    python3 scripts/fix-et-book-guillemets.py      (needs fontTools: pip install fonttools)

In ET Book as published, the glyphs that › and ‹ (U+203A, U+2039) map to are drawn as the
ligatures ﬄ and ﬃ, so "Settings › Music folder" showed "Settings ﬄ Music folder". This redraws
each from the larger chevron of » and «, moved to the double guillemet's left side bearing, with
the same right side bearing. Both bundled faces (roman and display italic) are fixed in place;
running it again gives the same files, since » and « are left as they are.
"""

from pathlib import Path

from fontTools.pens.recordingPen import RecordingPen
from fontTools.pens.transformPen import TransformPen
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib import TTFont

FONTS = Path(__file__).resolve().parent.parent / "assets/fonts"
FACES = ["et-book-roman-line-figures.ttf", "et-book-display-italic-old-style-figures.ttf"]
# single guillemet: the double one it's drawn from
PAIRS = {"guilsinglright": "guillemotright", "guilsinglleft": "guillemotleft"}


def contours(glyphset, name):
    """The glyph's outline, one list of pen operations per contour."""
    rec = RecordingPen()
    glyphset[name].draw(rec)
    out, cur = [], []
    for op in rec.value:
        cur.append(op)
        if op[0] in ("closePath", "endPath"):
            out.append(cur)
            cur = []
    return out


def xs(contour):
    return [p[0] for _, args in contour for p in args]


def ys(contour):
    return [p[1] for _, args in contour for p in args]


def fix(path):
    font = TTFont(path)
    glyphset, glyf, hmtx = font.getGlyphSet(), font["glyf"], font["hmtx"]
    for single, double in PAIRS.items():
        parts = contours(glyphset, double)
        assert len(parts) == 2, f"{path.name}: {double} has {len(parts)} contours, not 2"
        # The outer chevron is the taller one.
        chevron = max(parts, key=lambda c: max(ys(c)) - min(ys(c)))
        advance, lsb = hmtx[double]
        rsb = advance - max(max(xs(c)) for c in parts)
        shift = lsb - min(xs(chevron))
        pen = TTGlyphPen(None)
        tpen = TransformPen(pen, (1, 0, 0, 1, shift, 0))
        for op, args in chevron:
            getattr(tpen, op)(*args)
        glyph = pen.glyph()
        glyph.recalcBounds(glyf)
        glyf[single] = glyph
        hmtx[single] = (glyph.xMax + rsb, glyph.xMin)
        print(f"{path.name}: {single} ← one chevron of {double}, advance {glyph.xMax + rsb}")
    font.save(path)


if __name__ == "__main__":
    for face in FACES:
        fix(FONTS / face)
