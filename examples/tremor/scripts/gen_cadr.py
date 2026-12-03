# Build a model of the MIT CADR LISP machine as a static .glb for Tremor: a
# tall black rack, closed on the sides and back, with the wire-wrapped
# backplane showing through a clear front panel, a blue power panel at the
# bottom, and the "LISP MACHINE" sign on top. The mesh helpers and the bake
# come from gen_rotary_cannon.py. Standard library only.
#
# Usage: gen_cadr.py texture out.png          bake the texture atlas
#        gen_cadr.py glb texture.jpg out.glb  write the model with it
# The texture is baked as a PNG and turned into a JPEG in between, e.g. with
# sips -s format jpeg -s formatOptions 88 out.png --out texture.jpg
#
# Model space is in meters, at about the real size: x to the right of someone
# facing it, y up from the floor, and its front facing +z.
import sys, math, struct, json
import gen_rotary_cannon as gc
from gen_rotary_cannon import Mesh, tube, box, atlas_xy, bake, png_encode, fbm, vnoise, hash2

gc.ATLAS = 512
gc.PAD = 1

def pack_skyline(m, atlas, pad):
    """Lay out the charts bottom-left on a skyline, each turned whichever way
    sits lower, at the highest density at which they all fit"""
    names = sorted(m.charts, key=lambda n: -max(m.charts[n]['w'], m.charts[n]['h']) * min(m.charts[n]['w'], m.charts[n]['h']) ** 0.5)
    def attempt(dens):
        sky = [0] * atlas
        place = {}
        for n in names:
            c = m.charts[n]
            best = None
            for rot in (False, True):
                cw, ch = (c['h'], c['w']) if rot else (c['w'], c['h'])
                w = int(math.ceil(cw * dens)) + 2 * pad
                h = int(math.ceil(ch * dens)) + 2 * pad
                if w > atlas: continue
                for x in range(0, atlas - w + 1):
                    top = max(sky[x:x + w])
                    if top + h <= atlas and (best is None or (top + h, x) < (best[0], best[1])):
                        best = (top + h, x, top, w, rot)
            if best is None: return None
            end, x, top, w, rot = best
            for i in range(x, x + w): sky[i] = end
            place[n] = (x + pad, top + pad, rot)
        return place
    lo, hi = 10.0, 4000.0
    best = None
    for _ in range(22):
        dens = (lo + hi) / 2
        place = attempt(dens)
        if place: best = (dens, place); lo = dens
        else: hi = dens
    return best

# --- Dimensions ---

HW = 0.27                  # Half the width of the cabinet's body
Z0, Z1 = -0.38, 0.33       # Back and front of the body
Y0, Y1 = 0.085, 1.66       # Bottom and top of the body
POST = 0.0175              # Half the width of the corner posts
FX, FY0, FY1, FZ = 0.245, 0.19, 1.53, 0.36   # Front frame: half width, bottom, top, front
BAR = 0.035                # Width of the frame's sides
WIN = (FX - BAR, FY0 + 0.06, FY1 - 0.07)     # The window: half width, bottom and top
WZ = FZ - 0.016            # The backplane, behind the clear panel
PY0, PY1 = 0.095, 0.185    # The blue power panel
SY0, SY1, SZ0, SZ1 = 1.73, 1.86, 0.0, FZ    # The sign, flush with the front
SHW = HW                   # Half the width of the sign, flush with the sides
# The white wire bundle: across from the right near the top, then down the
# middle to the band halfway
WIRE_X, WIRE_X1, WIRE_Y, WIRE_Y0 = 0.0, 0.18, 1.34, 0.77

# How much texture each chart gets, relative to its size
DENSITY = {'panel:pz': 1.6, 'sign:pz': 2.4, 'power:pz': 1.6, 'body:nz': 0.25, 'body:py': 0.3, 'top:py': 0.35,
           'sign:py': 0.5, 'sign:ny': 0.3, 'base:ny': 0.1, 'body:px': 0.45, 'body:nx': 0.45, 'fan:pz': 1.2}

