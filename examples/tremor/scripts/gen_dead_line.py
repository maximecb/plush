# Generate Tremor's dead_line map: a block of concrete between an overpass and a
# railway cutting. It reads the sizes of the textures from ../textures.
# Standard library only.
#
# Usage: gen_dead_line.py out.map
#
# This overwrites the file, so any edits made to the map since in TrenchBroom are
# lost if it is given examples/tremor/maps/dead_line.map.
import sys, math, itertools, struct, random
from pathlib import Path

if len(sys.argv) != 2:
    sys.exit('usage: gen_dead_line.py out.map')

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
    def __init__(s): s.out=[];s.gid=0;s.ents=[];s.nb=0;s.cur=None;s.fb=[];s.bb=[];s.log=[]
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
        seen={}; 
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
    def light(s,x,y,z,rad,br,col): s.ent('light',x,y,z,radius=num(rad*1.2*40),brightness=num(br*1.6),_color=col)
    def spot(s,x,y,z,rad,br,col,mangle='0 -90 0',inner=50,cone=85):
        s.ent('light_spot',x,y,z,radius=num(rad*1.3*40),brightness=num(br*2.3),_color=col,mangle=mangle,_inner_cone=str(inner),_cone=str(cone))

# --- The pieces it is made of ---

random.seed(11)
m=Map()
CP='concrete_panel'; C='concrete_01'; CS='concrete_stained'; ASP='asphalt_01'; MD='metal_dark'; SK='skip'
AMB='255 172 96'; COOL='214 232 255'; WHT='255 240 214'; RED='255 60 40'

def street_lamp(x,z,dx,y=0.0,h=6.4,br=0.85,rad=14):
    m.box(x-.3,y,z-.3,x+.3,y+.6,z+.3,C)
    m.box(x-.1,y+.6,z-.1,x+.1,y+h,z+.1,'metal_01')
    xa,xb=sorted((x-.1*dx,x+dx*1.5))
    m.box(xa,y+h,z-.1,xb,y+h+.15,z+.1,'metal_01')
    xc,xd=sorted((x+dx*1.0,x+dx*2.0))
    m.box(xc,y+h-.2,z-.25,xd,y+h,z+.25,'metal_01',bot=fit('light_panel_amber'))
    m.spot((xc+xd)/2,y+h-.4,z,rad,br,AMB,inner=45,cone=80)
def ceil_lamp(x,yc,z,w=1.6,d=.8,tex='light_office',br=.5,rad=9,col=COOL,drop=.1,inner=50,cone=85):
    m.box(x-w/2,yc-drop,z-d/2,x+w/2,yc,z+d/2,'metal_01',bot=fit(tex))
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
    end='crate_metal'
    f=dict(n=tex,s=tex,e=fit('door_grate'),w=fit('door_grate')) if lx>lz else dict(e=tex,w=tex,n=fit('door_grate'),s=fit('door_grate'))
    m.box(x0,y,z0,x0+lx,y+2.6,z0+lz,tex,top='rust_01',**f)
def bench(x0,y,z0,x1,z1):
    m.box(x0,y+.4,z0,x1,y+.55,z1,'wood_planks_dark')
    if x1-x0>z1-z0:
        for x in (x0+.2,x1-.6): m.box(x,y,z0+.1,x+.4,y+.4,z1-.1,C)
    else:
        for z in (z0+.2,z1-.6): m.box(x0+.1,y,z,x1-.1,y+.4,z+.4,C)
def jersey(axis,c,a,b,y,outer=None):
    # A road barrier, flared at its foot
    m.prism(axis,[(c-.3,y),(c+.3,y),(c+.3,y+.1),(c+.12,y+.45),(c+.09,y+.9),(c-.09,y+.9),(c-.12,y+.45),(c-.3,y+.1)],a,b,C)
# A front of concrete bands and fins over windows. side is the way it faces, c
# the plane of the glass, a0..a1 its extent, y0 its foot
def facade(side,c,a0,a1,y0,n,lit=.16,band=.35,fin=.55,fins=True,tex=CP,st=3.2,skip=()):
    sg=1 if side in 'en' else -1
    def bx(u0,u1,y0_,y1_,d,t,**f):
        p,q=sorted((c,c+sg*d))
        if side in 'ew': m.box(p,y0_,u0,q,y1_,u1,t,**f)
        else: m.box(u0,y0_,p,u1,y1_,q,t,**f)
    for i in range(n+1):
        y=y0+i*st
        bx(a0,a1,y-.6,y+.6,band,tex)
    if fins:
        k=int(round((a1-a0)/6.4))
        for i in range(k+1):
            u=a0+i*(a1-a0)/k
            lo=max(a0,u-.3);hi=min(a1,u+.3)
            bx(lo,hi,y0-.6,y0+n*st+1.0,fin,C)
    bays=int(round((a1-a0)/st))
    for i in range(n):
        for b in range(bays):
            if random.random()<lit and (i,b) not in skip:
                u=a0+b*st; y=y0+i*st+.6
                t=random.choice(['light_window_warm','light_window_warm','light_window_cool'])
                f={side:al(t,1,0,24)}
                bx(u+.05,u+st-.05,y,y+2.0,.04,'metal_dark',**f)

# --- ground ---
m.group('Ground','x -41.6..41.6, z -56..28.8; the road is at y -0.2 and the rest at 0')
m.box(-6.4,-1.4,-56,6.4,-.2,28.8,ASP)
for s in (-1,1):
    a,b=sorted((s*6.4,s*9.6))
    m.box(a,-1.4,-56,b,0,27.2,CP)
m.box(-41.6,-1.4,-56,-9.6,0,18.4,C)
m.box(9.6,-1.4,-56,41.6,0,-20.8,C)
m.box(9.6,-1.4,-20.8,41.6,0,27.2,CP)
m.box(-41.6,-1.4,18.4,-33.6,0,28.0,C)
m.box(-28.8,-1.4,18.4,-16,0,28.0,C)
m.box(-16,-1.4,18.4,-9.6,0,27.2,C)
# Lane marks and the stop lines at the crossing under the overpass
def mark(x0,z0,x1,z1,y=-.2): m.box(x0,y,z0,x1,y+.025,z1,'concrete_white',bot=SK)
z=-54.4
while z<27:
    if not(-19<z<0): mark(-.1,z,.1,z+2.4)
    z+=4.8
for x in (-5.6,-4.0,-2.4,-.8,.8,2.4,4.0): mark(x,1.6,x+.8,4.8)
mark(-6.2,-.4,0,0); 

