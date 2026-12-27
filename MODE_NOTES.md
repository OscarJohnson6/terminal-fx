# Mode testing notes

For each mode, fill in what you can. Leave anything blank that you have no opinion on.

- **Verdict**: keep / fix / remove
- **Color**: which looks best: No tint, Rainbow, Ocean, Sunset, Matrix. Optionally how strong (light wash or full). Today's themes are not the final ramp versions, so treat this as a rough preference.
- **Settings**: things you'd want a slider or toggle for (phase 3)
- **Ideas**: bigger changes to how the mode behaves
- **Size**: anything that breaks at 30 or 50 rows

Lines starting with *Seen:* are what I noticed during the phase 2 pass.

---

### Aurora City — Futuristic skyline and aurora
- Verdict: keep (done)
- Rebuilt: scan lines, sweep bar and pulsing glows removed; planets, moons and galaxy sky, slow aurora curtains, cars landing at a planet-shaped restaurant and a rooftop pad, water reflections. Settings: aurora strength, flying cars, shooting stars.

### Beach Shore — ASCII shoreline scene
- Verdict: fix
- Ideas: pixel blocks instead of text, with depth shading in the water; random sand castles, boats passing, a bird diving for a fish.

### Biome Colony — Alien terrarium ecosystem
- Verdict: keep (done)
- The purple squares are now small caves with glowing crystals.

### Bounce — Kinetic physics simulation
*Seen: the net behind the balls is still there (phase 4 removes it).*
- Verdict:
- Color:
- Settings: floor bounciness, magic floor (kick balls that stop bouncing), ball count
- Ideas: balls lose momentum and sit on the floor (Python too): a tired ball disappears and comes back at high speed to stir up the others.
- Size:

### Castle Siege — Medieval battle with catapults
- Verdict: done (Tower rework: falling stones, catapults and cannons, changing shapes)
- Ideas: each projectile has an explosion radius (no single random pixel lost); different projectiles with different blast sizes; the castle repairs faster the more damaged it is, so it never falls.
- Ideas: a Tower class that knows its size compared to the enemy (decides projectiles and repair speed), stones that fall instead of floating, and a target shape it rebuilds toward.
- Ideas: a cannon or catapult gets built on each tower for stronger or extra attacks; the other tower has to destroy it. Keep the flags that appear after a while.
- Bug: pixels start to fall, stop in mid-air before landing, then get rebuilt there. Nothing checks whether a block has support under it.

### Crystal Vine — Shimmering vine and crystals
- Verdict: keep (done)
- Rebuilt: two tales at a tower, taking turns. A dryad plants and sings up a crystal vine, or a girl lets down her golden hair; a man with a torch burns it from the bottom up, and it grows again. Settings: story, story speed, time of day.
- Color: no tint (rainbow wash)
- Ideas: a dryad walks in from one side and plants a seed that grows the vine; later someone from the other side burns it, and the cycle repeats. Story setting: alternate version where a girl in a tower lets her hair down as the vine (fairy-tale style), he burns it, and she lets it down again later.

### Faction Wars — Endless global domination cycle
*Seen: factions blend together into one mass after a while.*
- Verdict: fix (redesign)
- Color:
- Settings:
- Ideas: engines firing, planes flying by to bomb an area, supply lines that can be cut
- Size:

### Fishtank — Bio-organic aquatic sim
- Verdict: move to the Python wallpaper (suits text better than pixel art)

### Landscape — Atmospheric day/night scene
*Seen: the rainbow theme puts a color wash over the whole scene.*
- Verdict: fix (redesign)
- Settings: season, time of day, foliage
- Ideas: the grass looks like a river. Mountain or river view, with animals on paths: birds leaving a nest, squirrels climbing trees, a deer walking by and eating.
- Done: rebuilt as one river valley opening onto a snowy peak that catches the moonlight. The time of day decides which animals are out. Settings for time of day, day length, season, animals, foliage and wind.

### Matrix — Encrypted data stream
- Verdict: keep, looks good
- Settings: hide Pixel style (Square / Sine means nothing for text); give it its own settings

### Metaballs — Lava-lamp organic blobs
- Verdict: keep, a favourite (done)
- Now two styles: Floating (unchanged) and Lava lamp, which replaces the separate Lava Lamp mode. Settings: balls, lamps, wax colour.

### Retro Racer — Endless race (was Neon Subway)
- Verdict: fix (redesign)
- Ideas: liked for its retro racer feel, so rename it and make it a race track or roller coaster: turns and hills in the path ahead, obstacles at the sides.
- Ideas: two styles, one futuristic (F-Zero X feel) and one normal (Pole Position feel).
- Done: rebuilt as one mode with a Style setting: hovercraft on a floating neon track, or open-wheel cars on tarmac with pit stops.
- Ideas: a separate subway mode seen from a platform (trains rush in, doors open, people get on, neon on a wet floor) could come later.

### Plasma — Demo-scene sine plasma
- Verdict: remove (phase 4)

### Rain — Storm with lightning
- Verdict: keep (done)
- New Grass field scene: gusts roll over the grass, lightning lights the hills. Settings: scene, lightning, wind.

### Rebirth City — A city grows, meets monsters and disasters, and comes back
- Verdict: rebuilt (done)
- Cottages grow into towers. Giant lizard, dragon, saucers, tornado, flood or earthquake. If enough stands the city mends itself; if not, nature takes over and a different city starts. Settings: disasters, which one, damage, army, building speed, time of day.

### Meteor Night — A meteor shower that leaves real craters (was Stars)
- Verdict: rebuilt (done)
- The ground is a height map, so craters overlap; big impacts throw rocks that dig more. Splashes in the lake. Settings: meteors, big impacts, colours, land, lake, campers, how long craters last.

