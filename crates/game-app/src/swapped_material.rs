//! A material whose diffuse texture is swapped for one loaded from a UTF
//! file and put back afterwards (`Client\cmn\SwappedMaterial.cpp`,
//! `FSwappedMaterial`): the news vendor's and the mission vendor's video
//! screens (`MV_vidmaterial`).
//!
//! The material library and the texture library are the engine's, reached
//! through the interface's mesh loader ([`MeshLoader`]); without one (a
//! window outside an engine) every call does nothing, as the swap's only
//! effect is on the drawn screen.

use neuron_client::ui::control::{DtName, MeshLoader};
use neuron_core::diag::{self, DumpFlags};

const SWAPPED_MATERIAL_CPP: &str = "Client\\cmn\\SwappedMaterial.cpp";

/// The interface's mesh loader, which reaches the engine's libraries.
pub fn mesh_loader(ui: &mut neuron_client::ui::tree::Ui) -> Option<&mut dyn MeshLoader> {
    match ui.mesh_loader.as_deref_mut() {
        Some(loader) => Some(loader),
        None => None,
    }
}

/// `FSwappedMaterial`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SwappedMaterial {
    /// `+0x00` the material's name (a prefix of it).
    material_name: Option<Vec<u8>>,
    /// `+0x04` the captured `Dt_name`.
    original_texture: Option<Vec<u8>>,
    /// `+0x08` its texture record.
    original_record: Option<usize>,
    /// `+0x0c` the swapped-in texture's record.
    swap_record: Option<usize>,
    /// `+0x10`.
    swapped: bool,
}

impl SwappedMaterial {
    /// The swapped-in texture is in place.
    #[must_use]
    pub fn swapped(&self) -> bool {
        self.swapped
    }

    /// `Reset`: every field cleared (nothing released).
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// `Release`: a swap undone (the original texture set back), both
    /// texture records released, both strings freed and every field
    /// cleared.
    pub fn release(&mut self, loader: Option<&mut dyn MeshLoader>) {
        let Some(loader) = loader else {
            self.reset();
            return;
        };
        if self.swapped {
            self.set_dt_name(loader, self.original_texture.clone().as_deref());
            self.release_records(loader);
            self.swapped = false;
        }
        self.release_records(loader);
        self.reset();
    }

    /// `Init(name)`: the name kept and the material's current `Dt_name`
    /// captured (`CaptureOriginal`), not swapped; false when no material
    /// of group 0 starts with the name.
    pub fn init(&mut self, loader: Option<&mut dyn MeshLoader>, name: &[u8]) -> bool {
        self.material_name = Some(name.to_vec());
        let found = loader.is_some_and(|l| self.capture_original(l));
        self.swapped = false;
        found
    }

    /// `Swap(texture, utf_file)`: an earlier swap undone, the texture
    /// loaded from the UTF file and its record kept, then set as the
    /// material's `Dt_name`.
    pub fn swap(&mut self, loader: Option<&mut dyn MeshLoader>, texture: &[u8], utf_file: &[u8]) {
        let Some(loader) = loader else {
            self.swapped = true;
            return;
        };
        if self.swapped {
            self.set_dt_name(loader, self.original_texture.clone().as_deref());
            self.release_records(loader);
            self.swapped = false;
        }
        self.swap_record = loader.load_swap_texture(texture, utf_file);
        self.set_dt_name(loader, Some(texture));
        self.swapped = true;
    }

    fn release_records(&mut self, loader: &mut dyn MeshLoader) {
        if let Some(record) = self.original_record.take() {
            loader.release_texture_record(record);
        }
        if let Some(record) = self.swap_record.take() {
            loader.release_texture_record(record);
        }
    }

    /// `CaptureOriginal`: the material's string `Dt_name` kept with its
    /// texture record; reported when it has none. False only without the
    /// material.
    fn capture_original(&mut self, loader: &mut dyn MeshLoader) -> bool {
        let name = self.material_name.clone().unwrap_or_default();
        match loader.material_texture_name(&name) {
            None => false,
            Some(DtName::Text(text)) => {
                let text = text.unwrap_or_default();
                self.original_record = loader.find_texture_record(&text);
                self.original_texture = Some(text);
                true
            }
            Some(DtName::Missing) => {
                no_dt_name(0x9c, &name);
                true
            }
        }
    }

