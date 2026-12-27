//! Synchronous declarations for the numeric subset of the Blood ABI.
//! Keep the exceptional conversions (packed flags, strided matrices and
//! casts to scalar arrays) explicit in their owning adapters.

/// Fixed Windows x64 layout, checked by rustc and against the Blood header.
/// The first pair is size and alignment in bytes. Named offsets are always
/// relative to the record, including for fields following nested arrays.
macro_rules! blood_layout {
    ($record:ident: $size:literal, $align:literal $(, $field:ident: $offset:literal)* $(,)?) => {
        const _: () = {
            assert!(size_of::<$record>() == $size);
            assert!(align_of::<$record>() == $align);
            $(assert!(std::mem::offset_of!($record, $field) == $offset);)*
        };
    };
}

/// Declare a fieldless host choice and its checked wire mapping together.
/// The wire values are independent of Rust discriminants. Never cast a raw
/// return code to an enum, even for codes that look contiguous.
#[macro_export]
macro_rules! blood_enum {
    ($(#[$meta:meta])* $vis:vis enum $name:ident($wire:ty) {
        $($(#[$attr:meta])* $variant:ident => $value:literal),+ $(,)?
    }) => {
        $(#[$meta])*
        $vis enum $name { $($(#[$attr])* $variant,)+ }
        impl $name {
            fn decode(code: $wire) -> Option<Self> {
                match code {
                    $($value => Some(Self::$variant),)+
                    _ => None,
                }
            }
        }
    };
}

/// Describe the borrowed Rust arguments once. Each slice lowers to a pointer
/// followed by its own element count. A single record lowers to one pointer.
/// The ABI test checks names, direction, sizes and order against ad_core.h.
/// The result is wrapped in Option to distinguish a trap from a returned
/// zero. Use `as RequestName` to construct a named request for wide calls.
macro_rules! blood_api {
    ($(fn $name:ident($($params:tt)*) -> $result:ident $(as $request:ident)?;)+) => {
        $(blood_api!(@start $name [$result $($request)?] $($params)* ,);)+
    };
    (@start $name:ident [$result:ident] $($params:tt)*) => {
        blood_api!(@params $name [$result] [] [] [] [] $($params)*);
    };
    // A snapshot made exclusively of scalars has no borrowed lifetime.
    (@start $name:ident [$result:ident $request:ident] $($id:ident: $t:ident,)+ $(,)?) => {
        blood_api!(@params $name [$result $request] [] [$($id: $t,)+] [$(_: $t,)+] [$($id,)+]);
    };
    (@start $name:ident [$result:ident $request:ident] $($params:tt)*) => {
        blood_api!(@params $name [$result $request] ['a] [] [] [] $($params)*);
    };
    // Only the native polling service loads the flag, always atomically.
    // The borrow outlives the stack descriptor and the synchronous call.
    (@params $name:ident $ret:tt [$($lt:lifetime)?] [$($rust:tt)*] [$($abi:tt)*] [$($args:tt)*]
        $id:ident: &AtomicBool, $($tail:tt)*) => {
        blood_api!(@params $name $ret [$($lt)?]
            [$($rust)* $id: &$($lt)? std::sync::atomic::AtomicBool,]
            [$($abi)* _: *const $crate::kernel::StopToken,]
            [$($args)* &$crate::kernel::StopToken { flag: $id.as_ptr().cast_const().cast() },] $($tail)*);
    };
    // A surface index is one borrow. Never combine a face array from one
    // mesh with the traversal order or spatial tree from another.
    (@params $name:ident $ret:tt [$($lt:lifetime)?] [$($rust:tt)*] [$($abi:tt)*] [$($args:tt)*]
        $id:ident: &Index, $($tail:tt)*) => {
        blood_api!(@params $name $ret [$($lt)?]
            [$($rust)* $id: &$($lt)? $crate::kernel::nearest::Index<$($lt)?>,]
            [$($abi)* _: *const $crate::DVec3, _: usize, _: *const $crate::Face, _: usize,
             _: *const u8, _: usize, _: *const usize, _: usize,
             _: *const $crate::kernel::refit::Node, _: usize,]
            [$($args)* $id.points.as_ptr(), $id.points.len(), $id.faces.as_ptr(), $id.faces.len(),
             $id.flags.as_ptr(), $id.flags.len(), $id.order.as_ptr(), $id.order.len(),
             $id.nodes.as_ptr(), $id.nodes.len(),] $($tail)*);
    };
    // Keep a full skin's row offsets and influence table together. Batched
    // row windows still use explicit slices with their own start and length.
    (@params $name:ident $ret:tt [$($lt:lifetime)?] [$($rust:tt)*] [$($abi:tt)*] [$($args:tt)*]
        $id:ident: &Skin, $($tail:tt)*) => {
        blood_api!(@params $name $ret [$($lt)?]
            [$($rust)* $id: &$($lt)? $crate::Skin,]
            [$($abi)* _: *const u32, _: usize, _: *const $crate::Influence, _: usize,]
            [$($args)* $id.offsets.as_ptr(), $id.offsets.len(),
             $id.influences.as_ptr(), $id.influences.len(),] $($tail)*);
    };
    (@params $name:ident $ret:tt [$($lt:lifetime)?] [$($rust:tt)*] [$($abi:tt)*] [$($args:tt)*]
        $id:ident: &mut [$t:ty], $($tail:tt)*) => {
        blood_api!(@params $name $ret [$($lt)?]
            [$($rust)* $id: &$($lt)? mut [$t],] [$($abi)* _: *mut $t, _: usize,]
            [$($args)* $id.as_mut_ptr(), $id.len(),] $($tail)*);
    };
    (@params $name:ident $ret:tt [$($lt:lifetime)?] [$($rust:tt)*] [$($abi:tt)*] [$($args:tt)*]
        $id:ident: &[$t:ty], $($tail:tt)*) => {
        blood_api!(@params $name $ret [$($lt)?]
            [$($rust)* $id: &$($lt)? [$t],] [$($abi)* _: *const $t, _: usize,]
            [$($args)* $id.as_ptr(), $id.len(),] $($tail)*);
    };
    (@params $name:ident $ret:tt [$($lt:lifetime)?] [$($rust:tt)*] [$($abi:tt)*] [$($args:tt)*]
        $id:ident: &mut $t:ty, $($tail:tt)*) => {
        blood_api!(@params $name $ret [$($lt)?]
            [$($rust)* $id: &$($lt)? mut $t,] [$($abi)* _: *mut $t,]
            [$($args)* $id,] $($tail)*);
    };
    (@params $name:ident $ret:tt [$($lt:lifetime)?] [$($rust:tt)*] [$($abi:tt)*] [$($args:tt)*]
        $id:ident: &$t:ty, $($tail:tt)*) => {
        blood_api!(@params $name $ret [$($lt)?]
            [$($rust)* $id: &$($lt)? $t,] [$($abi)* _: *const $t,]
            [$($args)* $id,] $($tail)*);
    };
    (@params $name:ident $ret:tt [$($lt:lifetime)?] [$($rust:tt)*] [$($abi:tt)*] [$($args:tt)*]
        $id:ident: $t:ident, $($tail:tt)*) => {
        blood_api!(@params $name $ret [$($lt)?]
            [$($rust)* $id: $t,] [$($abi)* _: $t,]
            [$($args)* $id,] $($tail)*);
    };
    (@params $name:ident $ret:tt $life:tt $rust:tt $abi:tt $args:tt ,) => {
        blood_api!(@params $name $ret $life $rust $abi $args);
    };
    (@params $name:ident [$result:ident] [] [$($rust:tt)*] $abi:tt $args:tt) => {
        #[inline]
        fn $name($($rust)*) -> Option<$result> {
            blood_api!(@call $name $result $abi $args)
        }
    };
    // Use named fields for wide calls where many arguments share a type.
    (@params $name:ident [$result:ident $request:ident] [$($lt:lifetime)?]
        [$($id:ident: $t:ty,)*] $abi:tt $args:tt) => {
        struct $request$(<$lt>)? { $($id: $t,)* }
        impl$(<$lt>)? $request$(<$lt>)? {
            #[inline]
            fn invoke(self) -> Option<$result> {
                let Self { $($id,)* } = self;
                blood_api!(@call $name $result $abi $args)
            }
        }
    };
    (@call $name:ident $result:ident [$($abi:tt)*] [$($args:tt)*]) => {{
        unsafe extern "C" {
            fn $name($($abi)*) -> $result;
        }
        // SAFETY: Rust enforces initialized storage and exclusive mutable
        // borrows for the entire call. Each declared record has a matching
        // C layout. Kernels check dimensions and retain no caller pointers.
        invoke(|| unsafe { $name($($args)*) })
    }};
}
