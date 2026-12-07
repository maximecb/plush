# Generate Tremor's glass_canyon map: a night avenue between towers, with an
# elevated railway along one side, glass skybridges across it, back lanes round
# the blocks and a floodlit tower closing the far end. It reads the sizes of
# the textures from ../textures.
# Standard library only.
#
# Usage: gen_glass_canyon.py out.map
#
# This overwrites the file, so any edits made to the map since in TrenchBroom are
# lost if it is given examples/tremor/maps/glass_canyon.map.
import sys, math, itertools, struct, random
from pathlib import Path

if len(sys.argv) != 2:
    sys.exit('usage: gen_glass_canyon.py out.map')

TEX = Path(__file__).resolve().parent.parent / 'textures'

_sz={}
def size(n):
    if n not in _sz:
        _sz[n]=struct.unpack('>II',(TEX/(n+'.png')).read_bytes()[16:24])
    return _sz[n]
# How a texture lies on a face
class Spec:
    # The mode is 'world' to align it to the world, 'fit' to show it whole on
    # the face, or 'align' to start it at the face's top left corner
    def __init__(s,name,scale=1,mode='world',su=0,sv=0,rot=False):
        s.name,s.scale,s.mode,s.su,s.sv,s.rot=name,scale,mode,su,sv,rot
def fit(n): return Spec(n,mode='fit')
def al(n,scale=1,su=0,sv=0): return Spec(n,scale,'align',su,sv)
def sc(n,scale,su=0,sv=0): return Spec(n,scale,'world',su,sv)
def num(v):
    v=round(v,4); return str(int(v)) if v==int(v) else repr(v)
def sub(a,b): return tuple(x-y for x,y in zip(a,b))
def cross(a,b): return (a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0])
def dot(a,b): return sum(x*y for x,y in zip(a,b))
def norm(a):
    l=math.sqrt(dot(a,a)); return tuple(x/l for x in a)
# The line of the file for a face, given its corners and its normal
def face(verts,n,spec):
    if isinstance(spec,str): spec=Spec(spec)
    ax=max(range(3),key=lambda i:(abs(n[i])+(0.001 if i==2 else 0)))
    if ax==2: U=(1,0,0);V=(0,-1,0)
    elif ax==0: U=(0,1 if n[0]>0 else -1,0);V=(0,0,-1)
    else: U=(-1 if n[1]>0 else 1,0,0);V=(0,0,-1)
    if spec.rot: U,V=V,U
    us=[dot(v,U) for v in verts]; vs=[dot(v,V) for v in verts]
    w,h=size(spec.name) if spec.name!='skip' else (32,32)
    if spec.mode=='fit':
        a=(max(us)-min(us))/w;b=(max(vs)-min(vs))/h
        ou=-min(us)/a;ov=-min(vs)/b
    else:
        a=b=spec.scale
        if spec.mode=='align': ou=-min(us)/a+spec.su;ov=-min(vs)/b+spec.sv
        else: ou,ov=spec.su,spec.sv
        ou%=w;ov%=h
    # Three points with (p1-p2)x(p3-p2) along the normal
    p=None
    for t in itertools.permutations(verts,3):
        c=cross(sub(t[0],t[1]),sub(t[2],t[1]))
        if dot(c,n)>1e-6: p=t;break
    pts=' '.join('( '+' '.join(num(x) for x in q)+' )' for q in p)
    return f"{pts} {spec.name} [ {' '.join(map(str,U))} {num(ou)} ] [ {' '.join(map(str,V))} {num(ov)} ] 0 {num(a)} {num(b)}"
# The brushes and entities of the map. Positions are in meters, in the game's axes.
class Map:
    def __init__(s): s.out=[];s.gid=0;s.ents=[];s.nb=0;s.cur=None;s.fb=[];s.bb=[];s.log=[];s.nl=0
    def group(s,name,com):
        s.flush(); s.gid+=1; s.cur=(name,com); s.br=[];s.fb=[];s.ge=[]
    def flush(s):
        if not s.cur: return
        n,c=s.cur; o=s.out
        o.append(f'// {n}: {c}')
        o+=['{','"classname" "func_group"','"_tb_type" "_tb_group"',f'"_tb_name" "{n}"',f'"_tb_id" "{s.gid}"']
        for b in s.br: o+=['{']+b+['}']
        o+=['}']
        for keys,bs in s.fb:
            o+=['{']+[f'"{k}" "{v}"' for k,v in keys]+[f'"_tb_group" "{s.gid}"']
            for b in bs: o+=['{']+b+['}']
            o+=['}']
        for keys in s.ge:
            o+=['{']+[f'"{k}" "{v}"' for k,v in keys]+[f'"_tb_group" "{s.gid}"','}']
        o.append(''); s.cur=None
    # The convex hull of some points. top, bot, slope and n, s, e, w give the
    # textures of its faces that way.
    def hull(self,pts,tex,to=None,**f):
        self.bb.append([f(p[i] for p in pts) for f in (min,max) for i in range(3)])
        P=[tuple(round(c*40,3) for c in (x,z,y)) for x,y,z in pts]
        P=list(dict.fromkeys(P)); c0=tuple(sum(p[i] for p in P)/len(P) for i in range(3))
        seen={}
        for t in itertools.combinations(P,3):
            n=cross(sub(t[1],t[0]),sub(t[2],t[0]))
            if dot(n,n)<1e-6: continue
            n=norm(n);d=dot(n,t[0])
            if dot(n,c0)>d: n=tuple(-x for x in n);d=-d
            if all(dot(n,p)<=d+0.01 for p in P):
                k=tuple(round(x,3)+0.0 for x in n)
                if k not in seen: seen[k]=(n,[p for p in P if abs(dot(n,p)-d)<0.02])
        b=[]
        for n,vs in seen.values():
            if 0.5<n[2]<0.95 and 'slope' in f: k='slope'
            elif n[2]>0.5: k='top'
            elif n[2]<-0.5: k='bot'
            elif abs(n[0])>=abs(n[1]): k='e' if n[0]>0 else 'w'
            else: k='n' if n[1]>0 else 's'
            # No one stands high enough to see a top above the lift's head house
            if k=='top' and min(v[2] for v in vs)>HIDE_ABOVE*40: b.append(face(vs,n,'skip')); continue
            b.append(face(vs,n,f.get(k,tex)))
        assert len(b)>=4,pts
        self.nb+=1
        (self.br if to is None else to).append(b)
    def box(self,x0,y0,z0,x1,y1,z1,tex,to=None,**f):
        assert x1>x0 and y1>y0 and z1>z0,(x0,y0,z0,x1,y1,z1)
        self.hull([(x,y,z) for x in (x0,x1) for y in (y0,y1) for z in (z0,z1)],tex,to,**f)
    # A prism: a polygon across two axes, run along the third
    def prism(self,axis,poly,a,b,tex,to=None,**f):
        pts=[]
        for u,v in poly:
            for t in (a,b): pts.append({'x':(t,v,u),'z':(u,v,t),'y':(u,t,v)}[axis])
        self.hull(pts,tex,to,**f)
    def brush_ent(s,keys):
        l=[]; s.fb.append((keys,l)); return l
    def ent(s,cls,x,y,z,**k):
        s.log.append((cls,x,y,z))
        s.ge.append([('classname',cls),('origin',f'{num(x*40)} {num(z*40)} {num(y*40)}')]+[(('_'+a[1:]) if a.startswith('_') else a,v) for a,v in k.items()])
    # Both kinds of light are scaled here, to set the level over the whole map
    def light(s,x,y,z,rad,br,col): s.nl+=1; s.ent('light',x,y,z,radius=num(rad*1.2*40),brightness=num(br*1.6),_color=col)
    def spot(s,x,y,z,rad,br,col,mangle='0 -90 0',inner=50,cone=85):
        s.nl+=1
        s.ent('light_spot',x,y,z,radius=num(rad*1.3*40),brightness=num(br*2.3),_color=col,mangle=mangle,_inner_cone=str(inner),_cone=str(cone))

# A box with boxes cut out of it, as the boxes that are left. Each is
# x0, y0, z0, x1, y1, z1.
def carve(b,holes):
    for i,h in enumerate(holes):
        if all(h[k]<b[k+3] and h[k+3]>b[k] for k in range(3)):
            out=[]; rest=list(b)
            for k in range(3):
                if rest[k]<h[k]:
                    p=list(rest); p[k+3]=h[k]; out.append(p); rest[k]=h[k]
                if rest[k+3]>h[k+3]:
                    p=list(rest); p[k]=h[k+3]; out.append(p); rest[k+3]=h[k+3]
            others=holes[:i]+holes[i+1:]
            return [q for p in out for q in carve(tuple(p),others)]
    return [tuple(b)]
