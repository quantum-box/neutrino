#!/usr/bin/env python3
"""Draws the stickers for both apps: an SVG for Apple's, a vector drawable for Android's.

    pip install fonttools
    python3 stickers/draw.py MPLUSRounded1c-Black.ttf

The words are outlines of M PLUS Rounded 1c (SIL Open Font License), from
https://github.com/google/fonts/tree/main/ofl/mplusrounded1c . The font itself is only in the Android app, for a theme: Apple's devices have a round one of their own.
A new sticker also needs its line in Stickers.swift and Stickers.kt. An id never changes its meaning:
it is all that a message says.
"""
import json, math, pathlib, sys
from fontTools.misc.transform import Transform
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont

ROOT = pathlib.Path(__file__).resolve().parent.parent
SIZE = 240
LINE, FUR, BLUSH, INNER = "#5C4033", "#FFF3DC", "#FFB4A8", "#FFCFC4"
RED, PINK, BLUE, SKY, GREEN, GOLD, NAVY, WHITE = "#E5484D", "#F2709C", "#2F7FE0", "#8CCBF5", "#2E9E5B", "#FFC53D", "#3D4E8A", "#FFFFFF"


class Picture:
    def __init__(self, font):
        self.font, self.glyphs, self.names, self.parts = font, font.getGlyphSet(), font.getBestCmap(), []

    def add(self, draw, fill=None, stroke=None, width=0, move=Transform()):
        """`draw` gets a pen. Everything comes out as one path with absolute places."""
        pen = SVGPathPen(None, lambda v: f"{v:.1f}".rstrip("0").rstrip(".") if "." in f"{v:.1f}" else f"{v:.1f}")
        draw(TransformPen(pen, move))
        self.parts.append((pen.getCommands(), fill, stroke, width))

    def oval(self, x, y, rx, ry, fill=None, stroke=LINE, width=5, turn=0):
        k = 0.5523
        def draw(p):
            p.moveTo((rx, 0))
            p.curveTo((rx, k * ry), (k * rx, ry), (0, ry))
            p.curveTo((-k * rx, ry), (-rx, k * ry), (-rx, 0))
            p.curveTo((-rx, -k * ry), (-k * rx, -ry), (0, -ry))
            p.curveTo((k * rx, -ry), (rx, -k * ry), (rx, 0))
            p.closePath()
        self.add(draw, fill, stroke, width, Transform().translate(x, y).rotate(math.radians(turn)))

    def shape(self, points, fill=None, stroke=LINE, width=5, closed=True):
        """Points are (x, y), or three of them for a curve."""
        def draw(p):
            p.moveTo(points[0])
            for q in points[1:]:
                p.curveTo(*q) if isinstance(q[0], tuple) else p.lineTo(q)
            p.closePath() if closed else p.endPath()
        self.add(draw, fill, stroke, width)

    def line(self, *points, color=LINE, width=5):
        self.shape(list(points), None, color, width, closed=False)

    def heart(self, x, y, s, fill=PINK, stroke=None, width=0):
        at = lambda a, b: (x + a * s, y + b * s)
        self.shape([at(0, 1), (at(-1.5, 0), at(-1, -1.1), at(0, -0.4)), (at(1, -1.1), at(1.5, 0), at(0, 1))], fill, stroke, width)

    def star(self, x, y, r, fill=GOLD, spikes=5, deep=0.5):
        points = []
        for n in range(spikes * 2):
            a, d = math.pi * n / spikes - math.pi / 2, r if n % 2 == 0 else r * deep
            points.append((x + d * math.cos(a), y + d * math.sin(a)))
        self.shape(points, fill, fill, 3)

    def words(self, text, color, y=214, size=46, x=SIZE / 2):
        em = self.font["head"].unitsPerEm
        names = [self.names[ord(c)] for c in text]
        size = min(size, 222 / (sum(self.glyphs[n].width for n in names) / em))
        scale, at = size / em, x - sum(self.glyphs[n].width for n in names) * size / em / 2
        places = []
        for n in names:
            places.append((n, Transform(scale, 0, 0, -scale, at, y)))
            at += self.glyphs[n].width * scale
        # One path for each letter: Android takes no very long ones.
        for n, move in places: self.add(self.glyphs[n].draw, WHITE, WHITE, 11, move)
        for n, move in places: self.add(self.glyphs[n].draw, color, None, 0, move)

    # The cat

    def arm(self, x, y, turn): self.oval(x, y, 13, 22, FUR, turn=turn)

    def cat(self, eyes="open", mouth="smile", arms="down", tilt=0):
        # Open at the bottom, where the words are.
        body = [(80, 184), ((78, 150), (90, 136), (120, 136)), ((150, 136), (162, 150), (160, 184))]
        self.shape(body, FUR, None, 0)
        self.shape(body, closed=False)
        if arms == "up": self.arm(58, 126, -35); self.arm(182, 126, 35)
        for s in (-1, 1):
            self.shape([(120 + s * 60, 72), ((120 + s * 64, 44), (120 + s * 62, 28), (120 + s * 54, 22)), ((120 + s * 44, 22), (120 + s * 30, 34), (120 + s * 22, 44))], FUR)
            self.shape([(120 + s * 52, 56), (120 + s * 51, 36), (120 + s * 36, 46)], INNER, INNER, 4)
        self.shape([(120, 40), ((168, 40), (192, 66), (192, 96)), ((192, 132), (160, 148), (120, 148)), ((80, 148), (48, 132), (48, 96)), ((48, 66), (72, 40), (120, 40))], FUR)
        # The ears grow out of the head without a line.
        for s in (-1, 1): self.shape([(120 + s * 57, 71), (120 + s * 26, 48), (120 + s * 26, 60), (120 + s * 50, 78)], FUR, None, 0)
        for s in (-1, 1): self.oval(120 + s * 48, 112, 11, 7, BLUSH, None, 0)
        self.eyes(eyes)
        self.mouth(mouth)

    def eyes(self, how):
        for s in (-1, 1):
            x, y = 120 + s * 30, 96
            if how == "open":
                self.oval(x, y, 6.5, 8.5, LINE, None, 0)
                self.oval(x + 2, y - 3, 2.4, 2.8, WHITE, None, 0)
            elif how == "happy": self.line((x - 11, y + 3), ((x - 7, y - 9), (x + 7, y - 9), (x + 11, y + 3)), width=6)
            elif how == "asleep": self.line((x - 11, y - 2), ((x - 7, y + 8), (x + 7, y + 8), (x + 11, y - 2)), width=6)
            elif how == "tight": self.line((x - s * -8, y - 8), (x - s * 8, y), (x - s * -8, y + 8), width=6)
            elif how == "heart": self.heart(x, y, 14, RED)
            elif how == "wide":
                self.oval(x, y - 2, 13, 14, WHITE, width=5)
                self.oval(x, y - 2, 4, 4.5, LINE, None, 0)
            elif how == "sad":
                self.oval(x, y + 2, 6.5, 8, LINE, None, 0)
                self.oval(x + 2, y - 1, 2.4, 2.8, WHITE, None, 0)
                self.line((x + s * 12, y - 13), (x - s * 7, y - 20), width=5)
            elif how == "shiny":
                self.oval(x, y, 13, 15, LINE, None, 0)
                self.oval(x + 4, y - 5, 5, 5.5, WHITE, None, 0)
                self.oval(x - 4, y + 6, 3, 3, WHITE, None, 0)

    def mouth(self, how):
        self.shape([(115, 107), (125, 107), (120, 112)], LINE, LINE, 3)
        if how == "smile":
            self.line((108, 116), ((110, 123), (118, 123), (120, 115)), ((122, 123), (130, 123), (132, 116)), width=5)
        elif how == "laugh":
            self.shape([(102, 117), ((106, 119), (134, 119), (138, 117)), ((138, 142), (102, 142), (102, 117))], RED)
        elif how == "sad": self.line((108, 126), ((112, 116), (128, 116), (132, 126)), width=5)
        elif how == "o": self.oval(120, 125, 7, 9, RED)
        elif how == "wail": self.shape([(100, 134), ((100, 114), (140, 114), (140, 134)), ((132, 128), (108, 128), (100, 134))], RED)

    # Out

    def everything(self):
        """A white edge around it all, so that it can be seen on any background."""
        edge = [(d, WHITE if f else None, WHITE, w + 9) for d, f, _, w in self.parts]
        return edge + self.parts

    def svg(self):
        lines = [f'<path d="{d}" fill="{f or "none"}"' + (f' stroke="{s}" stroke-width="{w}" stroke-linecap="round" stroke-linejoin="round"' if s else "") + "/>" for d, f, s, w in self.everything()]
        return f'<svg xmlns="http://www.w3.org/2000/svg" width="{SIZE}" height="{SIZE}" viewBox="0 0 {SIZE} {SIZE}">\n' + "\n".join(lines) + "\n</svg>\n"

    def drawable(self):
        lines = [f'    <path android:pathData="{d}"' + (f' android:fillColor="{f}"' if f else "")
                 + (f' android:strokeColor="{s}" android:strokeWidth="{w}" android:strokeLineCap="round" android:strokeLineJoin="round"' if s else "") + " />" for d, f, s, w in self.everything()]
        return (f'<!-- Made by stickers/draw.py. -->\n<vector xmlns:android="http://schemas.android.com/apk/res/android" android:width="{SIZE}dp" android:height="{SIZE}dp"'
                f' android:viewportWidth="{SIZE}" android:viewportHeight="{SIZE}">\n' + "\n".join(lines) + "\n</vector>\n")


