//! The volumetric nebula's renderer (work package P6.4, decision O7;
//! `nebula_volume.cpp`, `DrawEntry` and `EnsureResources`): one nebula is
//! ray-marched against the scene's depth into a target below the scene's
//! size (`shaders/nebula_volume.hlsl`), which is then drawn over the scene
//! with `ONE, SRCALPHA` (`shaders/nebula_composite.hlsl`). The owner
//! fills the medium's registers ([`VolumeDraw`]); this module fills those
//! of the camera and the targets.

pub mod noise;

use crate::program_blobs;
use crate::render::appearance::Camera;
use crate::render::ff::device::{Backend, Device};
use crate::render::ff::state::{Blend, BlendOp, RenderState};
use crate::render::pass::{
    Address, ExFormat, ExProgram, ExTexture, Filter, MipFilter, PassDesc, PassError, PassTarget,
    ProgramBlobs, RenderTargetDesc, SamplerState, TargetSize,
};

/// The ray march's pixel registers (`kRaymarchRegisterCount`).
pub const REGISTERS: usize = 103;
/// The composite's pixel registers.
const COMPOSITE_REGISTERS: usize = 5;

/// The first register of each of the medium's blocks, as
/// `nebula_volume.hlsl` declares them (`nebula_volume.cpp`'s `kReg*` and
/// its comments). The camera's (0 to 5, 36, part of 35 and 78) are
/// [`VolumeRenderer::draw`]'s.
pub mod register {
    pub const ZONE_CENTRE: usize = 6;
    pub const ZONE_ROWS: usize = 7;
    pub const MARCH: usize = 10;
    pub const MEDIUM: usize = 11;
    pub const NOISE_UP: usize = 12;
    pub const TILE_OFFSETS: usize = 13;
    pub const SHAPE: usize = 16;
    pub const WARP: usize = 17;
    pub const HAZE_ALBEDO: usize = 18;
    pub const HAZE_GLOW: usize = 19;
    pub const CLOUD_GLOW: usize = 20;
    pub const PUFF_COLOUR_A: usize = 21;
    pub const PUFF_COLOUR_B: usize = 22;
    pub const AMBIENT: usize = 23;
    pub const OCCLUSION_PROBE: usize = 24;
    pub const KEY_DIR: usize = 25;
    pub const KEY_COLOUR: usize = 26;
    pub const KEY_NOISE: usize = 27;
    pub const SCATTER: usize = 28;
    pub const SHADOW_STEPS: usize = 29;
    pub const COUNTS: usize = 35;
    pub const EXCLUSION_CENTRES: usize = 37;
    pub const EXCLUSION_ROWS: [usize; 3] = [45, 53, 61];
    pub const LIGHT_POSITIONS: usize = 69;
    pub const LIGHT_COLOURS: usize = 73;
    pub const LOD: usize = 77;
    pub const EXTERIOR: usize = 78;
    pub const BUDGET: usize = 79;
    pub const MACRO_SHADOW: usize = 80;
    pub const SHADOW_STEPS_HALF: usize = 81;
    pub const LIGHT_SHAPE: usize = 84;
    pub const LIGHT_MORE: usize = 85;
    pub const LIGHT_EXTRA: usize = 86;
    pub const PUFF_COLOUR_DELTA: usize = 87;
    pub const SHELL: usize = 88;
    pub const HALO: usize = 89;
    pub const SHELL_NOISE: usize = 90;
    pub const SHELL_MORE: usize = 91;
    pub const KEY_LOCAL: usize = 92;
    pub const FAR_SPHERES: usize = 93;
    pub const STAR_GLOWS: usize = 97;
    pub const STAR_DISTANCES: usize = 100;
    pub const STAR_WEIGHTS: usize = 101;
    pub const ASTEROID_FADE: usize = 102;
}

/// The array bounds the shader declares.
pub mod limit {
    pub const STEPS: usize = 128;
    pub const SHADOW_STEPS: usize = 6;
    pub const SHADOW_STEPS_HALF: usize = 3;
    pub const EXCLUSIONS: usize = 8;
    pub const LIGHTS: usize = 4;
    pub const FAR_SPHERES: usize = 4;
    pub const STAR_GLOWS: usize = 3;
}

/// How the light is brought to the screen's range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tone {
    /// `exposure`.
    pub exposure: f32,
    /// `tonemap`: 0 none, 1 Reinhard, 2 filmic.
    pub mode: f32,
    /// `tonemap_white`: Reinhard's white.
    pub white: f32,
}

impl Tone {
    /// The light as it is (the debug views).
    pub const NONE: Tone = Tone {
        exposure: 1.0,
        mode: 0.0,
        white: 1.0,
    };
}