# Build a box with holes in it. The faces on its outside take outer's texture
# for that side, and the faces round the holes take inner, or with floor and
# ceiling, those for the floors and ceilings of the holes.
def solid(b,holes,inner,outer={},floor=None,ceiling=None):
    within={'top':floor or inner,'bot':ceiling or inner}
    for p in carve(b,holes):
        f={}
        for k,(lo,hi) in enumerate((('w','e'),('bot','top'),('s','n'))):
            f[lo]=outer.get(lo,inner) if abs(p[k]-b[k])<1e-6 else within.get(lo,inner)
            f[hi]=outer.get(hi,inner) if abs(p[k+3]-b[k+3])<1e-6 else within.get(hi,inner)
        m.box(*p,inner,**f)

# --- The pieces it is made of ---

# The height above which tops are never seen
HIDE_ABOVE=48.0

# How far trim stands off a wall
GAP=.01

random.seed(23)
m=Map()
CP='concrete_panel'; C='concrete_01'; CS='concrete_stained'; CW='concrete_white'; ASP='asphalt_01'; MD='metal_dark'; SK='skip'; MT='metal_01'
WIN=Spec('window_dark',1,'world',0,64)
# For fronts whose floors are at multiples of 3.2 m
WIN0=Spec('window_dark',1,'world',0,0)
# The floors between two heights
def nfl(a,b): return int(round((b-a)/3.2))
AMB='255 172 96'; COOL='214 232 255'; WHT='255 240 214'; RED='255 60 40'; CYAN='110 215 255'; PINK='255 100 190'; FLOOD='255 214 156'

def street_lamp(x,z,dx,y=0.0,h=6.4,br=0.85,rad=14):
    m.box(x-.3,y,z-.3,x+.3,y+.6,z+.3,C)
    m.box(x-.1,y+.6,z-.1,x+.1,y+h,z+.1,MT)
    xa,xb=sorted((x-.1*dx,x+dx*1.5))
    m.box(xa,y+h,z-.1,xb,y+h+.15,z+.1,MT)
    xc,xd=sorted((x+dx*1.0,x+dx*2.0))
    m.box(xc,y+h-.2,z-.25,xd,y+h,z+.25,MT,bot=fit('light_panel_amber'))
    m.spot((xc+xd)/2,y+h-.4,z,rad,br,AMB,inner=45,cone=80)
def ceil_lamp(x,yc,z,w=1.6,d=.8,tex='light_office',br=.5,rad=9,col=COOL,drop=.1,inner=50,cone=85):
    m.box(x-w/2,yc-drop,z-d/2,x+w/2,yc,z+d/2,MT,bot=fit(tex))
    m.spot(x,yc-drop-.15,z,rad,br,col,inner=inner,cone=cone)
def barrel(x,y,z,tex='rust_01'):
    r=.4; pts=[]
    for i in range(8):
        a=math.pi/8+i*math.pi/4
        for yy in (y,y+1.1): pts.append((round(x+r*math.cos(a),3),yy,round(z+r*math.sin(a),3)))
    m.hull(pts,tex)
def fire_barrel(x,y,z,br=.75):
    barrel(x,y,z)
    m.ent('flame',x,y+1.05,z,size='36')
    m.light(x,y+1.9,z,9,br,'255 140 60')
def crate(x,y,z,s=1.6,tex='crate_wood'):
    m.box(x-s/2,y,z-s/2,x+s/2,y+s,z+s/2,fit(tex))
def container(x0,y,z0,lx,lz,tex):
    f=dict(n=tex,s=tex,e=fit('door_grate'),w=fit('door_grate')) if lx>lz else dict(e=tex,w=tex,n=fit('door_grate'),s=fit('door_grate'))
    m.box(x0,y,z0,x0+lx,y+2.6,z0+lz,tex,top='rust_01',**f)
def jersey(axis,c,a,b,y):
    m.prism(axis,[(c-.3,y),(c+.3,y),(c+.3,y+.1),(c+.12,y+.45),(c+.09,y+.9),(c-.09,y+.9),(c-.12,y+.45),(c-.3,y+.1)],a,b,C)
def mark(x0,z0,x1,z1,y=-.2): m.box(x0,y+GAP,z0,x1,y+.025,z1,CW,bot=SK)

# A box set out from the plane c of a front facing side, over u0..u1 along
# it and y0..y1 up it, d deep. With gap, it stands that far off the plane, so
# that it doesn't cut the wall behind it into pieces, and its back isn't drawn.
OPP={'e':'w','w':'e','n':'s','s':'n'}
def out(side,c,u0,u1,y0,y1,d,t,to=None,gap=0,**f):
    sg=1 if side in 'en' else -1
    p,q=sorted((c+sg*gap,c+sg*d))
    if gap: f[OPP[side]]=SK
    if side in 'ew': m.box(p,y0,u0,q,y1,u1,t,to,**f)
    else: m.box(u0,y0,p,u1,y1,q,t,to,**f)

# A front of bands at each floor and fins up it, over windows. side is the way
# it faces, c the plane of the glass, a0..a1 its extent, y0 its first band and
# n the floors above it. lit is the share of windows with their lights on.
def facade(side,c,a0,a1,y0,n,lit=.16,band=.35,bh=.6,btex=CP,fin=.55,fw=.3,ftex=C,fstep=6.4,fins=True,bands=True,st=3.2,cool=.33,corners=True):
    n=int(round(n))
    for i in range(n+1 if bands else 0):
        y=y0+i*st
        out(side,c,a0,a1,y-bh,y+bh,band,btex,gap=GAP)
    if fins:
        k=int(round((a1-a0)/fstep))
        for i in range(k+1):
            if not corners and i in (0,k): continue
            u=a0+i*(a1-a0)/k
            lo=max(a0,u-fw);hi=min(a1,u+fw)
            out(side,c,lo,hi,y0-bh,y0+n*st+bh,fin,ftex,gap=GAP)
    bays=int(round((a1-a0)/st))
    for i in range(n):
        for b in range(bays):
            if random.random()<lit:
                u=a0+b*st; y=y0+i*st+.6
                t='light_window_cool' if random.random()<cool else 'light_window_warm'
                out(side,c,u+.05,u+st-.05,y,y+2.0,.04,SK,gap=GAP,**{side:al(t,1,0,24)})
# A row of lit shop windows at the foot of a building, with the light they give
def shops(side,c,a0,a1,y=0.0,h=3.2,every=2,col='255 190 120',br=.45,skip=()):
    bays=int(round((a1-a0)/3.2)); sg=1 if side in 'en' else -1
    # A dark metal shopfront behind the panes, so the wall's windows don't show between them
    out(side,c,a0,a1,y,y+h,.02,MD,gap=GAP)
    for b in range(bays):
        u=a0+b*3.2
        if b in skip: continue
        out(side,c,u+.2,u+3.0,y+.3,y+h-.3,.05,SK,gap=GAP,**{side:fit('light_window_warm')})
        if b%every==0:
            lx,lz=(c+sg*1.2,u+1.6) if side in 'ew' else (u+1.6,c+sg*1.2)
            m.light(lx,y+2.0,lz,7,br,col)
    out(side,c,a0,a1,y+h,y+h+.5,.3,MD)
# A lamp on the ground that throws its light up a wall. side is the way the
# wall faces, and the lamp stands off from it by off.
def uplight(side,c,u,y,off=1.2,rad=34,br=1.0,col=FLOOD,pitch=78,inner=14,cone=30):
    sg=1 if side in 'en' else -1
    yaw={'e':180,'w':0,'n':270,'s':90}[side]
    if side in 'ew':
        x=c+sg*off; m.box(x-.3,y,u-.3,x+.3,y+.3,u+.3,MD,top=fit('light_panel_white')); m.spot(x,y+.45,u,rad,br,col,mangle=f'{yaw} {pitch} 0',inner=inner,cone=cone)
    else:
        z=c+sg*off; m.box(u-.3,y,z-.3,u+.3,y+.3,z+.3,MD,top=fit('light_panel_white')); m.spot(u,y+.45,z,rad,br,col,mangle=f'{yaw} {pitch} 0',inner=inner,cone=cone)
# A lamp on a wall over a lane or a side street, lighting the wall and the ground
def wall_lamp(side,c,u,y=3.4,tex='light_panel_amber',col=AMB,br=.6,rad=11):
    out(side,c,u-.5,u+.5,y,y+.25,.45,MT,bot=fit(tex))
    sg=1 if side in 'en' else -1
    if side in 'ew': m.light(c+sg*1.0,y-.4,u,rad,br,col)
    else: m.light(u,y-.4,c+sg*1.0,rad,br,col)
# A neon tube up a corner or across a crown, glowing on what is around it
def tube(x0,y0,z0,x1,y1,z1,tex,col,lights=(),br=.6,rad=10,**f):
    b=m.brush_ent([('classname','func_brush'),('light','15')])
    m.box(x0,y0,z0,x1,y1,z1,fit(tex),b,**f)
    for (x,y,z) in lights: m.light(x,y,z,rad,br,col)

