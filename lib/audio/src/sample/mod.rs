use core::{
    fmt::Debug,
    ops::{Add, AddAssign, Mul, MulAssign, Sub, SubAssign},
};

use fixed::{
    FixedI8, FixedI16, FixedI32, FixedI64, FixedU8, FixedU16, FixedU32, FixedU64,
    types::extra::{U7, U8, U15, U16, U31, U32, U63, U64},
};
use num::Zero;

use self::average::Average;

mod average;
mod conversion;
mod iterator;

pub use conversion::*;
pub use iterator::SampleIterator;

/// Base trait for samples
pub trait SampleFormat:
    Add<Output = Self>
    + Sub<Output = Self>
    + Mul<Output = Self>
    + AddAssign
    + SubAssign
    + MulAssign
    + Zero
    + PartialOrd
    + Debug
    + Copy
    + Send
    + Sync
    + Average
    + 'static
{
    /// The minimum value of the sample
    fn min_sample() -> Self;

    /// The maximum value of the sample
    fn max_sample() -> Self;

    /// The midpoint of the sample range
    fn equilibrium() -> Self;

    /// Clamps the sample, should be done after every set of operations
    fn normalize(self) -> Self {
        num::clamp(self, Self::min_sample(), Self::max_sample())
    }
}

/// Automatic sample implementation macro
macro_rules! sample_impl {
    (float, $sample:ty) => {
        impl SampleFormat for $sample {
            #[inline]
            fn min_sample() -> Self {
                -1.0
            }

            #[inline]
            fn max_sample() -> Self {
                1.0
            }

            #[inline]
            fn equilibrium() -> Self {
                0.0
            }
        }
    };

    (unsigned_fixed, $sample:ty, $bits:ty) => {
        impl SampleFormat for $sample {
            #[inline]
            fn min_sample() -> Self {
                Self::MIN
            }

            #[inline]
            fn max_sample() -> Self {
                Self::MAX
            }

            #[inline]
            fn equilibrium() -> Self {
                Self::from_bits(1 << (<$bits>::BITS - 1))
            }
        }
    };

    (signed_fixed, $sample:ty, $bits:ty) => {
        impl SampleFormat for $sample {
            #[inline]
            fn min_sample() -> Self {
                Self::MIN
            }

            #[inline]
            fn max_sample() -> Self {
                Self::MAX
            }

            #[inline]
            fn equilibrium() -> Self {
                Self::ZERO
            }
        }
    };
}

sample_impl!(unsigned_fixed, FixedU8<U8>, u8);
sample_impl!(unsigned_fixed, FixedU16<U16>, u16);
sample_impl!(unsigned_fixed, FixedU32<U32>, u32);
sample_impl!(unsigned_fixed, FixedU64<U64>, u64);
sample_impl!(signed_fixed, FixedI8<U7>, i8);
sample_impl!(signed_fixed, FixedI16<U15>, i16);
sample_impl!(signed_fixed, FixedI32<U31>, i32);
sample_impl!(signed_fixed, FixedI64<U63>, i64);
sample_impl!(float, f32);
sample_impl!(float, f64);