def build():
    m = Mesh()
    black = m.part('black', 'black')
    side = m.part('side', 'side')
    panel = m.part('panel', 'panel')
    blue = m.part('blue', 'blue')
    sign = m.part('sign', 'sign')
    dark = m.part('dark', 'dark')

    # The body, closed on the sides and back
    box(m, side, 0, 'side', 'body', [0, (Y0 + Y1) / 2, (Z0 + Z1) / 2], [HW, (Y1 - Y0) / 2, (Z1 - Z0) / 2], skip=('pz', 'ny'))
    # Corner posts, standing a little proud of the panels
    for x in (-HW + POST - 0.006, HW - POST + 0.006):
        for z in (Z0 + POST - 0.006, Z1 - POST + 0.012):
            box(m, black, 0, 'black', 'post', [x, (Y0 + Y1) / 2 + 0.01, z], [POST, (Y1 - Y0) / 2 + 0.01, POST], skip=('ny',))
    # Base on four casters
    box(m, black, 0, 'black', 'base', [0, (0.035 + Y0) / 2, (Z0 + Z1) / 2], [HW - 0.01, (Y0 - 0.035) / 2, (Z1 - Z0) / 2 - 0.01],
        skip=('py',))
    for x in (-HW + 0.05, HW - 0.05):
        for z in (Z0 + 0.06, Z1 - 0.06):
            tube(m, dark, 0, 'dark', 'caster', [x - 0.012, 0.022, z], [x + 0.012, 0.022, z], 0.022, 0.022, 8, cap0=True, cap1=True)
            box(m, black, 0, 'black', 'fork', [x, 0.04, z], [0.018, 0.006, 0.02], skip=('py',))

    # Front: a black frame around the window onto the backplane
    d = (FZ - Z1) / 2; cz = (FZ + Z1) / 2
    box(m, black, 0, 'black', 'ftop', [0, (WIN[2] + FY1) / 2, cz], [FX, (FY1 - WIN[2]) / 2, d], skip=('nz',))
    # A header above the frame, up to the lid
    box(m, black, 0, 'black', 'head', [0, (FY1 + Y1) / 2, cz - 0.004], [HW - 2 * POST, (Y1 - FY1) / 2, d - 0.004], skip=('nz',))
    box(m, black, 0, 'black', 'fbot', [0, (FY0 + WIN[1]) / 2, cz], [FX, (WIN[1] - FY0) / 2, d], skip=('nz',))
    for x in (-FX + BAR / 2, FX - BAR / 2):
        box(m, black, 0, 'black', 'fside', [x, (WIN[1] + WIN[2]) / 2, cz], [BAR / 2, (WIN[2] - WIN[1]) / 2, d], skip=('nz', 'py', 'ny'))
    # Latches down the right side of the frame
    for y in (0.55, 1.15):
        box(m, dark, 0, 'dark', 'latch', [FX - BAR / 2, y, FZ + 0.006], [0.008, 0.02, 0.006], skip=('nz',))
    # The backplane, seen through the clear panel
    box(m, panel, 0, 'panel', 'panel', [0, (WIN[1] + WIN[2]) / 2, (Z1 + WZ) / 2], [WIN[0], (WIN[2] - WIN[1]) / 2, (WZ - Z1) / 2],
        skip=('nz', 'px', 'nx', 'py', 'ny'))
    # Between the frame and the floor: the black front of the body, and the
    # blue power panel
    box(m, black, 0, 'black', 'kick', [0, (Y0 + FY0) / 2, cz - 0.004], [HW - 2 * POST, (FY0 - Y0) / 2, d - 0.004], skip=('nz',))
    box(m, blue, 0, 'blue', 'power', [0, (PY0 + PY1) / 2, FZ + 0.004], [FX, (PY1 - PY0) / 2, 0.006], skip=('nz',))
    # Connectors and switches on it
    box(m, dark, 0, 'dark', 'plug', [-0.09, (PY0 + PY1) / 2, FZ + 0.015], [0.025, 0.02, 0.005], skip=('nz',))
    box(m, dark, 0, 'dark', 'switch', [0.12, (PY0 + PY1) / 2, FZ + 0.014], [0.018, 0.014, 0.004], skip=('nz',))
    tube(m, dark, 0, 'dark', 'jack', [-0.17, (PY0 + PY1) / 2, FZ + 0.01], [-0.17, (PY0 + PY1) / 2, FZ + 0.02], 0.012, 0.012, 10,
         cap1=True)

    # Top: a lid, the fan housing under the sign, and the sign
    box(m, black, 0, 'black', 'top', [0, Y1 + 0.012, (Z0 + Z1) / 2], [HW, 0.012, (Z1 - Z0) / 2], skip=('ny',))
    box(m, dark, 0, 'dark', 'fan', [0, (Y1 + 0.024 + SY0) / 2, 0.12], [0.2, (SY0 - Y1 - 0.024) / 2, 0.2], skip=('ny', 'py'))
    box(m, sign, 0, 'sign', 'sign', [0, (SY0 + SY1) / 2, (SZ0 + SZ1) / 2], [SHW, (SY1 - SY0) / 2, (SZ1 - SZ0) / 2])
    return m