# --- south end ---
m.group('South end','the road tunnel behind the start, shut, x -9.6..9.6, z -60.8..-56')
m.box(-9.6,-1.4,-60.8,-6.4,14.4,-56,CP)
m.box(6.4,-1.4,-60.8,9.6,14.4,-56,CP)
m.box(-6.4,5.6,-60.8,6.4,14.4,-56,CP)
m.box(-6.4,-1.4,-60,6.4,5.6,-58.4,C,n=al('hazard_wall',1.6*.625))
m.box(-6.4,-1.4,-58.4,6.4,-.2,-56,ASP)
m.prism('z',[(-6.4,5.6),(-6.4,3.6),(-4.4,5.6)],-58.4,-56,C)
m.prism('z',[(6.4,5.6),(6.4,3.6),(4.4,5.6)],-58.4,-56,C)
m.box(-9.6,6.0,-56,9.6,7.2,-55.2,C)
ceil_lamp(-3.2,5.6,-57.2,br=.6,rad=12,col=AMB,tex='light_panel_amber',d=.5)
ceil_lamp(3.2,5.6,-57.2,br=.6,rad=12,col=AMB,tex='light_panel_amber',d=.5)
crate(-4.8,-.2,-55.0,1.6,'crate_metal')
m.ent('info_player_start',0,-.2,-51.2,angle='90')

# --- apartments ---
m.group('Apartments','x -41.6..-9.6, z -56..-20.8, an arcade along the street under six storeys')
m.box(-41.6,0,-56,-14.4,4.8,-20.8,C,e=CP,n=CP,w=SK,s=SK)
m.box(-41.6,4.8,-56,-9.6,24.8,-20.8,C,e=Spec('window_dark',1,'world',0,64),n=Spec('window_dark',1,'world',0,64),w=SK,s=SK,bot=CP)
facade('e',-9.6,-56,-20.8,4.8,6,lit=.17)
facade('n',-20.8,-41.6,-9.6,4.8,6,lit=.12)
for i in range(6):
    z=-54.4+i*6.4
    m.prism('y',[(-10.4,z-.4),(-9.6,z-.4),(-9.6,z+.4),(-10.4,z+.4)],0,4.8,C)
    m.box(-14.4,4.2,z-.3,-10.4,4.8,z+.3,C)
for i in range(5):
    z=-51.2+i*6.4
    if i in (0,2,3): m.box(-14.4,.0,z-2,-14.3,3.2,z+2,['corrugated_dark','corrugated_rust','corrugated_moss','corrugated_rust','corrugated_dark'][i],e=al(['corrugated_dark','corrugated_rust','corrugated_moss','corrugated_rust','corrugated_dark'][i]))
    else:
        m.box(-14.4,0,z-2,-14.3,3.2,z+2,MD); m.box(-14.35,0.3,z-1.6,-14.25,3.0,z+1.6,fit('window_dark'))
    m.box(-14.4,3.2,z-2.2,-14.0,3.6,z+2.2,C)
    if i!=1: ceil_lamp(-12,4.8,z,d=.5,w=1.6,tex='light_panel_white',br=.5,rad=9,col=WHT)
bench(-14.1,0,-40.0,-13.4,-36.8)
m.ent('shotgun',-12,0,-45.2,angle='0')
m.ent('shotgun_ammo',-12,0,-43.6,angle='0')
m.ent('health_kit',-13.2,0,-24.0,angle='0')
m.box(-14.4,0,-56,-9.6,4.8,-55.2,CP)
crate(-13.4,0,-22.6,1.6); crate(-13.4,1.6,-22.6,.8,'crate_01'); crate(-11.6,0,-21.8,.8,'crate_01')

# --- parking garage ---
m.group('Parking garage','x 9.6..41.6, z -52.8..-20.8, floors at 0, 4 and 8, ramps along the east side')
def slab(y):
    for a in ((9.6,-52.8,35.2,-20.8),(35.2,-52.8,41.6,-43.2),(35.2,-30.4,41.6,-20.8)):
        m.box(a[0],y-.4,a[1],a[2],y,a[3],C)
slab(4);slab(8)
m.prism('x',[(-43.2,0),(-30.4,4),(-30.4,0)],35.2,41.6,C)
m.prism('x',[(-43.2,4),(-30.4,8),(-30.4,7.6),(-43.2,3.6)],35.2,41.6,C)
for x in (10.4,18,26,34.4):
    for z in (-52,-44.8,-36.8,-28.8,-21.6):
        m.box(x-.4,0,z-.4,x+.4,7.6,z+.4,C)
for z in (-44.8,-36.8,-28.8):
    for y in (3.6,7.6): m.box(9.6,y-.3,z-.3,35.2,y,z+.3,C)
# Upstands along the open sides, and a painted band on them
def up_w(y,z0,z1,h=1.0): m.box(9.6,y,z0,9.9,y+h,z1,CP)
def up_n(y,x0,x1,h=1.0): m.box(x0,y,-21.1,x1,y+h,-20.8,CP)
up_w(0,-52.8,-36.4,2.4);up_w(0,-29.2,-20.8,2.4)
up_n(0,9.9,18.4,2.4);up_n(0,25.6,41.6,2.4)
up_w(4,-52.8,-20.8,1.2); up_n(4,9.9,41.6,1.2)
up_w(8,-52.8,-20.8,1.2); up_n(8,9.9,25.6,1.2); up_n(8,28.8,41.6,1.2)
for y in (4,8):
    m.box(9.2,y-.4,-52.8,9.6,y+.2,-20.8,CP); m.box(9.2,y-.4,-20.8,41.6,y+.2 if y==4 else y,-20.4,CP)
for y in (4,8):
    m.box(34.9,y,-43.2,35.2,y+1.0,-30.4,C)
m.box(35.2,8,-43.5,41.6,9.0,-43.2,C)
# Entrance: a height bar, and kerbs
m.box(9.2,3.1,-36.4,9.6,3.6,-29.2,al('hazard_stripes',.5))
# Bays
for z0 in (-52.4,-28.4):
    for i in range(6):
        x=12+i*3.6
        if x<33:
            for y in (0,4,8): m.box(x-.05,y,z0+.4,x+.05,y+.025,z0+5.2,'concrete_white',bot=SK)
for y in (3.6,7.6):
    for (x,z) in ((14.2,-40.8),(22,-40.8),(30,-40.8),(14.2,-32.8),(22,-32.8),(30,-32.8),(22,-48.4),(30,-25.2),(14.2,-25.2)):
        if (x,z,y) in ((22,-40.8,3.6),(30,-32.8,7.6),(14.2,-25.2,7.6)): continue
        ceil_lamp(x,y,z,w=2.0,d=.5,br=.42,rad=8.5,col='214 255 226')
