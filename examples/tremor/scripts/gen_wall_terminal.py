# Build an original wall-mounted computer terminal as a static, quantized .glb
# for Tremor: a grey and black housing around a recessed screen, for a brush to
# show the screen itself in. The mesh helpers, the atlas and the bake come from
# gen_rotary_cannon.py. Standard library only.
#
# Usage: gen_wall_terminal.py texture out.png          bake the texture atlas
#        gen_wall_terminal.py glb texture.jpg out.glb  write the model with it
# The texture is baked as a PNG and turned into a JPEG in between, e.g. with
# sips -s format jpeg -s formatOptions 85 out.png --out texture.jpg
#
# Model space is in meters, with y up, x to the right of someone facing it, and
# the wall it hangs on at z = 0. It is centred in x, 1.3 m wide (52 map units),
# 0.3 m deep (12 units) and 1.25 m tall (50 units), from y = -0.675 to 0.575. The
# screen's glass is 1 x 0.75 m (40 x 30 units), from 0.35 m above the bottom, and
# 0.175 m out from the wall.
import sys, math, struct, json
import gen_rotary_cannon as gc
from gen_rotary_cannon import Mesh, tube, box, pack, atlas_xy, bake, png_encode, add, sub, mul, dot, cross, norm, fbm, vnoise, hash2

gc.ATLAS = 512
gc.PAD = 3

# --- The housing ---

HW, HH = 0.65, 0.575               # Half the width and height of the body
Z_BACK, Z_BODY, Z_SIDE, Z_FRONT = 0.04, 0.14, 0.215, 0.24
SX, SY0, SY1, Z_GLASS = 0.5, -0.325, 0.425, 0.175
CHIN = -0.455                      # The middle of the strip under the screen
VENT, PLATE, LOCK, LAMPS = -0.315, -0.065, 0.10, 0.345
LIP = 0.03                         # How much wider the recess is at the front

# The corners of the body, pulled in by some and cut off by some
def outline(inset, cut):
    x, y = HW - inset, HH - inset
    return [(x, -y + cut), (x, y - cut), (x - cut, y), (-x + cut, y), (-x, y - cut), (-x, -y + cut), (-x + cut, -y), (x - cut, -y)]

# A convex flat polygon, in a chart laid out on its own plane
def poly(m, part, mat, key, pts, out):
    n = norm(out)
    u = norm(sub(pts[1], pts[0]))
    v = cross(n, u)
    c = [(dot(sub(p, pts[0]), u), dot(sub(p, pts[0]), v)) for p in pts]
    u0 = min(a for a, _ in c); v0 = min(b for _, b in c)
    ch = m.chart(key, max(a for a, _ in c) - u0, max(b for _, b in c) - v0, mat, part)
    vs = [m.vert(p, n, ch, a - u0, b - v0, 0) for p, (a, b) in zip(pts, c)]
    for i in range(1, len(vs) - 1): m.tri(vs[0], vs[i], vs[i + 1], part, n)

# The sides between two outlines, one at each depth. Opposite sides are alike
# but for the light on them, so each has a chart of its own.
def skirt(m, part, mat, key, a, za, b, zb):
    for i in range(len(a)):
        j = (i + 1) % len(a)
        pts = [[a[i][0], a[i][1], za], [a[j][0], a[j][1], za], [b[j][0], b[j][1], zb], [b[i][0], b[i][1], zb]]
        n = cross(sub(pts[1], pts[0]), sub(pts[3], pts[0]))
        mid = [(a[i][0] + a[j][0]) / 2, (a[i][1] + a[j][1]) / 2, 0.0]
        if dot(n, mid) < 0: n = mul(n, -1.0)
        poly(m, part, mat, '%s:%d' % (key, i), pts, n)

# A front part, whose chart is the front of the terminal seen straight on
def flat(m, part, mat, pts, z):
    ch = m.chart('front', 2 * HW, 2 * HH, mat, part)
    vs = [m.vert([x, y, z], [0, 0, 1], ch, x + HW, HH - y, 0) for x, y in pts]
    for i in range(1, len(vs) - 1): m.tri(vs[0], vs[i], vs[i + 1], part, [0, 0, 1])

# A tube with a flat cap on its end, or on both. The caps have no middle corner,
# which saves two triangles each over those of tube().
def rod(m, part, mat, key, p0, p1, r0, r1, sides, both=False):
    tube(m, part, 0, mat, key, p0, p1, r0, r1, sides)
    d = norm(sub(p1, p0))
    u, v = gc.basis(d)
    ends = [(p1, r1, d)] + ([(p0, r0, mul(d, -1.0))] if both else [])
    for p, r, n in ends:
        pts = [add(p, add(mul(u, r * math.cos(a)), mul(v, r * math.sin(a)))) for a in (2 * math.pi * i / sides for i in range(sides))]
        poly(m, part, mat, key + ':cap', pts, n)

