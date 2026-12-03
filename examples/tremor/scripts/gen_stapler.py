# Build a red desk stapler as a static .glb for Tremor: a long red base with a
# black rubber strip along its foot and a chrome anvil at the front, a black
# hinge block at the back, and the red arched arm over the grey magazine. The
# mesh helpers and the bake come from gen_rotary_cannon.py, the packing and
# writing from gen_cadr.py.
#
# Usage: gen_stapler.py texture out.png          bake the texture atlas
#        gen_stapler.py glb texture.jpg out.glb  write the model with it
#
# Model space is in meters: x across, y up from the desk, and its front, where
# the staples come out, facing +z.
import sys, math
import gen_rotary_cannon as gc
from gen_rotary_cannon import Mesh, prism, box, bake, png_encode
from gen_cadr import pack_skyline, write_glb

gc.ATLAS = 128
gc.PAD = 2

# --- Dimensions ---

BW = 0.019                 # Half the width of the base
AW = 0.018                 # Half the width of the arm
HW = 0.015                 # Half the width of the hinge block
BASE_TOP = 0.010
FOOT = 0.003               # Height of the rubber strip along the foot
MAG = (0.0105, 0.0245, 0.0300)  # Half width, bottom and top of the magazine
L = 0.88                   # How much the lengths along z below are shortened
ANVIL_Z = 0.074 * L        # Middle of the anvil

# Side profiles as (y, z), each convex, going round. The arm's goes over the
# top from the back of its underside to the front.
def shorten(poly): return [(y, z * L) for y, z in poly]
BASE = shorten([(0.0, 0.100), (0.0, -0.096), (0.007, -0.096), (BASE_TOP, -0.090), (BASE_TOP, 0.093), (0.006, 0.100)])
HINGE = shorten([(BASE_TOP, -0.070), (BASE_TOP, -0.094), (0.026, -0.094), (0.034, -0.086), (0.034, -0.070)])
ARM = shorten([(0.030, -0.094), (0.039, -0.097), (0.047, -0.080), (0.054, -0.035), (0.057, 0.030),
               (0.056, 0.075), (0.050, 0.093), (0.040, 0.097), (0.030, 0.088)])
ROUND = 0.006              # Radius of the rounding along the arm's two top edges
ROUND_STEPS = 3

# How much texture each chart gets, relative to its size. Faces that can't be
# seen get next to nothing.
DENSITY = {'base:side0': 0.02, 'arm:bottom': 0.25, 'hinge:side0': 0.02, 'hinge:side4': 0.05,
           'mag:pz': 0.5, 'mag:nz': 0.05, 'anvil:pz': 0.3, 'anvil:nz': 0.3}

# The two sides of each prism look alike, so they share one chart. A box's
# two sides can't: their charts lie at right angles to each other.
SHARED = {'base:cap1': 'base:cap0', 'hinge:cap1': 'hinge:cap0'}

# The arm: its profile swept across, with its two long top edges rounded. Each
# point of the profile has a cross section, set in from it along its normal,
# with flat sides, a flat top and a quarter circle between them.
def arm(m, part):
    n = len(ARM)
    # Outward normals in (y, z) at each point: the ends of the underside push
    # straight back and forward, the rest average the segments either side
    norms = []
    cy = sum(p[0] for p in ARM) / n; cz = sum(p[1] for p in ARM) / n
    for i in range(n):
        if i == 0: norms.append((0.0, -1.0)); continue
        if i == n - 1: norms.append((0.0, 1.0)); continue
        acc = [0.0, 0.0]
        for a, b in ((ARM[i - 1], ARM[i]), (ARM[i], ARM[i + 1])):
            dy, dz = b[0] - a[0], b[1] - a[1]
            k = math.hypot(dy, dz); ny, nz = dz / k, -dy / k
            mid = ((a[0] + b[0]) / 2 - cy, (a[1] + b[1]) / 2 - cz)
            if ny * mid[0] + nz * mid[1] < 0: ny, nz = -ny, -nz
            acc[0] += ny; acc[1] += nz
        k = math.hypot(*acc); norms.append((acc[0] / k, acc[1] / k))

    # The cross section, left to right, as x, depth in from the profile, and
    # the share of the lateral and outward normal
    sec = []
    for j in range(ROUND_STEPS + 1):
        a = math.pi / 2 * j / ROUND_STEPS
        sec.append((-(AW - ROUND) - ROUND * math.cos(a), ROUND - ROUND * math.sin(a), -math.cos(a), math.sin(a)))
    sec += [(-x, d, -lx, o) for x, d, lx, o in reversed(sec)]
    across = [0.0]
    for j in range(1, len(sec)):
        across.append(across[-1] + math.hypot(sec[j][0] - sec[j - 1][0], sec[j][1] - sec[j - 1][1]))
    along = [0.0]
    for i in range(1, n):
        along.append(along[-1] + math.hypot(ARM[i][0] - ARM[i - 1][0], ARM[i][1] - ARM[i - 1][1]))

    def point(i, j):
        x, d, lx, o = sec[j]
        (y, z), (ny, nz) = ARM[i], norms[i]
        return [x, y - d * ny, z - d * nz], [lx, o * ny, o * nz]

    ch = m.chart('arm:top', across[-1], along[-1], 'red', part)
    for i in range(n - 1):
        for j in range(len(sec) - 1):
            vs = []
            for ii, jj in ((i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)):
                p, nn = point(ii, jj)
                vs.append(m.vert(p, nn, ch, across[jj], along[ii], 0))
            m.quad(*vs, part)

    # The sides, through the sections' outer points, sharing one chart
    sides = [point(i, 0)[0] for i in range(n)]
    ys = [p[1] for p in sides]; zs = [p[2] for p in sides]
    ch = m.chart('arm:cap', max(ys) - min(ys), max(zs) - min(zs), 'red', part)
    for sx in (-1, 1):
        out = [float(sx), 0.0, 0.0]
        vs = [m.vert([sx * AW, p[1], p[2]], out, ch, p[1] - min(ys), p[2] - min(zs), 0) for p in sides]
        for i in range(1, n - 1):
            m.tri(vs[0], vs[i], vs[i + 1], part, out)

    # The underside, between the sections at its two ends
    ring = [point(0, j)[0] for j in range(len(sec))] + [point(n - 1, j)[0] for j in reversed(range(len(sec)))]
    xs = [p[0] for p in ring]; zs = [p[2] for p in ring]
    ch = m.chart('arm:bottom', max(xs) - min(xs), max(zs) - min(zs), 'red', part)
    down = [0.0, -1.0, 0.0]
    vs = [m.vert(p, down, ch, p[0] - min(xs), p[2] - min(zs), 0) for p in ring]
    for i in range(1, len(vs) - 1):
        m.tri(vs[0], vs[i], vs[i + 1], part, down)

