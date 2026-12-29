//! An ability that points back at what gives it (CR 201.5a): "equipped creature has "{T}, Sacrifice
//! Blazing Torch: Blazing Torch deals 2 damage to any target"". Which object that is gets written
//! into the ability when it's given, so whoever pays, aims or resolves it later needn't know.

use magic_ir::AbilityDef;
use serde_json::Value;

use crate::id::ObjectId;

/// The ability as `by` gives it. Only one that names its giver costs more than a copy.
pub(crate) fn given(ability: &AbilityDef, names_giver: bool, by: Option<ObjectId>) -> AbilityDef {
    match by {
        Some(by) if names_giver => pointing_at(ability, by),
        _ => ability.clone(),
    }
}

pub(crate) fn pointing_at<T>(ability: &T, giver: ObjectId) -> T
where
    T: serde::Serialize + serde::de::DeserializeOwned,
{
    fn walk(v: &mut Value, id: u64) {
        match v {
            Value::Object(m) => {
                for (key, x) in m {
                    if key == "giver" || key == "unattachGiver" {
                        x["id"] = id.into();
                    } else {
                        walk(x, id);
                    }
                }
            }
            Value::Array(a) => a.iter_mut().for_each(|x| walk(x, id)),
            _ => {}
        }
    }
    let filled = serde_json::to_value(ability).and_then(|mut v| {
        walk(&mut v, giver.packed());
        serde_json::from_value(v)
    });
    // It was read from this form. Unfilled, it would point at nobody.
    filled.expect("an ability survives being written and read")
}