/// One nebula to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct VolumeDraw {
    /// The medium's registers ([`register`]).
    pub registers: Box<[[f32; 4]; REGISTERS]>,
    /// The target's size, of the scene's (`resolution_scale`).
    pub scale: f32,
    /// The tone mapping.
    pub tone: Tone,
    /// `upsample_depth_threshold`: how far apart, of the depth, two pixels
    /// may be and still be blended.
    pub depth_threshold: f32,
}

/// The programs, the noise volume and the target, made at the first draw.
#[derive(Debug, Default)]
pub struct VolumeRenderer {
    resources: Option<Resources>,
    failed: bool,
}

#[derive(Debug)]
struct Resources {
    raymarch: ExProgram,
    composite: ExProgram,
    noise: ExTexture,
    target: ExTexture,
    scale: f32,
    /// The target keeps light above the screen's range; an 8-bit one gets
    /// the light tone-mapped.
    float16: bool,
}

const RAYMARCH: ProgramBlobs =
    program_blobs!("nebula_volume", "nebula_volume_vs", "nebula_volume_ps");
const COMPOSITE: ProgramBlobs = program_blobs!(
    "nebula_composite",
    "nebula_composite_vs",
    "nebula_composite_ps"
);

/// The target at a scale of the scene: 16-bit floats, or bytes when the
/// device refuses them (`CreateVolumeTarget`).
fn create_target<B: Backend>(
    device: &mut Device<B>,
    scale: f32,
) -> Result<(ExTexture, bool), PassError> {
    let size = TargetSize::Scaled(scale);
    let mut create = |format| device.create_render_target(RenderTargetDesc { size, format });
    match create(ExFormat::Rgba16Float) {
        Ok(target) => Ok((target, true)),
        Err(_) => create(ExFormat::Bgra8).map(|target| (target, false)),
    }
}

impl VolumeRenderer {
    /// Whether the volume could not be drawn: a program or a resource was
    /// refused. It is not tried again.
    #[must_use]
    pub fn failed(&self) -> bool {
        self.failed
    }

    /// The resources, the target at `scale` (`EnsureResources`).
    fn ensure<B: Backend>(
        &mut self,
        device: &mut Device<B>,
        scale: f32,
    ) -> Result<&Resources, PassError> {
        match &mut self.resources {
            Some(resources) => {
                if resources.scale != scale {
                    device.destroy_ex_texture(resources.target)?;
                    (resources.target, resources.float16) = create_target(device, scale)?;
                    resources.scale = scale;
                }
            }
            None => {
                let side = noise::SIZE as u32;
                let raymarch = device.create_program(&RAYMARCH)?;
                let composite = device.create_program(&COMPOSITE)?;
                let noise = device.create_volume_texture(
                    side,
                    side,
                    side,
                    ExFormat::Bgra8,
                    Some(noise::noise().texels()),
                )?;
                let (target, float16) = create_target(device, scale)?;
                self.resources = Some(Resources {
                    raymarch,
                    composite,
                    noise,
                    target,
                    scale,
                    float16,
                });
            }
        }
        self.resources.as_ref().ok_or(PassError::InvalidParams)
    }

    /// Draws one nebula over the scene as it is drawn so far, through
    /// `camera` with its planes. With `no_depth` the scene's depth is not
    /// looked at (a nebula drawn before the opaque scene). Answers whether
    /// it was drawn.
    pub fn draw<B: Backend>(
        &mut self,
        device: &mut Device<B>,
        camera: &mut dyn Camera,
        draw: &VolumeDraw,
        no_depth: bool,
    ) -> bool {
        if self.failed {
            return false;
        }
        let drawn = self.try_draw(device, camera, draw, no_depth);
        if let Err(error) = &drawn {
            self.failed = true;
            neuron_core::diag::dump(
                neuron_core::diag::DumpFlags::WARNING,
                &format!("the volumetric nebula is off: {error}"),
            );
        }
        drawn.is_ok()
    }