def build():
    m = Mesh()
    red = m.part('red', 'red')
    black = m.part('black', 'black')
    metal = m.part('metal', 'chrome')
    prism(m, red, 0, 'red', 'base', -BW, BW, BASE)
    prism(m, black, 0, 'black', 'hinge', -HW, HW, HINGE)
    arm(m, red)
    mw, my0, my1 = MAG
    box(m, metal, 0, 'grey', 'mag', [0, (my0 + my1) / 2, 0.006 * L], [mw, (my1 - my0) / 2, 0.082 * L], skip=('py',))
    box(m, metal, 0, 'chrome', 'anvil', [0, BASE_TOP + 0.0006, ANVIL_Z], [0.0125, 0.0006, 0.014], skip=('ny',))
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

# --- The paint ---

MATS = {'red': (196, 22, 26), 'black': (28, 28, 30), 'grey': (128, 130, 134), 'chrome': (200, 203, 208)}

def shade(mat, cu, cv, chart, p, n, edge, ao):
    r, g, b = MATS[mat]
    # Gloss: faces turned up catch the light from the ceiling
    k = 0.82 + 0.3 * max(0.0, n[1])
    if mat == 'red' and chart == 'base:cap0' and p[1] < FOOT:
        r, g, b = MATS['black']
    elif mat == 'chrome':
        # A streak of reflection across the anvil, and the two staple grooves
        k = 0.85 + 0.3 * max(0.0, 1.0 - abs(p[2] - (ANVIL_Z - 0.006)) / 0.01)
        if chart == 'anvil:py' and abs(p[2] - ANVIL_Z) < 0.004 and 0.002 < abs(p[0]) < 0.0045: k = 0.55
    elif mat == 'grey':
        k = 0.9
    if edge is not None and mat in ('red', 'chrome'):
        k *= 1.0 + 0.25 * max(0.0, 1.0 - edge / 0.0025)
    return [r * k, g * k, b * k]

if __name__ == '__main__':
    if len(sys.argv) < 3 or sys.argv[1] not in ('texture', 'glb'):
        sys.exit('usage: gen_stapler.py texture out.png | glb texture.jpg out.glb')
    m = build()
    scale_charts(m)
    dens, place = pack_skyline(m, gc.ATLAS, gc.PAD)
    print('%d triangles, %d charts, %.0f texels per meter' % (len(m.tris), len(m.charts), dens), file=sys.stderr)
    if sys.argv[1] == 'texture':
        gc.shade_texel = shade
        img = bake(m, dens, place, rays=100, ao_shift=0)
        n = gc.ATLAS
        data = [bytearray(max(0, min(255, int(v + 0.5))) for x in range(n) for v in (img[y * n + x] or [0, 0, 0])) for y in range(n)]
        open(sys.argv[2], 'wb').write(png_encode(n, n, data))
    else:
        write_glb(m, dens, place, open(sys.argv[2], 'rb').read(), sys.argv[3], 'stapler')
