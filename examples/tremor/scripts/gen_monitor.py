# Build a modern flat computer monitor as a static .glb for Tremor: a thin
# panel with narrow bezels, a tapered housing on its back, and an aluminium
# stand with a slanted neck and a flat base. The mesh helpers and the bake
# come from gen_rotary_cannon.py, the packing and writing from gen_cadr.py.
#
# Usage: gen_monitor.py texture out.png          bake the texture atlas
#        gen_monitor.py glb texture.jpg out.glb  write the model with it
#
# Model space is in meters, at about the real size of a 27" screen: x to the
# right of someone facing it, y up from the desk, and its front facing +z.
import sys, math
import gen_rotary_cannon as gc
from gen_rotary_cannon import Mesh, box, prism, bake, png_encode, fbm, vnoise, hash2
from gen_cadr import pack_skyline, write_glb

gc.ATLAS = 256
gc.PAD = 1

# --- Dimensions ---

PW = 0.307                 # Half the width of the panel
PY0, PY1 = 0.105, 0.475    # Bottom and top of the panel
PZ0, PZ1 = -0.012, 0.0     # Back and front of the panel
SCR = (0.2985, PY0 + 0.022, PY1 - 0.008)   # The screen: half width, bottom and top
VENTS = 14                 # Vent slots across the back
SZ = PZ1 - 0.005           # The screen, set back behind the bezel
HW = 0.20                  # Half the width of the housing on the back
NW = 0.032                 # Half the width of the neck

# How much texture each chart gets, relative to its size
# Faces that can't be seen get next to nothing
DENSITY = {'front:pz': 0.7, 'lip:h': 0.4, 'lip:v': 0.4,
           'panel:nz': 0.2, 'panel:px': 0.3, 'panel:nx': 0.3, 'panel:py': 0.3, 'panel:ny': 0.3,
           'housing:side0': 0.02, 'housing:side1': 0.4, 'housing:side2': 0.4, 'housing:side3': 0.3, 'housing:cap0': 0.4,
           'neck:side0': 0.05, 'neck:side1': 0.6, 'neck:side2': 0.3, 'neck:side3': 0.4, 'neck:cap0': 0.35,
           'base:side0': 0.02, 'base:side1': 0.5, 'base:side2': 0.45, 'base:side3': 0.3, 'base:cap0': 0.4}

# The two ends of each prism look alike, so they share one chart
SHARED = {'housing:cap1': 'housing:cap0', 'neck:cap1': 'neck:cap0', 'base:cap1': 'base:cap0'}

def build():
    m = Mesh()
    panel = m.part('panel', 'panel')
    back = m.part('back', 'back')
    alu = m.part('alu', 'alu')

    # The panel, open at the front
    box(m, panel, 0, 'panel', 'panel', [0, (PY0 + PY1) / 2, (PZ0 + PZ1) / 2], [PW, (PY1 - PY0) / 2, (PZ1 - PZ0) / 2], skip=('pz',))
    front(m, panel)
    # The housing behind it, tapering toward the back
    prism(m, back, 0, 'back', 'housing', -HW, HW,
          [(0.17, PZ0), (0.43, PZ0), (0.40, -0.042), (0.20, -0.042)])
    # The neck, leaning back from the housing down to the base
    prism(m, alu, 0, 'alu', 'neck', -NW, NW,
          [(0.010, -0.092), (0.010, -0.112), (0.33, -0.062), (0.33, -0.042)])
    # A flat base, chamfered along its top
    prism(m, alu, 0, 'alu', 'base', -0.125, 0.125,
          [(0.0, -0.15), (0.0, 0.075), (0.010, 0.065), (0.010, -0.14)])
    return m

def front(m, part):
    """The front of the panel: the bezel as a ring of four trapezoids, lips
    down into the recess and the screen at the bottom of it. Every edge ends
    at corners it shares with its neighbours, so no cracks open between them.
    The bezel and screen share one chart, mapped straight on."""
    ch = m.chart('front:pz', 2 * PW, PY1 - PY0, 'panel', part)
    out = [0, 0, 1]
    def fv(x, y, z): return m.vert([x, y, z], out, ch, x + PW, y - PY0, 0)
    S, S0, S1 = SCR
    outer = [(-PW, PY0), (PW, PY0), (PW, PY1), (-PW, PY1)]
    inner = [(-S, S0), (S, S0), (S, S1), (-S, S1)]
    for i in range(4):
        j = (i + 1) % 4
        m.quad(fv(*outer[i], PZ1), fv(*outer[j], PZ1), fv(*inner[j], PZ1), fv(*inner[i], PZ1), part, out)
    m.quad(*[fv(x, y, SZ) for x, y in inner], part, out)
    # The lips face into the opening: up from the bottom edge, in from the sides
    depth = PZ1 - SZ
    for i, n in enumerate(([0, 1, 0], [-1, 0, 0], [0, -1, 0], [1, 0, 0])):
        j = (i + 1) % 4
        (x0, y0), (x1, y1) = inner[i], inner[j]
        L = abs(x1 - x0) + abs(y1 - y0)
        lc = m.chart('lip:h' if i % 2 == 0 else 'lip:v', L, depth, 'panel', part)
        a = m.vert([x0, y0, PZ1], n, lc, 0, 0, 0); b = m.vert([x1, y1, PZ1], n, lc, L, 0, 0)
        c = m.vert([x1, y1, SZ], n, lc, L, depth, 0); d = m.vert([x0, y0, SZ], n, lc, 0, depth, 0)
        m.quad(a, b, c, d, part, n)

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