ceil_lamp(38.4,7.6,-47.6,w=2.0,d=.5,br=.42,rad=8,col='214 255 226')
ceil_lamp(38.4,3.6,-47.6,w=2.0,d=.5,br=.42,rad=8,col='214 255 226')
ceil_lamp(38.4,7.6,-25.6,w=2.0,d=.5,br=.42,rad=8,col='214 255 226')
ceil_lamp(38.4,3.6,-25.6,w=2.0,d=.5,br=.42,rad=8,col='214 255 226')
for yy,zz in ((4.6,-36.8),(8.4,-36.8)):
    m.box(41.45,yy,zz-.8,41.6,yy+.3,zz+.8,'metal_01',w=fit('light_panel_white'));m.light(40.6,yy,zz,8,.45,'214 255 226')
street_lamp(22,-24,-1,8,5.0,.7,12)
street_lamp(14,-46,1,8,5.0,.7,12)
m.box(24,8,-50.4,30.4,10.4,-46.4,'duct_side',top='duct_side',n=al('duct_grille'),w=al('duct_side'),e=al('duct_side'),s=SK)
crate(31.6,8,-29.6,1.6,'crate_metal');crate(30.2,8,-31.0,.8,'crate_01')
crate(12.0,0,-50.8,1.6);crate(13.6,0,-51.2,.8,'crate_01');crate(32,4,-50.6,1.6,'crate_metal')
m.ent('spider',16,0,-40,angle='180');m.ent('spider',30,3.0,-36,angle='180');m.ent('spider',22,4,-46,angle='0');m.ent('spider',14,7.0,-31,angle='0')
m.ent('claw_cyborg',24,4,-30,angle='0')
m.ent('shotgun_ammo',32.4,0,-50,angle='0');m.ent('shotgun_ammo',12,4,-23,angle='0');m.ent('health_kit',39.6,4,-50.8,angle='0')
m.ent('armor_shard',21,8,-50,angle='0');m.ent('armor_shard',22,8,-50,angle='0')
# Walls that close it in
m.box(9.6,-1.4,-60.8,48,14.4,-52.8,'brick_weathered',n=CP,s=SK)
m.box(41.6,-1.4,-52.8,48,16,-3.2,'brick_weathered',w=CP,e=SK)
for z in (-46.4,-36.8,-27.2): m.box(41.2,8,z-.4,41.6,16.4,z+.4,C)
for x in (16,25.6,35.2): m.box(x-.4,8,-52.8,x+.4,14.8,-52.4,C)
m.box(9.6,14.0,-53.2,41.6,14.8,-52.4,C); m.box(41.2,15.6,-52.8,42.4,16.4,-3.2,C)

# --- overpass ---
m.group('Overpass','x -41.6..41.6, z -16..-3.2, its deck at y 8')
m.box(-41.6,6.8,-16,41.6,8,-3.2,C,top='asphalt_01',n=CP,s=CP)
for z in (-14.4,-11.2,-8,-4.8): m.box(-41.6,5.6,z-.4,41.6,6.8,z+.4,C)
for x in (-27.2,-11.2,11.2,27.2):
    m.prism('x',[(-15.6,5.6),(-3.6,5.6),(-3.6,5.0),(-6.4,4.0),(-12.8,4.0),(-15.6,5.0)],x-.8,x+.8,C)
    m.prism('y',[(x-.8,-11.6),(x-.5,-12),(x+.5,-12),(x+.8,-11.6),(x+.8,-7.6),(x+.5,-7.2),(x-.5,-7.2),(x-.8,-7.6)],0,4.0,CP)
    m.box(x-1.1,0,-12.3,x+1.1,.5,-6.9,C)
    if abs(x)<20: m.box(x-.82,.5,-11.5,x+.82,1.3,-7.7,al('hazard_stripes',.5))
# Edges, with a gap to the gangway and one to the stairs
def par(z,a,b,out):
    m.prism('x',[(z-.3,8),(z+.3,8),(z+.3,8.1),(z+.15,8.5),(z+.12,9),(z-.12,9),(z-.15,8.5),(z-.3,8.1)],a,b,C)
par(-15.7,-41.6,25.6,-1);par(-15.7,28.8,41.6,-1)
par(-3.5,-41.6,-35.2,1);par(-3.5,-32,41.6,1)
for a,b in ((-35.2,-22.4),(-16,-3.2),(6.4,24.0),(30.4,41.6)): jersey('x',-9.6,a,b,8)
def dmark(x0,z0,x1,z1): m.box(x0,8,z0,x1,8.025,z1,'concrete_white',bot=SK)
x=-40
while x<40:
    dmark(x,-12.7,x+2.4,-12.5);dmark(x,-6.7,x+2.4,-6.5);x+=5.6
for x in (-24,0,24):
    # Two-armed lamps in the middle
    m.box(x-.3,8,-9.9,x+.3,8.9,-9.3,C);m.box(x-.1,8.9,-9.7,x+.1,15,-9.5,'metal_01')
    m.box(x-.1,15,-11.6,x+.1,15.15,-7.6,'metal_01')
    for z in (-11.4,-7.8):
        m.box(x-.25,14.8,z-.5,x+.25,15,z+.5,'metal_01',bot=fit('light_panel_amber'))
        m.spot(x,14.6,z,14,.7,AMB,inner=45,cone=80)
# Both ends go into shut tunnels
for s in (-1,1):
    def bx(x0,y0_,z0,x1,y1,z1,t,**f):
        a,b=sorted((s*x0,s*x1)); m.box(a,y0_,z0,b,y1,z1,t,**f)
    k='w' if s>0 else 'e'
    bx(41.2,8,-16,41.6,14.4,-14.4,C);bx(41.2,8,-4.8,41.6,14.4,-3.2,C);bx(41.2,13.2,-14.4,41.6,14.4,-4.8,C)
    bx(41.5,8,-14.4,41.6,13.2,-4.8,MD,**{k:fit('hazard_wall')})
    for z in (-12.8,-6.4):
        a,b=sorted((s*41.35,s*41.5)); m.box(a,12.2,z-.4,b,12.6,z+.4,'metal_01',**{k:fit('light_panel_red')})
        m.light(s*40.6,12.4,z,6,.5,RED)
    # Slopes under the ends
    m.prism('z',[(s*41.6,0),(s*33.6,0),(s*41.6,5.6)],-16,-3.6,CP,top=CP)
# Wrecked barricade, guards and the keycard
for x,z in ((-15,-13.8),(-13.2,-12.6),(8,-5.6)): m.box(x-.8,8,z-.3,x+.8,9.1,z+.3,al('hazard_stripes',.5))
crate(-30.4,8,-13.6,1.6,'crate_metal');crate(-28.8,8,-14.6,.8,'crate_01');crate(14.4,8,-5.2,1.6,'crate_metal');crate(16,8,-5.0,1.6,'crate_wood')
m.ent('keycard',-38.4,8.0,-9.6,angle='90')
m.ent('claw_cyborg',2,8,-6.4,angle='0');m.ent('spider',-36,8,-14,angle='0')
m.ent('shotgun_ammo',20,8,-14.6,angle='0');m.ent('shotgun_ammo',-20,8,-4.6,angle='0');
# The gangway from the garage
m.box(25.6,7.8,-20.8,28.8,8,-16,'floor_tread',n='metal_01',s='metal_01',e='metal_01',w='metal_01',top=sc('floor_tread',.5))
for x in (25.6,28.65):
    for yy in (8.45,8.95): m.box(x,yy,-20.8,x+.15,yy+.1,-16,'metal_01')
    for z in (-20.6,-18.4,-16.2): m.box(x,8,z-.075,x+.15,8.95,z+.075,'metal_01')
