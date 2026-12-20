use fixed::{
    FixedI8, FixedI16, FixedI32, FixedI64, FixedI128, FixedU8, FixedU16, FixedU32, FixedU64,
    FixedU128,
    traits::Fixed,
    types::extra::{U7, U8, U15, U16, U31, U32, U63, U64},
};

use super::SampleFormat;

pub trait Average: Sized {
    fn average(samples: impl ExactSizeIterator<Item = Self>) -> Self;
}

macro_rules! average_impl {
    (float, $sample:ty) => {
        impl Average for $sample {
            #[inline]
            fn average(samples: impl ExactSizeIterator<Item = Self>) -> Self {
                let count = samples.len();
                if count == 0 {
                    return Self::equilibrium();
                }

                samples.fold(0.0, |acc, s| acc + s) / count as Self
            }
        }
    };

    (fixed, $sample:ty, $accumulator:ty) => {
        impl Average for $sample {
            #[inline]
            fn average(samples: impl ExactSizeIterator<Item = Self>) -> Self {
                let count = samples.len();
                if count == 0 {
                    return Self::equilibrium();
                }

                let sum = samples.fold(<$accumulator>::ZERO, |acc, s| {
                    acc + <$accumulator>::from_num(s)
                });
                Self::from_num(sum / count as <$accumulator as Fixed>::Bits)
            }
        }
    };
}

average_impl!(fixed, FixedU8<U8>, FixedU64<U8>);
average_impl!(fixed, FixedU16<U16>, FixedU64<U16>);
average_impl!(fixed, FixedU32<U32>, FixedU64<U32>);
average_impl!(fixed, FixedU64<U64>, FixedU128<U64>);
average_impl!(fixed, FixedI8<U7>, FixedI64<U7>);
average_impl!(fixed, FixedI16<U15>, FixedI64<U15>);
average_impl!(fixed, FixedI32<U31>, FixedI64<U31>);
average_impl!(fixed, FixedI64<U63>, FixedI128<U63>);
average_impl!(float, f32);
average_impl!(float, f64);

#[cfg(test)]
mod tests {
    use fixed::{
        FixedI8, FixedI64, FixedU8, FixedU64,
        types::extra::{U7, U8, U63, U64},
    };

    use crate::{SampleFormat, SampleIterator};

    #[test]
    fn extreme_fixed_values_do_not_overflow() {
        assert_eq!(
            [FixedU8::<U8>::MAX; 3].into_iter().average(),
            FixedU8::<U8>::MAX
        );
        assert_eq!(
            [FixedI8::<U7>::MIN; 3].into_iter().average(),
            FixedI8::<U7>::MIN
        );
        assert_eq!(
            [FixedU64::<U64>::MAX; 3].into_iter().average(),
            FixedU64::<U64>::MAX
        );
        assert_eq!(
            [FixedI64::<U63>::MAX, FixedI64::<U63>::MIN]
                .into_iter()
                .average(),
            FixedI64::<U63>::from_bits(0)
        );
    }
}
