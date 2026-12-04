# Build a low poly energy drink can as a static .glb for Tremor, under a brand
# of our own, SYNAPSE: a sixteen-sided body wrapped in a black label, with the
# name in yellow on a red band, a yellow bolt in a red disc and small print
# round the back, a tapered neck, and a top and bottom taken from the photos
# in can_lids.png (from the CC0 creature drink can on OpenGameArt). The mesh helpers and the
# bake come from gen_rotary_cannon.py, the packing and writing from
# gen_cadr.py.
#
# Usage: gen_soda_can.py texture out.png          bake the texture atlas
#        gen_soda_can.py glb texture.jpg out.glb  write the model with it
#
# Model space is in meters, y up from the bottom of the can.
import sys, math, os
from gen_keyboard import FONT
import gen_rotary_cannon as gc
from gen_rotary_cannon import Mesh, tube, bake, png_encode, hash2
from gen_cadr import pack_skyline, write_glb
from model_to_glb import png_decode

gc.ATLAS = 256
gc.PAD = 2

SIDES = 16
R, R_TOP = 0.033, 0.028    # Radius of the body and of the top
H_BODY, H_TOP = 0.106, 0.120   # Top of the body and of the neck

def build():
    m = Mesh()
    can = m.part('can', 'can')
    a0 = math.pi / SIDES
    tube(m, can, 0, 'label', 'body', [0, 0, 0], [0, H_BODY, 0], R, R, SIDES, cap0=True, a0=a0)
    tube(m, can, 0, 'alu', 'neck', [0, H_BODY, 0], [0, H_TOP, 0], R, R_TOP, SIDES, cap1=True, a0=a0)
    return m

# --- The paint ---

YELLOW = (255, 212, 20)
RED = (232, 36, 28)
INK = (12, 11, 14)
# The aluminium of the neck, matched to the rim in the photo of the top
ALU = (104, 102, 96)

# The bolt, as a polygon in a unit box, x across and y down
BOLT = [(0.62, 0.0), (0.18, 0.56), (0.46, 0.56), (0.30, 1.0), (0.82, 0.38), (0.54, 0.38), (0.72, 0.0)]

def inside(poly, x, y):
    c = False
    for i in range(len(poly)):
        (x0, y0), (x1, y1) = poly[i], poly[i - 1]
        if (y0 > y) != (y1 > y) and x < x0 + (y - y0) * (x1 - x0) / (y1 - y0): c = not c
    return c

# Is the text, in the 3x5 font scaled s times, lit at (x, y) from its top
# left corner?
def text_at(text, s, x, y):
    if x < 0 or y < 0 or y >= 5 * s: return False
    i, dx = divmod(x, 4 * s)
    if i >= len(text) or dx >= 3 * s: return False
    g = FONT.get(text[i])
    return g is not None and g.split()[y // s][dx // s] == '1'

def label(col, row, w, h):
    # Row 0 at the top. The front is the middle of the chart, the back its
    # two ends.
    if row in (5, 6, h - 7, h - 6): return YELLOW
    fx = col - w // 2
    bx = (col + w // 2) % w - w // 2
    # A red band all the way round, with the name on the front in yellow
    if 14 <= row < 38:
        name, s = 'SYNAPSE', 3
        tw = len(name) * 4 * s - s
        return YELLOW if text_at(name, s, fx + tw // 2, row - 19) else RED
    # Under it, a yellow bolt in a red disc, and ENERGY
    cy, rd = 68, 23
    if math.hypot(fx, row - cy) < rd:
        bw, bh = 26, 36
        if inside(BOLT, (fx + bw / 2) / bw, (row - cy + bh / 2) / bh): return YELLOW
        return RED
    tw = 6 * 4 * 2 - 2
    if text_at('ENERGY', 2, fx + tw // 2, row - 99): return YELLOW
    # Back: small print, and a barcode
    for i, line in enumerate(('OVERCLOCK', 'YOUR BRAIN', '200MG', 'CAFFEINE')):
        tw = len(line) * 4 - 1
        if text_at(line, 1, bx + tw // 2, row - 46 - i * 8): return YELLOW
    if abs(bx) < 14 and 86 <= row < 106:
        if abs(bx) < 13 and row < 102 and hash2(bx + 40, 0, 5) > 0.45: return (10, 10, 12)
        return (235, 235, 235)
    return INK

def shade(mat, cu, cv, chart, p, n, edge, ao):
    col, row = int(cu * DENS), int(cv * DENS)
    if chart == 'body:side':
        w = int(2 * math.pi * R * DENS); h = int(H_BODY * DENS)
        r, g, b = label(col, h - 1 - row, w, h)
        # A soft sheen down one side of the can, on the paint as on the metal
        a = math.atan2(p[2], p[0])
        k = 0.9 + 0.3 * max(0.0, math.cos(a - 2.2)) ** 6
        return [r * k, g * k, b * k]
    if chart in ('neck:cap1', 'body:cap0'):
        # The top and the bottom, from the photos, each a 128 x 128 square
        # with the circle filling it
        r = R_TOP if chart == 'neck:cap1' else R
        ox = 0 if chart == 'neck:cap1' else LIDS_N
        k = LIDS_N / (2 * r)
        acc = [0, 0, 0]
        for dy in (-0.25, 0.25):
            for dx in (-0.25, 0.25):
                x = min(LIDS_N - 1, max(0, int((cu + dx / DENS) * k)))
                y = min(LIDS_N - 1, max(0, int((cv + dy / DENS) * k)))
                i = (y * LIDS_W + ox + x) * LIDS_C
                for c in range(3): acc[c] += LIDS[i + c] / 4
        return acc
    # The neck: brushed metal with a bright streak down the same side as
    # the label's sheen, and a brighter lip where it meets the top
    r, g, b = ALU
    a = math.atan2(p[2], p[0])
    k = 0.9 + 0.8 * max(0.0, math.cos(a - 2.2)) ** 6
    if p[1] > H_TOP - 0.0025: k *= 1.35
    k *= 0.96 + 0.06 * hash2(col, row, 3)
    return [r * k, g * k, b * k]

LIDS_W, LIDS_N, LIDS = png_decode(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), 'can_lids.png'), 'rb').read())
LIDS_C = len(LIDS) // (LIDS_W * LIDS_N)

if __name__ == '__main__':
    if len(sys.argv) < 3 or sys.argv[1] not in ('texture', 'glb'):
        sys.exit('usage: gen_soda_can.py texture out.png | glb texture.jpg out.glb')
    m = build()
    dens, place = pack_skyline(m, gc.ATLAS, gc.PAD)
    DENS = dens
    print('%d triangles, %d charts, %.0f texels per meter' % (len(m.tris), len(m.charts), dens), file=sys.stderr)
    if sys.argv[1] == 'texture':
        gc.shade_texel = shade
        img = bake(m, dens, place, rays=64, ao_shift=0)
        n = gc.ATLAS
        data = [bytearray(max(0, min(255, int(v + 0.5))) for x in range(n) for v in (img[y * n + x] or [0, 0, 0])) for y in range(n)]
        open(sys.argv[2], 'wb').write(png_encode(n, n, data))
    else:
        write_glb(m, dens, place, open(sys.argv[2], 'rb').read(), sys.argv[3], 'soda_can')
