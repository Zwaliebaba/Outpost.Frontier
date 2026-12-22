//! The room fog state (`gf_script.cpp`'s `G_GfFog` and its functions,
//! work package P5.9): what a scene script's SCENE entity sets through its
//! fog control (`SceneScript_Scene`'s `IFogControl`), what a room runtime's
//! creation resets, and what `RoomControlDraw` applies (`GfFogApply`) and
//! each room object's lighting tests (`GfFogIsActive`).

use neuron_client::engine::RoomFog;

/// `kGameOptEffectsGroup`, "[EFFECTS]".
pub const OPT_EFFECTS: u32 = 0x25;
/// `kGameOptNebula`, "NEBULA".
pub const OPT_NEBULA: u32 = 0x27;

/// `FGfFogState`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GfFog {
    /// `bOn`: set on and the "fog" slider enabled.
    pub on: bool,
    /// `0x00RRGGBB`.
    pub color: u32,
    pub start: f32,
    pub end: f32,
    pub density: f32,
    pub table_mode: u32,
    pub vertex_mode: u32,
    /// `RtcSlider::is_enabled("fog")`, which `GfFogSetOn` asks; the host
    /// answers it before the scripts run (the slider only moves between
    /// their updates).
    pub slider: bool,
    /// The `[EFFECTS]` and `NEBULA` options, which `GfFogIsActive` asks;
    /// the host answers them when a room runtime is made and before each
    /// room draw.
    pub options: bool,
    /// The device's table fog (pipeline ability 0xd), which
    /// `GfFogIsActive` asks of a table mode; the renderer has it.
    pub table_fog: bool,
}

impl GfFog {
    /// `GfFogReset`: every field zeroed (the host's answers are kept).
    pub fn reset(&mut self) {
        *self = GfFog {
            slider: self.slider,
            options: self.options,
            table_fog: self.table_fog,
            ..GfFog::default()
        };
    }

    /// `GfFogSetOn`: on only when asked and the slider allows it.
    pub fn set_on(&mut self, on: u8) {
        self.on = on != 0 && self.slider;
    }

    /// `GfFogIsActive`: on, with the `[EFFECTS]` and `NEBULA` options; a
    /// table mode also needs the device's table fog.
    #[must_use]
    pub fn is_active(&self) -> bool {
        if !self.on || !self.options {
            return false;
        }
        self.table_mode == 0 || self.table_fog
    }

    /// `GfFogSetColor`: the low byte of each channel.
    pub fn set_color(&mut self, rgb: [i32; 3]) {
        let [r, g, b] = rgb.map(|c| c.cast_unsigned() & 0xff);
        self.color = ((r << 8 | g) << 8) | b;
    }

    /// `GfFogGetColor`.
    #[must_use]
    pub fn color_rgb(&self) -> [i32; 3] {
        [16, 8, 0].map(|shift| ((self.color >> shift) & 0xff).cast_signed())
    }

    /// `GfFogSetRangeValue`.
    pub fn set_range(&mut self, start: f32, end: f32, density: f32) {
        self.start = start;
        self.end = end;
        self.density = density;
    }

    /// `GfFogSetMode`: the mode to the table slot or the vertex slot, the
    /// other zeroed.
    pub fn set_mode(&mut self, table: u8, mode: u32) {
        if table != 0 {
            self.table_mode = mode;
            self.vertex_mode = 0;
        } else {
            self.table_mode = 0;
            self.vertex_mode = mode;
        }
    }

    /// `GfFogGetMode`: a non-zero vertex mode wins.
    #[must_use]
    pub fn mode(&self) -> (u8, u32) {
        if self.vertex_mode != 0 {
            (0, self.vertex_mode)
        } else {
            (1, self.table_mode)
        }
    }

    /// `SceneScript_Scene::GetPacked` into the caller's eight words:
    /// `GfFogIsActive` (`GetOn`, byte 0), the colour (words 1 to 3), the
    /// range (words 5 to 7), the table byte (byte 1) and the mode (word
    /// 4); the word 0's other bytes are kept.
    pub fn get_packed(&self, out: &mut [u32; 8]) {
        let mut flags = out[0].to_le_bytes();
        flags[0] = u8::from(self.is_active());
        let [r, g, b] = self.color_rgb();
        out[1] = r.cast_unsigned();
        out[2] = g.cast_unsigned();
        out[3] = b.cast_unsigned();
        out[5] = self.start.to_bits();
        out[6] = self.end.to_bits();
        out[7] = self.density.to_bits();
        let (table, mode) = self.mode();
        flags[1] = table;
        out[0] = u32::from_le_bytes(flags);
        out[4] = mode;
    }

    /// `GfFogApply`'s states: `None` (the fog disabled) unless active,
    /// else the colour, range and modes it sets.
    #[must_use]
    pub fn apply(&self) -> Option<RoomFog> {
        self.is_active().then_some(RoomFog {
            color: self.color,
            start: self.start,
            end: self.end,
            density: self.density,
            table_mode: self.table_mode,
            vertex_mode: self.vertex_mode,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fog_is_on_only_with_the_slider_and_the_options() {
        let mut fog = GfFog::default();
        fog.set_on(1);
        assert!(!fog.on, "the slider is off");
        fog.slider = true;
        fog.set_on(1);
        assert!(!fog.is_active(), "the options are off");
        fog.options = true;
        assert!(fog.is_active());
        fog.set_mode(1, 3);
        assert_eq!((fog.table_mode, fog.vertex_mode), (3, 0));
        assert!(!fog.is_active(), "table fog unsupported");
        fog.table_fog = true;
        assert!(fog.is_active());
        fog.reset();
        assert!(!fog.on && fog.slider && fog.options && fog.table_fog);
    }

    #[test]
    fn the_packed_words_read_back_what_was_set() {
        let mut fog = GfFog {
            slider: true,
            options: true,
            ..GfFog::default()
        };
        fog.set_on(1);
        fog.set_color([0x1ff, 0x20, 0x30]);
        assert_eq!(fog.color, 0x00ff_2030);
        fog.set_range(10.0, 200.0, 0.5);
        fog.set_mode(0, 3);
        let mut out = [0xaabb_0000, 0, 0, 0, 0, 0, 0, 0];
        fog.get_packed(&mut out);
        assert_eq!(out[0], 0xaabb_0001, "vertex mode: table byte 0");
        assert_eq!(&out[1..5], &[0xff, 0x20, 0x30, 3]);
        assert_eq!(f32::from_bits(out[6]), 200.0);
        let states = fog.apply().expect("active");
        assert_eq!((states.color, states.vertex_mode), (0x00ff_2030, 3));
        fog.set_on(0);
        assert!(fog.apply().is_none());
    }
}
