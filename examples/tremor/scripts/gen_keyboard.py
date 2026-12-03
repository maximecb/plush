# Build a full-size computer keyboard as a static .glb for Tremor, to go with
# monitor.glb: an aluminium deck sloping up toward the back, with a low block
# of black keys on it. The keys are painted on the block's top, laid out in
# whole texels so that they all come out the same. The mesh helpers and the
# bake come from gen_rotary_cannon.py, the packing and writing from gen_cadr.py.
#
# Usage: gen_keyboard.py texture out.png          bake the texture atlas
#        gen_keyboard.py glb texture.jpg out.glb  write the model with it
#
# Model space is in meters: x to the right of someone typing on it, y up from
# the desk, and its front edge, where the space bar is, facing +z.
import sys, math
import gen_rotary_cannon as gc
from gen_rotary_cannon import Mesh, prism, bake, png_encode, hash2
from gen_cadr import pack_skyline, write_glb

gc.ATLAS = 256
gc.PAD = 1

# --- Dimensions ---

DW = 0.228                 # Half the width of the deck
DZ = 0.078                 # Half its depth
DY0, DY1 = 0.017, 0.007    # Height of its top at the back and at the front
U = 0.019                  # The key pitch
# Two blocks of keys side by side: the main keys, then the navigation keys and
# number pad, each with an eighth of a key around it
KX0 = -22.75 * U / 2
KXS = KX0 + 15.25 * U
KX1 = -KX0
KZ1 = 0.064                # Front and back of the blocks
KZ0 = KZ1 - 6.75 * U
KH = 0.008                 # How far the keys stand above the deck

def deck_y(z):
    return DY0 + (DY1 - DY0) * (z + DZ) / (2 * DZ)

# How much texture each chart gets, relative to its size. Faces that can't be
# seen get next to nothing.
DENSITY = {'keyl:side2': 1.0, 'keyr:side2': 1.0, 'keyl:side0': 0.02, 'keyr:side0': 0.02, 'keyl:side1': 0.3,
           'keyr:side1': 0.3, 'keyl:side3': 0.5, 'keyr:side3': 0.5, 'keyl:cap0': 0.4, 'keyl:cap1': 0.02, 'keyr:cap0': 0.02,
           'deck:side0': 0.02, 'deck:side1': 0.2, 'deck:side2': 0.25, 'deck:side3': 0.4, 'deck:cap0': 0.4}

# The two ends of each prism look alike, so they share one chart
SHARED = {'keyr:cap1': 'keyl:cap0', 'deck:cap1': 'deck:cap0'}

def build():
    m = Mesh()
    deck = m.part('deck', 'alu')
    keys = m.part('keys', 'keys')
    # The deck: bottom, back, top, front
    prism(m, deck, 0, 'alu', 'deck', -DW, DW, [(0.0, DZ), (0.0, -DZ), (DY0, -DZ), (DY1, DZ)])
    # The keys: bottom (sunk a little into the deck), back, top, front
    sec = [(deck_y(KZ1) - 0.001, KZ1), (deck_y(KZ0) - 0.001, KZ0), (deck_y(KZ0) + KH, KZ0), (deck_y(KZ1) + KH, KZ1)]
    prism(m, keys, 0, 'keys', 'keyl', KX0, KXS, sec)
    prism(m, keys, 0, 'keys', 'keyr', KXS, KX1, sec)
    return m

def scale_charts(m):
    for a, b in SHARED.items():
        del m.charts[a]
        for v in m.verts:
            if v['chart'] == a: v['chart'] = b
    for name, k in DENSITY.items():
        if name not in m.charts: continue
        c = m.charts[name]; c['w'] *= k; c['h'] *= k
    for v in m.verts:
        k = DENSITY.get(v['chart'])
        if k: v['cu'] *= k; v['cv'] *= k

# --- The layout, in key units: x from the left, y from the back ---

def layout():
    ks = []
    def row(y, x, widths, labels=''):
        # Labels go one per key, a space for none
        labels = labels.ljust(len(widths))
        for w, c in zip(widths, labels):
            if w > 0: ks.append((x, y, w, 1.0, c))
            x += abs(w)
    # Function row; negative widths are gaps
    row(0, 0, [1, -1, 1, 1, 1, 1, -0.5, 1, 1, 1, 1, -0.5, 1, 1, 1, 1])
    row(0, 15.25, [1, 1, 1])
    # The main block
    row(1.5, 0, [1] * 13 + [2], '`1234567890-=')
    row(2.5, 0, [1.5] + [1] * 12 + [1.5], ' QWERTYUIOP[]\\')
    row(3.5, 0, [1.75] + [1] * 11 + [2.25], ' ASDFGHJKL;\'')
    row(4.5, 0, [2.25] + [1] * 10 + [2.75], ' ZXCVBNM,./')
    row(5.5, 0, [1.25] * 3 + [6.25] + [1.25] * 4)
    # Navigation and arrows
    for y in (1.5, 2.5): row(y, 15.25, [1, 1, 1])
    row(4.5, 16.25, [1], '^')
    row(5.5, 15.25, [1, 1, 1], '<v>')
    # The number pad, with its tall + and Enter
    row(1.5, 18.5, [1, 1, 1, 1], ' /*-')
    row(2.5, 18.5, [1, 1, 1], '789'); ks.append((21.5, 2.5, 1.0, 2.0, '+'))
    row(3.5, 18.5, [1, 1, 1], '456')
    row(4.5, 18.5, [1, 1, 1], '123'); ks.append((21.5, 4.5, 1.0, 2.0, ' '))
    row(5.5, 18.5, [2, 1], '0.')
    return ks

