// ===== src/mode_registry.rs =====
//
// THE LIST OF MODES
//
// The menu, the command line and the web page all read `MODES`.
//
// TO ADD A MODE
//   1. Write src/modes/my_mode.rs with a type that implements `Mode` and
//      has `new(speed: f64, color: ColorProvider)`.
//   2. Add `pub mod my_mode;` to src/modes/mod.rs.
//   3. Add one line to the table at the bottom of this file.

use crate::color::ColorProvider;
use crate::mode_base::Mode;

pub struct ModeEntry {
    /// For `--mode` and the web page. Lowercase, and never changed: old
    /// names go in `find_mode`.
    pub id: &'static str,
    pub name: &'static str,
    pub desc: &'static str,
    /// Frames a second in the terminal.
    pub fps: u32,
    /// Draws only text characters, so the page's pixel styles do nothing.
    pub text_only: bool,
    pub build: fn(f64, ColorProvider) -> Box<dyn Mode>,
}

/// Look up a mode by id or an older name. Capitals do not matter.
pub fn find_mode(id: &str) -> Option<&'static ModeEntry> {
    let key = id.to_ascii_lowercase();
    let key = match key.as_str() {
        "cystal_vine" => "crystal_vine",
        "volcano_island" | "volcano_islands" => "volcano",
        "subway" | "neon_subway" | "racer" => "retro_racer",
        "ants" | "langtons_ants" => "ant_colony",
        "tidal" | "tidal_beach" => "beach_shore",
        "factions" | "faction_war" => "faction_wars",
        "train" => "train_journey",
        "clock" => "clock_tower",
        "stars" | "shooting_stars" | "meteor" => "meteor_night",
        "lava_lamp" => "metaballs",
        "fireplace" | "fireside" => "fire",
        "reef" => "coral_reef",
        "village" => "castle_village",
        other => other,
    };
    MODES.iter().find(|e| e.id == key)
}

/// Turns each line of the table into a `ModeEntry`.
macro_rules! modes {
    ( $( $module:ident :: $type:ident => $id:literal, $name:literal, $fps:literal, $draws:ident, $desc:literal; )+ ) => {
        pub static MODES: &[ModeEntry] = &[
            $( ModeEntry {
                id: $id,
                name: $name,
                desc: $desc,
                fps: $fps,
                text_only: modes!(@ $draws),
                build: |speed, color| Box::new(crate::modes::$module::$type::new(speed, color)),
            }, )+
        ];
    };
    (@ text) => { true };
    (@ pixels) => { false };
}