### Sky Harbor — Floating islands with airships
*Seen: same rainbow wash as Landscape.*
- Verdict: fix
- Color: no tint (rainbow wash)
- Ideas: make it feel alive: chimneys with smoke on the floating homes; different kinds of airships (not all the same one) that come and visit.
- Done: redesigned with cottages and chimney smoke, docks, five kinds of airships, a lighthouse and rope bridge, storms, and a day/night cycle.

### Ship — A fighter hunts saucers through the asteroids
- Verdict: fix (graphics only; the avoiding and routing are liked)
- Done: redrawn in pixels with round gliding asteroids, a turning fighter, saucers, lasers, a planet and nebula. Settings for asteroids, aliens and the route line.

### Tidal Beach — removed
- Merged into the Beach Shore redesign (it was an older pixel version of the same scene).

### Train Journey — Scenic steam locomotive ride
- Verdict: keep, extend
- Ideas: stops at stations to pick up or drop off cars; planes or birds flying by.
- Done: redesigned with a longer train, station stops (passengers, a porter, car swaps), farmland, forest, a mountain tunnel, a lake bridge and a town, plus birds, planes, balloons and a passing train.

### Tree — Seed to sapling to full tree
*Seen: nearly empty for the first several seconds while it grows.*
- Verdict: keep, extend
- Settings: season; how fast time passes
- Ideas: the tree lives through many seasons (leaves change, fall, regrow).
- Done: redesigned as one tree living about 10 years, with seasons, wind, falling leaves, snow and animals. Leaf shapes and colours come from `leaf.rs`; a new tree type later needs a new `LeafKind` there.

### Void Garden — Black-hole garden with blooms
- Verdict: keep
- Color: no tint (rainbow wash)

### Volcano Islands — ASCII eruptions and lava
- Verdict: fix (redesign)
- Ideas: replace the text stream with a pixel ocean that has smooth flowing waves; volcanoes as solid, blocky, stable shapes (no shaking).

### Warp — Hyperspace star tunnel
- Verdict: keep
- Settings: same treatment as Matrix
- Ideas: white light-speed streaks like in the movies instead of dots.

### Ant Colony — A queen, her workers and the nest they dig
- Verdict: fix (bigger job)
- Ideas: make more sense and have more depth. (The code is an ant colony, not Langton's ant.)
- Done: rebuilt and renamed (was Langton's Ants; the old name still opens it). Five ant jobs in one `ROLES` table, rooms with a purpose, limits on growth so the dirt never runs out, soldiers against invaders, birds, boot stomps, earthquakes and floods. Settings for start, time of day, colony size, growth speed, disasters, birds and invaders, scent trails.

### Boid Flock — Flocking birds with obstacles
- Verdict: keep (done)
- Birds over a sunset with a hawk by default; Dots is the old look. Settings: style, flock size, time of day, hawk.

### Reaction Diffusion — Chemical reaction simulation
- Verdict: keep
- Settings: how much it spreads; how many starting lines

### Oven Meatballs — Oven cam with wheat-free foods
- Verdict:
- Color:
- Settings: on/off toggle per food
- Ideas:
- Size:

### Street Parallax — A drive through the city, one district after another
- Verdict: keep (done)
- Rebuilt as a drive that follows one car through five districts, with traffic lights. Settings: car, time of day, weather, traffic, driving speed.

### Factory Supply Run — Dynamic factory supply chain simulation
*Seen (code): traps never kill. A bot near an active trap only slows down, and a brave bot walks straight through (`factory_supply_run.rs:528`).*
- Verdict: fix (done)
- Rebuilt: bots carry parts from the lit door to a product that is built piece by piece, then shipped, and the next shift runs the other way. Traps warn first and always stop a bot that touches an active one. Settings: bots, trap speed, a switch per trap (press, steam, saw, magnet, floor hatch).
- Settings: which traps appear
- Ideas: an active trap kills or stops a bot that touches it; bots spawn from the side whose lights were lit and must cross the floor; new drop trap they jump over; make it clearer what the bots are doing.

### Fire — Log fire, alone or in a fireplace
- New (done). Flames and burning logs live in `src/fire.rs` so other modes can use them. Settings: view, fire size, burn speed, flame colour, wind.

### Coral Reef — Reef life, a shark chase and a treasure hunt
- New (done). All under water, painted in five layers: back, rocks, plants, fish, front sand. Schools of fish, seaweed, a crab, clam, seahorse and octopus are always there. Shark chase, whale, submarine, turtle, manta, jellyfish, eel and a rare fishing hook are events with random rests: at most 2 at once by default, and only one big one. Settings: time of day, fish, events at once, submarine.

### Castle Village — A day in a walled town under its castle
- New (done). The layout and its drawing are in `src/town.rs`, the people in `castle_village.rs`. Farmers, merchants, a smith, a baker, children and guards follow the time of day. Events, one at a time: caravan, feast, parade, wedding, rain (snow in winter). Settings: view (whole town, close-up, switch between), time of day, day length, villagers, season, events.

### Spirit Grove — Mystical grove with floating spirits
- Verdict: keep (done)
- Still drawn in letters. Added spirits that drift and dance in a ring, a stag made of light, trunks and mist. Settings: season, spirits.

### Potion Lab — Alchemy lab with bubbling potions
- Verdict: keep (done)
- Rebuilt: the haze was see-through painting inside the mode, not the theme. Solid room, shelf potions that bubble, fizz, glow or smoke, a cat, six redrawn results. Settings: potion colour, brewing speed.

### Clock Tower — The real time, and the wheels that count it
- New mode (done). The seconds, minutes and hours wheels each move only when their hand does; figures and a bell on the hour. Settings: view, clock, figures, numbers.

---

## General ideas (not tied to one mode)

-
