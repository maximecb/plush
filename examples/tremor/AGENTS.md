# Tremor level design guidelines

Maps are in `maps/`, in the Valve 220 format that TrenchBroom writes. The
entities and texture conventions are described in `trenchbroom/README.md` and
`trenchbroom/Tremor.fgd`.

## Units and axes

- Map files use Quake-style units and axes, with +Z up, so that they work in
  TrenchBroom. The game works in meters with +Y up, and converts the map when
  it loads it (`UNITS_PER_METER` in `world.psh`).
- Everything in a map file is in map units: brush coordinates, and entity keys
  such as a light's `radius` or a door's `lift`. Only the game code works in
  meters.
- 40 units to the meter. The game's axes are x = qx/40, y = qz/40,
  z = qy/40, and yaw 0 faces the file's +Y.
- Size rooms in multiples of 1.6 m (64 units).
- The player is 1.7 m tall (68 units) with a 0.45 m radius, and their eye is
  at 1.6 m. A step can rise at most 0.7 m. Stairs use 0.4 m risers (16 units)
  on 0.8 m treads (32 units), a slope of 1 in 2. Treads as deep as the risers
  make a stair that looks like a ladder.
- The clear floor area at the base of a set of stairs should be at least as
  wide as the stairs along both dimensions.

## Textures

- The standard density is 40 texels per meter: texture scale 1, one texel per
  unit. Most textures are 256x256, so one tile covers 6.4 m.
- Use scale 1 for walls, floors, ceilings, trim and props.
- Rough natural surfaces (`rock_craggy`, `dirt`) use 1.25, which is
  32 texels per meter.
- Don't use scale 2 on floors: at 20 texels per meter they look blocky up
  close.
- Pay attention to texture alignment. Some textures should line up with
  the edges of brushes.
  - Panel textures such as `floor_plate`, metal plates or tiles should have
    their seams on the brush's edges, as much as reasonably possible.
  - Fixture textures such as `light_*` should show whole on their face. That
    can mean sizing the brush to the tile, or scaling the texture to fit:
    `light_square` is 128x128, so it fits a 64-unit face at scale 0.5.
  - The offset sets the alignment: u = p.U / scale + offset, in texels.
- Don't use flowing textures on walls. A flowing face ripples by moving its
  corners up and down, which tears a face that isn't horizontal. A glowing
  wall surface can use a `func_brush` with `light` 15 instead.

## Brushes

- Every brush must be convex. A face's three points satisfy
  (p1 - p2) x (p3 - p2) = outward normal.
- Faces textured `skip` are not drawn. Use it for faces that are always
  hidden.
- Seal every room with solid walls, floors and ceilings 64 units thick.
- Build rough rock, like the walls and roof of a cave, as a skin of facets
  over a plain shell that seals the space: each facet is the hull of four
  jittered corners on the rock face and the four behind them on the shell.
  Faces buried in other brushes are cut away, so the overlap costs nothing.
- Don't build vehicles out of brushes. They come out looking crude.
- Build curved shapes, like vaults and arches, from facets. Set the texture
  offsets so the pattern runs on from one facet to the next without a jump.

## Layout

- Use verticality. Balconies, catwalks over drops, raised platforms and pits make a
  space more interesting than a flat floor, and give fights more to them.
- Plan sightlines. Let the player see places before they can reach them:
  windows and openings onto rooms further on, a lower floor seen from a
  catwalk, or the way out glimpsed early from across a drop.
- Give each major room a focal point that draws the eye, such as a lava pit,
  a lightning arc, braziers, a light bank or a view of the sky.
- Break up large flat walls with trim, pillars, recessed panels, beams or
  ducts, and give floors a border in another material.

## Light and hazards

- Nothing is lit by hand: every surface takes its light from the `light`
  entities in the bake.
- Tie every light to something in the level that can be seen to give it off,
  such as a `light_*` face, a flame or lava, and place it close to that source.
  Don't add lights in mid-air to fill in a dark area: add a fixture, or let the
  bounce light it. A light's brightness and radius should suit the size of its
  source.