# --- ground ---
m.group('Ground','x -70.4..70.4, z -64..108.8; the roads are at y -0.2 and the sidewalks at 0')
# One slab of asphalt under every street, and a sidewalk slab under each block
m.box(-49.6,-1.4,-64,49.6,-.2,108.8,ASP)
for x0,z0,x1,z1 in ((-70.4,-64,-49.6,108.8),(49.6,-64,70.4,108.8),(-43.2,-64,-9.6,-24.0),(-43.2,-14.4,-9.6,46.4),(-43.2,52.8,-9.6,89.6),
                    (-9.6,-64,-6.4,89.6),(6.4,-64,16,89.6),(16,-64,43.2,-41.6),(16,-33.6,43.2,40.0),(16,46.4,43.2,89.6),(-49.6,102.4,49.6,108.8)):
    m.box(x0,-1.4,z0,x1,0,z1,CP)
# The ground beyond the blocks, seen from up high
m.box(-200,-2.4,-200,200,-1.4,240,ASP)
z=-62.4
while z<88:
    mark(-.1,z,.1,z+2.4); z+=4.8
for x in (-5.6,-4.0,-2.4,-.8,.8,2.4,4.0): mark(x,86.4+.4,x+.8,89.6-.4)
for z in (-36.8,):
    for x in (-5.6,-4.0,-2.4,-.8,.8,2.4,4.0): mark(x,z,x+.8,z+3.2)
x=-48
while x<48:
    if abs(x+1.2)>8: mark(x,95.9,x+2.4,96.1)
    x+=4.8

# --- south end ---
m.group('South end','the block across the avenue and the lanes behind the start, x -70.4..70.4, z -76.8..-64')
solid((-70.4,-1.4,-76.8,70.4,27.8,-64),[(-6.4,-1.4,-76.8,6.4,5.6,-64),(6.4,9.6,-76.8,14.4,15.2,-64)],CP,dict(n=WIN,s=SK,w=SK,e=SK))
m.box(-6.4,-1.4,-66.4,6.4,5.6,-65.6,MD,n=fit('hazard_wall'))
m.box(-6.4,-1.4,-76.8,6.4,-.2,-66.4,ASP); m.box(-6.4,-1.4,-65.6,6.4,-.2,-64,ASP)
m.box(6.4,9.6,-65.6,14.4,15.2,-64.8,MD,n=fit('hazard_wall'))
facade('n',-64,-70.4,-6.4,4.8,7,lit=.14,band=.35)
facade('n',-64,14.4,70.4,4.8,7,lit=.14,band=.35)
m.box(-6.4,5.6,-64,14.4,6.8,-63.4,C)
for x in (-3.2,3.2):
    m.box(x-.6,5.0,-64.0,x+.6,5.6,-63.6,MT,bot=fit('light_panel_red')); m.light(x,4.6,-63.2,7,.5,RED)
m.ent('info_player_start',0,-.2,-59.2,angle='90')

# --- avenue ---
m.group('Avenue','x -12.8..16, z -64..86.4: its lamps, and a checkpoint walled off across it')
# Lamps along the west side; the line lights the east side
for z in (-51.2,-25.6,0,25.6,51.2,76.8):
    street_lamp(-7.2,z,1,0,7.2,.85,15)
# A checkpoint the city left behind, burning. Containers wall off the avenue
# from the colonnade to the tower under the line: the way on is round the
# blocks by the lanes, or over it on the line.
for z0,z1 in ((10.4,16.8),(19.2,25.6)): jersey('z',-4.4,z0,z1,-.2)
jersey('x',18.4,2.0,6.0,-.2)
fire_barrel(-2.4,-.2,14.4,.7); fire_barrel(4.0,-.2,21.6,.65)
container(-12.8,0,30.4,6.4,2.4,'corrugated_rust'); container(-6.4,-.2,30.4,6.4,2.4,'corrugated_dark'); container(0,-.2,30.4,6.4,2.4,'corrugated_moss')
container(-3.2,2.4,30.4,6.4,2.4,'corrugated_rust')
for x0,x1 in ((6.4,11.2),(11.2,16)):
    m.box(x0,0,30.4,x1,3.6,30.6,MD,s=fit('door_grate'),n=fit('door_grate'))
for x in (6.4,11.2,15.8):
    m.box(x,0,30.2,x+.2,3.8,30.8,MT)
crate(-2.6,-.2,34.4,1.6,'crate_metal'); crate(-2.8,-.2,36.4,.8,'crate_01'); fire_barrel(3.2,-.2,35.2,.6)
m.ent('claw_cyborg',1.6,-.2,24,angle='270'); m.ent('spider',-3,-.2,-20,angle='270'); m.ent('shotgun_ammo',-.4,-.2,35.6,angle='0')
# Neon blade signs out over the west sidewalk
def blade(z,tex,col,y0=8.0,y1=15.2):
    for y in (y0+.4,y1-.8): m.box(-9.6,y,z-.08,-9.0,y+.4,z+.08,MD)
    m.box(-9.0,y0,z-.12,-7.4,y1,z+.12,MD)
    tube(-8.85,y0+.15,z-.15,-7.55,y1-.15,z+.15,tex,col,[(-6.4,(y0+y1)/2,z)],br=.45,rad=9,e=SK,w=SK,top=SK,bot=SK)
blade(-41.6,'light_panel_rose',PINK); blade(-28.8,'light_panel_cyan',CYAN,9.6,17.6)
blade(60.8,'light_panel_amber',AMB); blade(73.6,'light_panel_green','120 255 150',9.6,16.8)

# --- west side ---
m.group('Hotel','west of the avenue, x -41.6..-9.6, z -64..-25.6, an arcade under fifteen floors')
TOP_W1=4.8+15*3.2+.6
m.box(-41.6,0,-64,-14.4,4.8,-25.6,CP,s=SK)
m.box(-41.6,4.8,-64,-9.6,TOP_W1-3.2*2,-25.6,C,e=WIN,n=WIN,w=WIN,s=SK,bot=CP)
facade('e',-9.6,-64,-25.6,4.8,13,lit=.2)
facade('n',-25.6,-41.6,-9.6,4.8,13,lit=.12,fins=False)
facade('w',-41.6,-64,-25.6,4.8,13,lit=.1,fins=False,band=.3)
# Two setback floors on top
m.box(-41.6,TOP_W1-6.4,-64,-12.8,TOP_W1,-25.6,C,e=WIN,n=WIN,w=WIN,s=SK)
facade('e',-12.8,-64,-25.6,TOP_W1-.6-6.4+3.2,1,lit=.3,fins=False)
facade('e',-12.8,-64,-25.6,TOP_W1-.6-6.4,0,lit=0,fins=False,band=.5)
# The arcade: piers along the avenue, and shop fronts behind them
for z in [-57.6+6.4*i for i in range(5)]+[-26.0]:
    m.prism('y',[(-10.4,z-.4),(-9.6,z-.4),(-9.6,z+.4),(-10.4,z+.4)],0,4.8,C)
    m.box(-14.4,4.2,z-.3,-10.4,4.8,z+.3,C)
CORR=['corrugated_dark','corrugated_rust','corrugated_moss']
for i in range(6):
    z=-60.8+i*6.4
    if i in (1,4):
        m.box(-14.4,0,z-2.4,-14.3,3.2,z+2.4,MD); m.box(-14.35,.3,z-2.2,-14.25,3.0,z+2.2,fit('light_window_warm'))
        m.light(-13.2,2.2,z,7,.45,'255 190 120')
    else:
        t=CORR[i%3]; m.box(-14.4,0,z-2.4,-14.3,3.2,z+2.4,t,e=al(t))
    m.box(-14.4,3.2,z-2.6,-14.0,3.6,z+2.6,C)
    if i not in (1,4): ceil_lamp(-12,4.8,z,d=.5,w=1.6,tex='light_panel_white',br=.45,rad=9,col=WHT)
m.box(-14.4,0,-64,-9.6,4.8,-63.2,CP)
crate(-13.6,0,-28.0,1.6); crate(-13.4,1.6,-28.2,.8,'crate_01')
m.ent('shotgun',-12,0,-52.8,angle='0'); m.ent('shotgun_ammo',-12,0,-50.8,angle='0')
m.ent('health_kit',-13.0,0,-33.6,angle='0')
# Shops round the corner on the side street, and roller doors on the lane
shops('n',-25.6,-38.4,-16.0,h=3.6,every=3)
for z in (-57.6,-44.8):
    out('w',-41.6,z-2.0,z+2.0,0,3.6,.15,MD,w=fit('door_grate'))
wall_lamp('w',-41.6,-38.4)
# Neon down the corner over the side street
tube(-9.6,9.6,-26.0,-9.4,40.0,-25.8,'light_tube_pink',PINK,[(-8.6,16,-25.9),(-8.6,30,-25.9)],br=.45,rad=8)