def confetti(p):
    for x, y, c in [(28, 40, RED), (52, 16, GOLD), (204, 34, SKY), (184, 12, GREEN), (218, 78, GOLD), (18, 84, SKY)]:
        p.shape([(x, y), (x + 9, y + 4), (x + 5, y + 13), (x - 4, y + 9)], c, c, 2)

def morning(p):
    for n in range(8):
        a = math.pi * n / 4
        p.line((202 + 25 * math.cos(a), 36 + 25 * math.sin(a)), (202 + 31 * math.cos(a), 36 + 31 * math.sin(a)), color="#FF9F1C", width=6)
    p.oval(202, 36, 16, 16, GOLD, "#FF9F1C")
    p.cat("open", "laugh"); p.arm(66, 152, 40); p.arm(174, 152, -40); p.words("おはよう", "#E8590C")

def night(p):
    p.shape([(206, 12), ((184, 18), (180, 48), (204, 58)), ((190, 62), (170, 52), (170, 34)), ((170, 18), (186, 8), (206, 12))], GOLD, GOLD, 3)
    p.cat("asleep", "smile")
    for x, y, s in [(30, 58, 13), (18, 32, 9)]: p.line((x - s / 2, y - s / 2), (x + s / 2, y - s / 2), (x - s / 2, y + s / 2), (x + s / 2, y + s / 2), color=NAVY)
    p.words("おやすみ", NAVY)

