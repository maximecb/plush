# Editing tremor maps in TrenchBroom

Tremor maps are in the Valve 220 format that TrenchBroom writes.

## Setup

1. Copy this folder to TrenchBroom's games folder, under the name `Tremor`:
   - macOS: `~/Library/Application Support/TrenchBroom/games/Tremor/`
   - Linux: `~/.TrenchBroom/games/Tremor/`
   - Windows: `%AppData%\TrenchBroom\games\Tremor\`
2. In TrenchBroom's preferences, pick Tremor and set its game path to
   `examples/tremor`, the folder that holds `textures/`.
3. Make a new map for Tremor, or open one from `examples/tremor/maps/`, and
   run it with `plush examples/tremor/main.psh path/to/map.map`.

## Conventions

- One unit is 2.5 cm, 40 units to the meter, and +Z is up. A texture at
  scale 1 shows one texel per unit, which is the game's usual density.
- Faces textured `skip` are not drawn. They still bound the brush.
- Textures named `lava`, `lava_*`, `water` or `water_*` swim and burn at full
  brightness.
- Textures named `light_*` show at full brightness, so the lit face of a lamp
  glows while the rest of the lamp takes light from the bake like anything
  else.
- The bake includes bounced light: lit surfaces pass some of it on, tinted
  by their texture, and lava, `light_*` faces and faces with a fixed `light`
  level glow onto their surroundings. It never passes through walls.
- `light` shines all around. `light_spot` shines in a cone with a soft edge:
  `mangle` is the yaw, pitch and roll it points, with pitch -90 straight down
  (the default) and 90 straight up. It is at full strength within `_inner_cone`
  degrees of that (60 by default), and fades to nothing at `_cone` degrees
  (90 by default).
- On `worldspawn`, `moonlight` is how bright the moon's light is,
  `_sunlight_color` its color, and `_sunlight_mangle` the yaw, pitch and roll
  it shines, which also sets where the moon hangs in the sky. A yaw of 90 and a
  pitch of -25 put it to the south, 25 degrees up.
- `func_brush` holds level geometry that needs settings of its own: a `light`
  level to show at instead of a baked one, an `alpha` below 1 to make it
  see-through, or a `flow` of 0 or 1 that overrides the texture name.
- `func_door` makes each of its brushes a door, filling the brush's box when
  shut and rising by `lift` units to open.
- `func_elevator` makes each of its brushes a platform at the top of its
  travel, which goes down by `travel` units at `speed` units per second, and
  back up. With `start` set to `bottom`, it waits at the bottom at first.
  It sets off a second after the player steps on, and comes to them when they
  wait at the other end. Whatever stands on it rides with it.
- `trigger_once` shows its `message` the first time the player is in the box
  around one of its brushes, which are neither seen nor solid. Give them the
  `trigger` texture. `\n` in the message starts a new line. It stays up for
  `time` seconds before it fades (8 by default, or longer for a long message),
  and comes up `delay` seconds after the player comes in.
- `func_terminal` is the screen of a computer terminal: a solid brush whose one
  textured face, upright or leaning back or forward, shows its `message`
  being typed out in level lines, a line at a time, and then a blinking
  cursor. Its other faces take `skip`. Give the
  screen the `screen` texture, which stands in for it in the editor; the game
  fits the text to the face, 35 columns by 15 rows at 4:3. A wider face
  shows fewer rows, so that the text keeps its shape, such as 11 on a 16:9
  monitor. It only types while the player can see it, `speed` characters per
  second (25 by default). With `repeat` set to 1, it starts its message over
  once done, without end. With `shown` set to 1, the message is already on
  the screen, and only the cursor after it blinks. With `cursor` set to 0,
  there is no cursor, for a screen used as a sign. `_color` is the colour of
  the text, and `_bgcolor` that of the screen behind it, which is otherwise
  dark. Every other line is a little dimmer, like the scanlines of a tube,
  unless `scanlines` is set to 0.
- `lightning` arcs from its origin to the `info_target` whose `targetname`
  its `target` names. TrenchBroom draws a line between the two. `duty` below
  1 makes it strike now and then rather than crackle without a break.
- `prop` shows the `model` it names, a .glb file in `models/`, at its own size
  unless `height` gives another. It is not solid. One on a wall needs
  `light_out`, say 20 units, so that it takes its light from the room.
- `wall_terminal` is a prop 52 units wide and 50 tall, for a wall. Its origin is
  6 units out from the wall. Its screen is a `func_terminal` brush 40 x 30
  units and 1 thick, from 14 units above the origin and 7 units out from the
  wall.
- `info_player_start` stands the player at its origin. Entities stand with
  their base at their origin, and `angle` gives their facing in degrees.
  The `sword` stands point down with its tip at its origin instead, and
  takes `angles`, pitch, yaw and roll, so that it can be driven into rock at
  a slant.
