use std::num::ParseIntError;

pub trait FromStrRadix: Sized {
    fn from_str_radix(t: &str, radix: u32) -> Result<Self, ParseIntError>;
}

pub fn parse_int<T: FromStrRadix>(s: &str) -> Result<T, ParseIntError> {
    if let Some(s) = s.strip_prefix("0x") {
        T::from_str_radix(s, 16)
    } else {
        T::from_str_radix(s, 10)
    }
}

impl FromStrRadix for u32 {
    fn from_str_radix(s: &str, radix: u32) -> Result<Self, ParseIntError> {
        u32::from_str_radix(s, radix)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimal_ok() {
        assert_eq!(parse_int::<u32>("123"), Ok(123));
    }

    #[test]
    fn decimal_leading_zero_ok() {
        assert_eq!(parse_int::<u32>("0123"), Ok(123));
    }

    #[test]
    fn invalid_is_err() {
        assert!(parse_int::<u32>("0d123").is_err());
    }

    #[test]
    fn hex_ok() {
        assert_eq!(parse_int::<u32>("0x123"), Ok(0x123));
    }
}
