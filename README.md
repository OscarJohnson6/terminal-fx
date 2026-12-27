# TerminalFX

Animated wallpapers that run in a terminal: 33 small worlds drawn in text, from a coral reef to a city that rebuilds itself after a giant lizard walks through it.

| | |
|---|---|
| ![Castle Village](docs/screenshots/castle_village.png) | ![Coral Reef](docs/screenshots/coral_reef.png) |
| ![Meteor Night](docs/screenshots/meteor_night.png) | ![Rebirth City](docs/screenshots/rebirth_city.png) |
| ![Clock Tower](docs/screenshots/clock_tower.png) | ![Retro Racer](docs/screenshots/retro_racer.png) |

Each scene is a simulation, not a recording. The ants dig their own nest, craters cut into older craters, and no two runs are the same.

## Two versions

| Folder | Language | What it is |
|---|---|---|
| [`terminal_wallpaper/`](terminal_wallpaper) | Rust | The main one: 33 modes in half-block pixels, with settings for each. Also runs in the browser through WebAssembly. |
| [`wallpaper/`](wallpaper) | Python | Where it started: 19 simpler modes drawn with letters. |

## Run it

**Rust**, with [Rust](https://rustup.rs) installed:

```powershell
cd terminal_wallpaper
cargo run --release
```

On Windows you can double-click `terminal_wallpaper/Run_TerminalFX.bat` instead. `Make_Desktop_Shortcut.bat` next to it puts a shortcut on your desktop.

**Python** 3.10 or newer, from this folder:

```powershell
python -m wallpaper
```

Use a terminal with full colour, such as Windows Terminal. A maximised window looks best.

## Keys (Rust)

| Key | What it does |
|---|---|
| Up / Down | Pick a setting |
| Left / Right | Change it |
| R | Reset the settings |
| Enter | Start, or close the settings |
| S | Open the settings while a mode runs |
| H | Show the help box |
| M or Esc | Back to the list of modes |
| Q | Quit |

## The Rust modes

| Mode | Id | What you see |
|---|---|---|
| Ant Colony | `ant_colony` | A queen, her workers and the nest they dig |
| Aurora City | `aurora` | Futuristic skyline and aurora |
| Beach Shore | `beach_shore` | Waves, gulls, boats and sand castles |
| Biome Colony | `biome` | Alien terrarium ecosystem |
| Boid Flock | `boid_flock` | A flock at sunset, and the hawk that scatters it |
| Bounce | `bounce` | Kinetic physics simulation |
| Castle Siege | `castle` | Two towers build, break and rebuild under fire |
| Castle Village | `castle_village` | A day in a walled town under its castle |
| Clock Tower | `clock_tower` | The real time, and the wheels that count it |
| Coral Reef | `coral_reef` | Reef life, a shark chase and a treasure hunt |
| Crystal Vine | `crystal_vine` | Shimmering vine and crystals |
| Faction Wars | `faction_wars` | Tribes rise through the ages to rule the map |
| Factory Supply Run | `factory_supply_run` | Dynamic factory supply chain simulation |
| Fire | `fire` | Log fire, alone or in a fireplace |
| Landscape | `landscape` | A river valley, its mountain and its animals |
| Matrix | `matrix` | Encrypted data stream |
| Metaballs | `metaballs` | Soft blobs, floating or in lava lamps |
| Meteor Night | `meteor_night` | A meteor shower that leaves real craters |
| Oven Meatballs | `meatballs` | Oven cam with wheat-free foods |
| Potion Lab | `potion_lab` | Alchemy lab with bubbling potions |
| Rain | `rain` | Rain in the dark, or a storm over a grass field |
| Reaction Diffusion | `reaction_diffusion` | Chemical reaction simulation |
| Rebirth City | `rebirth` | A city grows, meets monsters and disasters, and comes back |
| Retro Racer | `retro_racer` | Endless race: hovercraft or classic cars |
| Ship | `ship` | A fighter hunts saucers through the asteroids |
| Sky Harbor | `skyharbor` | Floating islands with airships |
| Spirit Grove | `spirit_grove` | A grove drawn in letters, and the lights that live in it |
| Street Parallax | `street_parallax` | A drive through the city, one district after another |
| Train Journey | `train_journey` | Steam train ride with station stops |
| Tree | `tree` | One tree through the seasons, acorn to old age |
| Void Garden | `voidgarden` | Black-hole garden with blooms |
| Volcano Islands | `volcano` | Island volcanoes erupting into the sea |
| Warp | `warp` | Light-speed travel with jumps |