def build():
    m = Mesh()

    # The plate it is bolted to the wall by. Nothing faces the wall.
    p = m.part('plate', 'dark')
    skirt(m, p, 'dark', 'plate', outline(0.13, 0.06), 0.0, outline(0.13, 0.06), Z_BACK)

    # The body, which flares out from the plate, then the sides of the front and
    # their bevel
    p = m.part('body', 'body')
    o, f = outline(0.0, 0.09), outline(0.025, 0.08)
    skirt(m, p, 'body', 'body', outline(0.10, 0.07), Z_BACK, o, Z_BODY)
    p = front = m.part('front', 'front')
    skirt(m, p, 'front', 'side', o, Z_BODY, o, Z_SIDE)
    skirt(m, p, 'front', 'bevel', o, Z_SIDE, f, Z_FRONT)

    # The front around the opening: a strip along each side and a corner
    # piece between them
    hx, h0, h1 = SX + LIP, SY0 - LIP, SY1 + LIP
    c = [(hx, h0), (hx, h1), (-hx, h1), (-hx, h0)]
    flat(m, p, 'front', [f[0], f[1], c[1], c[0]], Z_FRONT)
    flat(m, p, 'front', [f[1], f[2], c[1]], Z_FRONT)
    flat(m, p, 'front', [f[2], f[3], c[2], c[1]], Z_FRONT)
    flat(m, p, 'front', [f[3], f[4], c[2]], Z_FRONT)
    flat(m, p, 'front', [f[4], f[5], c[3], c[2]], Z_FRONT)
    flat(m, p, 'front', [f[5], f[6], c[3]], Z_FRONT)
    flat(m, p, 'front', [f[6], f[7], c[0], c[3]], Z_FRONT)
    flat(m, p, 'front', [f[7], f[0], c[0]], Z_FRONT)

    # The recess, and the dark glass at the back of it
    g = [(SX, SY0), (SX, SY1), (-SX, SY1), (-SX, SY0)]
    p = m.part('recess', 'bezel')
    for i in range(4):
        j = (i + 1) % 4
        pts = [[c[i][0], c[i][1], Z_FRONT], [c[j][0], c[j][1], Z_FRONT], [g[j][0], g[j][1], Z_GLASS], [g[i][0], g[i][1], Z_GLASS]]
        n = cross(sub(pts[1], pts[0]), sub(pts[3], pts[0]))
        if n[2] < 0: n = mul(n, -1.0)
        poly(m, p, 'bezel', 'recess:%d' % i, pts, n)
    # It shares the chart of the front, so it is part of it
    flat(m, front, 'front', g, Z_GLASS)

    # A handle up each side
    p = m.part('handles', 'steel')
    for s in (-1, 1):
        x = s * 0.578
        for k, y in (('lo', -0.10), ('hi', 0.20)):
            tube(m, p, 0, 'steel', 'post_' + k, [x, y, Z_FRONT], [x, y, 0.283], 0.015, 0.015, 4, a0=math.pi / 4)
        rod(m, p, 'steel', 'bar', [x, -0.13, 0.283], [x, 0.23, 0.283], 0.017, 0.017, 6, True)

    # Bolts at the corners
    p = m.part('bolts', 'steel')
    for x in (-0.565, 0.565):
        for y in (SY0 - 0.11, SY1 + 0.05):
            rod(m, p, 'steel', 'bolt', [x, y, Z_FRONT], [x, y, Z_FRONT + 0.012], 0.024, 0.021, 6)

    # Under the screen: slats over the vent, a lock, and three lamps
    p = m.part('slats', 'dark')
    for i in range(4):
        box(m, p, 0, 'slat', 'slat', [VENT, CHIN + 0.054 - 0.036 * i, Z_FRONT + 0.006], [0.15, 0.010, 0.008], skip=('nz', 'px', 'nx'))
    p = m.part('lock', 'steel')
    rod(m, p, 'steel', 'lock', [LOCK, CHIN, Z_FRONT], [LOCK, CHIN, Z_FRONT + 0.016], 0.034, 0.031, 8)
    for k, dx in (('green', -0.075), ('amber', 0.0), ('off', 0.075)):
        p = m.part('lamp_' + k, 'lamp_' + k)
        box(m, p, 0, 'lamp_' + k, 'lamp_' + k, [LAMPS + dx, CHIN, Z_FRONT + 0.006], [0.022, 0.016, 0.008], skip=('nz',))

    # Two cables, out of the bottom and into the wall
    p = m.part('cables', 'cable')
    for x in (-0.22, -0.08):
        tube(m, p, 0, 'steel', 'gland', [x, -HH + 0.02, 0.10], [x, -HH - 0.035, 0.10], 0.032, 0.028, 6, cap1=True)
        pts = [[x, -HH - 0.03, 0.10], [x, -HH - 0.07, 0.06], [x, -HH - 0.078, 0.0]]
        for i in range(2):
            tube(m, p, 0, 'cable', 'cable%d' % i, pts[i], pts[i + 1], 0.022, 0.022, 6)
    return m

# --- The paint ---