    fn try_draw<B: Backend>(
        &mut self,
        device: &mut Device<B>,
        camera: &mut dyn Camera,
        draw: &VolumeDraw,
        no_depth: bool,
    ) -> Result<(), PassError> {
        let resources = self.ensure(device, draw.scale.clamp(0.125, 1.0))?;
        let depth = device.scene_depth();
        let full = device.ex_texture_size(depth)?;
        let low = device.ex_texture_size(resources.target)?;
        let mut registers = draw.registers.clone();
        camera_registers(&mut registers, camera, full, low, no_depth);
        let tone = if resources.float16 {
            // The composite maps the tone; the march leaves the light as is.
            registers[register::COUNTS][2] = 0.0;
            registers[register::COUNTS][3] = 1.0;
            draw.tone
        } else {
            registers[register::COUNTS][2] = draw.tone.mode;
            registers[register::COUNTS][3] = draw.tone.exposure;
            registers[36][2] = draw.tone.white.max(0.01);
            Tone::NONE
        };
        let composite: [[f32; 4]; COMPOSITE_REGISTERS] = [
            registers[0],
            [
                low.0 as f32,
                low.1 as f32,
                1.0 / low.0 as f32,
                1.0 / low.1 as f32,
            ],
            [
                registers[2][2],
                registers[2][3],
                draw.depth_threshold.max(0.0),
                f32::from(u8::from(no_depth)),
            ],
            [tone.exposure, tone.mode, tone.white.max(0.01), 0.0],
            registers[1],
        ];

        let point = SamplerState::default();
        let wrap = SamplerState::new(Filter::Linear, MipFilter::None, Address::Wrap);
        let clamp = SamplerState::new(Filter::Linear, MipFilter::None, Address::Clamp);
        let mut pass = device.begin_pass(PassDesc {
            target: PassTarget::Texture(resources.target),
            keep_depth: false,
            clear: None,
        })?;
        pass.bind_program(Some(resources.raymarch))?;
        pass.bind_texture(0, Some(depth), point)?;
        pass.bind_texture(1, Some(resources.noise), wrap)?;
        pass.set_pixel_constants(0, registers.as_slice())?;
        pass.draw_fullscreen_quad()?;

        pass.set_target(PassTarget::Scene, false)?;
        pass.bind_program(Some(resources.composite))?;
        pass.bind_texture(0, Some(depth), point)?;
        pass.bind_texture(1, Some(resources.target), clamp)?;
        pass.set_render_state(RenderState::AlphaBlendEnable(true));
        pass.set_render_state(RenderState::SrcBlend(Blend::One));
        pass.set_render_state(RenderState::DestBlend(Blend::SrcAlpha));
        pass.set_render_state(RenderState::BlendOperation(BlendOp::Add));
        pass.set_pixel_constants(0, &composite)?;
        pass.draw_fullscreen_quad()
    }
}