// type => id, name, frames a second, what it draws, description
// In order of name, as the menu and the web page show them.
modes! {
    ant_colony::AntColonyMode                 => "ant_colony",         "Ant Colony",         50, pixels, "A queen, her workers and the nest they dig";
    aurora_city::AuroraCityMode               => "aurora",             "Aurora City",        50, pixels, "Futuristic skyline and aurora";
    beach_shore::BeachShoreMode               => "beach_shore",        "Beach Shore",        60, pixels, "Waves, gulls, boats and sand castles";
    biome_colony::BiomeColonyMode             => "biome",              "Biome Colony",       50, pixels, "Alien terrarium ecosystem";
    boid_flock::BoidFlockMode                 => "boid_flock",         "Boid Flock",         60, pixels, "A flock at sunset, and the hawk that scatters it";
    bounce::BounceMode                        => "bounce",             "Bounce",             60, pixels, "Kinetic physics simulation";
    castle_siege::CastleSiegeMode             => "castle",             "Castle Siege",       50, pixels, "Two towers build, break and rebuild under fire";
    castle_village::CastleVillageMode         => "castle_village",     "Castle Village",     50, pixels, "A day in a walled town under its castle";
    clock_tower::ClockTowerMode               => "clock_tower",        "Clock Tower",        60, pixels, "The real time, and the wheels that count it";
    coral_reef::CoralReefMode                 => "coral_reef",         "Coral Reef",         50, pixels, "Reef life, a shark chase and a treasure hunt";
    crystal_vine::CrystalVineMode             => "crystal_vine",       "Crystal Vine",       50, pixels, "Shimmering vine and crystals";
    faction_wars::FactionWarsMode             => "faction_wars",       "Faction Wars",       50, pixels, "Tribes rise through the ages to rule the map";
    factory_supply_run::FactorySupplyRunMode  => "factory_supply_run", "Factory Supply Run", 50, pixels, "Dynamic factory supply chain simulation";
    fireside::FiresideMode                    => "fire",               "Fire",               50, pixels, "Log fire, alone or in a fireplace";
    landscape::LandscapeMode                  => "landscape",          "Landscape",          60, pixels, "A river valley, its mountain and its animals";
    matrix::MatrixMode                        => "matrix",             "Matrix",             60, text,   "Encrypted data stream";
    metaballs::MetaballsMode                  => "metaballs",          "Metaballs",          50, pixels, "Soft blobs, floating or in lava lamps";
    meteor_night::MeteorNightMode             => "meteor_night",       "Meteor Night",       60, pixels, "A meteor shower that leaves real craters";
    oven_meatballs::OvenMeatballsMode         => "meatballs",          "Oven Meatballs",     50, pixels, "Oven cam with wheat-free foods";
    potion_lab::PotionLabMode                 => "potion_lab",         "Potion Lab",         50, pixels, "Alchemy lab with bubbling potions";
    rain::RainMode                            => "rain",               "Rain",               60, text,   "Rain in the dark, or a storm over a grass field";
    reaction_diffusion::ReactionDiffusionMode => "reaction_diffusion", "Reaction Diffusion", 50, pixels, "Chemical reaction simulation";
    rebirth_city::RebirthCityMode             => "rebirth",            "Rebirth City",       50, pixels, "A city grows, meets monsters and disasters, and comes back";
    retro_racer::RetroRacerMode               => "retro_racer",        "Retro Racer",        60, pixels, "Endless race: hovercraft or classic cars";
    space_ship::SpaceShipMode                 => "ship",               "Ship",               60, pixels, "A fighter hunts saucers through the asteroids";
    sky_harbor::SkyHarborMode                 => "skyharbor",          "Sky Harbor",         50, pixels, "Floating islands with airships";
    spirit_grove::SpiritGroveMode             => "spirit_grove",       "Spirit Grove",       60, text,   "A grove drawn in letters, and the lights that live in it";
    street_parallax::StreetParallaxMode       => "street_parallax",    "Street Parallax",    60, pixels, "A drive through the city, one district after another";
    train_journey::TrainJourneyMode           => "train_journey",      "Train Journey",      50, pixels, "Steam train ride with station stops";
    tree::TreeMode                            => "tree",               "Tree",               60, pixels, "One tree through the seasons, acorn to old age";
    void_garden::VoidGardenMode               => "voidgarden",         "Void Garden",        50, pixels, "Black-hole garden with blooms";
    volcano_islands::VolcanoIslandsMode       => "volcano",            "Volcano Islands",    60, pixels, "Island volcanoes erupting into the sea";
    warp::WarpMode                            => "warp",               "Warp",               60, pixels, "Light-speed travel with jumps";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_mode_has_its_own_id() {
        for (i, a) in MODES.iter().enumerate() {
            assert!(MODES[..i].iter().all(|b| b.id != a.id), "{} is listed twice", a.id);
            assert_eq!(find_mode(a.id).map(|e| e.id), Some(a.id));
        }
    }

    #[test]
    fn modes_are_listed_alphabetically() {
        for pair in MODES.windows(2) {
            assert!(pair[0].name.to_lowercase() < pair[1].name.to_lowercase(), "{} comes after {}", pair[0].name, pair[1].name);
        }
    }
}