# --- The paint ---

MATS = {'panel': (20, 20, 23), 'back': (44, 45, 49), 'alu': (168, 171, 176)}

def shade(mat, cu, cv, chart, p, n, edge, ao):
    r, g, b = MATS[mat]
    x, y, z = p
    k = 0.96 + 0.06 * fbm(x * 9 + z * 7, y * 9, 3)

    if mat == 'panel' and n[2] > 0.9:
        if chart == 'front:pz' and z < PZ1 - 0.001:
            # The screen, off: near black glass, a little blue, with a soft
            # reflection across it and a fainter one beside it
            t = (y - SCR[1]) / (SCR[2] - SCR[1])
            r, g, b = 9 + 3 * t, 10 + 4 * t, 14 + 6 * t
            glare = max(0.0, 1.0 - abs(x * 0.55 + y - 0.40) / 0.09) ** 2 * 0.6 + \
                    max(0.0, 1.0 - abs(x * 0.55 + y - 0.21) / 0.03) ** 2 * 0.25
            return [c + (70 - c) * glare for c in (r, g, b)]
        # The bezel, with a power light on the right of the chin
        k = 1.0
        if math.hypot(x - 0.275, y - (PY0 + 0.011)) < 0.0024:
            return [230, 40, 30]
        # A slight sheen on the chin, a separate strip under the screen
        if y < SCR[1] - 0.001: k = 1.18
    elif mat == 'panel':
        k = 1.25
    if mat == 'back':
        k = 1.0
        if n[2] < -0.9:
            # Vent slots across the top of the back, two texels wide, two apart,
            # counted in texels so they all come out the same
            # The chart runs down from the top of the back, at y = 0.40
            row = int(cv * DENS); k_rows = DENSITY[chart] * DENS
            if chart == 'housing:side2' and round(0.03 * k_rows) <= row < round(0.09 * k_rows):
                t = int(cu * DENS) - (int(2 * HW * DENSITY[chart] * DENS) - (4 * VENTS - 2)) // 2
                if 0 <= t < 4 * VENTS - 2 and t % 4 < 2: k *= 0.45
            # Two plates of four ports low down, mirrored, also laid out in texels
            if chart == 'housing:side2':
                col = int(cu * DENS); wide = int(2 * HW * k_rows)
                a = min(col, wide - 1 - col) - round(0.03 * k_rows)
                pr = row - round(0.16 * k_rows)
                if 0 <= a < 22 and 0 <= pr < 5:
                    k *= 0.4
                    if pr == 2 and 2 <= a < 20 and (a - 2) % 5 < 3: k = 1.6
    if mat == 'alu':
        # Smooth satin finish
        k = 1.0
        if edge is not None:
            k *= 1.0 + 0.12 * max(0.0, 1.0 - edge / 0.004)
    return [r * k, g * k, b * k]

if __name__ == '__main__':
    if len(sys.argv) < 3 or sys.argv[1] not in ('texture', 'glb'):
        sys.exit('usage: gen_monitor.py texture out.png | glb texture.jpg out.glb')
    m = build()
    scale_charts(m)
    dens, place = pack_skyline(m, gc.ATLAS, gc.PAD)
    DENS = dens
    print('%d triangles, %d charts, %.0f texels per meter' % (len(m.tris), len(m.charts), dens), file=sys.stderr)
    if sys.argv[1] == 'texture':
        gc.shade_texel = shade
        # Occlusion for every texel, with many rays, so it comes out smooth
        img = bake(m, dens, place, rays=200, ao_shift=0)
        n = gc.ATLAS
        data = [bytearray(max(0, min(255, int(v + 0.5))) for x in range(n) for v in (img[y * n + x] or [0, 0, 0])) for y in range(n)]
        open(sys.argv[2], 'wb').write(png_encode(n, n, data))
    else:
        write_glb(m, dens, place, open(sys.argv[2], 'rb').read(), sys.argv[3], 'monitor')
