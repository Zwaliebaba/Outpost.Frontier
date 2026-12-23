//! The volumetric nebula's settings (`nebula_volume.cpp`,
//! `FNebulaVolumeSettings`): the reference's keys and defaults, which it
//! tuned on the Badlands' nebula. `[Nebula]` of
//! `DATA_EXTRA\VOLUMETRIC\volumetric.ini` changes them, `[NebulaOverride]`
//! for one nebula file. The file is not part of the data (fact F12);
//! without it the defaults stand.

use game_sim::data::{DataSource, open_ini};
use neuron_core::ini::IniReader;

/// The settings file, beside the data directory as the reference has it.
pub const PATH: &[u8] = b"..\\DATA_EXTRA\\VOLUMETRIC\\volumetric.ini";

macro_rules! settings {
    ($($(#[$doc:meta])* $name:ident = $default:expr;)*) => {
        /// The numbers of `[Nebula]`; the fields are the keys. Each is a
        /// float; the switches are on above a half. A length of 0 is
        /// chosen from the nebula's own values.
        #[derive(Clone, Debug, PartialEq)]
        pub struct Settings {
            $($(#[$doc])* pub $name: f32,)*
            /// `key_light_dir`: the fixed key's direction in the zone's
            /// frame.
            pub key_light_dir: [f32; 3],
            /// `key_light_colour`; black takes the clouds' first colour.
            pub key_light_colour: [f32; 3],
            /// `lightning_colour`; black takes the nebula's.
            pub lightning_colour: [f32; 3],
        }

        impl Default for Settings {
            fn default() -> Self {
                Settings {
                    $($name: $default,)*
                    key_light_dir: [0.3, 0.8, 0.5],
                    key_light_colour: [0.0; 3],
                    lightning_colour: [0.0; 3],
                }
            }
        }

        impl Settings {
            /// The number a key names.
            fn number(&mut self, reader: &IniReader) -> Option<&mut f32> {
                $(if reader.is_value(stringify!($name).as_bytes()) {
                    return Some(&mut self.$name);
                })*
                None
            }
        }
    };
}

settings! {
    /// The volume draws at all.
    enabled = 1.0;
    /// The ray march's target, of the scene's size.
    resolution_scale = 0.5;
    /// Steps along the longest march (at most 128).
    step_count = 96.0;
    /// Above 1 the steps are shorter near the camera.
    step_distribution = 1.5;
    /// How much each pixel's steps are shifted.
    jitter = 1.0;
    /// The longest march in metres; 0 from the haze.
    max_march_distance = 0.0;
    /// What the haze leaves at the longest march.
    march_end_transmittance = 0.02;
    /// The march is at least this many clear spans of the widest
    /// exclusion zone.
    auto_march_fog_distances = 3.0;
    /// The narrowest the outer shell can be, of the radius.
    edge_softness = 0.08;
    /// Both densities' scale.
    density_scale = 1.0;
    /// What the haze leaves at the fog's `distance`.
    haze_transmittance_at_fog_distance = 0.5;
    /// The optical depth of the fog's `distance` of full cloud.
    cloud_density = 6.0;
    /// A cloud's size in metres; 0 from the next.
    cloud_scale_m = 0.0;
    /// A cloud's size in fog `distance`s.
    cloud_scale_fog_distances = 2.5;
    /// The part of space inside clouds.
    coverage = 0.4;
    /// The part of a cloud that is its soft edge.
    cloud_softness = 0.6;
    /// How much flatter the clouds are along the zone's up axis.
    layer_stretch = 1.6;
    /// The edge detail's size in puff radii.
    detail_scale = 4.0;
    /// How much the detail cuts from the edges.
    erosion = 0.5;
    /// Billows (0) to wisps (1).
    wispiness = 0.35;
    /// How far the clouds are bent, of their size.
    warp = 0.3;
    /// Metres a second for each of the clouds' `puff_drift`.
    drift_scale = 6.0;
    /// The clouds' `near_fade_distance`, scaled.
    cloud_near_fade_scale = 1.0;
    /// The clouds' colours, scaled.
    cloud_brightness = 1.0;
    /// How much light the haze scatters.
    haze_albedo = 0.15;
    /// The clouds' own glow in the fog's colour.
    emission = 0.25;
    /// The haze's.
    haze_emission = 0.6;
    /// The `[NebulaLight]` ambient, scaled.
    ambient_scale = 1.5;
    /// How much the clouds above darken the ambient.
    ao_strength = 1.0;
    /// How far above is looked; 0 from the clouds' height.
    ao_distance = 0.0;
    /// The key light: 0 the system's star, 1 the fixed one.
    key_light_source = 0.0;
    /// The star's intensity.
    key_light_intensity = 3.0;
    /// The fixed key's.
    key_light_fixed_intensity = 1.5;
    /// The forward lobe's asymmetry.
    phase_g = 0.6;
    /// The backward lobe's.
    phase_back_g = 0.3;
    /// The backward lobe's share.
    phase_back_weight = 0.2;
    /// Each further scattering's share of the one before.
    ms_strength = 0.5;
    /// Its extinction.
    ms_extinction = 0.35;
    /// Its asymmetry.
    ms_phase = 0.5;
    /// How much thin edges darken.
    powder_strength = 0.6;
    /// Samples toward the key light (at most 6).
    shadow_steps = 6.0;
    /// How far they reach; 0 a cloud's size.
    shadow_distance = 0.0;
    /// Their density's scale.
    shadow_density = 1.0;
    /// The haze inside exclusion zones, scaled.
    exclusion_density_scale = 1.0;
    /// The haze goes on past the longest march.
    haze_tail = 1.0;
    /// The stars and the space colour stay behind the haze.
    real_background = 1.0;
    /// The far plane moves out to where the haze hides everything.
    extend_far_plane = 1.0;
    /// The light's scale before the tone mapping.
    exposure = 1.0;
    /// 0 none, 1 Reinhard, 2 filmic.
    tonemap = 2.0;
    /// Reinhard's white.
    tonemap_white = 2.0;
    /// How far apart two depths may be, of the depth, to share a pixel.
    upsample_depth_threshold = 0.1;
    /// The objects' fog stays out.
    replace_object_fog = 1.0;
    /// The fog overlay stays out.
    replace_fog_overlay = 1.0;
    /// The cloud puffs stay out.
    replace_clouds = 1.0;
    /// The volume draws from outside too.
    exterior = 1.0;
    /// Up to this distance.
    exterior_max_distance = 80_000.0;
    /// Fading in over the last of it.
    exterior_fade_distance = 20_000.0;
    /// The nebulae drawn a frame (at most 4).
    max_nebulae = 4.0;
    /// The exterior billboards stay out.
    replace_exterior_bits = 1.0;
    /// The fill sheets stay out.
    replace_fill_sheets = 1.0;
    /// The level of detail starts to fall this far from the nebula.
    lod_start_distance = 5000.0;
    /// And is lowest here.
    lod_end_distance = 50_000.0;
    /// The steps left there.
    lod_min_step_fraction = 0.5;
    /// The level where half the shadow samples are left.
    lod_shadow_switch = 0.5;
    /// The edge detail goes where it is smaller than a pixel.
    lod_detail_fade = 1.0;
    /// The large-scale shadow's density from outside.
    exterior_shadow_density = 0.25;
    /// The distance it comes in over.
    exterior_shadow_fade_in = 5000.0;
    /// The asteroid cubes go out as far as the haze shows them.
    asteroid_spawn = 1.0;
    /// To where it leaves this.
    asteroid_spawn_transmittance = 0.05;
    /// At most this far.
    asteroid_max_spawn_distance = 6000.0;
    /// Fading over this part of it.
    asteroid_fade_fraction = 0.25;
    /// Lightning strikes light the clouds from inside.
    lightning_enabled = 1.0;
    /// Their intensity.
    lightning_intensity_scale = 20.0;
    /// Their reach; 0 for one and a half clouds.
    lightning_radius = 0.0;
    /// The even middle of the light, of its reach.
    lightning_core_size = 0.45;
    /// The strike's own glow.
    lightning_core_emission = 2.0;
    /// Its size, of the reach.
    lightning_core_glow_size = 0.04;
    /// Strikes in the time of one.
    lightning_frequency_scale = 1.0;
    /// Their length, scaled.
    lightning_duration_scale = 1.0;
    /// How often one brings more.
    lightning_burst_chance = 0.35;
    /// The nearest a strike comes.
    lightning_min_distance = 400.0;
    /// And the farthest of the near ones.
    lightning_max_distance = 6000.0;
    /// How often one is a far one.
    lightning_far_chance = 0.25;
    /// Its farthest; 0 for the longest march.
    lightning_far_distance = 0.0;
    /// The part of them in view.
    lightning_view_bias = 0.75;
    /// The places tried, of which the cloudiest is taken.
    lightning_candidates = 12.0;
    /// The least cloud a near one needs.
    lightning_min_density = 0.3;
    /// The clouds between a strike and a point: 0 none, 1 guessed, 2
    /// sampled.
    lightning_shadow = 2.0;
    /// Their density's scale.
    lightning_shadow_density = 0.25;
    /// The strikes' light on the haze.
    lightning_haze_scale = 4.0;
    /// Its asymmetry.
    lightning_phase_g = 0.2;
    /// How much a strike flickers.
    lightning_flicker = 0.5;
    /// How far its pulses lie apart, of the reach.
    lightning_pulse_jitter = 0.1;
    /// How much a strike lifts the whole haze.
    lightning_haze_flash = 0.025;
    /// The strikes light ships: 0 not, 1 where the nebula has a light, 2
    /// everywhere.
    lightning_lights_ships = 2.0;
    /// How strongly.
    lightning_ship_intensity = 1.5;
    /// How far; 0 for three reaches.
    lightning_ship_distance = 0.0;
    /// The outer shell's width, of the radius.
    shell_width = 0.35;
    /// How far its radius is displaced.
    shell_noise = 0.12;
    /// The displacement's size, of the radius.
    shell_noise_scale = 0.5;
    /// How much sparser its clouds are.
    shell_cloud_falloff = 1.25;
    /// The halo's width past the surface.
    halo_extent = 0.25;
    /// Its density at the surface.
    halo_density = 0.12;
    /// The shell's density from far outside.
    exterior_shell_density = 0.3;
    /// How much softer far clouds are.
    far_cloud_softening = 2.0;
    /// How much of their detail goes.
    far_detail_fade = 0.6;
    /// How much of the scene a star's glow is at its centre.
    star_glow_weight = 2.0;
}

impl Settings {
    /// `ApplySettingKey`.
    fn apply(&mut self, reader: &mut IniReader) {
        if let Some(number) = self.number(reader) {
            *number = reader.value_float(0) as f32;
            return;
        }
        for (key, vector) in [
            (&b"key_light_dir"[..], &mut self.key_light_dir),
            (b"key_light_colour", &mut self.key_light_colour),
            (b"lightning_colour", &mut self.lightning_colour),
        ] {
            if reader.is_value(key) {
                let given = reader.num_parameters();
                for (i, v) in (0..).zip(vector) {
                    *v = if i < given {
                        reader.value_float(i) as f32
                    } else {
                        0.0
                    };
                }
                return;
            }
        }
    }
}

/// `[Debug] nebula_view`: what the volume shows instead of itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    /// The nebula.
    #[default]
    Normal,
    /// 1: how much is covered.
    Density,
    /// 2: the key light's shadow.
    Shadow,
    /// 3: without the clouds.
    Haze,
    /// 4: without the haze.
    Clouds,
}

/// The settings file as read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SettingsFile {
    /// `[Nebula]`.
    pub nebula: Settings,
    /// Each `[NebulaOverride]`: its nebula file's name without directory
    /// and extension, in lower case, and its settings over `[Nebula]`'s.
    pub overrides: Vec<(Vec<u8>, Settings)>,
    /// `[Debug] nebula_view`.
    pub view: View,
    /// `[Debug] lightning_force`: one strike after another near the
    /// camera.
    pub lightning_force: bool,
    /// `[Debug] lightning_show_positions`: the strikes' cores seen through
    /// everything.
    pub lightning_show_positions: bool,
}

/// `BaseName`: a path's file name without its extension, in lower case.
fn base_name(path: &[u8]) -> Vec<u8> {
    let name = path
        .rsplit(|&b| b == b'\\' || b == b'/')
        .next()
        .unwrap_or_default();
    let end = name.iter().position(|&b| b == b'.').unwrap_or(name.len());
    name[..end].to_ascii_lowercase()
}

impl SettingsFile {
    /// `NebulaVolume::LoadSettings`: the defaults without the file. The
    /// overrides start from `[Nebula]` wherever it stands in the file.
    #[must_use]
    pub fn load(source: &dyn DataSource) -> SettingsFile {
        let mut out = SettingsFile::default();
        let Some(mut reader) = open_ini(source, PATH) else {
            return out;
        };
        while reader.read_header() {
            if reader.is_header(b"Debug") {
                while reader.read_value() {
                    if reader.is_value(b"nebula_view") {
                        out.view = match reader.value_float(0).round() {
                            1.0 => View::Density,
                            2.0 => View::Shadow,
                            3.0 => View::Haze,
                            4.0 => View::Clouds,
                            _ => View::Normal,
                        };
                    } else if reader.is_value(b"lightning_force") {
                        out.lightning_force = reader.value_float(0) > 0.5;
                    } else if reader.is_value(b"lightning_show_positions") {
                        out.lightning_show_positions = reader.value_float(0) > 0.5;
                    }
                }
            } else if reader.is_header(b"Nebula") {
                while reader.read_value() {
                    out.nebula.apply(&mut reader);
                }
            }
        }
        let Some(mut reader) = open_ini(source, PATH) else {
            return out;
        };
        while reader.read_header() {
            if !reader.is_header(b"NebulaOverride") {
                continue;
            }
            let mut file = Vec::new();
            let mut settings = out.nebula.clone();
            while reader.read_value() {
                if reader.is_value(b"file") {
                    file = base_name(&reader.value_string());
                } else {
                    settings.apply(&mut reader);
                }
            }
            if !file.is_empty() {
                out.overrides.push((file, settings));
            }
        }
        out
    }

    /// `SettingsFor`: the settings of the nebula of a file.
    #[must_use]
    pub fn of(&self, nebula_file: &[u8]) -> &Settings {
        if self.overrides.is_empty() {
            return &self.nebula;
        }
        let name = base_name(nebula_file);
        self.overrides
            .iter()
            .find(|(file, _)| *file == name)
            .map_or(&self.nebula, |(_, settings)| settings)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct File(&'static [u8]);
    impl DataSource for File {
        fn read(&self, path: &[u8]) -> Option<Vec<u8>> {
            (path == PATH).then(|| self.0.to_vec())
        }
    }

    #[test]
    fn the_file_changes_the_defaults_and_one_nebula_more() {
        let file = SettingsFile::load(&File(
            b"[NebulaOverride]\nfile = solar\\nebula\\HE01_badlands.ini\ncoverage = 0.7\n\
              [Nebula]\ncoverage = 0.5\nkey_light_dir = 1, 2\nstep_count = 64\n\
              [Debug]\nnebula_view = 3\nlightning_force = 1\n",
        ));
        assert_eq!(file.nebula.coverage, 0.5);
        assert_eq!(file.nebula.key_light_dir, [1.0, 2.0, 0.0]);
        assert_eq!(file.view, View::Haze);
        assert!(file.lightning_force);
        let badlands = file.of(b"solar\\nebula\\he01_badlands.ini");
        assert_eq!((badlands.coverage, badlands.step_count), (0.7, 64.0));
        assert_eq!(file.of(b"solar\\nebula\\other.ini"), &file.nebula);
    }

    /// The table of `design/reference-build.md`, section 11, read as the
    /// file: every key is one of ours, and its default is ours.
    #[test]
    fn the_documented_defaults_are_these() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../design/reference-build.md"
        );
        let text = std::fs::read_to_string(path).expect("the document");
        let (_, section) = text
            .split_once("| Key | Default | What it sets |")
            .expect("the table");
        let mut ini = String::from("[Nebula]\n");
        for row in section.lines().filter(|l| l.starts_with("| `")) {
            let cells: Vec<_> = row.split('|').map(str::trim).collect();
            ini += &format!("{} = {}\n", cells[1].trim_matches('`'), cells[2]);
        }
        assert_eq!(ini.lines().count(), 111, "every key once");
        let mut reader = IniReader::new();
        assert!(reader.open_memory(ini.as_bytes()));
        assert!(reader.read_header());
        // Nothing left of numbers that differ from the defaults.
        let mut read = Settings::default();
        while reader.read_value() {
            if let Some(number) = read.number(&reader) {
                *number = f32::NAN;
            }
            read.apply(&mut reader);
        }
        assert_eq!(read, Settings::default());
    }

    #[test]
    fn without_the_file_the_defaults_stand() {
        struct Nothing;
        impl DataSource for Nothing {
            fn read(&self, _: &[u8]) -> Option<Vec<u8>> {
                None
            }
        }
        assert_eq!(SettingsFile::load(&Nothing), SettingsFile::default());
    }
}
