# SPDX-License-Identifier: CC0-1.0
# Usage: python3 scripts/room.py out.png   (needs Pillow)
# A cluttered, colourful bedroom in a flat-colour, outlined illustration
# style: a busy test scene for lunascii. Seeded, so it is reproducible.
import random, math, sys
from PIL import Image, ImageDraw, ImageFilter
random.seed(7)
W, H = 1920, 1080
S = 2  # supersample
im = Image.new("RGB", (W*S, H*S), (40, 30, 60))
d = ImageDraw.Draw(im)
OL = (25, 18, 35)
def R(x0, y0, x1, y1, fill, ol=OL, w=4):
    d.rectangle([x0*S, y0*S, x1*S, y1*S], fill=fill, outline=ol, width=w*S if ol else 0)
def P(pts, fill, ol=OL, w=4):
    d.polygon([(x*S, y*S) for x, y in pts], fill=fill, outline=ol)
    if ol: d.line([(x*S, y*S) for x, y in pts + [pts[0]]], fill=ol, width=w*S)
def E(x0, y0, x1, y1, fill, ol=OL, w=4):
    d.ellipse([x0*S, y0*S, x1*S, y1*S], fill=fill, outline=ol, width=w*S if ol else 0)
def shade(c, k): return tuple(max(0, min(255, int(v*k))) for v in c)

# back wall with wallpaper stripes, floor
R(0, 0, W, 760, (238, 190, 160), None)
for x in range(0, W, 48): R(x, 0, x+20, 760, (226, 174, 150), None)
P([(0, 760), (W, 760), (W, H), (0, H)], (150, 96, 72), None)
for i in range(14): d.line([((i*160-200)*S, H*S), ((W/2+(i-7)*40)*S, 760*S)], fill=(128, 80, 60), width=3*S)
# window with sunset + city
R(1180, 70, 1720, 430, (255, 150, 110))
for i, c in enumerate([(255, 120, 120), (255, 150, 110), (255, 190, 120), (255, 225, 150)]):
    R(1184, 74+i*36, 1716, 74+(i+1)*36, c, None)
E(1380, 210, 1500, 330, (255, 240, 200), None)
x = 1184
while x < 1716:
    w = random.randint(30, 70); h = random.randint(60, 200)
    R(x, 426-h, min(x+w, 1716), 426, random.choice([(70, 60, 120), (90, 70, 140), (60, 50, 100)]), OL, 2)
    for wy in range(426-h+10, 420, 18):
        for wx in range(x+6, min(x+w, 1716)-8, 14):
            if random.random() < 0.5: R(wx, wy, wx+6, wy+8, (255, 230, 120), None)
    x += w + 4
R(1180, 70, 1720, 430, None); d.line([(1450*S, 70*S), (1450*S, 430*S)], fill=OL, width=8*S)
d.line([(1180*S, 250*S), (1720*S, 250*S)], fill=OL, width=8*S)
# curtains
for cx, sgn in [(1150, 1), (1750, -1)]:
    P([(cx-40, 50), (cx+40, 50), (cx+40+sgn*30, 470), (cx-40+sgn*30, 470)], (110, 170, 220))
    for k in range(4): d.line([((cx-30+k*20)*S, 60*S), ((cx-30+k*20+sgn*25)*S, 460*S)], fill=(80, 130, 190), width=3*S)
d.line([(1080*S, 50*S), (1820*S, 50*S)], fill=OL, width=10*S)
# string lights
for i in range(40):
    x = 40 + i*45; y = 40 + 25*math.sin(i*0.5)
    E(x-9, y-9, x+9, y+12, random.choice([(255, 90, 90), (255, 220, 80), (120, 230, 140), (120, 180, 255), (255, 140, 220)]), OL, 2)
d.line([((40+i*45)*S, (40+25*math.sin(i*0.5))*S) for i in range(40)], fill=OL, width=3*S)
# posters
for (x, y, w, h) in [(80, 110, 200, 280), (300, 150, 160, 200), (480, 100, 230, 160), (520, 290, 140, 180), (730, 130, 180, 240)]:
    base = random.choice([(250, 120, 170), (120, 200, 250), (250, 210, 90), (160, 120, 240), (90, 220, 180)])
    R(x, y, x+w, y+h, base)
    for k in range(5):
        c = random.choice([(255, 255, 255), (40, 30, 60), shade(base, 0.6), (255, 240, 120), (255, 90, 120)])
        kind = random.random()
        cx, cy = x + random.randint(15, w-40), y + random.randint(15, h-40)
        if kind < 0.4: E(cx, cy, cx+random.randint(20, 60), cy+random.randint(20, 60), c, OL, 2)
        elif kind < 0.8: R(cx, cy, min(x+w-8, cx+random.randint(20, 80)), min(y+h-8, cy+random.randint(8, 30)), c, OL, 2)
        else: P([(cx, cy+40), (cx+25, cy), (cx+50, cy+40)], c, OL, 2)