street_lamp(5.2,38.0,-1,-.2,6.4,.7,13)
# Lamps under the deck
for x in (-32,-19.2,19.2):
    ceil_lamp(x,6.8,-9.6,w=2.4,d=.8,br=.62,rad=12,col=COOL)
for z in (-12.8,-6.4): ceil_lamp(0,6.8,z,w=2.4,d=.8,br=.55,rad=11,col=COOL)


# A roadblock of freight containers across the street, with one way through
m.group('Roadblock','under the overpass, x -10 .. 10, z -11.4..-7.6')
for x,y,z,t in ((-9.6,-.2,-10.8,'corrugated_rust'),(-1.6,-.2,-11.0,'corrugated_moss'),(4.8,-.2,-10.6,'corrugated_dark'),
    (-10.2,2.4,-10.7,'corrugated_moss'),(-3.8,2.4,-10.9,'corrugated_dark'),(2.6,2.4,-10.6,'corrugated_rust')):
    container(x,y,z,6.4,2.4,t)
for x in (-6,1): m.box(x-.8,-.2,-15.0,x+.8,.9,-14.4,al('hazard_stripes',.5))
crate(-5.6,-.2,-12.0,1.6);crate(-4.2,-.2,-12.3,.8,'crate_01');crate(6.4,-.2,-5.0,1.6)
# --- camp ---
m.group('Camp','under the west end of the overpass, x -33.6..-12, z -20.8..-3.6')
fire_barrel(-20.4,0,-14.4);fire_barrel(-30.4,0,-6.0,.6)
m.prism('z',[(-24.9,0),(-24.7,0),(-23.3,2.4),(-23.5,2.4)],-15.6,-12.4,'corrugated_rust')
m.prism('x',[(-19.6,2.75),(-16.4,2.4),(-16.4,2.5),(-19.6,2.85)],-19.6,-16.0,'corrugated_moss')
for x,z,h in ((-19.4,-19.4,2.775),(-16.4,-19.4,2.775),(-19.4,-16.6,2.475),(-16.4,-16.6,2.475)): m.box(x-.1,0,z-.1,x+.1,h,z+.1,'wood_dark')
m.box(-19.2,0,-19.4,-17.0,.25,-18.0,'carpet_red')
crate(-22.8,0,-18.8,1.6);crate(-24.2,0,-18.4,.8,'crate_01');crate(-29.4,0,-17.6,1.6);barrel(-28.0,0,-16.8);barrel(-27.2,0,-17.6,'metal_rusty')
bench(-19.4,0,-12.6,-17.0,-11.9)
m.ent('spider',-26,0,-17,angle='0');m.ent('spider',-34,0,-18,angle='0')
m.ent('health_kit',-18,.25,-18.7,angle='0');
m.ent('armor_shard',-30,0,-19.8,angle='0')
container(-40.0,0,-20.4,5.2,2.4,'corrugated_dark')

# --- stair tower ---
m.group('Stair tower','x -36..-12, z -3.6..0.4, from the deck down to the plaza')
m.box(-36,0,-3.6,-12,6.8,-3.2,C,s=CP)
m.box(-36,0,-3.2,-35.6,10.4,.4,CP)
m.box(-36,0,0,-30.2,10.4,.4,CP);m.box(-29.8,0,0,-25.4,10.4,.4,CP);m.box(-25.0,0,0,-20.6,10.4,.4,CP);m.box(-20.2,0,0,-12.8,10.4,.4,CP)
for x,lo,hi in ((-30.2,9.0,10.0),(-25.4,6.6,9.8),(-20.6,4.2,9.8)):
    m.box(x,0,0,x+.4,lo,.4,C);m.box(x,hi,0,x+.4,10.4,.4,C)
m.box(-35.6,0,-3.2,-32,8,0,C,n=C)
m.box(-35.2,7.8,-3.6,-32,8,-3.2,C)
for i in range(19):
    x=-32+.8*i
    m.box(x,0,-3.2,x+.8,8-.4*(i+1),0,C)
m.box(-36.4,10.4,-.4,-11.6,10.8,.8,C)
# End wall with its door
m.box(-12.8,0,-3.6,-12,8,-2.8,CP);m.box(-12.8,0,-.4,-12,10.4,.4,CP)
m.box(-12.8,3.2,-2.8,-12.55,8,-.4,CP);m.box(-12.25,3.2,-2.8,-12,8,-.4,CP);m.box(-12.55,6.5,-2.8,-12.25,8,-.4,C)
d=m.brush_ent([('classname','func_door'),('lift','122'),('from','nx')])
m.box(-12.5,0,-2.85,-12.3,3.2,-.35,fit('door_grate'),d)
for z0,z1 in ((-3.0,-2.8),(-.4,-.2)): m.box(-12.0,0,z0,-11.85,3.4,z1,MD)
m.box(-12.0,3.2,-2.8,-11.85,3.4,-.4,MD)
m.box(-16.4,4.6,-.1,-15.0,4.9,0,'metal_01',s=fit('light_panel_white'));m.light(-15.7,4.6,-.9,7,.5,WHT)
m.box(-28.2,8.6,-.1,-26.8,8.9,0,'metal_01',s=fit('light_panel_white'));m.light(-27.5,8.5,-.9,7,.45,WHT)
# The lamp over the door outside
m.box(-12,4.0,-2.2,-11.8,4.3,-1.0,'metal_01',e=fit('light_panel_red'));m.light(-11.0,4.1,-1.6,5,.45,RED)

# --- plaza ---
m.group('Plaza','x 9.6..28.8, z -3.2..27.2, a terrace at y 1.6 with a monolith, under the billboard')
m.box(19.2,0,3.2,28.8,1.6,22.4,CP)
for i in range(3): m.box(16.8+.8*i,0,8,17.6+.8*i,.4*(i+1),17.6,C)
m.box(16.8,0,3.2,19.2,2.0,8,CP,top='grass_olive');m.box(16.8,0,17.6,19.2,2.0,22.4,CP,top='grass_olive')
for z0,z1 in ((3.2,8),(17.6,22.4)):
    m.box(16.6,2.0,z0-.2 if z0<5 else z0,16.9,2.2,z1 if z0<5 else z1+.2,C)
