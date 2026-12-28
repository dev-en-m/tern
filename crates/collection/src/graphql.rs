use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _, ser::Error as _};
use serde_json::{Map, Value};

use crate::HttpDetails;

fn each_body(request: &mut Value, edit: impl Fn(&mut Map<String, Value>)) {
    match request.get_mut("body") {
        Some(Value::Object(body)) => edit(body),
        Some(Value::Array(variants)) => variants
            .iter_mut()
            .filter_map(|variant| variant.get_mut("body")?.as_object_mut())
            .for_each(edit),
        _ => {}
    }
}

pub fn deserialize<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<HttpDetails>, D::Error> {
    let mut request = Value::deserialize(deserializer)?;
    each_body(&mut request, |body| {
        body.insert("type".into(), "graphql".into());
    });
    serde_json::from_value(request).map_err(D::Error::custom)
}

pub fn serialize<S: Serializer>(
    request: &Option<HttpDetails>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    let mut request = serde_json::to_value(request).map_err(S::Error::custom)?;
    each_body(&mut request, |body| {
        body.shift_remove("type");
    });
    if let Some(fields) = request.as_object_mut()
        && fields.get("body") == Some(&Value::Object(Map::new()))
    {
        fields.shift_remove("body");
    }
    request.serialize(serializer)
}
