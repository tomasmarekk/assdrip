//! Property changes are planned before the host opens a history entry.
use super::invoke;
use crate::kernel::layering::stack::Layer;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Values {
    pub layer: Layer,
    pub fabric: [u8; 3],
    pub gravity: u8,
    pub detail: u8,
}

#[derive(Clone, Copy)]
#[repr(u8)]
pub enum Property {
    Snapshot,
    Materials = 5,
    Accessory = 7,
    StoredMaterials,
    OpenGarment = 10,
    OpenPair,
}

#[repr(C)]
pub struct MaterialEdit {
    pub slot: u64,
    pub value: [f32; 5],
    pub base: [f32; 5],
    pub unchanged: u8,
    pub keep: u8,
}

blood_layout!(Values: 13, 1, fabric: 8, gravity: 11, detail: 12);
blood_layout!(MaterialEdit: 56, 8, base: 28, unchanged: 48, keep: 49, value: 8);
blood_layout!(Access: 48, 8, visible: 32, frozen: 35, locked: 36, reversed: 37, moved: 40, cached: 44);

blood_api! {
    fn ad_edit_settings(
        kind: u8, access: &Access, values: &Values,
        edits: &mut [MaterialEdit], name: &[u8],
    ) -> u32;
}

#[repr(C)]
#[derive(Default)]
pub struct Access {
    pub current: u64,
    pub requested: u64,
    pub slots: usize,
    pub saved: usize,
    pub visible: u8,
    pub preview: u8,
    pub solved: u8,
    pub frozen: u8,
    pub locked: u8,
    pub reversed: u8,
    pub posed: u8,
    pub lined: u8,
    pub moved: u8,
    pub shape: u8,
    pub turns: u8,
    pub preserve: u8,
    pub cached: u8,
}

impl Access {
    pub fn source(&self, field: Property, name: &str) -> Result<(), &'static str> {
        decision(ad_edit_settings(
            field as u8,
            self,
            &Values::default(),
            &mut [],
            name.as_bytes(),
        ))
        .map(|_| ())
    }

    pub fn materials(
        live: Option<Self>,
        slots: usize,
        edits: &mut [MaterialEdit],
    ) -> Result<bool, &'static str> {
        let field = if live.is_some() {
            Property::Materials
        } else {
            Property::StoredMaterials
        };
        let access = Self {
            slots,
            ..live.unwrap_or_default()
        };
        let blank = Values::default();
        let changed = decision(ad_edit_settings(field as u8, &access, &blank, edits, &[]))?;
        if changed && edits.iter().any(|row| row.keep > 1) {
            return Err("Invalid garment settings.");
        }
        Ok(changed)
    }
}

pub(in crate::kernel) fn decision(status: Option<u32>) -> Result<bool, &'static str> {
    match status {
        Some(3) => Ok(false),
        Some(4) => Ok(true),
        Some(1) => Err("This layer changed. Reopen Materials."),
        Some(2) => Err("Check the material slots and values."),
        Some(9) => Err("Choose an unweighted, editable accessory first."),
        Some(10) => Err("Choose an unedited static GLB or glTF garment."),
        Some(11) => Err("Choose an unedited GLB or glTF pair of gloves or footwear."),
        Some(12) => Err("Separate items before moving them."),
        Some(13) => Err("Preview the current placement first."),
        _ => Err("Invalid garment settings."),
    }
}

impl Values {
    pub fn valid(&self) -> bool {
        ad_edit_settings(
            Property::Snapshot as u8,
            &Access::default(),
            self,
            &mut [],
            &[],
        ) == Some(3)
    }
}

#[test]
fn material_snapshot_and_live_limits_never_publish_a_prefix() {
    let current = || {
        Some(Access {
            visible: 1,
            saved: 1,
            ..Access::default()
        })
    };
    let mut rows: Vec<_> = (0..4097)
        .map(|slot| MaterialEdit {
            slot,
            base: [0.; 5],
            value: [0.; 5],
            unchanged: 0,
            keep: u8::MAX,
        })
        .collect();
    rows[0].value[2] = 1.;
    rows[0].unchanged = 1;
    assert_eq!(Access::materials(None, 4097, &mut rows[..4096]), Ok(false));
    assert!(rows.iter().all(|row| row.keep == u8::MAX));
    assert_eq!(
        Access::materials(current(), 4097, &mut rows[..4096]),
        Ok(false)
    );
    assert_eq!(rows[0].keep, 1);
    assert!(rows[1..4096].iter().all(|row| row.keep == 0));
    rows[0].unchanged = 0;
    assert_eq!(
        Access::materials(current(), 4097, &mut rows[..4096]),
        Ok(true)
    );
    let bad = Err("Check the material slots and values.");
    assert_eq!(Access::materials(current(), 4097, &mut rows), bad);
    assert_eq!(Access::materials(None, 4097, &mut rows), bad);
    rows[4095].value[4] = f32::NAN;
    assert_eq!(Access::materials(current(), 4097, &mut rows[..4096]), bad);
    assert_eq!(Access::materials(None, 4097, &mut rows[..4096]), bad);
    assert_eq!(
        Access::materials(Some(Access::default()), 4097, &mut rows),
        Err("This layer changed. Reopen Materials.")
    );
    assert_eq!(Access::materials(current(), 0, &mut []), Ok(true));
}