# Uplights before the monolith, and a lamp on the wall of the station alley
for z in (9.4,15.8):
    m.box(21.2,1.6,z,21.8,1.8,z+.6,MD,top=fit('light_panel_white'));m.spot(21.5,1.95,z+.3,10,.5,WHT,mangle='0 60 0',inner=40,cone=80)
m.box(-29.0,3.6,6.2,-27.8,3.9,6.4,'metal_01',s=fit('light_panel_amber'));m.light(-28.4,3.6,5.2,9,.55,AMB)
# The monolith, two leaning slabs over a pool of red light
m.prism('x',[(11.2,1.6),(12.4,1.6),(13.0,9.6),(12.2,9.6)],23.2,24.8,C)
m.prism('x',[(14.4,1.6),(13.2,1.6),(13.3,8.0),(14.0,8.0)],23.4,24.6,CS)
m.box(22.0,1.6,10.4,26.0,2.0,15.2,C)
m.box(23.3,2.0,12.5,24.7,2.05,13.1,MD,top=fit('light_strip_red'))
m.light(24.0,2.7,12.8,7,.7,RED)
bench(10.4,0,0.8,11.1,4.0);bench(20.8,1.6,4.2,24.0,4.9);bench(20.8,1.6,20.7,24.0,21.4)
m.box(11.2,0,22.4,14.4,.9,25.6,CP,top='grass_olive')
street_lamp(13.2,-1.6,1,0);
street_lamp(7.2,6.4,-1);street_lamp(-7.2,20.8,1);street_lamp(-7.2,-30.4,1);street_lamp(7.2,-46.4,-1);street_lamp(7.2,-19.2,-1)
street_lamp(27.6,20.8,-1,1.6,5.2,.75,12)
m.ent('claw_cyborg',3,-.2,-5.5,angle='90');m.ent('claw_cyborg',22,1.6,18,angle='180');
m.ent('health_kit',27.6,1.6,4.2,angle='0');m.ent('shotgun_ammo',27.4,1.6,6,angle='0')
m.ent('armor_shard',27,1.6,21.6,angle='0')
# Block C
m.box(28.8,-1.4,-3.2,48,29.6,28.8,CP,e=SK,s=SK,w=Spec('window_dark',1,'world',0,64))
m.box(28.5,0,-3.2,28.8,4.2,28.8,CP)
facade('w',28.8,-3.2,28.8,4.8,7,lit=.15,band=.8,fin=.5)
m.box(28.8,-1.4,-3.6,48,29.6,-3.2,CP,e=SK)
# The billboard over the terrace
m.box(27.6,10.0,6.2,27.9,17.0,19.4,MD)
for z in (8,12.8,17.6): m.box(27.9,11,z-.15,28.8,11.3,z+.15,MD);m.box(27.9,15.6,z-.15,28.8,15.9,z+.15,MD)
b=m.brush_ent([('classname','func_brush'),('light','12')])
m.box(27.55,10.4,6.4,27.6,16.8,19.2,MD,b,w=fit('billboard_pharma'))

# --- station alley / west boundary ---
m.group('West side','x -48..-36, z -20.8..28.8')
m.box(-48,-1.4,-20.8,-41.6,21.2,28.8,CP,w=SK,e=Spec('window_dark',1,'world',0,64))
m.box(-41.6,0,-3.2,-41.2,4.6,6.4,CP);m.box(-41.6,0,-20.8,-41.2,5.6,-16,CP)
facade('e',-41.6,-3.2,28.8,8.0,4,lit=.14)
m.box(-41.6,0,.0,-41.2,7.4,6.4,CP)
container(-40.4,0,1.2,6.4,2.4,'corrugated_moss');crate(-32.4,0,5.4,1.6);crate(-30.8,0,5.8,.8,'crate_01');barrel(-30,0,5.4,'metal_rusty')
m.ent('shotgun_ammo',-40.6,0,5.2,angle='0');m.ent('health_kit',-39.4,0,5.4,angle='0');m.ent('spider',-36,0,5.2,angle='0')


# --- station ---
m.group('Station','x -36..-16, z 6.4..28.8, its hall at y 0 and stairs down to the platform')
m.box(-41.6,0,6.4,-36,9.0,28.8,CP)
m.box(-36,0,6.4,-16,6.4,7.2,CP)
# North wall with a window over the tracks
m.box(-36,-1.4,28,-25.6,6.4,28.8,CP);m.box(-16.8,-1.4,28,-16,6.4,28.8,CP)
m.box(-25.6,-1.4,28,-16.8,1.0,28.8,CP);m.box(-25.6,4.4,28,-16.8,6.4,28.8,CP)
for x in (-22.8,-19.8): m.box(x-.15,1,28.2,x+.15,4.4,28.6,"metal_01")
# East wall, with the door
def ew(z0,y0_,z1,y1): m.box(-16.8,y0_,z0,-16,y1,z1,CP)
ew(7.2,0,8,6.4);ew(8,0,11.2,1);ew(8,4.4,11.2,6.4);ew(11.2,0,12.8,6.4);ew(16,0,17.6,6.4);ew(17.6,0,27.2,1);ew(17.6,4.4,27.2,6.4);ew(27.2,0,28,6.4)
m.box(-16.8,3.2,12.8,-16.55,6.4,16,CP);m.box(-16.25,3.2,12.8,-16,6.4,16,CP)
for z in (20.8,24): m.box(-16.55,1,z-.15,-16.25,4.4,z+.15,"metal_01")
g=m.brush_ent([('classname','func_brush'),('alpha','0.28')])
m.box(-16.45,1,8,-16.35,4.4,11.2,'glass_grey',g);m.box(-16.45,1,17.6,-16.35,4.4,27.2,'glass_grey',g)
m.box(-25.6,1,28.35,-16.8,4.4,28.45,'glass_grey',g)
d=m.brush_ent([('classname','func_door'),('lift','122'),('key','blue')])
m.box(-16.5,0,12.75,-16.3,3.2,16.05,fit('door_panel'),d)
for z0,z1 in ((12.6,12.8),(16,16.2)): m.box(-16,0,z0,-15.85,3.4,z1,MD);m.box(-16.95,0,z0,-16.8,3.4,z1,MD)
m.box(-16,3.2,12.8,-15.85,3.4,16,MD);m.box(-16.95,3.2,12.8,-16.8,3.4,16,MD)
m.box(-16,4.0,13.6,-15.8,4.3,15.2,'metal_01',e=fit('light_panel_blue'));m.light(-15,4.1,14.4,6,.55,'90 140 255')
# Roof, with a deep edge and a canopy out over the forecourt
m.box(-36,6.4,6.0,-10.8,7.4,28.8,C,n=CP,s=CP,e=CP)
m.box(-36,7.4,6.0,-10.8,7.8,6.4,C);m.box(-11.2,7.4,6.4,-10.8,7.8,28.8,C)
for z in (8.8,20.4,26.4): m.box(-12.8,0,z-.4,-12,6.4,z+.4,C)
ceil_lamp(-13.6,6.4,11.2,w=1.2,d=1.2,tex='light_panel_white',br=.5,rad=10,col=WHT);ceil_lamp(-13.6,6.4,18,w=1.2,d=1.2,tex='light_panel_white',br=.5,rad=10,col=WHT)
# Hall
for x in (-30.4,-22.4):
    m.box(x-.4,0,12.0,x+.4,6.4,12.8,C)