# bookshelf left
R(40, 420, 520, 900, (150, 100, 70))
for sy in range(440, 900, 115):
    R(55, sy, 505, sy+100, (110, 70, 50), OL, 3)
    x = 62
    while x < 495:
        w = random.randint(14, 34); h = random.randint(60, 96)
        c = random.choice([(230, 70, 90), (70, 150, 230), (250, 200, 70), (110, 200, 110), (180, 110, 220), (250, 140, 60), (240, 240, 230), (60, 60, 90)])
        if random.random() < 0.15 and x+60 < 495:
            P([(x, sy+98), (x+12, sy+98), (x+58, sy+98-h+20), (x+46, sy+98-h+20)], c, OL, 2); x += 60; continue
        R(x, sy+100-h, x+w, sy+98, c, OL, 2)
        d.line([(x*S, (sy+100-h+12)*S), ((x+w)*S, (sy+100-h+12)*S)], fill=shade(c, 0.6), width=3*S)
        x += w + 1
    if random.random() < 0.8:  # figurine
        fx = random.randint(80, 440); E(fx, sy+30, fx+26, sy+56, (255, 220, 190), OL, 2); P([(fx-4, sy+98), (fx+30, sy+98), (fx+13, sy+52)], random.choice([(255, 90, 140), (90, 160, 255)]), OL, 2)
# desk with monitor, keyboard, mugs, lamp, papers
R(600, 600, 1130, 640, (190, 130, 90)); R(620, 640, 650, 900, (150, 100, 70)); R(1080, 640, 1110, 900, (150, 100, 70))
R(700, 400, 1000, 580, (30, 30, 40)); R(712, 412, 988, 568, (60, 40, 110), None)
for i in range(18):
    R(720, 420+i*8, 720+random.randint(40, 250), 424+i*8, random.choice([(120, 230, 160), (250, 120, 200), (120, 200, 255), (255, 230, 120)]), None)
R(830, 580, 870, 600, (40, 40, 50)); R(780, 595, 920, 602, (40, 40, 50))
R(720, 604, 960, 620, (220, 220, 230))
for k in range(20): R(724+k*12, 607, 732+k*12, 616, (180, 180, 200), None)
E(980, 560, 1020, 600, (240, 120, 120)); E(1030, 570, 1060, 600, (120, 220, 200))
P([(1050, 600), (1070, 470), (1090, 470), (1080, 600)], (80, 80, 90)); P([(1030, 480), (1130, 480), (1110, 430), (1050, 430)], (255, 210, 90))
for k in range(5): P([(620+k*14, 598-k*3), (700+k*14, 598-k*3), (705+k*14, 590-k*3), (625+k*14, 590-k*3)], random.choice([(250, 250, 240), (255, 240, 200)]), OL, 2)
# plants
for (px, py, s) in [(1150, 760, 1.0), (560, 520, 0.6), (1760, 640, 1.2)]:
    R(px-40*s, py, px+40*s, py+80*s, (210, 110, 80))
    for k in range(14):
        a = -math.pi/2 + random.uniform(-1.3, 1.3); l = random.uniform(60, 140)*s
        x1, y1 = px + math.cos(a)*l, py + math.sin(a)*l
        P([(px, py), (x1-12*s, y1), (x1+12*s, y1)], random.choice([(70, 170, 90), (100, 200, 110), (50, 140, 80)]), OL, 2)
# bed with patterned blanket and pillows, plushies
R(1250, 650, 1900, 760, (240, 240, 245)); P([(1200, 760), (1920, 760), (1920, 1000), (1150, 1000)], (120, 120, 220))
for yy in range(770, 1000, 36):
    for xx in range(1160, 1920, 36):
        if (xx//36 + yy//36) % 2 == 0: E(xx+6, yy+6, xx+26, yy+26, (255, 200, 90), OL, 2)
        else: R(xx+10, yy+10, xx+22, yy+22, (250, 120, 170), OL, 2)
E(1270, 600, 1450, 700, (255, 180, 200)); E(1460, 610, 1640, 700, (180, 220, 255))
E(1680, 560, 1820, 690, (240, 200, 140)); E(1690, 520, 1730, 570, (240, 200, 140)); E(1770, 520, 1810, 570, (240, 200, 140))
E(1720, 600, 1735, 615, OL, None); E(1765, 600, 1780, 615, OL, None)
# rug + scattered stuff on the floor
E(300, 920, 1100, 1070, (90, 200, 200))
for k in range(6): E(340+k*20, 935+k*8, 1060-k*20, 1055-k*8, None, (60, 160, 170) if k % 2 else (250, 240, 200), 4)
for k in range(30):
    x, y = random.randint(150, 1150), random.randint(900, 1060)
    c = random.choice([(250, 80, 80), (80, 160, 250), (250, 220, 80), (240, 240, 240), (160, 90, 220)])
    if random.random() < 0.5: R(x, y, x+random.randint(20, 60), y+random.randint(12, 30), c, OL, 2)
    else: E(x, y, x+random.randint(16, 40), y+random.randint(16, 40), c, OL, 2)
# soft light from the window and lamp
im = im.resize((W, H), Image.LANCZOS)
glow = Image.new("RGB", (W, H), (0, 0, 0)); gd = ImageDraw.Draw(glow)
gd.ellipse([1150, -100, 1800, 600], fill=(90, 50, 20)); gd.ellipse([960, 380, 1220, 640], fill=(80, 60, 10))
glow = glow.filter(ImageFilter.GaussianBlur(120))
im = Image.composite(im, im, Image.new("L", (W, H), 255))
from PIL import ImageChops
im = ImageChops.add(im, glow)
vign = Image.radial_gradient("L").resize((W, H)).point(lambda v: 255 - v*0.45)
im = Image.composite(im, Image.new("RGB", (W, H), (0, 0, 0)), vign)
im.save(sys.argv[1])