def thanks(p):
    p.heart(30, 46, 15); p.heart(212, 40, 18); p.heart(200, 82 - 66, 8)
    p.cat("happy", "smile"); p.arm(98, 160, 40); p.arm(142, 160, -40); p.words("ありがとう", PINK)

def sorry(p):
    p.cat("sad", "sad"); p.arm(98, 160, 40); p.arm(142, 160, -40)
    p.shape([(206, 44), ((222, 66), (214, 76), (206, 76)), ((198, 76), (190, 66), (206, 44))], SKY, BLUE, 4)
    p.words("ごめんね", BLUE)

def ok(p):
    p.cat("open", "smile"); p.arm(76, 160, 20)
    p.oval(188, 82, 13, 26, FUR, turn=-38)
    p.words("りょうかい", GREEN)

def good(p):
    p.star(30, 48, 16); p.star(208, 30, 12)
    p.cat("happy", "laugh"); p.arm(66, 152, 40)
    # A thumb up.
    p.shape([(190, 108), (190, 92), ((190, 82), (204, 82), (204, 94)), (204, 104), (216, 104), ((226, 104), (226, 134), (214, 134)), (190, 134), ((178, 134), (178, 108), (190, 108))], FUR)
    p.words("いいね！", "#E8590C")

def yay(p):
    confetti(p); p.cat("tight", "laugh", "up"); p.words("やったー！", RED)

def love(p):
    p.heart(28, 54, 12); p.heart(214, 46, 15)
    p.cat("heart", "smile"); p.arm(96, 162, 50); p.arm(144, 162, -50); p.heart(120, 158, 19, RED, LINE, 5); p.words("だいすき", RED)

def laugh(p):
    p.cat("happy", "laugh")
    for s in (-1, 1): p.oval(120 + s * 66, 90, 6, 9, SKY, BLUE, 4, turn=s * -40)
    p.arm(100, 162, 50); p.arm(140, 162, -50); p.words("あはは", "#E8590C")