m.box(-22.8,0,20,-22,6.4,20.8,C)
for x,z in ((-33,9.8),(-26.4,9.8),(-19.6,9.8),(-33,15.4),(-26.4,15.4),(-19.6,15.4),(-24.6,24),(-19.6,21.6)):
    if (x,z)!=(-33,15.4): ceil_lamp(x,6.4,z,w=1.6,d=1.6,tex='light_square',br=.5,rad=9.5,col=WHT)
bench(-26.4,0,17.0,-23.2,17.7);bench(-21.2,0,25.2,-17.8,25.9);bench(-27.0,0,7.3,-23.8,8.0)
# Ticket counter, with boards over it
m.box(-35.9,0,8.8,-34.4,1.1,15.2,'wood_planks_dark',top='marble_white');m.box(-36,3.0,8.8,-34.4,3.4,15.2,MD)
for z in (9.6,12.0,14.4): m.box(-34.6,1.1,z-.1,-34.4,3.0,z+.1,MD)
m.box(-35.8,0,19.6,-34.8,2.0,21.2,fit('crate_metal'))
# A terminal on the wall by the counter
m.ent('prop',-35.85,.9,16.8,angle='0',model='wall_terminal',light_out='20')
b=m.brush_ent([('classname','func_terminal'),('message','LINE 4 SIGNAL CONTROL  v2.07\\n(C) CITY TRANSIT AUTHORITY\\n\\n> status\\nTRACK POWER ......... OFFLINE\\nSIGNALS ............. OFFLINE\\nSEISMIC ARRAY ....... 9.1 ??\\nSTAFF ON SITE ....... 0\\n\\n> where is everyone\\nCOMMAND NOT RECOGNIZED\\n\\n> help\\nDO NOT GO INTO THE EAST TUNNEL.\\nIT IS LISTENING.\\n\\n> ')])
m.box(-35.825,1.25,16.3,-35.8,2.0,17.3,SK,b,e='screen')
m.ent('claw_cyborg',-24,0,11,angle='0');m.ent('spider',-20,0,24,angle='0');
m.ent('health_kit',-17.6,0,26.8,angle='0');m.ent('shotgun_ammo',-18,0,8,angle='0')
# Railing around the stairs
m.box(-34.0,0,18.4,-33.6,1.0,28,C);m.box(-28.8,0,18.4,-28.4,1.0,28,C)
# Stairs: thirteen rises down to the platform
m.box(-35.2,-7.4,18.4,-33.6,-1.4,28.8,C,e=CP);m.box(-28.8,-7.4,18.4,-27.2,-1.4,28.8,C,w=CP)
m.box(-33.6,-7.4,16.8,-28.8,-1.4,18.4,C)
for i in range(12):
    z=18.4+.8*i
    m.box(-33.6,-7.4,z,-28.8,-.4*(i+1),z+.8,C)
m.box(-33.6,-7.4,28.0,-28.8,-5.2,28.8,C)
ceil_lamp(-31.2,-1.4,28.4,w=1.6,d=.5,tex='light_panel_white',br=.45,rad=7,col=WHT)

# --- rail cut ---
m.group('Rail cut','x -41.6..41.6, z 28.8..48, its bed at y -6.4, the platform at -5.2')
m.box(-44.8,-7.4,28.8,81.6,-6.4,48,'dirt_gravel')
# Retaining walls
m.box(-41.6,-7.4,27.2,-35.2,0,28.8,CP);m.box(-27.2,-7.4,27.2,41.6,-1.4,28.8,CP)
m.box(-16,-1.4,27.2,-9.6,0,28.8,CP);m.box(9.6,-1.4,27.2,28.8,0,28.8,CP);m.box(-9.6,-1.4,27.2,-6.4,0,28.8,CP);m.box(6.4,-1.4,27.2,9.6,0,28.8,CP)
m.box(-48,-7.4,48,48,-.4,56,CP)
for i in range(13):
    x=-38.4+6.4*i
    m.hull([(x-.5,-6.4,48),(x+.5,-6.4,48),(x-.5,-6.4,47.2),(x+.5,-6.4,47.2),(x-.5,-.6,48),(x+.5,-.6,48),(x-.5,-.6,47.8),(x+.5,-.6,47.8)],C)
m.box(-41.6,-.6,47.5,41.6,0,48,C)
# The building over the far wall
m.box(-48,-.4,48,48,22.4,56,CP,s=Spec('window_dark',1,'world',0,0),n=SK)
facade('s',48,-41.6,-6.4,3.2,5,lit=.15);facade('s',48,6.4,41.6,3.2,5,lit=.15)
m.box(-41.6,0,47.8,-6.4,2.8,48,CP);m.box(6.4,0,47.8,41.6,2.8,48,CP)
# Where the bridge goes into it
m.box(-6.4,5.6,47.4,6.4,22.4,48,CP);m.box(-6.4,-.4,47.9,6.4,5.6,48,MD,s=al('hazard_wall'))
for s in (-1,1):
    a,b=sorted((s*6.4,s*5.4)); m.box(a,-.2,47.4,b,5.6,48,C)
m.box(-1.2,6.2,47.2,1.2,6.6,47.4,'metal_01',s=fit('light_panel_red'));m.light(0,6.2,46.4,9,.6,RED)
# Ends
for s in (-1,1):
    def bx(x0,y0_,z0,x1,y1,z1,t,**f):
        a,b=sorted((s*x0,s*x1)); m.box(a,y0_,z0,b,y1,z1,t,**f)
    bx(41.6,-7.4,28.8,44.8,0,35.2,CP);bx(41.6,-7.4,44.8,44.8,0,48,CP);bx(41.6,-.4,35.2,44.8,0,44.8,C) 
    bx(41.0,-6.4,34.0,41.6,.6,35.2,C);bx(41.0,-6.4,44.8,41.6,.6,46.0,C);bx(41.0,-.6,35.2,41.6,.6,44.8,C)
    bx(41.6,0,28.8,48,18,48,CP)
    for z,zz in ((35.2,36.8),(44.8,43.2)):
        a,b=sorted((s*41.2,s*44.8)); m.prism('x',[(z,-.4),(z,-2.0),(zz,-.4)],a,b,C)