# A 3x5 font for the legends
FONT = dict(zip('ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789', '''
111 101 111 101 101|110 101 110 101 110|111 100 100 100 111|110 101 101 101 110|111 100 110 100 111|111 100 110 100 100|
111 100 101 101 111|101 101 111 101 101|111 010 010 010 111|001 001 001 101 111|101 101 110 101 101|100 100 100 100 111|
101 111 111 101 101|111 101 101 101 101|111 101 101 101 111|111 101 111 100 100|111 101 101 111 001|111 101 110 101 101|
111 100 111 001 111|111 010 010 010 010|101 101 101 101 111|101 101 101 101 010|101 101 111 111 101|101 101 010 101 101|
101 101 111 010 010|111 001 010 100 111|111 101 101 101 111|010 110 010 010 111|111 001 111 100 111|111 001 111 001 111|
101 101 111 001 001|111 100 111 001 111|111 100 111 101 111|111 001 001 001 001|111 101 111 101 111|111 101 111 001 111
'''.replace('\n', '').split('|')))
FONT.update({'`': '100 010 000 000 000', '-': '000 000 111 000 000', '=': '000 111 000 111 000', '[': '110 100 100 100 110',
             ']': '011 001 001 001 011', '\\': '100 100 010 001 001', ';': '000 010 000 010 100', "'": '010 010 000 000 000',
             ',': '000 000 000 010 100', '.': '000 000 000 000 010', '/': '001 001 010 100 100', '*': '000 101 010 101 000',
             '+': '000 010 111 010 000', '^': '000 010 111 000 000', 'v': '000 111 010 000 000', '<': '001 011 001 000 000',
             '>': '100 110 100 000 000'})

KEYS = layout()
UH = 6.5                   # The layout's depth in key units

# --- The paint ---

MATS = {'alu': (168, 171, 176), 'keys': (30, 30, 33)}

def shade(mat, cu, cv, chart, p, n, edge, ao):
    r, g, b = MATS[mat]
    k = 1.0
    if chart in ('keyl:side2', 'keyr:side2'):
        # Whole texels across the top, and how many make a key
        left = chart == 'keyl:side2'
        col, row = int(cu * DENS), int(cv * DENS)
        kd = DENSITY[chart] * DENS
        u = int(U * kd)
        span, x_from = (15.0, 0.0) if left else (7.25, 15.25)
        wide = int(((KXS - KX0) if left else (KX1 - KXS)) * kd)
        deep = int((KZ1 - KZ0) * kd)
        ox, oy = (wide - round(span * u)) // 2, (deep - round(UH * u)) // 2
        r, g, b = 12, 12, 14
        for i, (kx, ky, kw, kh, label) in enumerate(KEYS):
            if (kx < 15) != left: continue
            kx -= x_from
            x0, y0 = ox + round(kx * u), oy + round(ky * u)
            x1, y1 = ox + round((kx + kw) * u) - 1, oy + round((ky + kh) * u) - 1
            if not (x0 <= col < x1 and y0 <= row < y1): continue
            r, g, b = MATS['keys']
            # Lit from the back, so each cap's back edge is light and its
            # front edge dark
            if row == y0: k = 1.35
            elif row == y1 - 1: k = 0.7
            elif col == x0 or col == x1 - 1: k = 0.88
            # The legend near the top left
            elif label in FONT and y0 + 3 <= row <= y0 + 7 and x0 + 3 <= col <= x0 + 5:
                if FONT[label].split()[row - y0 - 3][col - x0 - 3] == '1': r, g, b = 150, 152, 156
            break
        else:
            # Three lamps above the number pad
            ly = oy + round(0.5 * u)
            for j in range(3):
                lx = ox + round((3.75 + j * 1.2) * u)
                if not left and row == ly and lx <= col < lx + 2: return [90, 200, 120] if j == 0 else [40, 60, 48]
    elif mat == 'keys':
        k = 0.9
    if mat == 'alu':
        if edge is not None:
            k *= 1.0 + 0.12 * max(0.0, 1.0 - edge / 0.004)
    return [r * k, g * k, b * k]

if __name__ == '__main__':
    if len(sys.argv) < 3 or sys.argv[1] not in ('texture', 'glb'):
        sys.exit('usage: gen_keyboard.py texture out.png | glb texture.jpg out.glb')
    m = build()
    scale_charts(m)
    dens, place = pack_skyline(m, gc.ATLAS, gc.PAD)
    DENS = dens
    print('%d triangles, %d charts, %.0f texels per meter' % (len(m.tris), len(m.charts), dens), file=sys.stderr)
    if sys.argv[1] == 'texture':
        gc.shade_texel = shade
        # Occlusion for every texel, with many rays, so it comes out smooth
        img = bake(m, dens, place, rays=100, ao_shift=0)
        n = gc.ATLAS
        data = [bytearray(max(0, min(255, int(v + 0.5))) for x in range(n) for v in (img[y * n + x] or [0, 0, 0])) for y in range(n)]
        open(sys.argv[2], 'wb').write(png_encode(n, n, data))
    else:
        write_glb(m, dens, place, open(sys.argv[2], 'rb').read(), sys.argv[3], 'keyboard')