    /// `SetDtName(texture)`: the material's string `Dt_name` set, then
    /// applied; reported without the material or the parameter.
    fn set_dt_name(&self, loader: &mut dyn MeshLoader, texture: Option<&[u8]>) {
        let name = self.material_name.clone().unwrap_or_default();
        match loader.set_material_texture_name(&name, texture) {
            None => diag::dump(
                DumpFlags::ERROR,
                &format!(
                    "{SWAPPED_MATERIAL_CPP}({}) : *** ERROR: cannot find material name {}\n",
                    0xdf,
                    String::from_utf8_lossy(&name)
                ),
            ),
            Some(false) => no_dt_name(0xd4, &name),
            Some(true) => {}
        }
    }
}

fn no_dt_name(line: u32, name: &[u8]) {
    diag::dump(
        DumpFlags::ERROR,
        &format!(
            "{SWAPPED_MATERIAL_CPP}({line}) : *** ERROR: Cannot find Dt_name parameter in material {}",
            String::from_utf8_lossy(name)
        ),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use neuron_client::ui::control::ControlMesh;

    /// One material `mv_vidmaterial` with a `Dt_name`; records numbered by
    /// the texture's first byte; every call logged.
    #[derive(Default)]
    struct Lib {
        dt_name: Option<Vec<u8>>,
        log: Vec<String>,
    }

    impl MeshLoader for Lib {
        fn load(&mut self, _: &[u8], _: &[u8]) -> Option<Box<dyn ControlMesh>> {
            None
        }
        fn material_texture_name(&mut self, prefix: &[u8]) -> Option<DtName> {
            b"mv_vidmaterial"
                .starts_with(&prefix.to_ascii_lowercase())
                .then(|| DtName::Text(self.dt_name.clone()))
        }
        fn set_material_texture_name(
            &mut self,
            prefix: &[u8],
            name: Option<&[u8]>,
        ) -> Option<bool> {
            self.material_texture_name(prefix)?;
            self.dt_name = name.map(<[u8]>::to_vec);
            self.log.push(format!(
                "set {}",
                String::from_utf8_lossy(name.unwrap_or(b"-"))
            ));
            Some(true)
        }
        fn find_texture_record(&mut self, name: &[u8]) -> Option<usize> {
            self.log
                .push(format!("find {}", String::from_utf8_lossy(name)));
            name.first().map(|&b| usize::from(b))
        }
        fn release_texture_record(&mut self, record: usize) {
            self.log.push(format!("release {record}"));
        }
        fn load_swap_texture(&mut self, name: &[u8], utf: &[u8]) -> Option<usize> {
            self.log.push(format!(
                "load {} {}",
                String::from_utf8_lossy(name),
                String::from_utf8_lossy(utf)
            ));
            name.first().map(|&b| usize::from(b))
        }
    }

    /// Init captures the original; a swap sets the new texture; a second
    /// swap puts the original back and releases both records first; the
    /// release puts the original back once more.
    #[test]
    fn a_swap_puts_the_original_back_before_the_next() {
        let mut lib = Lib {
            dt_name: Some(b"A.tga".to_vec()),
            ..Lib::default()
        };
        let mut m = SwappedMaterial::default();
        assert!(m.init(Some(&mut lib), b"MV_vidmaterial"));
        m.swap(Some(&mut lib), b"B.tga", b"x.txm");
        assert_eq!(lib.dt_name.as_deref(), Some(&b"B.tga"[..]));
        m.swap(Some(&mut lib), b"C.tga", b"x.txm");
        m.release(Some(&mut lib));
        assert_eq!(
            lib.log,
            [
                "find A.tga",
                "load B.tga x.txm",
                "set B.tga",
                "set A.tga",
                "release 65",
                "release 66",
                "load C.tga x.txm",
                "set C.tga",
                "set A.tga",
                "release 67",
            ]
        );
        assert_eq!(lib.dt_name.as_deref(), Some(&b"A.tga"[..]));
        assert_eq!(m, SwappedMaterial::default());
    }

    /// Without the material, Init is false and nothing is captured.
    #[test]
    fn init_without_the_material_is_false() {
        let mut lib = Lib::default();
        let mut m = SwappedMaterial::default();
        assert!(!m.init(Some(&mut lib), b"Other"));
        assert!(lib.log.is_empty());
    }
}