/// The registers of the camera and of the scene's and the target's sizes
/// (`BuildRaymarchConstants`' c0 to c5, c36 and part of c78).
fn camera_registers(
    registers: &mut [[f32; 4]; REGISTERS],
    camera: &mut dyn Camera,
    full: (u32, u32),
    low: (u32, u32),
    no_depth: bool,
) {
    let (near, far) = (f64::from(camera.z_near()), f64::from(camera.z_far()));
    let q = far / (far - near);
    // depth = (x z + y) / (z z + w).
    registers[0] = [q as f32, (-near * q) as f32, 1.0, 0.0];
    let (width, height) = (full.0 as f32, full.1 as f32);
    // The viewport's last column and row belong to it.
    let [left, top, right, bottom] = camera.viewport();
    let [left, top, right, bottom] = [left, top, right + 1, bottom + 1].map(|v| v as f32);
    registers[1] = if right > left && bottom > top {
        [
            left / width,
            top / height,
            (right - left) / width,
            (bottom - top) / height,
        ]
    } else {
        [0.0, 0.0, 1.0, 1.0]
    };
    let tan_y = f64::from(camera.fov_y_deg()).to_radians().tan();
    let tan_x = tan_y * f64::from(camera.aspect());
    registers[2] = [tan_x as f32, tan_y as f32, 0.5 / width, 0.5 / height];
    let view = camera.view_transform();
    for row in 0..3 {
        registers[3 + row] = [view[row * 3], view[row * 3 + 1], view[row * 3 + 2], 0.0];
    }
    registers[36] = [low.0 as f32, low.1 as f32, 1.0, 0.0];
    // The angle of a target pixel, for the detail's fade with its size.
    let rows = f64::from(low.1) * f64::from(registers[1][3]);
    registers[register::EXTERIOR][1] = if rows > 0.5 {
        (2.0 * tan_y / rows) as f32
    } else {
        0.0
    };
    registers[register::EXTERIOR][3] = f32::from(u8::from(no_depth));
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::render::ff::defaults::Defaults;
    use crate::render::ff::device::RecordingBackend;
    use crate::render::pass::ExBinding;
    use crate::ui::camera::Camera as ViewCamera;
    use crate::ui::widescreen::Surface;

    /// Even haze of one colour in a sphere of 1000 metres about the
    /// camera, without clouds, light or a soft edge.
    pub(crate) fn fog(colour: [f32; 3], extinction: f32) -> VolumeDraw {
        let mut r = Box::new([[0.0; 4]; REGISTERS]);
        for (i, row) in r[register::ZONE_ROWS..][..3].iter_mut().enumerate() {
            row[i] = 0.001;
        }
        r[register::MARCH] = [64.0, 5000.0, 1.0, 0.0];
        r[register::MEDIUM] = [extinction, 0.0, 0.0, 0.0];
        r[register::HAZE_GLOW] = [colour[0], colour[1], colour[2], 0.0];
        r[register::EXTERIOR][0] = 1.0;
        r[register::KEY_LOCAL][3] = 1.0;
        r[register::SHELL] = [1000.0, 0.0, 1.0e9, 0.0];
        r[register::HALO] = [1.0, 1.0, 0.0, 1.0];
        r[register::SHELL_MORE][3] = 1000.0;
        r[register::STAR_DISTANCES] = [-1.0, -1.0, -1.0, 0.0];
        VolumeDraw {
            registers: r,
            scale: 0.5,
            tone: Tone::NONE,
            depth_threshold: 0.1,
        }
    }

    fn device() -> (Device<RecordingBackend>, ViewCamera) {
        let mut camera = ViewCamera::win3d(Surface::new(640, 480));
        camera.set_near_far(1.0, 1001.0);
        let backend = RecordingBackend::default();
        (Device::new(Defaults::builtin(), 640, 480, backend), camera)
    }

    #[test]
    fn a_nebula_is_marched_below_the_scenes_size_and_laid_over_it() {
        let (mut device, mut camera) = device();
        let mut renderer = VolumeRenderer::default();
        let draw = VolumeDraw {
            tone: Tone {
                exposure: 1.5,
                mode: 2.0,
                white: 2.0,
            },
            ..fog([0.5; 3], 0.01)
        };
        assert!(renderer.draw(&mut device, &mut camera, &draw, false));
        assert_eq!(device.backend.ex.passes_ended, 1);
        let [march, composite] = &device.backend.ex.draws[..] else {
            panic!("two draws");
        };
        assert_eq!(march.target_size, (320, 240));
        assert_eq!(march.key.target_format, ExFormat::Rgba16Float);
        assert!(matches!(
            march.textures[0],
            Some((ExBinding::SceneDepth, _))
        ));
        assert!(march.key.base.blend.is_none());
        let r = &march.pixel_constants;
        // The depth back to metres at both planes.
        for (depth, metres) in [(0.0, 1.0), (1.0, 1001.0)] {
            let z = r[0][1] / (depth - r[0][0]);
            assert!((z - metres).abs() < metres * 1.0e-2, "{z}");
        }
        assert_eq!(r[1], [0.0, 0.0, 1.0, 1.0], "the whole viewport");
        assert_eq!(r[36][..2], [320.0, 240.0]);
        assert_eq!(r[register::COUNTS][2..], [0.0, 1.0], "no tone mapping yet");
        assert_eq!(composite.target, PassTarget::Scene);
        assert_eq!(composite.target_size, (640, 480));
        assert!(composite.key.base.blend.is_some());
        assert_eq!(composite.pixel_constants[3][..3], [1.5, 2.0, 2.0]);

        // Another scale makes the target again, the rest stays.
        let created = device.backend.ex.created.len();
        let draw = VolumeDraw {
            scale: 0.25,
            ..draw
        };
        assert!(renderer.draw(&mut device, &mut camera, &draw, true));
        assert_eq!(device.backend.ex.created.len(), created + 1);
        let march = &device.backend.ex.draws[2];
        assert_eq!(march.target_size, (160, 120));
        assert_eq!(
            march.pixel_constants[register::EXTERIOR][3],
            1.0,
            "no depth"
        );
    }

    #[test]
    fn a_target_of_bytes_gets_mapped_light_and_none_turns_the_volume_off() {
        let (mut device, mut camera) = device();
        device.backend.ex.refuse_targets = vec![ExFormat::Rgba16Float];
        let mut renderer = VolumeRenderer::default();
        let draw = VolumeDraw {
            tone: Tone {
                exposure: 1.5,
                mode: 1.0,
                white: 3.0,
            },
            ..fog([0.5; 3], 0.01)
        };
        assert!(renderer.draw(&mut device, &mut camera, &draw, false));
        let [march, composite] = &device.backend.ex.draws[..] else {
            panic!("two draws");
        };
        assert_eq!(march.pixel_constants[register::COUNTS][2..], [1.0, 1.5]);
        assert_eq!(march.pixel_constants[36][2], 3.0);
        assert_eq!(composite.pixel_constants[3][..2], [1.0, 0.0]);

        device.backend.ex.refuse_targets.push(ExFormat::Bgra8);
        let mut refused = VolumeRenderer::default();
        assert!(!refused.draw(&mut device, &mut camera, &draw, false));
        device.backend.ex.refuse_targets.clear();
        assert!(!refused.draw(&mut device, &mut camera, &draw, false));
        assert!(refused.failed(), "not tried again");
    }
}