m.group('Side street west','between the hotel and the glass tower, x -43.2..-9.6, z -25.6..-12.8, from the avenue to the west lane')
container(-33.6,-.2,-22.4,6.4,2.4,'corrugated_rust')
fire_barrel(-19.2,-.2,-16.0,.7); crate(-25.6,-.2,-15.2,1.6); barrel(-24.0,-.2,-16.8,'metal_rusty')
wall_lamp('s',-12.8,-28.8)
m.ent('spider',-22,-.2,-19,angle='0'); m.ent('armor_shard',-36.8,0,-24.8,angle='0')

m.group('Glass tower','west of the avenue, x -41.6..-12.8, z -12.8..44.8, 92 m, over a colonnade')
TOP_W2=4.8+25*3.2+.6
# The ground floor, with a loading dock let into it from the lane
DOCK=(-41.6,0,12.8,-35.2,4.0,22.4)
solid((-41.6,0,-12.8,-12.8,4.8,44.8),[DOCK],'corrugated_dark',dict(e=CP,w=CP,n=CP,s=CP,top=SK,bot=SK),ceiling=CP)
m.box(-41.6,4.8,-12.8,-12.8,TOP_W2,44.8,CP,e=WIN,s=WIN,n=WIN,w=WIN,top=MD,bot=SK)
facade('e',-12.8,-12.8,44.8,8.0,24,lit=.24,bands=False,fin=.7,fw=.15,ftex=MD,fstep=3.2,cool=.6)
for side,c in (('s',-12.8),('n',44.8)):
    facade(side,c,-41.6,-12.8,4.8,25,lit=.2,band=.25,bh=.2,btex=MD,fins=False,cool=.6)
facade('w',-41.6,-12.8,44.8,4.8,25,lit=.1,band=.25,bh=.2,btex=MD,fins=False,cool=.6)
# The crown: a narrower box on top, ringed with pink light
m.box(-41.6,TOP_W2,-6.4,-19.2,TOP_W2+9.6,38.4,MD,e=WIN,w=SK)
facade('e',-19.2,-6.4,38.4,TOP_W2-.6+3.2,2,lit=.5,band=.25,bh=.2,btex=MD,fins=False,cool=.9)
m.box(-12.9,TOP_W2-.2,-12.9,-12.4,TOP_W2+.2,44.9,MD); m.box(-19.3,TOP_W2+9.6,-6.5,-18.8,TOP_W2+10.0,38.5,MD)
tube(-19.19,TOP_W2+9.25,-6.4,-18.99,TOP_W2+9.55,38.4,'light_panel_rose',PINK,[(-18.2,TOP_W2+9.0,4.0),(-18.2,TOP_W2+9.0,28)],br=.5,rad=12)
tube(-12.5,TOP_W2-.6,-12.8,-12.3,TOP_W2-.2,44.8,'light_panel_rose',PINK,[(-11.4,TOP_W2-1.6,0),(-11.4,TOP_W2-1.6,32)],br=.5,rad=12)
for z in (-12.6,44.6): tube(-12.6,9.6,z-.2,-12.3,TOP_W2-.6,z+.2,'light_tube_pink',PINK,[(-11.2,24,z),(-11.2,50,z),(-11.2,76,z)],br=.35,rad=9)
# The colonnade: a canopy on columns, and lamps on it that light the tower
m.box(-12.8,4.8,-12.8,-9.6,5.6,44.8,C,top=CP)
m.box(-9.9,5.6,-12.8,-9.6,6.2,44.8,C)
for i in range(10):
    z=-9.6+i*6.4
    m.box(-10.4,0,z-.4,-9.6,4.8,z+.4,CW)
    if i%2==0 and i<9: uplight('e',-12.8,z+3.2,5.6,off=1.4,rad=34,br=.9,col=FLOOD)
shops('e',-12.8,-12.8,44.8,every=3,col='200 225 255',br=.4)
for i in range(9):
    z=-9.6+i*6.4+3.2
    if i%2==1: ceil_lamp(-11.2,4.8,z,w=1.2,d=1.2,tex='light_square',br=.45,rad=8,col=WHT)
m.ent('health_kit',-11.6,0,22.0,angle='0'); m.ent('claw_cyborg',-11.2,0,12.8,angle='90')

m.group('Side street west, north','between the glass tower and the brick block, x -43.2..-9.6, z 44.8..54.4')
wall_lamp('n',44.8,-27.2)
fire_barrel(-35.2,-.2,49.6,.65); crate(-20.8,-.2,50.4,1.6,'crate_metal')
m.ent('claw_cyborg',-30,-.2,50,angle='0')

m.group('Brick block','west of the avenue, x -41.6..-9.6, z 54.4..86.4, nine floors of brick')
TOP_W3=4.8+8*3.2+.6
m.box(-41.6,4.2,54.4,-9.6,TOP_W3,86.4,'brick_red_small',e=WIN,n=WIN,w=WIN,s=WIN,top=C,bot=SK)
m.box(-41.6,0,54.4,-9.4,4.2,86.4,'brick_tan',top=C)
for side,c,a0,a1,lit in (('e',-9.6,54.4,86.4,.25),('n',86.4,-41.6,-9.6,.25),('s',54.4,-41.6,-9.6,.2),('w',-41.6,54.4,86.4,.12)):
    facade(side,c,a0,a1,4.8,8,lit=lit,band=.3,btex='brick_tan',ftex='brick_tan',fin=.45,cool=.15,fins=side in 'en')
shops('e',-9.4,54.4,86.4,h=3.6,every=2)
shops('n',86.4,-38.4,-9.6,h=3.6,every=2)
shops('s',54.4,-38.4,-12.8,h=3.6,every=3)
wall_lamp('w',-41.6,70.4)
for x0,z0,x1,z1 in ((-10.0,54.4,-9.6,86.4),(-41.6,86.0,-10.0,86.4),(-41.6,54.4,-10.0,54.8),(-41.6,54.8,-41.2,86.0)):
    m.box(x0,TOP_W3,z0,x1,TOP_W3+1.2,z1,'brick_tan')
# A water tank on the roof
for x,z in ((-30.4,60.8),(-27.2,60.8),(-30.4,64.0),(-27.2,64.0)): m.box(x-.15,TOP_W3,z-.15,x+.15,TOP_W3+3.2,z+.15,MD)
r=2.4; pts=[]
for i in range(8):
    a=math.pi/8+i*math.pi/4
    for yy in (TOP_W3+3.2,TOP_W3+7.2): pts.append((round(-28.8+r*math.cos(a),3),yy,round(62.4+r*math.sin(a),3)))
m.hull(pts,'wood_planks_dark')
m.prism('y',[(-28.8+2.6*math.cos(a+math.pi/8),62.4+2.6*math.sin(a+math.pi/8)) for a in [i*math.pi/4 for i in range(8)]],TOP_W3+7.2,TOP_W3+7.4,MD)

# --- east side ---
m.group('East block','east of the avenue, x 16..41.6, z -64..-48, twelve floors')
TOP_E1=4.8+11*3.2+.6
m.box(16,0,-64,41.6,9.6,-48,C,w=WIN,n=CP,e=CP,s=SK,top=CP)
m.box(16,9.6,-64,41.6,TOP_E1,-48,C,w=WIN,n=WIN,e=WIN,s=SK,top=CP,bot=SK)
facade('w',16,-64,-48,4.8,11,lit=.2,band=.4,fin=.5)
facade('n',-48,16,41.6,11.2,9,lit=.15,band=.4,fins=False)
facade('e',41.6,-64,-48,11.2,9,lit=.1,band=.4,fins=False)
shops('w',16,-64,-48,h=3.6,every=2)
m.box(16,TOP_E1,-64,16.4,TOP_E1+1.0,-48,C)
out('e',41.6,-59.2,-54.4,0,3.6,.15,MD,e=fit('door_grate'))

m.group('Stair','x 14.4..30.4, z -48..-41.6, a stair from the side street up to the elevated line')
for i in range(12):
    x=16+.8*i; m.box(x,0,-48,x+.8,.4*(i+1),-44.8,C,top=CP)
m.box(25.6,0,-48,30.4,4.8,-41.6,C,top=CP)
for j in range(12):
    x=25.6-.8*(j+1); m.box(x,0,-44.8,x+.8,4.8+.4*(j+1),-41.6,C,top=CP)
m.box(14.4,8.4,-44.8,16,9.6,-41.6,C,top=CP)
# Rails along both sides of the upper flight, and round the landing
for z0 in (-45.0,-41.8):
    m.prism('z',[(16,8.8),(25.6,4.0),(25.6,5.8),(16,10.6)],z0,z0+.2,MT)
