use crate::check::{self, Rule};
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct DesktopBrowserCommandViewerSizeSize {
    #[serde(deserialize_with = "de_i64")]
    pub width: i64,
    #[serde(deserialize_with = "de_i64")]
    pub height: i64,
}

fn check_i64(v: &mut i64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt])?;
    Ok(())
}

fn de_i64<'de, D: Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
    let mut value = <i64>::deserialize(d)?;
    check_i64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
