//! Owned backing storage for the kernel's exact three-word index.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(super) struct Site {
    pub key: [u64; 3],
    child: [u32; 2],
}

blood_layout!(Site: 32, 8, child: 24);