m.box(25.6,4.8,-41.8,30.4,5.8,-41.6,MT); m.box(30.2,4.8,-48,30.4,5.8,-41.8,MT)
m.box(17.6,3.6,-48,18.8,3.9,-47.8,MT,n=fit('light_panel_white')); m.light(18.2,3.6,-46.8,9,.55,WHT)
m.box(27.2,7.4,-48,28.8,7.7,-47.8,MT,n=fit('light_panel_amber')); m.light(28.0,7.4,-46.8,9,.55,AMB)
m.box(17.8,12.2,-32.2,19.0,12.5,-32,MT,s=fit('light_panel_white')); m.light(18.4,12.2,-33.2,9,.55,WHT)
m.ent('shotgun_ammo',28.8,4.8,-46.4,angle='0'); m.ent('spider',28,4.8,-43.6,angle='180')

m.group('Side street east','between the stair and the office tower, x 16..43.2, z -41.6..-33.6, out to the east lane')
wall_lamp('s',-32,40.0)
barrel(34.4,-.2,-40.4,'metal_rusty'); barrel(35.3,-.2,-40.6); crate(22.4,-.2,-40.0,1.6,'crate_wood')

m.group('Office tower','east of the avenue, x 16..41.6, z -32..38.4, 105 m in three steps')
TA=4.8+15*3.2+.6; TB=4.8+24*3.2+.6; TC=4.8+31*3.2+.6
m.box(16,0,-32,41.6,4.4,38.4,CP,w=WIN,top=SK)
m.box(16,4.4,-32,41.6,TA,38.4,CP,w=WIN,s=WIN,n=WIN,e=WIN,top=CP,bot=SK)
for side,c,a0,a1,lit in (('w',16,-32,38.4,.26),('s',-32,16,41.6,.2),('n',38.4,16,41.6,.2),('e',41.6,-32,38.4,.12)):
    facade(side,c,a0,a1,8.0,14,lit=lit,band=.45,bh=.35,btex=CW,fins=False,cool=.5)
m.box(22.4,TA,-25.6,41.6,TB,32,CP,w=WIN,s=WIN,n=WIN,e=WIN,top=CP)
facade('w',22.4,-25.6,32,TA-.6+3.2,nfl(TA,TB)-1,lit=.24,band=.45,bh=.35,btex=CW,fins=False,cool=.5)
facade('s',-25.6,22.4,41.6,TA-.6+3.2,nfl(TA,TB)-1,lit=.2,band=.45,bh=.35,btex=CW,fins=False,cool=.5)
facade('n',32,22.4,41.6,TA-.6+3.2,nfl(TA,TB)-1,lit=.2,band=.45,bh=.35,btex=CW,fins=False,cool=.5)
m.box(28.8,TB,-19.2,41.6,TC,25.6,CP,w=WIN,s=WIN,n=WIN,e=WIN,top=CP)
# Its foot on the side streets and the lane
shops('s',-32,19.2,38.4,h=4.4,every=3,col='200 225 255',br=.4)
for z in (-12.8,19.2):
    out('e',41.6,z-2.4,z+2.4,0,3.6,.15,MD,e=fit('door_grate'))
wall_lamp('e',41.6,3.2,tex='light_panel_white',col='190 235 210')
wall_lamp('n',38.4,28.8)
facade('w',28.8,-19.2,25.6,TB-.6+3.2,nfl(TB,TC)-1,lit=.3,band=.45,bh=.35,btex=CW,fins=False,cool=.6)
facade('s',-19.2,28.8,41.6,TB-.6+3.2,nfl(TB,TC)-1,lit=.2,band=.45,bh=.35,btex=CW,fins=False,cool=.5)
# Cyan light along each setback, and a mast on top with a red lamp
for (x,z0,z1,y) in ((16,-32,38.4,TA),(22.4,-25.6,32,TB),(28.8,-19.2,25.6,TC)):
    tube(x-.25,y-.6,z0,x,y-.2,z1,'light_panel_cyan',CYAN,[(x-1.6,y-1.6,z0+(z1-z0)*.25),(x-1.6,y-1.6,z0+(z1-z0)*.75)],br=.55,rad=14)
for (x,z,y,yy) in ((19.2,-28.8,TA,TB),(25.6,-22.4,TB,TC)):
    uplight('w',x+3.2,z+12.8,y,off=1.6,rad=30,br=.8,col=CYAN,inner=12,cone=28)
    uplight('w',x+3.2,z+38.4,y,off=1.6,rad=30,br=.8,col=CYAN,inner=12,cone=28)
m.box(34.4,TC,1.6,36.0,TC+12.8,3.2,MD); m.box(33.6,TC,.8,36.8,TC+.8,4.0,MT)
m.box(34.8,TC+12.8,2.0,35.6,TC+13.4,2.8,MT,top=fit('light_panel_red'),n=fit('light_panel_red'),s=fit('light_panel_red'),e=fit('light_panel_red'),w=fit('light_panel_red')); m.light(35.2,TC+14.2,2.4,6,.7,RED)
# The lobby under the line
shops('w',16,-32,38.4,h=4.4,every=2,col='200 225 255',br=.45,skip=(9,10))
m.box(15.8,0,-3.2,16,4.4,3.2,MD,w=fit('door_panel'))

# --- the elevated line ---
m.group('Elevated line','x 6.4..14.4, z -64..108.8, its deck at y 9.6 on piers every 12.8 m')
m.box(6.4,8.4,-64,14.4,9.6,108.8,C,top=CP)
for z0,z1 in ((-64,-44.8),(-41.6,64),(67.2,104.0)): m.box(14.4,8.0,z0,14.8,10.6,z1,CP,bot=C)
m.box(6.0,8.0,-64,6.4,10.6,108.8,CP,bot=C)
for x in (7.2,13.2): m.box(x,7.6,-64,x+.4,8.4,108.8,MD)
for zc in (8.4,12.4):
    m.prism('z',[(zc-1.6,9.6),(zc-1.2,9.9),(zc+1.2,9.9),(zc+1.6,9.6)],-64,108.8,'dirt_gravel',top=sc('track_ballast',1),slope='dirt_gravel')
    for r in (-.775,.775): m.box(zc+r-.06,9.9,-64,zc+r+.06,10.05,108.8,MT,e='metal_rusty',w='metal_rusty')
PIERS=[-57.6+12.8*k for k in range(13)]
for z in PIERS:
    m.prism('y',[(9.8,z-.8),(11.0,z-.8),(11.4,z-.4),(11.4,z+.4),(11.0,z+.8),(9.8,z+.8),(9.4,z+.4),(9.4,z-.4)],0,7.2,C)
    m.prism('z',[(6.4,8.4),(14.4,8.4),(14.4,7.8),(12.0,6.8),(8.8,6.8),(6.4,7.8)],z-.8,z+.8,C)
    m.box(9.0,-.2 if z>89 else 0,z-1.2,11.8,.5,z+1.2,C,top=CP)
    if z>89: m.box(9.38,.5,z-.85,11.42,1.4,z+.85,al('hazard_stripes',.5))
# Lamps under the deck, and over the tracks on posts
for z in PIERS[:-1]:
    ceil_lamp(10.4,8.4,z+6.4,w=2.4,d=.6,tex='light_panel_white',br=.55,rad=11,col=COOL)
for z in PIERS:
    if z>100: continue
    m.box(10.3,9.6,z-.1,10.5,15.2,z+.1,MT)
    m.box(8.0,15.2,z-.1,12.8,15.35,z+.1,MT)
    for x in (8.4,12.4):
        m.box(x-.5,15.0,z-.25,x+.5,15.2,z+.25,MT,bot=fit('light_panel_white'))
        m.spot(x,14.8,z,13,.6,COOL,inner=45,cone=80)
# The gangway into the tower on the right
m.box(14.4,8.4,64,16,9.6,67.2,'floor_tread',top=sc('floor_tread',.5))
# Buffer stops at the far end, before the shut portal
for x0,x1 in ((7.2,9.6),(11.2,13.6)):
    m.box(x0,9.9,106.4,x1,10.9,107.2,MD,s=al('hazard_stripes',.5))
crate(8.0,9.9,98.4,1.6,'crate_metal'); crate(12.8,9.9,93.6,1.6,'crate_wood')
m.ent('armor_shard',10.4,9.6,101.6,angle='0'); m.ent('shotgun_ammo',10.4,9.6,104.0,angle='0')
m.ent('claw_cyborg',12.4,9.9,48,angle='270'); m.ent('claw_cyborg',8.4,9.9,84,angle='270')
m.ent('spider',12.4,9.9,16,angle='270'); m.ent('spider',8.4,9.9,-8,angle='270'); m.ent('spider',12.4,9.9,72,angle='270')
m.ent('shotgun_ammo',10.4,9.6,30,angle='0'); m.ent('health_kit',10.4,9.6,60.8,angle='0'); m.ent('armor_shard',10.4,9.6,-20,angle='0')

