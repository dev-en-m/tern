use std::fs;

use collection::Values;

pub fn rows(path: &str, is_csv: bool) -> Result<Vec<Values>, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("Could not open {path}: {e}"))?;
    let text = text.trim_start_matches('\u{feff}');
    let rows: Result<Vec<Values>, String> = if is_csv {
        let mut reader = csv::ReaderBuilder::new()
            .trim(csv::Trim::All)
            .from_reader(text.as_bytes());
        let rows = reader.deserialize::<std::collections::BTreeMap<String, String>>();
        rows.map(|row| {
            let row = row.map_err(|e| e.to_string())?;
            Ok(row.into_iter().map(|(k, v)| (k, v.into())).collect())
        })
        .collect()
    } else {
        serde_json::from_str(text).map_err(|e| e.to_string())
    };
    let rows = rows.map_err(|e| format!("The data file {path} is not valid: {e}"))?;
    if rows.is_empty() {
        return Err(format!("The data file {path} has no rows."));
    }
    Ok(rows)
}
