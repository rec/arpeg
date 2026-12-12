//! A single operation on two normalized i64 fractions fits in i128.
//! Reduce before narrowing so a large intermediate cannot wrap a deadline.

use crate::Beat;
use num_rational::Ratio;

pub(crate) const OVERFLOW: &str = "exact time exceeds the supported range";

pub(crate) fn wide(value: Beat) -> Ratio<i128> {
    Ratio::new_raw(i128::from(*value.numer()), i128::from(*value.denom()))
}

pub(crate) fn narrow(value: Ratio<i128>) -> Result<Beat, &'static str> {
    Ok(Beat::new_raw(
        i64::try_from(*value.numer()).map_err(|_| OVERFLOW)?,
        i64::try_from(*value.denom()).map_err(|_| OVERFLOW)?,
    ))
}

pub(crate) fn add(a: Beat, b: Beat) -> Result<Beat, &'static str> {
    narrow(wide(a) + wide(b))
}

pub(crate) fn mul(a: Beat, b: Beat) -> Result<Beat, &'static str> {
    narrow(wide(a) * wide(b))
}

pub(crate) fn div(a: Beat, b: Beat) -> Result<Beat, &'static str> {
    if *b.numer() == 0 {
        return Err("zero time divisor");
    }
    narrow(wide(a) / wide(b))
}

pub(crate) fn deadline(at: Beat, duration: Beat) -> Result<Beat, &'static str> {
    if *duration.numer() <= 0 {
        return Err("rhythm deadline must advance");
    }
    add(at, duration)
}