m.box(-44.8,-6.4,35.2,-44.0,-.4,44.8,MD,e=fit('hazard_wall'))
m.box(-44.0,-3.0,39.2,-43.8,-2.6,40.8,'metal_01',e=fit('light_panel_red'));m.light(-43.0,-2.8,40,8,.6,RED)
# Tracks
for zc in (37.6,42.4):
    m.prism('x',[(zc-2.0,-6.4),(zc-1.5,-6.1),(zc+1.5,-6.1),(zc+2.0,-6.4)],-44,81.6,'dirt_gravel',top=sc('track_ballast',1),slope='dirt_gravel')
    for r in (-.775,.775): m.box(-44,-6.1,zc+r-.06,81.6,-5.95,zc+r+.06,'metal_01',n='metal_rusty',s='metal_rusty')
# Platform
m.box(-41.6,-6.4,28.8,19.2,-5.2,33.6,C,top=CP,n=CP)
m.box(-41.6,-5.2,33.2,19.2,-5.175,33.6,'hazard_stripes',top=sc('hazard_stripes',.25),bot=SK)
m.prism('z',[(19.2,-5.2),(19.2,-6.4),(22.4,-6.4)],28.8,33.6,C)
m.box(-38.4,-1.9,28.8,-9.6,-1.5,33.0,C);m.box(9.6,-1.9,28.8,17.6,-1.5,33.0,C)
for x in (-36.8,-25.6,-19.2,-12.8,12.8): m.box(x-.3,-5.2,31.8,x+.3,-1.9,32.4,C)
for x in (-38.4,-31.2,-23,-16,15.2):
    ceil_lamp(x if x>-38 else -36.0,-1.9,30.6,w=1.8,d=.6,br=.5,rad=8.5,col=WHT)
bench(-24.4,-5.2,28.9,-21.2,29.6);bench(-18,-5.2,28.9,-14.8,29.6)
crate(14.6,-5.2,29.6,1.6,'crate_wood');crate(13.2,-5.2,29.2,.8,'crate_01')
# The street's bridge
m.box(-6.4,-1.4,28.8,6.4,-.2,47.9,C,top=ASP)
for x in (-6.4,-2.1,2.1,6.0) : m.box(x if x<6 else 6.0,-2.0,28.8,(x if x<6 else 6.0)+.4,-1.4,47.6,C)
m.prism('x',[(39.2,-2.0),(40.8,-2.0),(40.8,-6.4),(39.2,-6.4)],-6.0,-4.8,CP);m.box(4.8,-6.4,39.2,6.0,-2,40.8,CP);m.box(-.6,-6.4,39.2,.6,-2,40.8,CP)
m.box(-6.4,-2.6,39.0,6.4,-2.0,41.0,C)
z=30.4
while z<46:
    mark(-.1,z,.1,z+2.4);z+=4.8
# Edges with a clear screen over them, so that the drop can be seen but not taken
g=m.brush_ent([('classname','func_brush'),('alpha','0.22')])
for s in (-1,1):
    a,b=sorted((s*6.4,s*6.0))
    m.box(a,-.2,28.4,b,.9,47.4,CP)
    m.box(min(s*6.15,s*6.25),.9,28.4,max(s*6.15,s*6.25),3.2,47.4,'glass_grey',g)
    for z in (28.4,32.2,36,39.8,43.6,47.2): m.box(min(s*6.1,s*6.3),.9,z,max(s*6.1,s*6.3),3.2,z+.2,'metal_01')
    m.box(min(s*6.1,s*6.3),3.2,28.4,max(s*6.1,s*6.3),3.3,47.4,'metal_01')
for x0,x1 in ((-16,-6.0),(6.0,28.5)):
    m.box(x0,0,28.4,x1,.9,28.8,CP);m.box(x0,.9,28.55,x1,3.2,28.65,'glass_grey',g);m.box(x0,3.2,28.5,x1,3.3,28.7,'metal_01')
    k=round((x1-x0)/3.2)
    for i in range(k+1):
        x=x0+(x1-x0-.2)*i/k; m.box(x,.9,28.5,x+.2,3.2,28.7,'metal_01')
# Gantries over the tracks
for x in (-32,-18,18,32):
    for z in (34.2,45.8): m.box(x-.15,-6.4,z-.15,x+.15,.2,z+.15,MD)
    m.box(x-.15,-.4,34.05,x+.15,0.0,45.95,MD);m.box(x-.1,-1.2,34.2,x+.1,-1.0,45.8,MD)
    for z in (37.6,42.4): m.box(x-.06,-1.9,z-.06,x+.06,-.4,z+.06,MD)
# A lamp on the near wall past the platform
m.box(29.6,-2.4,28.8,30.8,-2.0,29.4,'metal_01',bot=fit('light_panel_amber'))
m.spot(30.2,-2.6,29.5,11,.75,AMB,mangle='90 -60 0',inner=50,cone=85)
m.box(-3.2,-2.2,30.6,-1.6,-2.0,31.2,'metal_01',bot=fit('light_panel_white'));m.spot(-2.4,-2.35,30.9,8.5,.5,WHT)
# Lamps on the far wall
for x in (-28.8,-9.6,9.6,22.4,35.2):
    m.box(x-.6,-2.4,47.4,x+.6,-2.0,48,'metal_01',bot=fit('light_panel_amber'))
    m.spot(x,-2.6,47.3,11,.75,AMB,mangle='270 -60 0',inner=50,cone=85)
container(-25.6,-6.1,41.2,6.4,2.4,'corrugated_rust');container(-18.8,-6.1,41.2,6.4,2.4,'corrugated_dark');container(-25.0,-3.5,41.2,6.4,2.4,'corrugated_moss')
container(12.8,-6.1,36.4,6.4,2.4,'corrugated_moss');container(23.2,-6.1,41.2,6.4,2.4,'corrugated_rust')
fire_barrel(25,-6.4,31.6,.7);crate(29,-6.4,30.2,1.6);barrel(31,-6.4,30.2,'metal_rusty');crate(35.4,-6.4,46.4,1.6,'crate_metal')
m.ent('claw_cyborg',-6,-6.4,35,angle='180');m.ent('claw_cyborg',28,-5.95,37.6,angle='180');m.ent('spider',10,-6.4,44.8,angle='180');m.ent('spider',0,-5.2,31,angle='180')
m.ent('health_kit',-39.4,-5.2,30.4,angle='0');m.ent('shotgun_ammo',-40,-5.2,32,angle='0');
m.ent('shotgun_ammo',-40,-6.4,46.4,angle='0');m.ent('armor_shard',-38,-6.4,46.6,angle='0')