# --- skybridges ---
m.group('Skybridges','across the avenue from the glass tower to the office tower, at y 25.6 and 44.8')
# A glazed corridor: floor and roof slabs, glass down both sides between
# mullions, and a vestibule at each end that hides the trim of the towers
def skybridge(y,z0,z1,x0=-12.8,x1=16):
    zc=(z0+z1)/2; xa,xb=x0+.8,x1-.6
    m.box(x0,y-.8,z0,x1,y,z1,MD,top='marble_white',bot=CP)
    m.box(x0,y+3.2,z0,x1,y+4.0,z1,MD,bot='ceiling_tile')
    m.box(x0,y,z0,xa,y+3.2,z1,MD); m.box(xb,y,z0,x1,y+3.2,z1,MD)
    m.box(xa+GAP,y,zc-.8,xa+.06,y+2.6,zc+.8,SK,e=fit('door_panel'))
    m.box(xb-.06,y,zc-.8,xb-GAP,y+2.6,zc+.8,SK,w=fit('door_panel'))
    gl=m.brush_ent([('classname','func_brush'),('alpha','0.35'),('light','6')])
    for zz,side in ((z0,'s'),(z1,'n')):
        g0=zz+.1 if side=='s' else zz-.2
        m.box(xa,y,g0,xb,y+3.2,g0+.1,sc('glass_blue',.5),gl)
        a,b=(zz,zz+.3) if side=='s' else (zz-.3,zz)
        for i in range(1,9):
            x=x0+3.2*i; m.box(x-.1,y,a,x+.1,y+3.2,b,CW)
        m.box(xa,y,a,xb,y+.15,b,CW)
        out(side,zz,x0,x1,y-.8,y,.15,CW); out(side,zz,x0,x1,y+3.2,y+4.0,.15,CW)
    # Lit from inside, so the glass glows and the walk across it shows
    for x in (-5.6,1.6,8.8):
        m.box(x-.6,y+3.1,zc-.6,x+.6,y+3.2,zc+.6,MT,bot=fit('light_square'))
        m.spot(x,y+2.95,zc,6,.45,WHT,inner=60,cone=88)
    tube(x0+3.2,y-.95,zc-.3,x1-3.2,y-.8,zc+.3,'light_panel_cyan',CYAN,top=SK)
    m.spot(1.6,y-1.2,zc,y+8,.5,CYAN,inner=40,cone=75)
skybridge(25.6,3.2,9.6)
skybridge(44.8,19.2,25.6)

# --- the tower with the roof terrace ---
m.group('Side street east, north','between the office tower and the terrace tower, x 16..43.2, z 38.4..48')
fire_barrel(36.0,-.2,43.2,.65); container(24.0,-.2,41.0,6.4,2.4,'corrugated_dark')
m.ent('claw_cyborg',33.6,-.2,44.8,angle='180')

m.group('Terrace tower','east of the avenue, x 16..41.6, z 48..86.4, its lobby at y 9.6 off the line and its roof at 41.6')
ROOF=41.6
LOBBY=(16.8,9.6,60.8,28.8,14.4,73.6)
SHAFT=(17.6,14.4,68.8,20.8,ROOF,72.0)
PIT=(17.6,9.0,68.8,20.8,9.6,72.0)
# Niches in the shaft's east wall for its lamps
NICHES=[(20.8,y,69.8,21.0,y+.3,71.0) for y in (16.0,22.4,28.8,35.2)]
DOORWAY=(16,9.6,64,16.8,12.8,67.2)
POCKET=(16.3,12.8,64,16.5,16.0,67.2)
solid((16,0,48,41.6,ROOF,86.4),[LOBBY,SHAFT,PIT,DOORWAY,POCKET]+NICHES,CP,dict(w=WIN0,n=WIN0,s=WIN0,e=WIN0,top=CP,bot=SK),floor='marble_white',ceiling='ceiling_tile')
facade('w',16,48,86.4,12.8,9,lit=.22,band=.4,fin=.5,cool=.3)
facade('n',86.4,16,41.6,12.8,9,lit=.22,band=.4,fin=.5,cool=.3)
facade('s',48,16,41.6,12.8,9,lit=.18,band=.4,fins=False,cool=.3)
facade('e',41.6,48,86.4,12.8,9,lit=.1,band=.4,fins=False,cool=.3)
shops('w',16,48,86.4,h=4.4,every=2)
shops('n',86.4,19.2,41.6,h=4.4,every=2)
m.box(16,4.4,48,16.3,9.6,86.4,CP); m.box(16,4.4,86.4,41.6,9.6,86.7,CP)
# A plain base on the side street and the lane
m.box(16,0,47.7,41.9,9.6,48,CP); m.box(41.6,0,48,41.9,9.6,86.4,CP)
wall_lamp('s',47.7,33.6)
wall_lamp('e',41.9,76.8,tex='light_panel_white',col='190 235 210')
out('e',41.9,57.6,62.4,0,3.6,.15,MD,e=fit('door_grate'))
d=m.brush_ent([('classname','func_door'),('lift','122'),('key','blue')])
m.box(16.3,9.6,64.05,16.5,12.8,67.15,fit('door_panel'),d)
for z0,z1 in ((63.8,64),(67.2,67.4)): m.box(15.85,9.6,z0,16,13.0,z1,MD)
m.box(15.85,12.8,64,16,13.0,67.2,MD)
m.box(15.8,13.4,64.8,16,13.7,66.4,MT,w=fit('light_panel_blue')); m.light(15.0,13.5,65.6,6,.55,'90 140 255')
# The lobby: lit from the ceiling, the lift at its back
for x,z in ((20.8,62.8),(26.4,62.8),(26.4,70.4)): ceil_lamp(x,14.4,z,w=1.2,d=1.2,tex='light_square',br=.36,rad=7,col=WHT)
# Dark panelling round the foot of its walls, and a desk
for x0,z0,x1,z1 in ((16.8,60.8,28.8,61.0),(16.8,73.4,28.8,73.6),(28.6,61.0,28.8,73.4),(16.8,61.0,17.0,64),(16.8,67.2,17.0,68.8)):
    m.box(x0,9.6,z0,x1,10.8,z1,'wood_planks_dark')
m.box(24.0,9.6,66.4,25.2,10.7,70.4,'wood_planks_dark',top='marble_white')
m.box(28.6,10.6,63.2,28.8,12.6,71.2,MD,w=fit('tech_panel_teal'))
e=m.brush_ent([('classname','func_elevator'),('travel',str(int((ROOF-9.6)*40))),('speed','240'),('start','bottom')])
m.box(17.65,ROOF-.4,68.85,20.75,ROOF,71.95,'floor_plate',e,top=fit('floor_plate'))
for y in (16.0,22.4,28.8,35.2):
    m.box(20.8,y,69.8,21.0,y+.3,71.0,MT,w=fit('light_panel_white')); m.light(19.4,y,70.4,5,.45,WHT)
m.box(17.6,9.6,68.6,20.8,9.65,68.8,'hazard_stripes',top=sc('hazard_stripes',.25),bot=SK)
m.ent('claw_cyborg',26.4,9.6,63.2,angle='180'); m.ent('shotgun_ammo',27.6,9.6,72.4,angle='0')
# The roof: the lift's head house, a terrace round it, the relic at its edge
HOUSE=(16.8,ROOF,66.4,24.8,ROOF+4.8,74.4)
solid(HOUSE,[(17.6,ROOF,68.8,20.8,ROOF+3.2,72.0),(17.6,ROOF,67.2,20.8,ROOF+3.2,68.8),(17.6,ROOF,66.4,20.8,ROOF+2.8,67.2)],CP,dict(n=CP,s=CP,e=CP,w=CP,top=MD,bot=SK),ceiling='ceiling_tile')
m.box(18.6,ROOF+3.1,68.0,19.8,ROOF+3.2,69.2,MT,bot=fit('light_square')); m.light(19.2,ROOF+2.6,68.6,5,.4,WHT)
m.box(18.4,ROOF+3.0,66.2,20.0,ROOF+3.3,66.4,MT,s=fit('light_panel_cyan')); m.light(19.2,ROOF+2.8,65.2,7,.5,CYAN)
for (x0,z0,x1,z1) in ((16,48,16.4,86.4),(16,86.0,41.6,86.4),(41.2,48,41.6,86.4),(16.4,48,41.2,48.4)):
    m.box(x0,ROOF,z0,x1,ROOF+1.0,z1,CP)
    if x1-x0<1: m.box(x0-.05,ROOF+1.0,z0,x1+.05,ROOF+1.1,z1,MT)
    else: m.box(x0,ROOF+1.0,z0-.05,x1,ROOF+1.1,z1+.05,MT)
# Planters and bollard lamps
for x0,z0,x1,z1 in ((17.6,49.6,19.2,57.6),(17.6,76.8,19.2,84.8),(28.8,84.8,40,85.6),(38.4,49.6,40.8,64)):
    m.box(x0,ROOF,z0,x1,ROOF+.6,z1,CP,top='grass_olive')