def scale_charts(m):
    for name, k in DENSITY.items():
        if name not in m.charts: continue
        c = m.charts[name]; c['w'] *= k; c['h'] *= k
    for v in m.verts:
        k = DENSITY.get(v['chart'])
        if k: v['cu'] *= k; v['cv'] *= k

# --- The paint ---

MATS = {'black': (30, 31, 34), 'side': (38, 39, 43), 'panel': (22, 34, 58), 'blue': (40, 88, 170),
        'sign': (206, 209, 212), 'dark': (18, 18, 20)}

FONT = {
    'L': ['10000', '10000', '10000', '10000', '10000', '10000', '11111'],
    'I': ['11111', '00100', '00100', '00100', '00100', '00100', '11111'],
    'S': ['01111', '10000', '10000', '01110', '00001', '00001', '11110'],
    'P': ['11110', '10001', '10001', '11110', '10000', '10000', '10000'],
    'M': ['10001', '11011', '10101', '10101', '10001', '10001', '10001'],
    'A': ['01110', '10001', '10001', '11111', '10001', '10001', '10001'],
    'C': ['01111', '10000', '10000', '10000', '10000', '10000', '01111'],
    'H': ['10001', '10001', '10001', '11111', '10001', '10001', '10001'],
    'N': ['10001', '11001', '10101', '10011', '10001', '10001', '10001'],
    'E': ['11111', '10000', '10000', '11110', '10000', '10000', '11111'],
    ' ': ['00000'] * 7,
}