# A terminal on the wall near the end of the platform, that has lost its mind
m.ent('prop',10.6,-4.3,28.95,angle='90',model='wall_terminal',light_out='20')
b=m.brush_ent([('classname','func_terminal'),('message','KILL YOU'),('repeat','1'),('speed','14'),('_color','255 40 30')])
m.box(10.1,-3.95,28.975,11.1,-3.2,29.0,SK,b,n='screen')

# --- tunnel ---
m.group('East tunnel','x 44.8..80, z 35.2..44.8, y -6.4..-0.4')
m.box(44.8,-7.4,33.6,81.6,.4,35.2,C,s=SK,e=SK,n=CP)
m.box(44.8,-7.4,44.8,60.8,.4,46.4,C,s=CP,e=CP);m.box(67.2,-7.4,44.8,81.6,.4,46.4,C,s=CP,w=CP,e=SK)
m.box(60.8,-2.4,44.8,67.2,.4,46.4,C,s=CP)
m.box(44.8,-.4,35.2,81.6,.4,44.8,C,top=SK)
m.prism('x',[(35.2,-.4),(35.2,-2.0),(36.8,-.4)],44.8,80,C);m.prism('x',[(44.8,-.4),(44.8,-2.0),(43.2,-.4)],44.8,80,C)
m.box(80,-6.4,35.2,81.6,-.4,44.8,MD,w=fit('hazard_wall'),e=SK)
for x in (48,54.4,60.8,67.2,73.6,79.0):
    m.box(x-.3,-6.4,35.2,x+.3,-2.0,35.5,C)
    if x<60 or x>68: m.box(x-.3,-6.4,44.5,x+.3,-2.0,44.8,C)
    m.box(x-.3,-.8,36.4,x+.3,-.4,43.6,C)
for x,c in ((51.2,AMB),(57.6,None),(64,AMB),(70.4,None),(76.8,RED)):
    if c:
        t='light_panel_red' if c==RED else 'light_panel_amber'
        m.box(x-.5,-2.9,35.2,x+.5,-2.5,35.4,'metal_01',n=fit(t));m.light(x,-2.9,36.3,9,.6,c)
for zz in (-3.6,-3.9): m.box(44.8,zz,35.2,80,zz+.15,35.35,'cables')
m.ent('spider',50,-6.4,40,angle='180');m.ent('spider',58,-6.05,37.6,angle='180');m.ent('spider',74,-6.05,37.6,angle='180')
m.ent('shotgun_ammo',78.4,-6.4,40,angle='0');m.ent('health_kit',77.4,-6.1,42.4,angle='0')
crate(73,-6.4,43.6,1.6,'crate_metal')
m.group('Pump hall','x 57.6..70.4, z 46.4..59.2, y -6.4..-0.4, where the relic is')
m.box(56,-7.4,46.4,72,-6.4,60.8,'floor_plate')
m.box(60.8,-7.4,44.8,67.2,-6.4,46.4,'floor_plate')
m.box(56,-6.4,46.4,57.6,.4,60.8,C,e=CP);m.box(70.4,-6.4,46.4,72,.4,60.8,C,w=CP);m.box(57.6,-6.4,59.2,70.4,.4,60.8,C,s=CP)
m.box(57.6,-.4,46.4,70.4,.4,59.2,C,top=SK)
for x in (60.0,68.0):
    for z in (50.4,55.2): m.box(x-.4,-6.4,z-.4,x+.4,-.4,z+.4,C)
for z in (50.4,55.2): m.box(57.6,-1.2,z-.4,70.4,-.4,z+.4,C)
m.box(62.4,-6.4,52.0,65.6,-5.9,55.2,MD,top=fit('metal_bolted'));m.box(63.2,-5.9,52.8,64.8,-5.0,54.4,fit('metal_plate'))
m.ent('relic',64,-4.4,53.6,angle='270')
for x in (62.6,65.4):
    for z in (52.2,55.0): m.box(x-.1,-5.9,z-.1,x+.1,-5.7,z+.1,MD,top=fit('light_panel_cyan'))
m.light(64,-3.6,51.6,9,.7,'120 220 255')
for x0,x1 in ((57.6,58.8),(69.2,70.4)):
    m.box(x0,-6.4,52.4,x1,-3.2,55.6,MD,e=fit('tech_panel_teal'),w=fit('tech_panel_teal'))
ceil_lamp(64,-.4,48.4,w=1.6,d=.8,br=.45,rad=8,col=COOL);ceil_lamp(64,-.4,57.2,w=1.6,d=.8,br=.45,rad=8,col=COOL)
m.ent('claw_cyborg',61.5,-6.4,57.6,angle='270')

# --- city beyond ---
m.group('City','towers beyond the block, out of reach')
def tower(x0,z0,x1,z1,h,tex,lv,scale=4,y0_=10):
    b=m.brush_ent([('classname','func_brush'),('light',str(lv))])
    m.box(x0,y0_,z0,x1,h,z1,sc(tex,scale),b,top=MD,bot=SK)
tower(-76,-40,-54,-14,62,'skyscraper_01',9);tower(-80,0,-56,24,84,'skyscraper_03',7)
tower(-62,64,-36,90,74,'skyscraper_04',11);tower(-18,66,8,92,102,'skyscraper_01',9);tower(26,64,50,88,66,'skyscraper_green',9)
tower(58,4,82,28,88,'skyscraper_04',11);tower(56,-40,76,-18,44,'skyscraper_03',6)
tower(-40,-92,-16,-68,70,'skyscraper_green',9);tower(-8,-104,16,-80,52,'skyscraper_03',7)

m.flush()
head='''// Game: Tremor
// Format: Valve
// Generated by examples/tremor/scripts/gen_dead_line.py
// Dead line: a block of concrete between an overpass and a railway cutting.
// The way through: the street, up the parking garage, over the gangway onto the
// overpass for the keycard, down the stair tower, then through the station to
// the tracks and the tunnel. Distances in the comments are meters, in the game's axes.

{
"classname" "worldspawn"
"mapversion" "220"
"moonlight" "0.6"
"_sunlight_color" "152 175 255"
"_sunlight_mangle" "130 -38 0"
}
'''
out=Path(sys.argv[1])
out.write_text(head+'\n'+'\n'.join(m.out))
print(m.nb,'brushes')

# Report the entities that are inside a brush. Ones on the track beds can be a
# little into them.
R={'claw_cyborg':(.6,2.3),'spider':(.4,.4),'health_kit':(.3,.4),'shotgun_ammo':(.3,.3),'armor_shard':(.2,.2),'keycard':(.3,.5),'shotgun':(.4,.2)}
for cls,x,y,z in m.log:
    if cls not in R: continue
    r,h=R[cls]
    for b in m.bb:
        if b[0]<x+r and b[3]>x-r and b[2]<z+r and b[5]>z-r and b[1]<y+h and b[4]>y+.06:
            print('overlap',cls,x,y,z,b)