# Lamp posts at the corners of the terrace
for x,z in ((17.2,49.2),(17.2,85.2),(40.4,85.2),(40.4,49.2)):
    m.box(x-.2,ROOF,z-.2,x+.2,ROOF+.4,z+.2,MD); m.box(x-.08,ROOF+.4,z-.08,x+.08,ROOF+3.6,z+.08,MD)
    m.box(x-.3,ROOF+3.6,z-.3,x+.3,ROOF+4.0,z+.3,MD,n=fit('light_panel_amber'),s=fit('light_panel_amber'),e=fit('light_panel_amber'),w=fit('light_panel_amber'))
    m.light(x,ROOF+3.2,z,12,.6,AMB)
for x,z in ((20.8,50.4),(20.8,57.6),(20.8,78.4),(30.4,83.2),(36.8,83.2),(36.8,62.4),(36.8,51.2)):
    m.box(x-.15,ROOF,z-.15,x+.15,ROOF+.9,z+.15,MD,top=fit('light_panel_white'))
    m.light(x,ROOF+1.3,z,6,.4,WHT)
m.box(21.2,ROOF,51.2,22.8,ROOF+.9,55.2,'wood_planks_dark',top='marble_white')
m.box(22.8,ROOF,50.4,23.6,ROOF+.5,56.8,'wood_planks_dark')
m.ent('relic',19.2,ROOF+.6,60.8,angle='270')
m.box(18.4,ROOF,60.0,20.0,ROOF+.6,61.6,MD,top=fit('metal_bolted'))
m.light(19.2,ROOF+2.6,60.8,6,.45,'200 230 255')
m.ent('spider',34,ROOF,72,angle='180'); m.ent('claw_cyborg',30,ROOF,52,angle='90'); m.ent('health_kit',39.2,ROOF,80,angle='0')

# --- cross street and the landmark ---
m.group('Cross street','x -51.2..51.2, z 86.4..108.8, joining the avenue and both lanes')
for s in (-1,1):
    street_lamp(s*24,88.0,-s,0,6.4,.8,13)
street_lamp(-24,104.0,1,0,6.4,.8,13); street_lamp(37.6,104.0,-1,0,6.4,.8,13)
container(-36.0,-.2,90.4,2.4,6.4,'corrugated_moss'); container(32.8,-.2,93.6,2.4,6.4,'corrugated_dark')
fire_barrel(-30.4,-.2,99.2,.7); crate(-31.6,-.2,92.0,1.6); crate(30.4,-.2,99.6,1.6,'crate_metal')
m.ent('claw_cyborg',-20,-.2,96,angle='0'); m.ent('spider',22,-.2,92,angle='180'); m.ent('health_kit',-33.6,-.2,100.8,angle='0')

m.group('North stair','x 14.4..33.6, z 104..108.8, from the plaza up to the end of the line')
for j in range(24):
    x=14.4+.8*j; m.box(x,0,104,x+.8,9.6-.4*j,108.8,C,top=CP)
m.prism('z',[(15.2,8.8),(32.8,0.0),(32.8,1.8),(15.2,10.6)],104.0,104.2,MT)
m.box(23.2,8.4,108.6,24.8,8.7,108.8,MT,s=fit('light_panel_white')); m.light(24.0,8.4,107.6,9,.55,WHT)

m.group('Landmark','on the axis of the avenue, x -25.6..25.6, z 108.8..140.8, rising in steps to a spire at 150 m')
# The podium, with the entrance and the line's shut portal
PH=16.0
solid((-41.6,0,108.8,41.6,PH,140.8),[(-4.8,1.2,108.8,4.8,9.6,110.4),(6.4,9.6,108.8,14.4,15.2,109.6)],'marble_white',dict(s=CW,top=CP,n=SK,e=SK,w=SK))
m.box(-4.0,1.2,110.2,4.0,8.0,110.4,MD,s=fit('door_waffle'))
m.box(6.4,9.6,109.6,14.4,15.2,110.0,MD,s=fit('hazard_wall'))
for i in range(3): m.box(-9.6,0,106.4+.8*i,9.6,.4*(i+1),108.8,CW,top='marble_white')
# Piers along the podium front, and a cornice
for x in [-38.4+6.4*i for i in range(13)]:
    if abs(x)<6 or 6<x<34: continue
    m.box(x-.6,0,108.0,x+.6,PH,108.8,CW)
m.box(-41.6,PH-1.2,107.8,41.6,PH,108.8,CW)
m.box(-5.6,9.6,108.2,5.6,10.4,108.8,CW)
for x in (-6.4,6.4):
    m.box(x-.4,3.2,108.4,x+.4,4.4,108.8,MT,s=fit('light_panel_amber')); m.light(x,3.8,107.0,8,.6,AMB)
m.box(-2.4,8.4,110.2,2.4,8.8,110.4,MT,bot=fit('light_panel_amber')); m.spot(0,8.2,110.0,8,.5,AMB,mangle='270 -40 0')
# Uplights on the plaza, washing the podium
for u in (-25.6,-16,-9.6,9.6,38.4):
    uplight('s',108.8,u,0,off=1.2,rad=20,br=.7,col=FLOOD,pitch=75,inner=18,cone=34)
# The tiers: piers of pale stone up every face that can be seen
TIERS=[(16,112,137.6,PH,64.0),(12.8,115.2,134.4,64.0,92.8),(9.6,118.4,131.2,92.8,115.2)]
for hw,z0,z1,y0,y1 in TIERS:
    m.box(-hw,y0,z0,hw,y1,z1,MD,s=WIN0,e=WIN0,w=WIN0,n=SK,top=CP)
    k=int(round(2*hw/3.2))
    for i in range(k+1):
        x=-hw+i*3.2; w=.8 if i in (0,k) else .35
        m.box(max(-hw-.8,x-w),y0,z0-.8,min(hw+.8,x+w),y1,z0-GAP,CW,n=SK)
    k=int(round((z1-z0)/3.2))
    for s in (-1,1):
        for i in range(k+1):
            zz=z0+i*3.2; w=.35 if 0<i<k else 0
            if i==0: continue
            a,b=sorted((s*(hw+GAP),s*(hw+.8)))
            m.box(a,y0,zz-max(w,.35),b,y1,min(z1,zz+.35),CW,**{('w' if s>0 else 'e'):SK})
    m.box(-hw-1.0,y1-1.2,z0-1.2,hw+1.0,y1,z1,CW,n=SK)
    # Spandrels between the piers every third floor
    for y in [y0+3.2*j for j in range(1,int((y1-y0)/3.2)) if j%3==0]:
        m.box(-hw,y-.3,z0-.3,hw,y+.3,z0-GAP,CW,n=SK)
    # The windows that are lit
    for i in range(int(2*hw/3.2)):
        for j in range(int((y1-y0)/3.2)):
            if random.random()<.12:
                x=-hw+i*3.2+.4; y=y0+j*3.2+.6
                m.box(x,y,z0-.05,x+2.4,y+2.0,z0-GAP,SK,s=al('light_window_warm',1,0,24))
# Floodlights on each setback, aimed up the tier above
for (hw,z0,z1,y0,y1),(xs,rad) in zip(TIERS,(((-11.2,-3.2,3.2,11.2),52),((-8,0,8),36),((-4.8,4.8),30))):
    for x in xs:
        uplight('s',z0,x,y0,off=1.6,rad=rad,br=1.0,col=FLOOD,pitch=82,inner=10,cone=24)
# The lantern and the spire
LY=115.2
m.box(-6.4,LY,121.6,6.4,LY+9.6,128,MD,top=MD,n=SK)
for i in range(4):
    x=-6.4+i*3.2
    out('s',121.6,x+.25,x+2.95,LY+.6,LY+9.0,.05,SK,s=fit('light_panel_amber'))
for zz in (122.4,125.6):
    for s in (-1,1):
        a,b=sorted((s*6.4,s*6.45)); m.box(a,LY+.6,zz+.25,b,LY+9.0,zz+2.95,MD,**{('e' if s>0 else 'w'):fit('light_panel_amber')})