def cry(p):
    p.cat("asleep", "wail")
    for s in (-1, 1): p.shape([(120 + s * 38, 104), ((120 + s * 40, 124), (120 + s * 42, 140), (120 + s * 44, 158)), (120 + s * 28, 158), ((120 + s * 27, 140), (120 + s * 25, 124), (120 + s * 23, 104))], SKY, BLUE, 4)
    p.words("うえーん", BLUE)

def wow(p):
    for a, b in [((30, 60), (14, 50)), ((44, 34), (34, 18)), ((210, 60), (226, 50)), ((196, 34), (206, 18))]: p.line(a, b, color=GOLD, width=8)
    p.cat("wide", "o"); p.arm(72, 142, 25); p.arm(168, 142, -25); p.words("えっ！？", "#7C3AED")

def tired(p):
    p.cat("happy", "smile"); p.arm(88, 160, 60); p.arm(152, 160, -60)
    p.shape([(101, 144), (139, 144), ((139, 178), (101, 178), (101, 144))], WHITE)
    p.oval(120, 145, 19, 5, GREEN)
    p.star(30, 50, 13, spikes=4, deep=0.4); p.star(212, 42, 16, spikes=4, deep=0.4)
    p.words("おつかれさま", GREEN)

def home(p):
    p.shape([(206, 14), (232, 38), (225, 38), (225, 62), (187, 62), (187, 38), (180, 38)], "#FF9F6B")
    p.shape([(201, 62), (201, 48), (211, 48), (211, 62)], WHITE, width=4)
    for y, x in [(104, 14), (124, 6), (144, 18)]: p.line((x, y), (x + 20, y), color=SKY, width=7)
    p.cat("open", "laugh"); p.arm(64, 146, 60); p.arm(174, 156, -30); p.words("かえるね", "#0B8A8F")

def congrats(p):
    confetti(p); p.cat("happy", "laugh", "up")
    p.shape([(120, 4), (144, 47), ((134, 53), (106, 53), (96, 47))], SKY)
    p.oval(120, 6, 7, 7, RED); p.oval(114, 38, 4, 4, WHITE, None, 0); p.oval(127, 31, 4, 4, WHITE, None, 0)
    p.words("おめでとう", PINK)

def please(p):
    p.star(28, 50, 13, spikes=4, deep=0.4); p.star(212, 42, 16, spikes=4, deep=0.4); p.star(200, 16, 8, spikes=4, deep=0.4)
    p.cat("shiny", "smile"); p.arm(108, 160, 16); p.arm(132, 160, -16); p.words("おねがい", "#7C3AED")

def wait(p):
    p.cat("open", "o"); p.arm(76, 160, 20)
    p.oval(192, 138, 20, 22, FUR); p.oval(192, 144, 8, 7, INNER, None, 0)
    for x, y in [(180, 131), (192, 127), (204, 131)]: p.oval(x, y, 3.6, 4.2, INNER, None, 0)
    for x in (192, 208, 224): p.oval(x, 30, 5, 5, NAVY, None, 0)
    p.words("まってね", NAVY)


ALL = [morning, night, thanks, sorry, ok, good, yay, love, laugh, cry, wow, tired, home, congrats, please, wait]

if __name__ == "__main__":
    if len(sys.argv) != 2: sys.exit(__doc__)
    font = TTFont(sys.argv[1])
    apple, android = ROOT / "apple/Musubi/Assets.xcassets/Stickers", ROOT / "android/app/src/main/res/drawable"
    apple.mkdir(exist_ok=True)
    info = {"author": "xcode", "version": 1}
    (apple / "Contents.json").write_text(json.dumps({"info": info, "properties": {"provides-namespace": True}}, indent=2) + "\n")
    for draw in ALL:
        name, picture = draw.__name__, Picture(font)
        draw(picture)
        folder = apple / f"{name}.imageset"
        folder.mkdir(exist_ok=True)
        (folder / f"{name}.svg").write_text(picture.svg())
        (folder / "Contents.json").write_text(json.dumps({"images": [{"filename": f"{name}.svg", "idiom": "universal"}], "info": info, "properties": {"preserves-vector-representation": True}}, indent=2) + "\n")
        (android / f"sticker_{name}.xml").write_text(picture.drawable())