MATS = {'front': (108, 110, 114), 'body': (54, 56, 60), 'dark': (34, 35, 38), 'slat': (46, 47, 50), 'bezel': (18, 19, 21),
        'steel': (138, 141, 146), 'cable': (26, 26, 28), 'lamp_green': (92, 226, 120), 'lamp_amber': (246, 176, 66), 'lamp_off': (62, 24, 22)}

# The seam under the screen
SEAM = SY0 - LIP - 0.025

def shade(mat, cu, cv, chart, p, n, edge, ao):
    r, g, b = MATS[mat]
    if mat.startswith('lamp'):
        k = 1.0 if n[2] > 0.5 else 0.7
        return [r * k, g * k, b * k]
    k = 0.92 + 0.16 * fbm(cu * 14, cv * 14, 3)
    if mat in ('front', 'body', 'dark'): k *= 0.95 + 0.10 * hash2(int(cu * 300), int(cv * 300), 5)
    if mat == 'steel': k *= 0.9 + 0.2 * vnoise(cu * 120, cv * 20, 7)
    if chart == 'front' and p[2] < Z_GLASS + 0.01:
        # The glass, with a faint sheen across it
        k = 1.0 + 0.5 * max(0.0, 1.0 - abs(p[0] + 0.5 * p[1] - 0.2) / 0.16)
        return [15 * k, 18 * k, 20 * k]
    if chart == 'front':
        x, y = p[0], p[1]
        # A black surround to the opening
        if abs(x) < SX + LIP + 0.022 and SY0 - LIP - 0.022 < y < SY1 + LIP + 0.022: r, g, b, k = 30, 31, 33, k
        # The vent behind the slats
        elif abs(x - VENT) < 0.165 and abs(y - CHIN) < 0.076: r, g, b = 14, 14, 15
        # A nameplate, and the dark panel the lamps are in
        elif abs(x - LAMPS) < 0.125 and abs(y - CHIN) < 0.04: r, g, b = 26, 27, 29
        elif abs(x - PLATE) < 0.07 and abs(y - CHIN) < 0.03:
            r, g, b = 168, 170, 172
            if abs(y - CHIN - 0.008) < 0.005 and abs(x - PLATE) < 0.055: r, g, b = 40, 40, 42
            if abs(y - CHIN + 0.012) < 0.004 and -0.055 < x - PLATE < 0.02: r, g, b = 70, 70, 72
        # Seams between the panels of the front
        elif abs(y - SEAM) < 0.004 or (abs(abs(x) - SX) < 0.004 and y < SEAM): k *= 0.55
        else:
            # Streaks of grime running down it
            k *= 1.0 - 0.18 * max(0.0, vnoise(x * 34, y * 3, 13) - 0.45)
    if mat == 'steel' and chart == 'lock:cap':
        if abs(p[0] - LOCK) < 0.005 and abs(p[1] - CHIN) < 0.018: k *= 0.2
    col = [r * k, g * k, b * k]
    if edge is not None and mat in ('front', 'body', 'slat'):
        w = 0.45 * max(0.0, 1.0 - edge / 0.007) * (0.35 + 0.65 * vnoise(p[0] * 22 + p[2] * 9, p[1] * 22, 21))
        col = [c + (188 - c) * w for c in col]
    return col

# --- Writing the .glb ---

def write_glb(m, dens, place, jpeg, out_path):
    P = [v['p'] for v in m.verts]
    # Positions are left as floats, in meters: the game takes a model's size from
    # them alone, without the scale of its node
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
        'asset': {'version': '2.0', 'generator': 'gen_wall_terminal.py'},
        'extensionsUsed': ['KHR_mesh_quantization'], 'extensionsRequired': ['KHR_mesh_quantization'],
        'scene': 0, 'scenes': [{'nodes': [0]}],
        'nodes': [{'name': 'wall_terminal', 'mesh': 0}],
        'meshes': [{'name': 'wall_terminal', 'primitives': [{
            'attributes': {'POSITION': 0, 'NORMAL': 1, 'TEXCOORD_0': 2}, 'indices': 3, 'material': 0}]}],
        'materials': [{'name': 'wall_terminal', 'pbrMetallicRoughness': {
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
        sys.exit('usage: gen_wall_terminal.py texture out.png | glb texture.jpg out.glb')
    m = build()
    dens, place = pack(m)
    print('%d triangles, %d charts, %.0f texels per meter' % (len(m.tris), len(m.charts), dens), file=sys.stderr)
    if sys.argv[1] == 'texture':
        gc.shade_texel = shade
        img = bake(m, dens, place)
        n = gc.ATLAS
        data = [bytearray(max(0, min(255, int(v + 0.5))) for x in range(n) for v in (img[y * n + x] or [0, 0, 0])) for y in range(n)]
        open(sys.argv[2], 'wb').write(png_encode(n, n, data))
    else:
        write_glb(m, dens, place, open(sys.argv[2], 'rb').read(), sys.argv[3])