for x in (-6.4,-3.2,0,3.2,6.4): m.box(x-.25,LY,121.0,x+.25,LY+9.6,121.6,CW)
m.light(0,LY+4.8,119.6,16,.7,'255 190 110'); m.light(-8,LY+4.8,124.8,12,.5,'255 190 110'); m.light(8,LY+4.8,124.8,12,.5,'255 190 110')
m.box(-7.2,LY+9.6,120.8,7.2,LY+10.4,128.8,CW)
m.hull([(-4.8,LY+10.4,122.4),(4.8,LY+10.4,122.4),(-4.8,LY+10.4,127.2),(4.8,LY+10.4,127.2),(-.3,LY+38,124.5),(.3,LY+38,124.5),(-.3,LY+38,125.1),(.3,LY+38,125.1)],MT)
m.box(-.4,LY+38,124.4,.4,LY+38.8,125.2,MT,top=fit('light_panel_red'),n=fit('light_panel_red'),s=fit('light_panel_red'),e=fit('light_panel_red'),w=fit('light_panel_red'))
m.light(0,LY+39.6,124.8,7,.8,RED)
# Low blocks either side of it, and blocks closing the ends of the lanes
for s in (-1,1):
    a,b=sorted((s*25.6,s*41.6))
    facade('s',108.8,a,b,PH+1.6,2,lit=.25,band=.35,fins=False)
    m.box(a,PH,108.8,b,PH+1.6+6.4+.6,140.8,C,s=WIN,n=SK,e=SK,w=SK,top=CP)
    a,b=sorted((s*41.6,s*70.4))
    m.box(a,0,108.8,b,4.8+6*3.2+.6,140.8,CP,s=WIN,n=SK,e=SK,w=SK,top=CP)
    facade('s',108.8,a,b,4.8,6,lit=.15,band=.35,fins=False)
    shops('s',108.8,a+3.2,b-3.2,h=3.6,every=3)

# --- the lanes ---
m.group('Lanes','x -51.2..-41.6 and 41.6..51.2, z -64..108.8: back lanes behind the blocks, between them and the blocks beyond')
# The blocks across the lanes: x0..x1 along it, floors, wall, trim
LANE_W=((-64,-25.6,6,'brick_red_small','brick_tan'),(-25.6,12.8,8,C,CP),(12.8,57.6,5,'brick_weathered',C),(57.6,108.8,7,CP,C))
LANE_E=((-64,-19.2,7,CP,C),(-19.2,32,5,'brick_tan',C),(32,76.8,8,C,CP),(76.8,108.8,6,'brick_red_small','brick_tan'))
for side,c,x0,x1,segs in (('e',-51.2,-70.4,-51.2,LANE_W),('w',51.2,51.2,70.4,LANE_E)):
    for z0,z1,n,t,bt in segs:
        m.box(x0,0,z0,x1,4.8+n*3.2+.6,z1,t,top=CP,**{side:WIN,OPP[side]:SK})
        facade(side,c,z0,z1,4.8,n,lit=.12,band=.3,btex=bt,ftex=bt,fin=.35,fins=t.startswith('brick'))
shops('e',-51.2,-22.4,9.6,h=3.6,every=3); shops('w',51.2,35.2,73.6,h=3.6,every=3)
for z in (-57.6,-38.4,22.4,41.6,64,96):
    out('e',-51.2,z-2.0,z+2.0,0,3.6,.15,MD,e=fit('door_grate'))
for z in (-57.6,-32,0,12.8,86.4):
    out('w',51.2,z-2.0,z+2.0,0,3.6,.15,MD,w=fit('door_grate'))
# Sodium lamps down the west lane, and paler ones down the east
for z in (-48,-28.8,17.6,51.2,92.8): wall_lamp('e',-51.2,z)
for z in (-3.2,35.2): wall_lamp('w',-41.6,z)
for z in (-44.8,-16,25.6,99.2): wall_lamp('w',51.2,z,tex='light_panel_white',col='190 235 210')
wall_lamp('e',41.9,51.2,tex='light_panel_white',col='190 235 210')
tube(-51.2,4.8,-6.6,-51.0,14.4,-6.2,'light_tube_green','120 255 150',[(-50.2,9.6,-6.4)],br=.4,rad=8)
tube(51.0,4.8,60.6,51.2,14.4,61.0,'light_tube_pink',PINK,[(50.2,9.6,60.8)],br=.4,rad=8)
# A loading dock let into the glass tower, with the keycard in it
m.box(-41.9,3.6,12.8,-41.6,4.0,22.4,MD,w=al('hazard_stripes',.5))
ceil_lamp(-38.4,4.0,17.6,w=1.6,d=.8,tex='light_office',br=.5,rad=8,col=COOL)
crate(-36.4,0,14.0,1.6,'crate_metal'); crate(-36.4,0,21.2,1.6); crate(-36.4,1.6,21.2,.8,'crate_01')
m.ent('keycard',-38.4,0,17.6,angle='90')
# What was left in the lanes
container(-48.8,-.2,-56.0,2.4,6.4,'corrugated_dark'); fire_barrel(-46.4,-.2,30.4,.65); crate(-44.4,-.2,7.2,1.6)
barrel(-48.0,-.2,62.4,'metal_rusty'); barrel(-47.2,-.2,63.2)
container(46.4,-.2,0,2.4,6.4,'corrugated_rust'); fire_barrel(47.2,-.2,-28.8,.65); crate(44.8,-.2,64.0,1.6,'crate_metal'); crate(44.4,-.2,65.8,.8,'crate_01')
m.ent('claw_cyborg',-46.4,-.2,-4,angle='270'); m.ent('spider',-45,-.2,60,angle='270'); m.ent('spider',-38.4,0,20,angle='180')
m.ent('health_kit',-50.4,0,-40,angle='0')
m.ent('claw_cyborg',46.4,-.2,32,angle='270'); m.ent('spider',45.6,-.2,-56,angle='90')
m.ent('shotgun_ammo',50.4,0,-20,angle='0'); m.ent('health_kit',50.4,0,48,angle='0')

# --- city beyond ---
m.group('City','blocks and towers beyond the canyon, out of reach')
def tower(x0,z0,x1,z1,h,tex,lv,scale=4.5,y0_=-1.4):
    b=m.brush_ent([('classname','func_brush'),('light',str(lv))])
    m.box(x0,y0_,z0,x1,h,z1,sc(tex,scale,0,16),b,top=MD,bot=SK)
# Mid-rise roofs behind the blocks on each side, seen from the terrace
tower(-104,-64,-70.4,0,38,'skyscraper_01',7); tower(-100,0,-70.4,86.4,34,'skyscraper_03',6); tower(-108,86.4,-70.4,140,40,'skyscraper_01',7)
tower(70.4,-64,104,-12.8,40,'skyscraper_03',6); tower(70.4,-12.8,100,38.4,34,'skyscraper_01',6); tower(70.4,38.4,108,86.4,32,'skyscraper_03',6); tower(70.4,86.4,108,140,38,'skyscraper_01',7)
tower(-70.4,140.8,70.4,160,34,'skyscraper_03',6); tower(-70.4,-112,70.4,-76.8,32,'skyscraper_01',6)
# Tall towers further off
for x0,z0,w,d,h,t,lv in ((-120,-30,26,26,118,'skyscraper_04',10),(-112,40,24,30,142,'skyscraper_01',9),(-104,120,28,24,96,'skyscraper_green',9),
                         (-70,170,26,26,128,'skyscraper_04',10),(-30,190,24,24,88,'skyscraper_03',7),(30,180,26,26,136,'skyscraper_green',9),
                         (64,150,26,24,112,'skyscraper_01',9),(96,90,26,28,150,'skyscraper_04',10),(100,10,24,24,104,'skyscraper_03',7),
                         (96,-60,26,26,124,'skyscraper_green',9),(-100,-100,26,24,84,'skyscraper_03',7),(-20,-150,26,26,110,'skyscraper_04',10),
                         (40,-130,24,24,92,'skyscraper_01',9),(-150,60,24,24,70,'skyscraper_03',6),(140,40,24,24,80,'skyscraper_03',6)):
    tower(x0,z0,x0+w,z0+d,h,t,lv)

m.flush()
head='''// Game: Tremor
// Format: Valve
// Generated by examples/tremor/scripts/gen_glass_canyon.py
// Glass canyon: an avenue at night between towers, with an elevated line along
// its east side, glass skybridges across it and a floodlit tower at its end.
// Side streets and back lanes run round every block. A checkpoint walls off the
// avenue halfway: the way on is round by a lane, or over it on the line, which
// has stairs at both ends. The keycard is in a loading dock off the west lane;
// it opens the way from the line into the terrace tower, whose lift goes up to
// the roof. Distances in the comments are meters, in the game's axes.

{
"classname" "worldspawn"
"mapversion" "220"
"moonlight" "0.5"
"_sunlight_color" "152 175 255"
"_sunlight_mangle" "274 -35 0"
}
'''
out_path=Path(sys.argv[1])
out_path.write_text(head+'\n'+'\n'.join(m.out))
print(m.nb,'brushes',m.nl,'lights')

# Report the entities that are inside a brush
R={'claw_cyborg':(.6,2.3),'spider':(.4,.4),'health_kit':(.3,.4),'shotgun_ammo':(.3,.3),'armor_shard':(.2,.2),'keycard':(.3,.5),'shotgun':(.4,.2),'info_player_start':(.45,1.7)}
for cls,x,y,z in m.log:
    if cls not in R: continue
    r,h=R[cls]
    for b in m.bb:
        if b[0]<x+r and b[3]>x-r and b[2]<z+r and b[5]>z-r and b[1]<y+h and b[4]>y+.06:
            print('overlap',cls,x,y,z,b)