def text_at(s, x0, y0, cap, x, y):
    """Whether (x, y) is on a string set from x0 along its baseline at y0,
    letters cap high"""
    px = cap / 7
    col = (x - x0) / px; row = 6 - int((y - y0) / px)
    if col < 0 or row < 0 or row > 6: return False
    i, c = int(col // 6), int(col % 6)
    if i >= len(s) or c > 4: return False
    return FONT[s[i]][row][c] == '1'

# Gold bands across the backplane, where the boards' edge connectors are
BANDS = [0.33, 0.55, 0.77, 0.99, 1.21, 1.42]

def shade(mat, cu, cv, chart, p, n, edge, ao):
    r, g, b = MATS[mat]
    x, y, z = p
    k = 0.93 + 0.14 * fbm(x * 9 + z * 7, y * 9, 3)
    front = n[2] > 0.9

    if mat == 'panel':
        # Wire-wrap, seen through the clear panel: bundles of blue wire running
        # mostly across, some down, over rows of pins
        k = 1.0
        run = vnoise(x * 18, y * 260, 7)
        if run > 0.55: r, g, b = (58, 98, 172)
        if run > 0.72: r, g, b = (92, 132, 204)
        if vnoise(x * 240, y * 14, 8) > 0.74: r, g, b = (70, 112, 190)
        if (y * 1000 / 12.7) % 1.0 < 0.22 and hash2(int(x * 1000 / 5), int(y * 1000 / 12.7), 4) > 0.35:
            r, g, b = (128, 138, 156)
        k *= 0.88 + 0.2 * vnoise(x * 60, y * 60, 9)
        for by in BANDS:
            if abs(y - by) < 0.007:
                r, g, b = (190, 150, 74); k = 0.85 + 0.2 * (int(x / 0.005) % 2)
            elif abs(y - by) < 0.011:
                r, g, b = (24, 26, 32); k = 1.0
        # A white bundle of wire, in from the right near the top, then turning
        # down the middle to the band halfway
        # A neat run, with a rounded corner, lit along its middle like a round bundle
        bend = 0.012
        cx, cy = WIRE_X + bend, WIRE_Y - bend
        if x > cx and WIRE_X1 > x:
            d = abs(y - WIRE_Y)
        elif y < cy and y > WIRE_Y0:
            d = abs(x - WIRE_X)
        elif x <= cx and y >= cy:
            d = abs(math.hypot(x - cx, y - cy) - bend)
        else:
            d = 1.0
        if d < 0.003:
            k = 1.0 - 0.3 * (d / 0.003) ** 2
            r, g, b = (228, 231, 235)
        # Glare off the clear panel in front, in a soft diagonal band
        glare = max(0.0, 1.0 - abs((x * 0.8 + y) - 1.25) / 0.18)
        col = [r * k, g * k, b * k]
        return [c + (200 - c) * 0.2 * glare for c in col]

    if mat == 'sign':
        k = 0.95 + 0.06 * vnoise(x * 400, y * 6, 13)
        if front:
            col = None
            # The logo: two boxes and an arrow out of them
            lx0, ly0, lx1, ly1 = -0.245, 1.775, -0.17, 1.825
            on_box = (lx0 <= x <= lx1 and ly0 <= y <= ly1 and
                      (min(x - lx0, lx1 - x, y - ly0, ly1 - y) < 0.0028 or abs(x - (lx0 + lx1) / 2) < 0.0014))
            on_arrow = (lx1 <= x <= lx1 + 0.05 and abs(y - 1.80) < 0.0014) or \
                       (lx1 + 0.035 <= x <= lx1 + 0.05 and abs(y - 1.80) < (lx1 + 0.05 - x) * 0.6)
            if on_box or on_arrow or text_at('LISP MACHINE', -0.07, 1.788, 0.03, x, y):
                r, g, b = (52, 54, 58)
            # The laboratory's name, as a line of small print under it
            elif 1.758 < y < 1.766 and -0.03 < x < 0.2 and (int(x / 0.0035) % 4 != 3):
                r, g, b = (110, 112, 116)
            # A red lamp
            elif math.hypot(x + 0.12, y - 1.763) < 0.005:
                r, g, b = (210, 40, 30); k = 1.0
    if mat == 'blue' and front:
        # Small labels
        if 0.02 < x < 0.08 and abs(y - 0.165) < 0.007: r, g, b = (220, 222, 226)
    if mat == 'dark' and chart.startswith('fan') and front:
        # The fan's grille, seen under the sign
        rr = math.hypot(x, (y - 1.70) * 3)
        if rr < 0.15 and int(rr / 0.012) % 2 == 0: k *= 2.2
    if mat == 'side' and abs(n[0]) > 0.9:
        # Louvres near the top and bottom of the sides
        for vy in (0.32, 1.45):
            if abs(y - vy) < 0.09 and -0.25 < z < 0.2 and (int((y - vy) / 0.012) % 2 == 0):
                k *= 0.6
        # Screws along the edges
        for sy in (0.15, 0.85, 1.6):
            for sz in (Z0 + 0.05, Z1 - 0.05):
                if math.hypot(y - sy, z - sz) < 0.005: k *= 1.8
    if mat in ('black', 'side') and front and chart.startswith('ftop'):
        # A label plate on the frame
        if 0.12 < x < 0.2 and abs(y - (WIN[2] + FY1) / 2) < 0.012: r, g, b = (190, 190, 180)

    col = [r * k, g * k, b * k]
    if edge is not None and mat in ('black', 'side', 'blue', 'sign'):
        w = 0.25 * max(0.0, 1.0 - edge / 0.006) * (0.5 + 0.5 * vnoise(x * 60 + z * 40, y * 60, 21))
        col = [c + (140 - c) * w for c in col]
    return col

# --- Writing the .glb ---

def write_glb(m, dens, place, jpeg, out_path, name='cadr'):
    P = [v['p'] for v in m.verts]
    qn = [[max(-127, min(127, round(x * 127))) for x in v['n']] for v in m.verts]
    qt = []
    for v in m.verts:
        uv = atlas_xy(place, v['chart'], v['cu'], v['cv'], dens)
        qt.append([round(min(1.0, max(0.0, x / gc.ATLAS)) * 65535) for x in uv])
    idx = [i for t in m.tris for i in t[:3]]

    def rows(fmt, rs): return b''.join(struct.pack('<' + fmt, *r) for r in rs)
    parts = [(rows('3f', P), 12), (rows('3bx', qn), 4), (rows('2H', qt), 4),
             (struct.pack('<%dH' % len(idx), *idx), None), (jpeg, None)]
    views = []; binb = b''
    for data, st in parts:
        while len(binb) % 4: binb += b'\0'
        view = {'buffer': 0, 'byteOffset': len(binb), 'byteLength': len(data)}
        if st: view['byteStride'] = st
        views.append(view); binb += data
    while len(binb) % 4: binb += b'\0'

    gl = {
        'asset': {'version': '2.0', 'generator': 'gen_%s.py' % name},
        'extensionsUsed': ['KHR_mesh_quantization'], 'extensionsRequired': ['KHR_mesh_quantization'],
        'scene': 0, 'scenes': [{'nodes': [0]}],
        'nodes': [{'name': name, 'mesh': 0}],
        'meshes': [{'name': name, 'primitives': [{
            'attributes': {'POSITION': 0, 'NORMAL': 1, 'TEXCOORD_0': 2}, 'indices': 3, 'material': 0}]}],
        'materials': [{'name': name, 'pbrMetallicRoughness': {
            'baseColorTexture': {'index': 0}, 'metallicFactor': 0.0, 'roughnessFactor': 1.0}}],
        'textures': [{'source': 0, 'sampler': 0}],
        'samplers': [{'magFilter': 9728, 'minFilter': 9728}],
        'images': [{'bufferView': 4, 'mimeType': 'image/jpeg'}],
        'accessors': [
            {'bufferView': 0, 'componentType': 5126, 'count': len(P), 'type': 'VEC3',
             'min': [min(p[j] for p in P) for j in range(3)], 'max': [max(p[j] for p in P) for j in range(3)]},
            {'bufferView': 1, 'componentType': 5120, 'normalized': True, 'count': len(P), 'type': 'VEC3'},
            {'bufferView': 2, 'componentType': 5123, 'normalized': True, 'count': len(P), 'type': 'VEC2'},
            {'bufferView': 3, 'componentType': 5123, 'count': len(idx), 'type': 'SCALAR'},
        ],
        'bufferViews': views, 'buffers': [{'byteLength': len(binb)}],
    }
    js = json.dumps(gl, separators=(',', ':')).encode()
    while len(js) % 4: js += b' '
    out = struct.pack('<III', 0x46546C67, 2, 28 + len(js) + len(binb)) + struct.pack('<II', len(js), 0x4E4F534A) + js \
        + struct.pack('<II', len(binb), 0x004E4942) + binb
    open(out_path, 'wb').write(out)
    print('wrote %s: %d triangles, %d vertices, %d bytes (texture %d)' % (out_path, len(m.tris), len(P), len(out), len(jpeg)))

if __name__ == '__main__':
    if len(sys.argv) < 3 or sys.argv[1] not in ('texture', 'glb'):
        sys.exit('usage: gen_cadr.py texture out.png | glb texture.jpg out.glb')
    m = build()
    scale_charts(m)
    dens, place = pack_skyline(m, gc.ATLAS, gc.PAD)
    print('%d triangles, %d charts, %.0f texels per meter' % (len(m.tris), len(m.charts), dens), file=sys.stderr)
    if sys.argv[1] == 'texture':
        gc.shade_texel = shade
        img = bake(m, dens, place)
        n = gc.ATLAS
        data = [bytearray(max(0, min(255, int(v + 0.5))) for x in range(n) for v in (img[y * n + x] or [0, 0, 0])) for y in range(n)]
        open(sys.argv[2], 'wb').write(png_encode(n, n, data))
    else:
        write_glb(m, dens, place, open(sys.argv[2], 'rb').read(), sys.argv[3])