- Light also bounces. Lit surfaces pass on some of their light, tinted by
  their texture, and lava, `light_*` fixtures and faces with a fixed `light`
  level glow onto what is around them. It is an approximation: it goes
  through openings, but falls off quickly to the side of them. It does not
  pass through walls. There is no flat ambient: a place no lamp reaches,
  directly or by a bounce, is close to black.
- Use a `light_spot`, aimed out of the lit face, for a panel set into or
  mounted flush on a ceiling or wall. A `light` that close to its fixture
  throws the fixture's shadow on the surface around it. Place the spot 4 to
  24 units out from the face.
- A spot does not light the wall it is on. For a wall lamp meant to light its
  own wall, use a `light` 32 units or more out from it.
- Underground levels set no `moonlight`. With moonlight, the open sky also
  gives a faint fill.
- A `flame` gives no light of its own. Place a `light` near it, warm orange
  such as `255 150 70` for torches.
- Keep the light level even where areas join, so that walking through a
  doorway doesn't jump from bright to dark. In level2, that is wall torches at
  brightness 0.35 and radius 400, every 6.4 m.
- Within an area, don't light everything evenly. Pools of light with dimmer
  stretches between them, and a brighter focal point, look better than a flat
  wash. Keep the dim parts readable: dark enough to give shape, not so dark
  that a monster can't be seen.
- Give lights some colour. A light next to a coloured fixture takes its
  colour, such as pink by `light_tube_pink`, so that the glow seems to come
  from it. One accent colour per area, such as a red warning light or a teal
  screen, against a neutral main light, goes a long way.
- Wall lights don't reach the middle of a room much wider than 10 m. Light it
  with something on the floor, such as braziers.
- Lava's surface swells up to 0.3 m above and below where it is built. Run
  the walls round it at least 0.4 m below its surface, so that no gap opens
  at its edges. A brush with a lava face covers nothing, so the walls still
  show under it.
- Flames burn at 20/s and lava at 40/s, so keep wall torches out of the
  player's reach, 3.5 m up.
- A door is not in the light bake. Each of its faces is lit by the room on
  that side.
- Give a door that slides up a clear pocket in the wall above to rise into,
  a little thicker than the door: make the door thinner or the wall thicker
  if need be. Leave about 5% of the door showing below the pocket when it is
  open, and sink its sides a little into its doorway's walls, so that no gap
  shows.
- A door's frame goes around its sides and top, and stops there. Don't run it
  up to the ceiling.
- Pick a door texture that suits the level, such as `door_iron` for a dungeon
  or `door_waffle` for a base. When turning door brushes into `func_door`s,
  keep their texture.
- Give bridges over a drop a parapet 0.8 m high, above the 0.7 m a monster can
  step up, so that monsters chasing the player don't walk off.

## Map file organization

- Start with a header comment naming the level.
- Give each area a section comment with its extent in meters, in the game's
  axes.
- Group the brushes of each area in a `func_group`, with a `_tb_name`.

## Checking a level

- Load the map and time it with
  `plush examples/tremor/main.psh path/to/map.map --bench`.
- To look at a map, copy `main.psh` to a temporary file and replace `TOUR`
  with viewpoints of the new area. Each entry is x, y, z, yaw, pitch.
- Then run that copy with `--bench --frames N --shots dir`, and read the
  PNGs. Delete the copy afterwards.
- Benchmark with interleaved runs, and take the median.

# Performance

We need to be somehat careful about performance, especially given that Plush
is an interpreted language. We want to avoid things that add overhead every
frame when possible. For example, avoid rendering objects that are hidden, and
avoid updating visual effects that are not visible. Avoid updating the logic or
collision detection for entities that are idle or not relevant to gameplay if
we can.

The main important metric is total frame time. We ideally want the frame rate
to always remain above 60fps, and preferably comfortably higher than that.

## Optimization

Do not store texture data in plain arrays as this wastes memory. Keep them in ByteArrays.